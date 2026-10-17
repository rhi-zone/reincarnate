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

Frontends assign the types they know (e.g. `fb.system_call("Flash.Object", "typeOf", &[a], Type::String)` in `reincarnate-frontend-flash/src/translate.rs`) and use `Type::fresh_var()` placeholders elsewhere (e.g. `reincarnate-frontend-gamemaker/src/translate/mod.rs`).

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

## IR

Source: `crates/reincarnate-core/src/ir/`.

- Nodes live in typed arenas (`PrimaryMap`, `entity.rs`) and are referenced by `u32` newtype ids (`define_entity!`: `FuncId`, `BlockId`, `ValueId`, ...). Ids are scoped to their module.
- Control flow uses block parameters and branch arguments instead of phi nodes. Each block ends in a `Terminator`: `Br`, `BrIf`, `Switch`, `Return` (`ir/inst.rs`).
- `Op` variants (`ir/inst.rs`): `Const`; `Alloc`, `Load`, `Store`, `GetField`, `SetField`, `GetIndex`, `SetIndex`, `GlobalRef`; `Call`, `MakeClosure`, `CallIndirect`, `SystemCall`, `MethodCall`; `Cast`, `TypeCheck`; `StructInit`, `ArrayInit`, `TupleInit`, `Spread`; `Yield`, `CoroutineCreate`, `CoroutineResume`. There are no arithmetic, comparison or bitwise `Op` variants; those are `Op::Call` to builtin `FuncId`s.
- `SystemCall { system, method, args }` is string-keyed. The `system` names frontends emit are engine runtime namespaces, e.g. `Flash.Scope`, `Flash.Memory`, `Flash.Object`, `SugarCube.Engine`, `Harlowe.Engine`, `Harlowe.H`.
- `Type::InferVar` is a location with no type yet. `Type::Value` is the type of a genuinely dynamic value. See `ir/ty.rs` and CLAUDE.md.
- `Module::runtime_registry: HashMap<String, FuncId>` maps names of runtime-provided functions (builtins, stdlib) to `FuncId`s (`register_runtime`/`lookup_runtime` in `ir/module.rs`); `attach_runtime_body` attaches an IR body to a registered function. `Module::core_builtin_fids` holds the core arithmetic/logic builtins.
- `Module::external_imports: BTreeMap<String, ExternalImport>` is keyed by qualified name; `ExternalImport { short_name, module_path }`. The Flash frontend fills it in `populate_external_imports` (`reincarnate-frontend-flash/src/class.rs`); the TypeScript backend reads it to emit imports (`emit/imports.rs`).
- Coroutine ops exist in the IR and `coroutine-lowering` is enabled by default (`PassConfig::coroutine_lowering`). No frontend currently emits `Yield` or `CoroutineCreate`.
- `pipeline/linker.rs`: `link_modules` builds a `SymbolTable` of exported symbols per module.

## Backend

Implemented: TypeScript only (`crates/backends/reincarnate-backend-typescript`). It emits `.ts` files, `index.html` and `tsconfig.json` (`src/scaffold.rs`), and copies the runtime package (`src/runtime.rs`). Other backends are not implemented; no crate exists for them.

Per function (`emit/class.rs`):

1. `structurize::structurize` (core) produces a `Shape`.
2. `linear::lower_function_linear` (core, `ir/linear/mod.rs`) emits the core AST and runs the core AST passes below.
3. `lower::lower_function` (`lower.rs`) converts the core AST to the backend AST (`JsStmt`/`JsExpr`, `js_ast.rs`).
4. An engine rewrite runs on the backend AST: `rewrites/gamemaker.rs`, `rewrites/flash/`, or `rewrites/twine/`.
5. `rewrite_global_assignments`, then `simplify_boolean_returns` and `hoist_else_after_terminal` (`ast_passes.rs`).
6. The printer (`ast_printer.rs`) writes the output.

### Core AST passes

Driver: `lower_function_linear`, passes in `ir/ast_passes/`. Order:

1. `lower_output_nodes`, only when `LoweringConfig::output_node_system` is set (the TypeScript backend sets it to `("Harlowe.H", "h")` for Twine, `emit/mod.rs`).
2. One-shot cleanup: `eliminate_self_assigns`, `eliminate_duplicate_assigns`, `eliminate_forwarding_stubs`, `invert_empty_then`, `eliminate_unreachable_after_exit`, `rewrite_ternary` (if `config.ternary`), `rewrite_minmax` (if `config.minmax`).
3. Loop until the statement count stops changing: `forward_substitute`, `rewrite_ternary` (if `config.ternary`), `simplify_ternary_to_logical`, `absorb_phi_condition`, `fold_identical_branch_assigns`, `narrow_var_scope`, `merge_decl_init`, `fold_single_use_consts`.
4. `inline_ordered_single_use`.
5. `rewrite_foreach_loops`, only when `LoweringConfig::foreach_iterator_system` is set (the TypeScript backend sets it to `Flash.Iterator` for Flash, `emit/mod.rs`), followed by `narrow_var_scope`, `merge_decl_init`, `fold_single_use_consts`.
6. `rewrite_loop_to_while`.

`LoweringConfig` has two presets, `literal` (`minmax: false`) and `optimized` (`minmax: true`); `Default` is `optimized`. `rewrite_minmax` emits calls named `Math.max` / `Math.min` (`ir/ast_passes/control_flow.rs`).

## Runtime packages

`runtime/<engine>/ts/` holds the TypeScript runtime for each engine (`flash`, `gamemaker`, `twine`). Each has a `runtime.json` (Twine also `runtime.harlowe.json`, selected through `FrontendOutput::runtime_variant`) that deserializes into `RuntimeConfig` (`reincarnate-core/src/project/runtime.rs`): `system_modules` (SystemCall name to module path), `scaffold`, `class_preamble`, `type_definitions`, `function_signatures`, `module_exports`, `function_modules`, `runtime_type`. The backend uses it to generate imports and scaffold code.

Platform code is split per concern into TypeScript modules re-exported from an `index.ts`:

- `runtime/flash/ts/shared/platform/`: audio, graphics, images, index, input, persistence, timing.
- `runtime/flash/ts/flash/platform/`: files, graphics, images, index, input, network, persistence, timing.
- `runtime/gamemaker/ts/shared/platform/`: audio, graphics, images, index, input, persistence, system, timing, window.
- `runtime/twine/ts/platform/`: audio, dialog, history, index, input, layout, persistence, save, save-ui, settings-ui, timing, and `_overlay`.

The Flash and GameMaker `shared/platform` functions take a per-concern state object as their first parameter (e.g. `setTransform(state: GraphicsState, canvas, a, b, c, d, e, f)` in `graphics.ts`). There is no null/test platform implementation and no non-TypeScript runtime.

## Persistence

`docs/persistence.md` describes the persistence code. Only the Twine runtime has a `SaveManager` (`runtime/twine/ts/platform/save.ts`).

## Architecture decision records

See `adr/`:

- `adr/001-harlowe-h-parameter.md`
- `adr/002-typescript-strict-config.md`
- `adr/003-project-identity-and-mod-surface.md`
