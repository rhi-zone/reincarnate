# Architecture

Reincarnate translates games from a source engine into code for a target platform. Frontends turn source formats into IR, a transform pipeline rewrites the IR, and a backend emits target code plus a runtime package.

```
Source binary/scripts
        |
   Frontend        (crates/frontends/*)
        |  Vec<Module> + AssetCatalog
        v
   Transform pipeline   (crates/reincarnate-core/src/transforms)
        |
   frontend_passes      (engine-specific PureIrPass instances)
        |
        v
   Backend         (crates/backends/reincarnate-backend-typescript)
```

## Frontends

Implemented frontends (`crates/frontends/`):

| Engine | Source format | Crate |
|--------|---------------|-------|
| Flash | ABC bytecode (via the `swf` crate) | `reincarnate-frontend-flash` |
| GameMaker | GML bytecode in `data.win` (parsed by `crates/formats/datawin`) | `reincarnate-frontend-gamemaker` |
| Twine | SugarCube and Harlowe passages in HTML (`src/sugarcube`, `src/harlowe`) | `reincarnate-frontend-twine` |

No frontend crate exists for other engines.

The `Frontend` trait (`pipeline/frontend.rs`) has `supported_engines` and `extract`, which returns a `FrontendOutput`: `modules`, `assets`, `runtime_variant`, and `frontend_passes: Vec<Box<dyn PureIrPass>>`. `PureIrPass` is a marker trait on `Transform` (`pipeline/transform.rs`). The CLI appends `frontend_passes` after the whole standard pipeline, so they run after `validate-no-escaped-type-vars` and before structurization.

Frontends assign the types they know (e.g. `fb.struct_init("Object", fields)` in `reincarnate-frontend-flash/src/translate.rs`) and use `fresh_var()` placeholders elsewhere (e.g. `reincarnate-frontend-gamemaker/src/translate/mod.rs`). Each placeholder is a distinct `InferVar`, drawn from the module's `TypeVarAllocator` (`ModuleBuilder::type_vars()`), which `FunctionBuilder::new` takes so that functions built outside the module still allocate from it.

## Transform pipeline

Passes implement `Transform` and declare `requires()` and `invalidates()`. The pipeline topo-sorts enabled passes and re-inserts passes that another pass invalidates (`pipeline/transform.rs`). Pass list: `all_passes()` in `crates/reincarnate-core/src/transforms/mod.rs`.

| Pass | Effect | Requires | `run_once` |
|------|--------|----------|------------|
| `inline` | Inlines calls to functions marked `InlineHint::Always` (single block, single return, parameter types equal to argument types) | | yes |
| `constant-folding` | Replaces operations whose operands are all constants with `Op::Const`; invalidated by `mem2reg`, so it runs again after it | | no |
| `cfg-simplify` | Forwards empty blocks, merges single-predecessor blocks, removes trivial block parameters, clears unreachable blocks, collapses `BrIf` with identical targets | | yes |
| `coroutine-lowering` | Rewrites coroutine functions into state-machine resume functions and rewrites callers | | no |
| `mem2reg` | Promotes `Alloc`/`Store`/`Load` to SSA values | `coroutine-lowering` | yes |
| `redundant-cast-elimination` | Removes `Cast(v, ty)` when `v` already has type `ty` | `mem2reg`, `constant-folding` | no |
| `dead-code-elimination` | Simplifies constant branches, removes dead instructions, unreachable blocks and dead block parameters | `redundant-cast-elimination` | yes |
| `validate-no-escaped-type-vars` | Fails the pipeline with `CoreError::UnresolvedInference`, listing every location that still has a `Type::InferVar`; cannot be skipped through `PassConfig` | `dead-code-elimination` | yes |

There is no type inference pass in the pipeline. `docs/design/type-inference.md` is a design for one and is not implemented.

`run_once` passes are skipped on fixpoint iterations after the first. Fixpoint iteration is off by default (`PassConfig::fixpoint`, `pipeline/config.rs`).

## Type checker

`check_module` (`crates/reincarnate-core/src/typecheck/`) runs once per module after the last pass, frontend passes included, and `cmd_emit` calls it with or without `--no-emit`. It checks each operation, call, branch edge and return against the types it accepts and determines, and returns `CoreError::IllTyped` with every refusal in the module. It changes nothing. The `CheckedModule` it returns has no other constructor, and `BackendInput::modules` holds only those. An operation whose typing rule is not settled is refused as `Rule::Unestablished`; TODO.md lists them.

## IR

Source: `crates/reincarnate-core/src/ir/`.

