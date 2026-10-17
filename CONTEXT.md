# Ubiquitous Language — Reincarnate

Terms with a precise meaning here, easily confused with a sibling concept.

---

## IR
_Avoid:_ AST, syntax tree

SSA-like, block-argument format (blocks carry typed parameters, branches pass arguments explicitly). The sole channel between pipeline stages. Not an AST.

The AST type (`crates/reincarnate-core/src/ir/ast.rs`) and the linear lowering that produces it (`lower_function_linear`, `ir/linear/mod.rs`) live in core but are called by the backend after structurization (`structurize::structurize` then `linear::lower_function_linear`, e.g. `crates/backends/reincarnate-backend-typescript/src/emit/class.rs`).

---

## Frontend
_Avoid:_ parser, decompiler, extractor

The `Frontend` trait (`pipeline/frontend.rs`): `extract` takes a `FrontendInput` and returns `FrontendOutput { modules: Vec<Module>, frontend_passes: Vec<Box<dyn PureIrPass>>, .. }`. Knows the source engine; must not know a target language (CLAUDE.md, Law 2).

---

## Backend
_Avoid:_ emitter, compiler

The `Backend` trait (`pipeline/backend.rs`): consumes modules, emits target-language output. Knows the target language; must not know a source engine. Structurization and scaffolding are part of the backend stage; the TypeScript backend is the only implementation in the workspace.

---

## Transform / TransformPipeline
_Avoid:_ "a transform" for the sequence; "the pipeline" for one pass

- `Transform` (`pipeline/transform.rs`): one pass, `apply(module, dirty)`. Declares `requires()` (pass names that must precede it) and `invalidates()`.
- `TransformPipeline`: the ordered sequence of passes; built by topo-sorting enabled passes on `requires()` and expanding `invalidates()` into re-runs.

---

## PureIrPass
_Avoid:_ transform, pass (unqualified)

Marker trait (`pub trait PureIrPass: Transform {}`) for passes that are stateless and IR-only. Frontends can only inject `PureIrPass` instances (`FrontendOutput::frontend_passes`), added to the pipeline with `add_pure`.

---

## Mem2Reg
_Avoid:_ variable promotion, phi insertion

`transforms/mem2reg.rs`: promotes `Op::Alloc` / `Store` / `Load` chains to direct value references. Has `promote_single_store` and `promote_multi_store` (dominance-frontier phi placement).

---

## InferVar / Value
_Avoid:_ `Type::Unknown`, `Type::Var` (retired names)

`Type::InferVar(TypeVarId)`: a not-yet-resolved inference variable. Every placeholder has its own id, issued by the owning module's `TypeVarAllocator` (`TypeVarAllocator::fresh_var`, `ModuleBuilder::fresh_var`, `FunctionBuilder::fresh_var`); ids are unique within a module, and two `InferVar`s are equal only if they are the same variable. `ValidateNoEscapedTypeVars` returns `CoreError::UnresolvedInference` (not skippable) if any `InferVar` survives in value types, signatures, globals or type-declaration fields; diagnostic code `RC0006` is named in comments.

`Type::Value`: the honest type of a genuinely dynamic value; backends present it idiomatically (TypeScript: `unknown`). Rules for how the two may and may not be used are in CLAUDE.md ("Quality").

---

## Coroutine Lowering
_Avoid:_ async/await lowering, generator lowering

`transforms/coroutine_lower.rs`: splits blocks at `Op::Yield`, builds a state struct and a resume function, rewrites callers. The IR uses `Op::Yield` and `Type::Coroutine { yield_ty, return_ty }` independent of source language.

---

## Module
_Avoid:_ file, namespace, package

Compilation unit (`ir/module.rs`): functions, `types: PrimaryMap<TypeId, TypeDecl>`, `type_names`, classes, globals, `runtime_registry`, entry point. A frontend returns `Vec<Module>`; the Flash frontend produces one module per `DoAbc`/`DoAbc2` tag (`crates/frontends/reincarnate-frontend-flash/src/lib.rs`).

---

## RuntimeRegistry (`module.runtime_registry`)
_Avoid:_ stdlib, builtin table

`HashMap<String, FuncId>` mapping engine API function names to IR functions with typed signatures, registered via `Module::register_runtime`. Core arithmetic builtins are registered separately by `register_core_builtins` and tracked in `core_builtin_fids`.

---

## StructDef
_Avoid:_ type declaration

Parameter type of `ModuleBuilder::add_struct()` (`ir/module.rs`, `ir/builder.rs`). Not stored on `Module`; the stored representation is `module.types`.

---

## Structurization
_Avoid:_ lowering, code generation

`ir/structurize.rs`: recovers structured control flow from the block CFG, producing a `Shape` tree (`structurize(func) -> Shape`). Read by the backend after the transform pipeline; not a `Transform`.