- Nodes live in typed arenas (`PrimaryMap`, `entity.rs`) and are referenced by `u32` newtype ids (`define_entity!`: `FuncId`, `BlockId`, `ValueId`, ...). Ids are scoped to their module.
- Control flow uses block parameters and branch arguments instead of phi nodes. Each block ends in a `Terminator`: `Br`, `BrIf`, `Switch`, `Return` (`ir/inst.rs`).
- `Op` variants (`ir/inst.rs`): `Const`; `Alloc`, `Load`, `Store`, `GetField`, `SetField`, `GetIndex`, `SetIndex`, `GlobalRef`; `Call`, `MakeClosure`, `CallIndirect`; `Cast`, `TypeCheck`; `StructInit`, `ArrayInit`, `TupleInit`, `Spread`; `Yield`, `CoroutineCreate`, `CoroutineResume`. There are no arithmetic, comparison or bitwise `Op` variants; those are `Op::Call` to builtin `FuncId`s. No operation names the function it calls by a string.
- `Function::implementation` (`ir/func.rs`) says how a function is implemented: an IR body, a core primitive (the closed enum `Primitive`, `ir/primitive.rs`), or externally, by the runtime library or the target. The Twine frontend declares an external function when a passage first calls it (`runtime_fns.rs`, a table of signatures per story format).
- `Type::InferVar` is a location with no type yet. `Type::Value` is the type of a genuinely dynamic value. See `ir/ty.rs` and CLAUDE.md.
- `Module::runtime_registry: HashMap<String, FuncId>` maps names of runtime-provided functions (builtins, stdlib) to `FuncId`s (`register_runtime`/`lookup_runtime` in `ir/module.rs`); `attach_runtime_body` attaches an IR body to a registered function. `Module::core_builtin_fids` holds the core arithmetic/logic builtins.
- `Module::types: PrimaryMap<TypeId, TypeDecl>` is the authoritative type representation; `TypeDecl::Object` carries `name`, `namespace`, `visibility`, `parent`, `fields`, `methods` and `class_ref`. Instance-side entries are keyed by plain name in `Module::type_names` (`"Foo"`); static-side (classref) entries by `"classref::Foo"`; both have `name: Some("Foo")`. `ClassDef.type_id` is the instance-side `TypeId`; a pure struct is a `TypeDecl::Object` whose `TypeId` is no `ClassDef.type_id`. Frontends write types through `ModuleBuilder::add_struct(StructDef)` and `intern_type()`.
- `Module::external_imports: BTreeMap<String, ExternalImport>` is keyed by qualified name; `ExternalImport { short_name, module_path }`. The TypeScript backend reads it to emit imports (`emit/imports.rs`).
- Coroutine ops exist in the IR and `coroutine-lowering` is enabled by default (`PassConfig::coroutine_lowering`). No frontend currently emits `Yield` or `CoroutineCreate`.
- `pipeline/linker.rs`: `link_modules` builds a `SymbolTable` of exported symbols per module.

## Backend

Implemented: TypeScript only (`crates/backends/reincarnate-backend-typescript`). It emits `.ts` files, `index.html` and `tsconfig.json` (`src/scaffold.rs`), and copies the runtime package (`src/runtime.rs`). Other backends are not implemented; no crate exists for them.

Per function (`emit/class.rs`):

1. `structurize::structurize` (core) produces a `Shape`.
2. `linear::lower_function_linear` (core, `ir/linear/mod.rs`) emits the core AST and runs the core AST passes below.
3. `lower::lower_function` (`lower.rs`) converts the core AST to the backend AST (`JsStmt`/`JsExpr`, `js_ast.rs`).
4. For GameMaker, `rewrites/gamemaker.rs` runs on the backend AST.
5. `rewrite_global_assignments`, then `simplify_boolean_returns` and `hoist_else_after_terminal` (`ast_passes.rs`).
6. The printer (`ast_printer.rs`) writes the output.

### Core AST passes

Driver: `lower_function_linear`, passes in `ir/ast_passes/`. Order:

1. One-shot cleanup: `eliminate_self_assigns`, `eliminate_duplicate_assigns`, `eliminate_forwarding_stubs`, `invert_empty_then`, `eliminate_unreachable_after_exit`, `rewrite_ternary` (if `config.ternary`), `rewrite_minmax` (if `config.minmax`).
2. Loop until the statement count stops changing: `forward_substitute`, `rewrite_ternary` (if `config.ternary`), `simplify_ternary_to_logical`, `absorb_phi_condition`, `fold_identical_branch_assigns`, `narrow_var_scope`, `merge_decl_init`, `fold_single_use_consts`.
3. `inline_ordered_single_use`.
4. `rewrite_loop_to_while`.

`LoweringConfig` has two presets, `literal` (`minmax: false`) and `optimized` (`minmax: true`); `Default` is `optimized`. `rewrite_minmax` emits calls named `Math.max` / `Math.min` (`ir/ast_passes/control_flow.rs`).

## Runtime packages

`runtime/<engine>/ts/` holds the TypeScript runtime for each engine (`flash`, `gamemaker`, `twine`). Each has a `runtime.json` (Twine also `runtime.harlowe.json`, selected through `FrontendOutput::runtime_variant`) that deserializes into `RuntimeConfig` (`reincarnate-core/src/project/runtime.rs`): `engine`, `function_bindings` (external function to a method of its first argument or a function of the global scope), `scaffold`, `class_preamble`, `type_definitions`, `function_signatures`, `module_exports`, `function_modules`, `runtime_type`. The backend uses it to generate imports and scaffold code. A program that calls an external function with no binding, no `function_modules` entry and no native construct in the backend (`is_native_external`, `lower.rs`) is refused, and the error names the caller and the function.

Platform code is split per concern into TypeScript modules:

- `runtime/gamemaker/ts/shared/platform/`: input, persistence, system, timing, window.
- `runtime/twine/ts/platform/`: audio, history, index, timing.

The GameMaker `persistence.ts` functions take a per-concern state object as their first parameter (e.g. `storePersistence(state: PersistenceState, key, data)`). There is no null/test platform implementation and no non-TypeScript runtime.

## Persistence

`docs/persistence.md` describes the persistence code.

## Architecture decision records

See `adr/`:

- `adr/001-harlowe-h-parameter.md`
- `adr/002-typescript-strict-config.md`
- `adr/003-project-identity-and-mod-surface.md`
