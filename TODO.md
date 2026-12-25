# TODO

Every item here is open and was checked against the code or comes from a direct user statement. Anything not listed is not known to be true.

Entries recorded on 2026-10-18 come from a read-only audit of the sources at HEAD 9cb6c231 and of the 2026-10-17 deletion arc (`6ace1554` through about `58b7da7d`). File:line references come from the audit's sub-agents, which read each site; they were not all re-read. Nothing in the audit built or ran the translators. `cargo test --workspace --offline -- --include-ignored` was run by an earlier session agent on 2026-10-18: 859 passed, 0 failed (reported, not re-run by the audit). Corpora: `scripts/check-corpora.sh` stops each corpus at its first refusal and no mode collects all refusals; `deadestate`, `bounty`, `undertale`, `dol` and `flashcc` each produced one refusal and no check summary.

## Architecture and cross-cutting design

### Backends beyond TypeScript

User's rationale: "the typescript backend is an excuse for claude to be sloppy". Several backends are planned, not one (user: "why pick one"). None is started. `docs/design/shared-backend.md` designs what they share and the build steps; step 1 (calls by id) is implemented.
- Strictly validated: C# (NativeAOT), Kotlin/Native, Rust with a garbage-collected heap (the user pointed to Ruffle as evidence that Rust can hold these object graphs).
- LuaJIT on LÖVE: an idea from the user, not evaluated. LÖVE brings its own graphics, audio, input and file layer; Lua checks no types, so the IR type checker would be the only check.
- Host layer: emitted code and runtimes depend on interfaces for graphics, audio, input and files, never on a library directly (the user suggested dependency inversion). SDL is one candidate implementation for the native backends; which parts it should cover is open.

### The IR type checker refuses what has no established typing rule

`check_module` (`crates/reincarnate-core/src/typecheck/`) runs after the last pass, and a backend accepts only the `CheckedModule` it returns. An operation whose typing rule nothing in the code base settles is refused as `Rule::Unestablished`. Each of these needs a decision about what the IR means before code that uses it can be emitted:

- `Op::GetIndex` / `Op::SetIndex`: what an index outside an array, or a key that is not in a map, gives or does. No indexing passes the checker until this is settled.
- `CastKind::NullableCoerce` that can fail: its comment (`ir/inst.rs`) gives null, `FunctionBuilder::cast` records the target type without null, and the TypeScript backend prints `asType(..)!`.
- `Constant::Null`: its type is `Option(Value)`, and there is no type for null alone, so every null constant is refused.
- `Op::Alloc` / `Op::Load` / `Op::Store` left after `mem2reg`, and `CaptureMode::ByRef`: no type for a reference to a cell.
- `Op::ArrayInit` of no elements or of elements of different types (see "`Op::ArrayInit` element type has no inference rule").
- `Op::Spread`, `Op::Yield`, `Op::CoroutineCreate`, `Op::CoroutineResume`, and functions with `coroutine` set.
- `cmp_*` of operands that are not scalars or may be null, `array_contains_arr` of elements that are not scalars, and `Terminator::Switch` on a value that is not of one scalar type.
- `Op::TypeCheck` that must tell one numeric type from another, or arrays by element type, or that checks for null, an enum, a map, a tuple, a function, a class reference or a coroutine.
- A rest parameter whose type is not `Array(T)`. The checker reads `Array(T)` as the list the function receives, so each argument is a `T`. The generated signature of the GameMaker `array_concat` (`builtins_generated.rs:412`) instead gives its rest parameter the type of one argument, which is an array; nothing states which reading is the rule.
- `Type::Instance` with type arguments (see the next section on declared arity).
- `CastKind::Coerce` between the types that `scalar_coercion_defined` (`typecheck/types.rs`) leaves out, listed next.

### Constant folding and the TypeScript backend convert differently

`fold_cast` (`crates/reincarnate-core/src/transforms/const_fold.rs`) and `ast_printer.rs` do not give the same result for these `Coerce` casts, so the same source expression has two values depending on whether its operand is constant. The type checker refuses such a cast, but does not see one that was folded:

- To `UInt(32)` from a float: `-1` folds to 0; emission (`>>> 0`) gives 2^32 - 1. From a signed integer, `fold_cast` gives 2^64 - 1, which `fold_function` rejects because it is no `UInt(32)`, so that cast stays and is refused.
- From `UInt(64)` to another integer type: folding takes the low bits, emission holds the operand as a double.
- To an 8 or 16 bit integer: folding wraps, emission does nothing.
- To or from `Float(32)`: folding does not round to 32 bits, nor does emission.

Two more differences in folding, not casts:
- String ordering: folding compares UTF-8 bytes, emission UTF-16 code units. They differ for a character above U+FFFF against one in U+E000 to U+FFFF.
- `not_bool` and the condition of a `BrIf` fold for constants that are not `Bool`, by JavaScript truthiness (`is_constant_truthy`). This is a language's rule in core, and it hides an ill-typed operand from the type checker by folding it away.

### `emit` does not run the target's type checker

`cmd_emit` (`crates/reincarnate-cli/src/main.rs`) reports success once the files are written; only `check` runs `tsgo` on them.

### `check` installs an unpinned TypeScript compiler, and two at once can break it (2026-12-25)

The checker (`reincarnate-checker-typescript/src/lib.rs`) runs `bunx @typescript/native-preview` without a version, so the result depends on the day. Two `check` processes that start while `bunx` installs the package fail now and then with "failed copying files from cache" or "Cannot find package '#getExePath'". `tests/twine_stories.rs` runs one at a time for this reason.

### The IR type checker does not check dominance

`check_module` checks that an operand is defined somewhere in the function, not that its definition dominates the use. IR that breaks this is emitted.

### Field accesses use qualified names that no type declares

A Flash field access names the field with its namespace (`classes:BaseContent::flags`), and the TypeScript backend drops everything up to the last `::` (`lower.rs:357`, `emit/imports.rs:524`). The type checker looks the name up as written, so an access whose class declares the short name is refused as an unknown field. Which form the IR holds must be settled in the frontend; two fields that differ only in namespace print alike today.

### Engine names in `reincarnate-core` (CLAUDE.md Law 2)

Verified present in the working tree (2026-10-18):
- `crates/reincarnate-core/src/ir/ast_passes/control_flow.rs` (`rewrite_minmax`, `:252`): emits the JavaScript names `Math.max` / `Math.min` (`:286-297`) (target-language knowledge in core).

### Runtime functions whose signatures are not known (2026-12-25)

Every call goes to a declared function. These are declared with an unresolved type or with `Value`, so the type checker refuses each call of one by name:

- SugarCube (`sugarcube/runtime_fns.rs`): `state_get`, `state_set`, `setup_get`, `setup_set` (no story variable has a declared type), `output_print_markup`, `output_set_attribute`, `audio_audio`, `audio_masteraudio`, `js_global`, `js_new`, `js_regexp`, the JavaScript operators on operands of unknown type (`js_add` and the other `js_*` but `js_string_to_number` and `js_primitive_to_string`), `instanceof_val`, `global_number`, `global_string`, `array_is_array`.
- Harlowe (`harlowe/runtime_fns.rs`): `state_get`, `state_set`, `state_check_temp_set`, `state_bind_ref`, `h_print_markup`, `plus`, `minus`, `contains`, `is_in`, `get_property`, `set_property`, `str`, `array`, `datamap`, `dataset`, `either`, and `audio_track`, `audio_playlist`, `audio_group`, `audio_master_audio`.
- GameMaker (`register_gml_syscall_intrinsics`, `lib.rs`): `GameMaker.Instance.*`, `GameMaker.Global.get`, `GameMaker.Global.set`, `getInstances`, `getInstancesOf`, `@@NewGMLObject@@`. Their signatures do not say what they return. They wait for `docs/design/gamemaker-instances.md`.
- Flash (`primitives.rs`): see "Flash `Value`-operand primitives exist only in the TypeScript backend".

### Twine runtime functions that no backend implements (2026-12-25)

These have a signature but no entry in `runtime/twine/ts/runtime.json` or `runtime.harlowe.json`, so the TypeScript backend refuses a program that calls one: `navigation_goto`, `navigation_back`, `navigation_return`, `visited`, `output_link_block_start`, `output_passage_link_block_start`, `output_link_block_end`, `output_timed_*`, `output_repeat_*`, `math_clamp`, `math_ease_in_out` (all SugarCube; `<<goto>>` and `<<back>>` need `Engine.play`), `string_replace_all` (not in the ES2020 library the output is checked against) and Harlowe `audio_playlist`.

### Closures are refused end to end

`crates/backends/reincarnate-backend-typescript/src/lower.rs:336` refuses every `MakeClosure`; `emit/mod.rs:143-157` (`refuse_closure_functions`, called at `:198` and `:1282`) refuses any module containing a `MethodKind::Closure` function. Everything that produces a closure is therefore refused or fails at emit:
- GameMaker `with` bodies are extracted as `MethodKind::Closure` (`translate/with_body.rs:455`), so every `with` block is refused at emit (derived from the code, not run).
- GameMaker `@@NewGMLObject@@` (`rewrites/gamemaker.rs:332`).
- Harlowe hooks and lambdas (`harlowe/translate.rs:1030`, `:1089`, `:1235`, `:1280-1297`, `:1444`, `:1650`), SugarCube arrow functions (`sugarcube/translate.rs:532`), AVM2 `newfunction` (`flash/translate.rs:1043`).

`docs/design/closures.md` surveys the representation options and their tradeoffs; it awaits an owner decision. The messages at `lower.rs:336` and `emit/mod.rs:143` state no dependency.

Found during that survey (2026-10-18, read from the code, not run):
- The IR has no type for an `Alloc` pointer or a cell (the `Alloc` result is a fresh `InferVar`, `reincarnate-core/src/ir/builder.rs:731-736`), so `CaptureMode::ByRef` has no representation. The lowering's effect model (`ir/effects.rs`) treats every captured cell as captured by reference, which is safe for both.
- `MakeClosure::func` is a `String`, not a `FuncId` (`ir/inst.rs:143`; `ir/name_table.rs:13-17`).
- `JsExpr::ArrowFunction` is printed and rewritten (`ast_printer.rs:1099`, `rewrites/gamemaker.rs`) but nothing constructs it (grep for constructors).

### Coroutines are refused

`crates/reincarnate-core/src/transforms/coroutine_lower.rs:39` returns `UnsupportedLowering` for every function with `coroutine` set. The earlier lowering was removed in `d5bb07ff`; `CoroutineCreate` and `CoroutineResume` callers are not rewritten. No dependency is stated.

### Exception model: implement `docs/design/exceptions.md`

Not implemented; until it is, these refuse: SugarCube `throw` and `try`; GameMaker runtime faults (refusals in `crates/frontends/reincarnate-frontend-gamemaker/src/translate/ops.rs` that cite a GML runner error the IR cannot express: `divisor_refusal` for `Rem`/`Mod`, `bool_arith_refusal`, `string_arith_refusal`, `string_number_cmp`, `string_conversion`, `variable_operand_error`, `cmp_refusal`) and GMS 2.3+ `try` (no refusal site located; SPECULATION: `lib.rs:314-319`); Flash exception handlers.

`docs/design/exceptions.md` lists open questions: reference runtime, stack traces, resource exhaustion, caught-value typing in the TypeScript and Kotlin backends.

### `rewrite_minmax` changes results

`rewrite_minmax` (`crates/reincarnate-core/src/ir/ast_passes/control_flow.rs:252`) turns `a >= b ? a : b` into `Math.max(a, b)`, and is on in the optimized preset (`pipeline/config.rs`). With `a` NaN the ternary gives `b` and `Math.max` gives NaN (run with bun: `NaN >= 1 ? NaN : 1` is 1, `Math.max(NaN, 1)` is NaN). They also differ for `-0` against `0`. It puts a JavaScript name into core as well.

### `hoist_allocs` gives every loop iteration the same variable

`hoist_allocs` (`crates/reincarnate-core/src/ir/func.rs:179`, called at `crates/backends/reincarnate-backend-typescript/src/emit/class.rs:145` and `:513`) moves every `Op::Alloc` to the entry block. A variable that a closure made in a loop captures by reference must be new in each iteration; hoisted, all the closures share one. Found by reading; it has no effect until `CaptureMode::ByRef` passes the checker.

## Core IR, type system and type inference

### Type inference: implement `docs/design/type-inference.md`

The design is not implemented. The old inference engine is being deleted from `crates/` (see below). Owner answers to D1-D7 (2026-10-17) are in §10 of that document; its rule text is not yet revised to match. Only D5 (function duplication) is still marked `OPEN`.

- Rule 2 does not specify how declaration evidence is weighed against other evidence (open).

### `Type::Instance` type arguments have no declared arity

`Type::Instance(TypeId, Vec<Type>)` carries the type arguments of a generic class (`docs/design/type-inference.md` §3, written `Instance(TypeId, [args])`). No `TypeDecl`, `StructDef` or `ClassDef` declares type parameters, so the type checker refuses every argument list, and the TypeScript class emitter prints `class Box` without `<T>` while a use site prints `Box<number>` (a TypeScript error). No frontend produces arguments, so no emitted output is affected today. Where a class declares its parameters, how a method refers to them, and how a generic `parent` is written are undecided (see the type-parameter entry below).

### Runtime checks against a generic `Instance`

`Op::TypeCheck` and the `NullableCoerce` form of `Op::Cast` print `instanceof` / `asType` against the class only; the arguments of a generic class are erased at run time, so no emitted code can verify them. `reject_erased_args` (`crates/backends/reincarnate-backend-typescript/src/ast_printer.rs`) fails the print with an error when the target has arguments rather than testing the class and dropping them. What the IR means by such an op (forbidden by a core check, allowed and class-only, or something else) is undecided.

### Type parameters are not represented

`FunctionSig` has no type parameters and `Type` has no variable bound by one, so a parametric function (`docs/design/type-inference.md` §4.6) cannot be written in the IR. This also blocks SugarCube `clone` (see below). The representation was not implemented because it depends on points the document does not settle: how a parameter reference is bound (an id unique within the module, or a position within its declaring item), whether a method sees its class's parameters implicitly or re-declares them, whether parameters carry bounds, variance of class arguments, whether a parameter carries a source name, and alpha-equivalence of generic function types. `Type::Function(FunctionSig)` shares the signature type, so those points apply to generic function values too. Equality on `FunctionSig` is structural.

### Stale `CLAUDE.md` Goal / Law citations

`CLAUDE.md` no longer has a Goal or numbered Laws. These sites still cite them: `docs/design/type-inference.md:21` (Goal), `:34` (Law 3), `:82` (Law 4); `docs/design/exceptions.md:17`, `:129`, `:133`, `:213`, `:361`, `:442`, `:506`, `:580`; `CONTEXT.md:19`; `TODO.md:13` (heading), `:247`; `crates/backends/reincarnate-backend-typescript/src/rewrites/gamemaker.rs:305`; `crates/reincarnate-core/src/ir/module.rs:625`; `crates/reincarnate-core/src/pipeline/transform.rs:70`; `crates/reincarnate-core/src/pipeline/frontend.rs:40`; `crates/frontends/reincarnate-frontend-gamemaker/src/translate/variable_access.rs:683`; `tools/gen-gml-builtins/src/main.rs:100`. The quoted rule behind each citation is not in `CLAUDE.md` now; which rules they stood for is UNVERIFIED.

### `ts_type_with_names_and_module` resolves only a top-level `Instance`

`crates/backends/reincarnate-backend-typescript/src/types.rs`: for any type that is not itself `Instance` it calls `ts_type_with_names`, which calls `ts_type`, which fails on an `Instance` nested in `Array`, `Map`, `Option`, `Tuple`, `Union` or `Function`. By reading, not by running a case. Instance arguments are printed through the function recursively, so they are not affected.

### Repository formatting and hooks

- At HEAD, `cargo fmt --all` rewrites `crates/frontends/reincarnate-frontend-gamemaker/src/translate/ops.rs` and `crates/frontends/reincarnate-frontend-gamemaker/src/translate/tests.rs` without any edit to them, so the tree is not rustfmt-clean.
- `.git/hooks/pre-commit` says the live hook is `.githooks/pre-commit`, and `.githooks/` does not exist, so no pre-commit hook runs.

### `Op::ArrayInit` element type has no inference rule

The GameMaker translator lowers `@@NewGMLArray@@` (array literal) to `Op::ArrayInit` typed `Array(InferVar)`, as the Twine frontend does for JS array literals. `docs/design/type-inference.md` does not yet state a rule joining the elements' types into that element variable. Until the solver exists, every such literal ends as an unresolved `InferVar` and stops the pipeline at `ValidateNoEscapedTypeVars` (`CoreError::UnresolvedInference`, `crates/reincarnate-core/src/error.rs:23`).

### Old inference engine, frontend guesses, silent fallbacks: deletion in progress

An agent is deleting them and replacing unhandled cases with hard errors. `cargo check --workspace` succeeds (re-run 2026-10-18) and `cargo test --workspace --offline -- --include-ignored` passed, 859 passed and 0 failed (2026-10-18), while the deletion is in progress. Its list of unhandled cases has not been delivered yet; add it here when it is.

### `>>>` and `>>>=` on a non-`Int(32)` operand

`FunctionBuilder::ushr` coerces each non-`Int(32)` operand with `Cast(Coerce)` to `Int(32)` (ToInt32; same bits as ToUint32). Whether the TypeScript emission of that cast from a `Value`/`InferVar` operand performs ToInt32 has not been checked end to end.

### The `literal` preset's pipeline is refused

`pipeline/config.rs:288-295` and `transforms/mod.rs:189-199`: the `literal` preset disables dead-code elimination, which `validate-no-escaped-type-vars` requires, so the preset's pipeline is refused (`TransformPipeline::validate_ordering` returns the `requires` error). The code comment at `pipeline/config.rs:290` calls this a "Known defect".

### Core gaps stated only by code comments (UNVERIFIED)

Each is the claim of a comment that cites TODO.md; none was re-checked against the code on 2026-10-18.
- `reincarnate-core/src/ir/module.rs:170`: `TypeDecl::Object.methods` is not populated; no frontend or core code pushes to it, so it is always empty.
- `reincarnate-core/src/ir/module.rs:176`: `TypeDecl::Object.class_ref` is not populated; no frontend or core code sets it, so it is always `None`.
- `reincarnate-core/src/ir/module.rs:339`: `Module::type_names` is not serialized and nothing rebuilds it after deserialization, so a deserialized module has an empty index.

### Evaluation order: what the lowering does not cover

The lowering and the core syntax tree passes keep the IR's order of effects (`ir/effects.rs`, `ir/linear/emit.rs`, `ir/ast_passes/`; tests in `reincarnate-backend-typescript/src/emit/evaluation_order_tests.rs`). Found on 2026-12-25 while making them do so, and still open:
- A getter that writes, raises or calls can be reordered against other reads: the IR defines `GetField` as a plain read and has no information about accessors. Setters are treated as calls.
- The model assumes that a `GlobalRef` never changes, and that the function a runtime binding leads to (`rt.State.get`) stays the same while the arguments of the call are evaluated.
- Every call of a function that is not a core primitive counts as able to do anything. A declaration cannot state that an external function has no effects (`string_index_of`, `math_round`), and the effects of a function with an IR body are not computed from it, so such calls get names they do not need.
- The syntax tree names the functions it calls, so its passes and the backend (`lower_call`) take a user function named like a core primitive (`select`) for the primitive.
- The backend's own rewrites (`reincarnate-backend-typescript/src/rewrites/`, `src/ast_passes.rs`) were not audited for order.
- `CallIndirect` whose callee is a field read prints `o.f(x)`, which binds `this`.
- Generated names (`v{index}`) are not checked against source variables of the same name.
- Leftover block parameter assignments that nothing reads (`n = n_next`) are printed.
- `rewrite_minmax` matches only `Expr::Cmp`, which the lowering does not construct, so it does nothing on lowered IR.

### Fallthrough between switch cases is printed with a labeled block

A case that runs into the next one comes out right, but not as anyone would write it: `case 1: a; case 2: b; break; default: c` prints `a` and `c` in the `switch`, `b` after it, and a labeled `break` in the default (`a_case_runs_into_the_next_one` in the backend's order tests). `Stmt::Switch` and `Shape::Switch` have no way to say that a case goes on with the next one. Whoever adds it has to see to the passes that take the end of a case for the end of the `switch`, and to `sink` in `ir/linear/emit.rs`, which moves a value into the one case that uses it.

### Removed with no replacement and no refusal

Deleted by `6ace1554` and neighbors; nothing replaces the responsibility and nothing refuses its absence:
- Narrowing `Value` to concrete types: no pass does it (`reincarnate-core/src/ir/ty.rs:59-62`).
- Declaring struct fields seen only through constructor and method `SetField` (`ConstructorStructInfer`, `TypeDecl::inferred`). What declares GameMaker instance fields now is UNVERIFIED.
- Promoting Int 0/1 to Bool where a Bool is demanded (`IntToBoolPromotion`).
- `Module::external_function_sigs` and `external_type_defs` are still populated by the CLI (`reincarnate-cli/src/main.rs:723-724`, `:2202-2203`) and read by nothing.
- `transforms/mem2reg.rs:405-411` leaves an alloc unpromoted without an error; the null-sentinel initial value for a load with no reaching store is gone.
- The emit-time TypeScript-compile casts (`wrap_class_refs_as_any`, `cast_narrowed_syscall_results_for` and others) are gone; whether the output still typechecks is UNVERIFIED.
- `foreach` to `for-of`, the XML index coercion and the struct-indexed-by-dynamic-key refusal were deleted from linear lowering (`ea89a140`); whether Flash still produces those ops is UNVERIFIED.
- `TypeConstraint` (`ir/ty.rs:150-152`) has no user besides its re-export (`ir/mod.rs:31`).

## GameMaker

### GameMaker bytecode operators refused because a source does not establish them

Semantics were read from GameMaker-HTML5 (https://github.com/YoYoGames/GameMaker-HTML5, commit 60e51be5, `scripts/functions/Function_Maths.js`, `scripts/yyTypes.js`), UndertaleModTool (commit f43e12c4, `UndertaleModLib/Models/UndertaleCode.cs`) and Underanalyzer (commit 4ff50a86, `Underanalyzer/VMDataTypeExtensions.cs`, `Compiler/Nodes/BinaryChainNode.cs`, `Compiler/Bytecode/BytecodeContext.cs`). The HTML5 runner executes compiled JavaScript, not bytecode: it has no integer or single-precision stack types, so it cannot establish what the typed bytecode operations do. UndertaleModTool documents only the opcode mnemonics; Underanalyzer documents the stack result type of a binary operation (`BinaryResultWith`), which is what the `Double` with `Int32`/`Int16` promotion rests on. No source for the native VM/YYC runners was available; every rule translated from HTML5 is unverified against them. Translated: `Cmp` on two numbers (`Double`/`Int32`/`Int16`) or two strings, arithmetic on a `Double` with an `Int32`/`Int16`, `Conv` to Int32 from Double/Bool/Int32/Int16, to Bool from Double/Int32/Int16, to String from Int32/Int16. Refused, each with the reason in the translation error:

- **Any operand of type `Variable` (`Cmp`, `Add`/`Sub`/`Mul`/`Div`/`Mod`, `Conv` to Int32/Bool/String).** For two values of the same kind (both numbers, both strings) every source agrees. For values of different kinds, HTML5 `yyCompareVal` coerces (a string is parsed as a number by a regular-expression prefix match, a boolean becomes 0 or 1) while its `yyfless` family contains a check meant to raise "unable to compare" that the paths read never reach; `yyfplus` raises "unable to add string to ..."; `yyGetInt32`/`yyGetBool`/`yyGetReal` raise "unable to convert ..."; comparing an array in an ordering raises "illegal array use". The native VM's rule for different kinds is not established, and the IR has no primitive that raises a GML error (a runtime body cannot refuse at run time). Both are needed before a `Value`-taking builtin can be written. This blocks `bounty` (`button_click`, `Cmp Equal` on `Int32` and `Variable`) and `undertale` (`SCR_TEXT`) at translation, as it did before. User decision, 2026-10-18: operations with `Variable` (dynamic) operands stay refused for now.
- **`Rem` (GML `div`, Underanalyzer `GMLDivRemainder`).** Both operands become Int64 (truncation toward zero; a NaN, an infinity and a value outside the Int64 range become `INT64_MIN`), then 64-bit truncated division, read back as a Real (`real_to_int64_f64`, `div_i64`; 732 `remx` points fit on the Windows bytecode 15, the two Linux bytecode 15 and the bytecode 16 runners). Translated for a divisor that is a constant, not zero as an Int64. `INT64_MIN div -1` is `INT64_MIN` on bytecode 15 and 16 and an error on 17, and an Int32 minimum `div -1` kills the runner: a `Rem` by a constant -1 is refused on bytecode 17 and for an Int32 dividend. Every other `Rem` is refused with `DoRem :: Divide by zero` quoted (the IR cannot raise a GML error). `Rem` on two `Int64` operands is translated on bytecode 16 and 17 only: the 1.0.0.1757 bytecode 15 build differs from the other bytecode 15 runners there (`INT64_MAX div -1`, `-(2^63 - 1) div 2`, as if the quotient went through a Double), so no rule is established for bytecode 15. Other bytecode versions are refused.
- **`Mod`.** `rem_f64` (C `fmod`) for a constant divisor of magnitude at least 1 only; a zero divisor is `DoMod :: Divide by zero` (refused for any other divisor). `Mod` on two `Int32` operands is refused whatever the divisor: the runner stops on a zero divisor with a dialog text that could not be read (`mod.mod.i.i 5i 0i`, exit code 136 on the bytecode 16 runner), and the Int32 `Mod` of other operands has no case beyond `-7 mod 2`. `Mod` of an `Int64` is not probed and stays refused.
- **Arithmetic.** `Add`, `Sub`, `Mul` wrap at 32 bits for two `Int32` operands (`add_i32`, `sub_i32`, `mul_i32`) and at 64 bits for an `Int64` with an `Int64` or `Int32` (new core builtins `add_i64`, `sub_i64`, `mul_i64`); `Div` on two `Int32`, any operation on `Int16`, `Float`, `Int64` with a `Double`, and `Div`/`Mod` on `Int64` were not probed and stay refused. A `Bool` operand of `Add` or `Rem` is refused with the runner's error (`DoAdd :: Execution Error`, `DoRem :: Execution Error`); other operations on a `Bool` were not probed. A `String` operand is refused except `Add` of two Strings (concatenation): bytecode 15 and 16 raise `DoSub :: Execution Engine - Cannot operate on string type` (`-`), the same with `DoRem` (`div`), `DoAdd :: Execution Error` (`+`); bytecode 17 parses a String as a number (error `unable to convert string "abc" to float` for one that is not, not known until run time); `Mul` with a String on the left is `DoMul :: Execution Error` and with one on the right stops the runner with no readable text (`str.mul.s.i`, `str.mul.s.d`, exit code 139 on the Linux runner).
- **`Conv`.** To Int32 and Int64 from a Real: truncation toward zero in range, `-2147483648` / `-9223372036854775808` for everything else (`real_to_int32_f64`, `real_to_int64_f64`). To String from a Real: C `%g` with six significant digits by the runner's C library (`real_to_string_old_windows_f64`: Windows bytecode 15, the 17-digit expansion rounded half up, three-digit exponent, `1.#QNAN`, `1.#INF`; `real_to_string_c99_f64`: Linux bytecode 15 and 16 and Windows bytecode 17, the exact value rounded to even, two-digit exponent, `nan`, `inf`), refused for a value that may be a NaN (below). From a Bool: `true`/`false`; from an Int64: its digits. From a String on bytecode 15 and 16: `string_to_real_old_windows_f64` / `string_to_real_c99_f64` (`strtod`: the `d` exponent on Windows; hexadecimal floats and `inf`/`infinity`/`nan` on Linux) to Double, `string_to_int_f64` (`atoi` clamped to 32 bits) to Int32, and `s == "true"` to Bool; refused on bytecode 17 (below). `Conv` from Int64 to Int32, to Int16, and the others stay refused. The C library conversions are shared runtime functions (`InlineHint::Never`), emitted once and called, not repeated at each use.
- **GameMaker bitwise operations on non-Int64 operand types are still 32-bit.** The manual (`Data_Types.htm`) says every bitwise operation returns a 64-bit integer. `emit_gml_bitwise` (`translate/ops.rs`) computes `And`/`Or`/`Xor`/`Shl`/`Shr` in 64 bits only when an operand type is `Int64`. Any other type pair goes through `{op}_i32`: exact for `And`/`Or`/`Xor` on two int32-range operands and for `Shl`/`Shr` on two `Int32` (count taken modulo 32: `shift.shl.i.i 1i 40i` is `256`, every result file), wrong for a `Double` operand beyond 32 bits. A `Not` on `Double`, `Variable`, `String` or `Float` is refused.
- **`Shl` and `Shr` on `Int64`.** Per bytecode version, from the `shiftc`, `shiftbig` and `shiftsweep` rows: bytecode 16 and 17 take the count modulo 64 (the `shl_i64` and new `shr_i64` builtins); bytecode 15 takes `b = n & 0xFF` and gives 0 for `<<` when `b >= 64`; `>>` on bytecode 15 is translated only for a constant count with `b < 64` (the sign fill for `b >= 64` was probed with a negative left operand only). Other bytecode versions are refused. An `Int64` shifted by an `Int32` (or the reverse) is refused: `shift.shr.i.l -5L 1i` is `4294967293` on all six runners (the 32-bit result zero-extended) and no other mixed shift was probed.
- **An `Int64` stored in a GML variable or converted to a Real is a double.** `Conv` from Int64 to Variable or Double is `Number(x)`: exact up to 2^53, and the rounding above is not established (HTML5 keeps a `Long` object in a variable, and its arithmetic on one is not established). `UInt(64)` is still a `number` in the TypeScript backend (`types.rs`) although only a bigint holds every value; no producer of `UInt(64)` other than `Constant::UInt` and `const_uint` was audited.
- **`Cmp`.** Two numbers: on bytecode 15 and 16 (all four runners) `f = a - b`; if `f` is NaN every comparison is false, otherwise `==` is `|f| <= eps`, `!=` `|f| > eps`, `<` `f < -eps`, `>` `f > eps`, `<=` `f <= eps`, `>=` `f >= -eps` (`eps_*_f64`; `inf <= inf` is false). On bytecode 17 no rule fits NaN and infinity (64 of 618 `cmpx` points unexplained by the best model), so a bytecode 17 comparison is translated only when both operands are whole numbers or finite constants. A String against an `Int32` or `Double`: `==` and `<` are false on bytecode 15 and 16; refused on 17 (the String is parsed, `5 < "abc"` is an error, and the rule for what counts as a number was not measured beyond a few strings). `Cmp` with `Bool`, `Int64`, `Float` operands stays refused.

Runner measurements, 2026-10-18 (`docs/gamemaker-runner-probes.md`; six real VM runners, bytecode 15, 16 and 17 at 2023.8, 2024.4, 2024.11 and 2024.13; full output in `docs/gamemaker-runner-probes/results/`). They are the authority for the operator semantics above, and the translation follows them (`translate/runner_results.rs`, see `docs/capabilities.md`). Open points:

- **The IR cannot raise a GML error.** Every case the runner answers with an error and that the operands do not rule out stays refused, quoting the runner's text: `Rem`/`Mod` by a divisor that is not a constant (or is zero after truncation), `Add`/`Rem` with a Bool, `Sub`/`Rem`/`Add`/`Mul` with a String, `Cmp` of a String against a number and `Conv` from a String on bytecode 17. When the IR or the runtime can raise a GML error, these are the cases to translate with the observed message.
- **Runtime version.** The input file gives a bytecode version (GEN8) and, from `datawin`'s detection, a runtime version that is a lower bound read from the chunk layouts, not the version of the runner the game shipped with. No translated case depends on it: the one measured difference between runtime versions is the 2024.11 change in `Conv` from String (`"12abc"` is 12 up to 2024.4, an error from 2024.11), on a conversion that is an error for other strings on every bytecode 17 runner, so it is refused for all of them. Where the boundary lies between 2024.4 and 2024.11 was not probed.
- **Platform.** The C library of the runner, not the bytecode version, decides the conversions between numbers and strings (`docs/gamemaker-runner-probes.md`, "Platform or bytecode version": the Linux bytecode 15 runners match the Linux bytecode 16 runner at every probed point and differ from the Windows bytecode 15 runner). The data file does not record the platform; the frontend reads it from the input (`translate/runner.rs`, `Platform::of_source`): a file named `game.unx` is Linux, a `.exe` or a `data.win` with a `.exe` beside it (the sibling `.exe` `assets::extract_assets` reads the icon from) is Windows, anything else (a `data.win` with no `.exe`, such as the Linux Chronicon's; `game.ios`) is unknown. A conversion that depends on the platform is refused when it is unknown, and for the runners that were not run: Windows bytecode 16, Linux bytecode 17 (two Linux bytecode 17 runners, Chronicon and SPACE_MECH_PILOT, read the probe but did not run the room creation code). The bytecode 15 `Shl`/`Shr` count rule was measured on the Windows runner only, so on a Linux or unknown platform bytecode 15 `Int64` shifts are refused.
- **The sign of a NaN.** The runners print it (`tostrx.conv.d.s`: the x86 default NaN of `0/0` or `inf - inf`, sign bit set, is `-1.#IND` on Windows bytecode 15, `-nan` on Linux, `-nan(ind)` on Windows bytecode 17; a NaN with the sign clear is `1.#QNAN`, `nan`, `nan`; a signaling one `nan(snan)` on Windows bytecode 17), the IR does not carry it, and JavaScript cannot tell the two apart. `Conv` Double to String is therefore translated only for a value that cannot be a NaN: a constant that is not one, a whole number converted to a Real, the result of `real_to_int32_f64`; every other Double operand (arithmetic results, which may be `0/0`) is refused. The same NaN also arises from `strtod` of `-nan` on Linux. To lift this, the IR needs to carry the sign of a NaN, or the formatting needs to know a value is not one.
- **Still refused although probed**, because the probe leaves the case open or the case has no readable result: `Mod` on two Int32 (dialog text not read), `Mul` with a String on the right (`str.mul.s.i`, `str.mul.s.d`: no readable text), mixed-width shifts, `Cmp` of Bool or Int64 operands and `Conv` Int64 to Int32 (`other.conv.l.i`: one value probed, -1 for the maximum), `Shr` of a non-negative left operand by `b >= 64` on bytecode 15 (the sweep used `-8`; refused unless the count is a constant below 64), which no task covered.
- **Observed and fixed:** the backend's `check_calls_resolvable` refused every module containing a call to `and_bool`, `or_bool` or `select` (core builtins the linear emitter lowers to `&&`, `||`, `?:`), so any function with an epsilon comparison body or a `select` could not be emitted; it now accepts every core builtin. The backend printed an infinite float constant as `inf`, which is not JavaScript; it prints `Infinity` and `-Infinity`. Whether `emit` of the corpora passes the later stages was not checked: the corpora stop at their first translation refusal (`scripts/check-corpora.sh`).
- Float and Int16 operands of `Cmp`/arithmetic were not measured (no instruction here produces one).
- `Push` with data type Float or Boolean advances by one 4-byte operand word on all six runners (observed by popping the stack after the push as Int32, Int64 and Double); a Boolean leaves that word as a 4-byte value, a Float leaves 8 raw bytes (the word and the 4 bytes after it). `bytecode::decode`/`encode` and the CODE scan now read and write them as `Operand::Word`; pushes with bits outside the low nibble of the third byte were not probed and stay refused.
- Not measured or not read: the dialog text of some erroring cases ("dialog text not read" in the results); `Cmp`/arithmetic on Float operands (no instruction here produces one); the bytecode 16 runner is a Linux build (differences from the bytecode 15 Windows runner cannot be assigned to the bytecode version); the runner banner of the 2024.11 runner was not printed.
- The probe harness's slow path: each runtime error restarts the runner and repeats the case under a trace (about 20 minutes per Windows runner, an hour for the Linux runner for 436 cases).

Unverified rules that are translated, taken from HTML5 only:
- `Cmp` of two numbers: `|a - b| <= epsilon` is equality, ordered comparisons are against ±epsilon, a NaN operand makes every test false (`!=` true), equal infinities are equal (`yyCompareVal`). Whether the native comparison uses `<` or `<=` at the boundary is not established. The epsilon is `math_get_epsilon()` of the runtime instance; `math_set_epsilon` is still not implemented (HTML5 ignores a value outside [0, 1) and maps 0 to 1e-11; the 0 mapping is HTML5-only), so programs that call it are still refused by `refuse_unimplemented_runtime_calls`.
- `Cmp` of two strings is the target's string order (JavaScript compares UTF-16 code units, as HTML5 does); the native VM's order for characters outside the Basic Multilingual Plane is not established.
- `array_equals` (`runtime_bodies.rs`) compares elements with strict `!=`; HTML5 `array_equals` compares two numbers with the comparison epsilon (`yyfequal`).
- Several GameMaker 2.3+ games stop after translation with "call to `extension_stubfunc_real` has no entry in the function registry" (`deadestate`, `justhitthebutton`, `maxmanos`, `nubbys`, `schism`, ...). Investigated 2026-10-18, not fixed. `add_extension_stubs` (`lib.rs`) gives every EXTN function an IR body that calls `extension_stubfunc_real`/`_string`. Those two names were invented in `2708dde6` (runtime.ts `return 0`, later `throw new Error("...: not yet implemented")`) and deleted in `34e094e3` (runtime.json) and `d78fb90c` (runtime.ts); no source establishes them as GameMaker functions (absent from GameMaker-HTML5 `60e51be5`). The `add_extension_stubs` doc comment ("already in the runtime") was stale before the arc's end. In `deadestate` the failing function is `steam_user_owns_dlc` from extension `Steamworks` (`Steamworks_x64.dll`, include kind 4 = `Generic` per UndertaleModTool `UndertaleExtensionKind`), whose EXTN table lists native symbols (`init=steam_init`). Semantics of calling a native-backed extension function with no native code are not established by any source read: GameMaker-HTML5 supports only JS extensions (`LoadGame.js` `LoadExtensions`/`jsFiles`), has `external_define`/`external_call` as `ErrorFunction` "not supported" returning -1 (`Unsupported.js:324-326`), and has no `steam_*` function. The manual (manual.gamemaker.io) returned HTTP 403 to the fetcher and was not read. The representation of native extension calls is an open design decision.
- Steamworks 1.7.0 extension (GMEXT-Steamworks, matches `deadestate` EXTN: 261 functions) cannot yet be translated from its source. Prerequisites established 2026-10-18 from the source and this repo. Now in place: the per-runtime asynchronous event queue and `async_load` lifetime (`async.ts`, `GameRuntime.createAsyncEventWithDSMap`, `processAsyncEvents`); `game_end` (`GameRuntime.game_end`, `processGameEnd`); the manual's save-area/bundle read-write rule for the existing file functions (`GameRuntime._readFile`, `_writeFile`); the embedder host (`createGameRuntime(host)`, `host.ts`); the extension option list (`datawin` `ExtEntry.options`). Still missing: (a) the Steam functions themselves, and the host service they use; (b) the source returns GML value kinds (real, bool, int64, string) that the EXTN return tag (Real/String) does not distinguish, and the Int64 representation is being changed concurrently; (c) `steam_appid.txt` is read next to the executable (`DesktopExtensionTools_getPathToExe`) and the runtime has no `program_directory`/`working_directory`/`game_save_id` and no `isRunningFromIDE`; with the sandbox the manual describes, a file next to the executable is in neither file area, so it is absent unless the host's bundle supplies it; (d) the frontend does not yet pass the extension options (`appID`, `debug`, read from `Extn`) to the runtime.

### GameMaker C library conversions: what the IR bodies leave open (2026-10-23)

`c_library.rs` builds the conversions from IR (`docs/capabilities.md`). Open points, none of them observed to differ from a runner:
- ESTABLISHED (was SPECULATION): a character that is not ASCII ends what is read by `strtod`, `atoi` and the Bool comparison. `nonascii` rows, all eight runners, zero disagreements (`translate/runner_results.rs` `non_ascii_rule_*` and the per-runner result checks): see "Characters that are not ASCII" in `docs/gamemaker-runner-probes.md`. Not covered, and not claimed: Variable operands of these conversions (stay refused), a `setlocale` other than what the runners ran with (the rule is what they did), the bytecode 17 conversions (refused, they raise errors the IR cannot express), and Linux bytecode 17 runners (none ran).
- The Bool conversion of a String compared the whole string with `true`; the runners compare the C string, which ends at the first NUL (`"true\0"` is 1 on every bytecode 15 and 16 runner). Fixed with `string_to_bool_c`.
- `datawin` reads a string of the STRG chunk as UTF-8 (`Cursor::read_gm_string` -> `Error::InvalidString`) and `Strg` holds `String`s, so a data file with a string that is not UTF-8 does not parse, although the runners take such strings (the probes patch the bytes into the built file, `patch_raw_strings`). Whether a real game has one is not known. Strings in the IR are Rust strings too.
- The runner probe harness created its wine prefix and killed the scope when `wineboot -u` returned, before the processes that fill the registry (COM classes) had finished; under load the prefix then lacked `MMDeviceEnumerator` and every bytecode 17 runner spun forever in `Audio_Init` (a one-time initialization waits for a state nothing sets; `CoCreateInstance` failed, `class {bcde0395-...} not registered`). Fixed (`wineserver -w` and an assertion on the class), not yet checked against a prefix made on an idle machine.
- **Static CRT:** none of the five Windows runner exes imports any C runtime function from a DLL; the CRT is statically linked. 10SNX shows VS2008 linker 9.0 plus the MSVC CRT strings. The bc17 runners show linker 14.29 plus the UCRT strings. So the Windows rows measured Microsoft's CRT code running under wine. **Still open:** the statically linked CRT still calls wine's kernel32 for locale and character-class work (`GetStringTypeA/W`, `LCMapStringA/W`, `CompareStringW`). There's no evidence that changes any result.
- The bytecode 17 `nonascii` rows were run without reading each error dialog (`GM_PROBE_NO_TRACE`; a restart per error); the message was read for `"\x8012"` only (`unable to convert string "\ufffd12" to float`, the string shown with U+FFFD for the invalid byte, on 2023.8 and 2024.11). The other stops are taken to be the same error (UNVERIFIED), by the same four-second silence the earlier rows were.
- The bytecode 17 `nonascii` sweep is reduced (`Profile::Reduced` in `gm_probe.rs`): every character before, inside and after a number for Double, Int32 for the code points only (not the bytes and byte sequences), Bool for `X12`, `12X`, `1X2`; no position after a sign, at a fraction or at an exponent. Each error costs a runner restart. The bytecode 15 and 16 runners ran the full sweep.
- What a unit of a string is (a byte on the runners, a UTF-16 code unit in the TypeScript output) is the backend's; the conversions do not depend on it for the probed characters. Constant folding of the string primitives is limited to ASCII constants for the same reason.
- UNVERIFIED: `%g` rounding of the exact value (`c_library_format_g`, rounding 0) tells an exact tie from the first 101 significant digits (`format_e_f64(x, 100)`): a 5 followed by zeros up to the 101st digit. A double whose digits after the 101st are nonzero but whose digits `p + 2` to 101 are all zero would be read as a tie. The earlier hand-written lowering had the same limit. Whether such a double exists was not shown.
- The `rounding` 1 form (Windows bytecode 15) needs `precision <= 16` (it writes 17 digits); the one caller passes 6.
- UNVERIFIED: hexadecimal floats scale the 60-bit mantissa by `2^places` in two `pow_f64(2, n)` factors; that `Math.pow(2, n)` is exact for integer `n` in V8 was not checked beyond the probe strings (`0x1p3`, `0x1.8`, `0x.8`, `0x1.8p1`). The probes have no hexadecimal float with more than 15 significant digits or an exponent near the range limits.

### Asynchronous events, game end and file areas (runtime)

- There is no game loop in the GameMaker runtime: `runtime.json` has no scaffold `entry` (the `tick` field is gone), so nothing runs the step, and nothing calls `GameRuntime.processAsyncEvents` or `processGameEnd`. They are the primitives the step has to call; where in the step they go is not established (below). `fps_real`, `room` and the room data are in the same state.
- UNVERIFIED: where in the step the asynchronous event queue is processed. The manual's Event Order page does not list async events at all. GameMaker-HTML5 (secondary source, `_GameMaker.js` `GameMaker_DoAStep`) runs `g_pASyncManager.Process()` after the Begin Step event and before timelines, time sources and alarms. The native VM's order was not available in any source consulted (`gm14` in the scratchpad is a third-party Undertale-oriented VM, not YoYo's runner).
- UNVERIFIED: whether an event raised while the queue is processed runs in the same pass. `processAsyncEvents` runs only the events queued when it starts. HTML5's `yyASyncManager.Process` re-reads `queueLength` and so would run them in the same pass.
- UNVERIFIED: `async_load` inside a nested `event_perform_async`. The runtime restores the previous value afterwards (the manual says it is valid during an async event and -1 at all other times); HTML5 `event_perform_async` does the same.
- UNVERIFIED: a second `game_end` call before the end of the step. The runtime keeps the first call's return code and runs the Game End event once. The manual is silent; HTML5 `game_end` runs the game-end scripts once (`g_InEndGame`) and reports the first code.
- `game_end` on the platforms the manual lists (Android, iOS, consoles, HTML5 leaving a blank canvas) is not modeled; the runtime only records the request and hands the return code to the embedder through `processGameEnd`.
- `event_perform_async(type, ds_map)` is in the manual and `builtins.json` but not implemented: the `ev_async_*` constants it takes have no values in the manual (the numeric ids are only given for the extension-only `EVENT_OTHER_*` constants) and the project defines none.
- Asynchronous event ids 61 (`EVENT_OTHER_WEB_SOUND_LOAD`) and 76 (`EVENT_OTHER_MESSAGE_EVENT`) are in the manual's table but have no object-editor event and no handler name in the frontend (`other_event_name` in `object.rs`), so `createAsyncEventWithDSMap` refuses them. Audio Playback Ended has no id in the manual (HTML5 uses 80, secondary source), and `other_event_name` maps no id to it, so an object with that event is refused at translate.
- `ASYNC_EVENT_HANDLERS` (`async.ts`) repeats the id to handler-name mapping of `other_event_name` (`object.rs`); no test ties the two together.
- `CreateAsyncEventWithDSMapAndBuffer(map, buffer, event)` (extension API, `Extension_Interface.h`) has no runtime equivalent.
- The file functions know one file area, the save area (the persistence layer), plus the bundle the host may supply. Not implemented, though the manual documents them: `file_rename`, `file_copy`, `file_find_first/next/close`, `file_attributes`, `directory_exists/create/destroy` (the persistence layer has no directories and no listing; the manual says directories cannot be created or destroyed on HTML5), `file_bin_*`, `file_text_read_string/read_real/write_real/eoln`, `file_text_open_from_string`, the filename helpers, `working_directory`, `program_directory`, `game_save_id` (empty on HTML5 per the manual), `temp_directory`, `cache_directory`, and the option that turns the sandbox off. The Included Files are not emitted from `data.win`, so the bundle is empty unless an embedder supplies it. `file_rename`/`file_copy` also need decisions the manual does not give (what happens when the target exists for `file_rename`, and what `file_copy` returns).
- Save-area keys (`gml_file:<path>` in `runtime.ts`) have no per-game component, and `localStorage` is shared by every game on the page, so two different games on one page share files. Before this change `ini_open`/`ini_close` used another key scheme (`__gml_fs_<gameName>_<path>`, with `gameName` never set) than the text and binary file functions, so an INI file was invisible to `file_exists`; they now share one.

Possibly wrong claim in the refused list above: it lists "`Conv` ... from String/Int64/Variable to the other targets" as refused. `translate/ops.rs:1334-1337` sends a `Conv` to Double or Float from any source to a plain `coerce` with no refusal, and a Float target is refused only for the single-precision operand rule (`translate/mod.rs:517`). So String, Variable and Bool to Double are not refused. Whether translating them is established by a source is not stated anywhere.

### Frontends drop types the source or runtime declares (measured 2026-12-25)

Counted by an agent on the corpora, over functions that translate; leaving out constants and entry params, before the fixes, 2% of GameMaker values had a concrete type, 5% of Harlowe, 15% of SugarCube, none of Flash.
- Flash, Harlowe and SugarCube: done for what the source or runtime settles. The same count, before and after (the count of translated and of refused functions is unchanged; a refused function is counted up to its first refusal):
  - Flash: 0% to 57% in functions that translate, 0% to 55% in refused ones. All that is left there is the cell of `alloc` and four `newobject`.
  - Harlowe: 5% to 93%, and 4% to 88%. What is left is mostly story variables. Most of the gain was DOM nodes that content methods returned, which they no longer do.
  - SugarCube: 15% to 30%, and 25% to 36%. What is left is mostly story variables, `setup`, and what is read from or computed with them.

Values still untyped because the IR has no type for them. Each needs a decision in core, not in a frontend:
- An object with properties not known in advance: a SugarCube object literal and an AS3 `newobject`. `FunctionBuilder::struct_init` always gives its result a type variable, and `TypeDecl::Object` cannot say that it is open.
- A set (Harlowe datasets), a BigInt (JavaScript arithmetic with no operand known), an AS3 `Object` (every value but `undefined`), an XMLList (AS3 `add`), and the `false` part of a boolean (`a && b` with a boolean `a` and a `b` of another type).
- The cell `FunctionBuilder::alloc` returns: the slot's type is in the op, and the value's own type is always a type variable.
- JavaScript's globals and methods as values (`Math`, `x.includes`): only the results of calling them are typed.

Found while typing them:
- AS3 `add` with a string operand gives a String (avmplus `Verifier.cpp`, `OP_add`), but `add_val` is declared to return `Value`, so its result says nothing.
- `Type::ClassRef` has no TypeScript type (`types.rs`, `ts_type_with_module`), so a value printed with one is refused at emit. A Flash static method's `this` has that type; whether its translation reaches such a print is UNVERIFIED.

### `datawin` corpus tests fail on `chronicon` (seen 2026-12-25)

Seven tests in `chronicon_corpus`, `code_corpus`, `linkage_corpus`, `meta_corpus` and `world_corpus` fail on the installed `chronicon` file: it has no `CODE` chunk, has a `UILR` chunk, and is detected as runtime 2024.14.1, none of which the tests expect. SPECULATION: the game was updated to a build compiled with YYC.

### GameMaker values without a known type (2026-12-25)

The frontend gives a value the type its declaration or its operands establish; these stay a type variable:
- **Instances returned by `instance_create`, `instance_create_layer`, `instance_create_depth`.** Declared `Value` like every instance reference (`rust_type` in `tools/gen-gml-builtins`), so a call gives a type variable. Every probed runner returns a plain number (`instance.create`, `instance.create_layer` in `docs/gamemaker-runner-probes.md`), but `950f5e4a` decided that an instance reference is not typed as a number. Whether these are a number or an instance in the IR belongs to the design of instances: a user decision.
- **Builtin instance variables whose manual type is a Boolean, an asset, a color, an instance or a constant** (`Declared::Untyped` in `translate/object_fields.rs`: `visible`, `solid`, `persistent`, `sprite_index`, `mask_index`, `image_blend`, `object_index`, `id`, `path_index`, `path_endaction`, `timeline_index`, `timeline_running`, `timeline_loop`). A new instance holds a number in each on every runner (`instance.field.*`). What one holds after a Boolean or, on bytecode 17, an asset reference is stored was not probed.
- **Handles** (`ds_list_create` and the like) are declared `Int(32)`, but arithmetic on one held in a Variable stays refused: it works on bytecode 15 and 16 and stops the bytecode 17 runners (`handle.*` rows).
- Closures (`MakeClosure`): the IR states no convention for the type of one.
- Builtins declared `Value` (`choose`, `array_get`, ...), and builtins declared `Void` whose result the program uses. What the runner returns in the second case was not probed.
- Extension functions: `extension_stubfunc_real` and `extension_stubfunc_string` are not in the builtin registry, so the stubs that call them are refused.

### GameMaker translation: open points found while typing operands (2026-12-25)

- And, Or and Xor with a Variable operand are translated as 32-bit operations. No runner was probed. The shifts were wrong in the same way (64-bit on the runners) and are refused now.
- `Neg` of a typed Bool is refused: `mixed.neg.b` reads its result back as a Bool, so the result type of `neg.b` is not established.
- `max`, `min` and `mean` are folded with `*_f64` calls whatever the type of their arguments, so an argument of unknown type makes ill-typed IR.
- `static` variables (instance type -16) are refused: the IR has no storage that outlives a call. `InstanceType` had -15 (argument) and -16 (static) swapped (Underanalyzer `IGMInstruction.InstanceType`); fixed.
- `pushref` of an asset type the frontend has no table for (type tags of 4 and above, whose meaning differs between versions) is refused.
- `pop.e.v` (the swap form of `pop`) is decoded by datawin with a variable operand (`bytecode/decode.rs`); the frontend refuses it.
- `exit` or `return` that leaves a `with` body is refused. Seven functions (six in mindwave, `createTextEffect` in deadestate) were accepted before only because their `with` was wrongly inlined on self.
- Four functions of Dead Estate's `GifReader` (`read@anon@8972`, `readPixels@anon@11749`, `readExtension@anon@15049`, `readApplicationExtension@anon@18691`) are refused because the operand stack has a different depth on two paths into a block. The cause was not looked into. The other stack-depth refusals (1,943 before, over the twelve games) came from the misread `-9` marker, compound writes and `Dup` sizes.
- `withInstances` (`runtime/gamemaker/ts/gamemaker/runtime.ts`) reads -1 as every instance and -2 as nothing, and does nothing for an instance id, which is what `instance_create` returns on the runners. In GML -1 is self, -2 other and -3 all.
- A write to an element of an array variable that holds no array yet creates the array in GML; the translation writes to whatever the variable holds. Neither this nor copying a shared array on write in versions before 2.3 is modeled or refused. UNVERIFIED on a runner.
- Functions defined inside an object event (bytecode 17) get the class of the object as the type of self, though they can be bound to a struct.
- The object index in an own-variable reference (`self_object_index`, `ancestor_indices`) is taken as self. No source or probe was found for this.
- An extension function with the same name as a script of the game is shadowed by the script; which one the runner calls is not known.
- Seven corpus tests of `datawin` fail on the installed Chronicon only: `chronicon_values`, `push_high_nibble_counts`, `reference_chains_resolve_on_corpora`, `code_ids_name_code_entries_on_corpora`, `version_probes_of_this_group`, `agrp_tags_feat_values`, `uilr_values_on_corpora`. The local `data.win` is dated 2026-11-23, after the tests were written (2026-10-18), and is now version 2024.14.1 without a CODE chunk (compiled to native code, probably; not checked). The "no 2024.14 data" corpus gap below may be coverable with it.

### GameMaker instances: implement `docs/design/gamemaker-instances.md`, and errors it found (2026-12-25)

- The recorded bytecode 17 results for references are wrong. The harness converts each result to its own type (`conv.v.v`) before printing it, which strips a reference: without that instruction `instance_create` gives `ref instance 100001` on 2023.8, 2024.4 and 2024.13, not a number. The `instance.create*`, `handle.*` and `instance.field.*` rows of `docs/gamemaker-runner-probes.md`, and every entry here that rests on them, need a rerun. On bytecode 15 and 16 an id is a number.
- `scope_of_code` (`translate/variable_access.rs:145`) takes an object's own index, or a parent's, as `self`. On bytecode 15, 2022.9 and 2024.13 such an access reads the first instance and writes all of them, so emitted code is wrong when there is more than one. 533 such accesses in the decompiled text of 8 games.
- `GMLObject.id` returns `this`; on every runner `self == id` is false.

### GameMaker closures, function references and method values

Found 2026-10-18 during the closure survey (`docs/design/closures.md`); read from the code, not run.
- Generic `with` closures capture outer locals `CaptureMode::ByValue` (`translate/with_body.rs:325-331`); the comment at `:292-295` says ByRef would be faithful because with-bodies are inline code. Writes to an outer `var` inside the body are therefore lost to the enclosing function. Since 2026-12-25 this applies to more blocks: a `with` on a value in bytecode 17 is a closure on that value and no longer wrongly inlined on self.
- RESOLVED (`9e4dd165`): self reads inside a `with` closure resolved to the `_rt` capture. Confirmed by `test_with_body_self_field_read_uses_iteration_target`; the parameter layout is now defined once in `TranslateCtx::{self_param, other_param, argument_param}` (`translate/mod.rs`), and `translate/ops.rs` was touched at three `fb.param(1)` sites.
- A GMS 2.3 function reference pushed by a plain `Push` (address is a FUNC occurrence in `func_ref_map`) was a float constant of the overwritten operand bits. It is now refused unless it feeds `@@NewGMLObject@@` (`translate/variable_access.rs`, `test_function_reference_push_is_refused_not_a_float`). Source: UndertaleModTool `UndertaleModLib/Models/UndertaleCode.cs` reads a Push Int32 operand as a function reference (FUNC occurrence chain in the low bits) and disassembles it `[function]name`. The correct translation is a function value for that function (zero-capture `make_closure` already exists for constructor references), bound with `self` by `method(...)`; lowering it needs the closure design, so it stays refused. The `@@NewGMLObject@@` path still pushes the garbage float and discards it (`translate/ops.rs`). Underanalyzer was searched via the web and gave no result; nothing about its handling is verified.
- `CallV` pops the receiver and discards it (`translate/ops.rs:1244-1257`).
- `array_foreach` is declared with params `(element: Value, index: Float)` (`builtins_generated.rs:555-565`), which looks like the callback's signature rather than `array_foreach`'s own (UNVERIFIED).
- Runtime callback signatures use `any`: `method` (`runtime/gamemaker/ts/gamemaker/runtime.ts:484`) and `withInstances` (`:274`, `any[]`).
- Whether GML 2.3 function literals capture enclosing `var` locals is stated by no source in the repo; it must be established before closures are lowered.

### GameMaker output has no program entry point

`runtime/gamemaker/ts/runtime.json` has no `scaffold.entry` (removed in `a2ecfd04`) and the GameMaker frontend never sets `entry_point` (agent grep). `crates/backends/reincarnate-backend-typescript/src/scaffold.rs:438-445` raises "no entry point".

### GameMaker data, assets and rooms are not translated

Deleted in `70e3d5c3`, `bbfa2200`, `4b6751c6`, `a2ecfd04` and `1f49fb10`, with nothing replacing them and no refusal:
- `data/{textures,sprites,fonts,sounds,shaders,rooms,objects}.ts` and `asset_ids.d.ts`; `Sprites.Name` rewriting and import; `{initialRoom}` and `data_imports`. A `pushref` to a sprite, sound or room emits an undeclared bare identifier (`translate/ops.rs:1597`, backend `lower.rs:314`; `emit/imports.rs:947-948` does nothing for a non-class `GlobalRef`).
- Room data (name, size, speed, placed instances) and room creation code. Nothing refuses a game that has rooms. datawin now parses ROOM fully (`chunks/room.rs`, including `creation_code_id`, layers and per-instance `pre_create_code_id`); the frontend uses none of it. Whether per-instance room creation code was ever translated is UNVERIFIED.
- PascalCase of object, sprite and room names and duplicate-name disambiguation. Names are now raw OBJT strings (`lib.rs:1250-1262`); `ModuleBuilder::add_class` (`reincarnate-core/src/ir/builder.rs:1125-1145`) has no duplicate-name check. Whether two OBJT entries with one raw name are caught anywhere is UNVERIFIED.
- Nothing in the tree writes `roomVariables`, `classes` or the instance lists (`.instances.push` was deleted in `1f49fb10`), while the backend still emits `Obj.instances[0]!`, `getInstances` and `withInstances` (`rewrites/gamemaker.rs:74-89`) and the runtime reads them (`runtime/gamemaker/ts/runtime.ts:84-86`, `:226-295`, `:866`, `:873`). SPECULATION: these always see empty lists.
- External texture pages are not extracted (`assets.rs`: an external `TextureData` is an error). datawin parses BGND, SEQN, ROOM, SPRT, FONT and SHDR fully now; the frontend translates nothing from them beyond names (inferred from an accessor grep, SPECULATION).

### GameMaker: 2036 registered runtime functions have no implementation

`register_gml_builtins` (`lib.rs:1445-1465`) registers every entry of `builtins_generated.rs` as a bodyless stub; a stub is implemented only if it has an `InlineHint::Always` IR body, takes `_rt: GameRuntime` as parameter 0, is a core builtin, or is declared backend-lowered (`refuse.rs:32-102`, called at `lib.rs:419`). Counts come from a regex over the sources and were not confirmed by running: 2270 table entries, 54 aliases, 70 distinct functions with a body, 164 stateful names in the table, 2036 bodyless. The largest groups by name prefix are `layer_*` 192, `audio_*` 103, `physics_*` 100, `draw_*` 94, `gpu_*` 89, `ds_*` 68, `flexpanel_*` 67, `part_*` 63, `sprite_*` 49, `skeleton_*` 44, `date_*` 42, `string_*` 39, `path_*` 37, `vertex_*` 37, `window_*` 37. Individually checked as bodyless: `round`, `random`, `irandom`, `random_range`, `irandom_range`, `string_length`, `string`, `real`, `chr`, `ord`, `choose`, `instance_create_layer`, `instance_create_depth`, `instance_find`, `instance_number`, `place_meeting`, `draw_sprite`, `draw_text`, `keyboard_check`, `audio_play_sound`, `room_goto`, `script_execute`, `array_push`, `variable_struct_get`, `json_encode`, `math_set_epsilon`, `median`. `median` has an implementation at `runtime/gamemaker/ts/math.ts:11`, but `is_implemented` does not consult `runtime.json` for non-stateful names.

Since those counts, `function_bodies.rs` gives 36 of them a body for the runners that were run: `round`, `string_length`, `string_pos`, `chr`, `ord`, `string_format`, the color components and others, listed in `docs/gamemaker-runner-probes.md`, "Functions of numbers and strings".

The refusal walks only `Op::Call`; it does not examine `CallV` or `MakeClosure` targets or runtime-internal callers.

Anomalies in the same mechanism:
- `array_sort_arr` is registered as backend-lowered (`lib.rs:1620-1628`) and called by the `array_sort` body (`runtime_bodies.rs:1945-1959`), so `refuse.rs` accepts it; the backend arm was deleted in `caa8193c`, so it is refused only at emit (`emit/imports.rs:359-400`).

About 874 `runtime.json` stateful names and about 927 `runtime.ts` members were deleted on 2026-10-17 (`34e094e3`, `d78fb90c`, `1f49fb10`, `292b72ba`); counts by regex, approximate. 562 of those names are still bodyless table entries; 312 were never registered and now fall under the unknown-FUNC refusal at `lib.rs:314-319`. Also deleted: the platform files `shared/platform/{audio,graphics,images,index}.ts`, `shared/render-root.ts`, `gamemaker/webgl.ts`, and `gamemaker/{global,input,instance,particles,room,string}.ts`.

### GameMaker functions of numbers and strings: what the runner probes leave open (2026-12-25)

`function_bodies.rs`, `translate/function_results.rs`; the rules and the rows left out are in `docs/gamemaker-runner-probes.md`, "Functions of numbers and strings".

Bodies that are missing:
- `string_upper`, `string_lower` (6 corpora call each): outside ASCII the runner uses the case tables of its host (kernel32 or the C library), which the probes ran against wine and glibc, not Windows. Needs a decision on whose tables a translated game has.
- `rectangle_in_triangle`: results recorded for all eight runners, three variants, rules not fitted. `base64_encode`: recorded (11 calls), body not written. `date_valid_datetime`: takes and returns numbers, not probed.
- `string_copy` on Linux build 1757 (VA-11 Hall-A) and Windows build 466 (Bounty): the copy ends in an extra NUL that hides what is appended to it. `filename_ext` on build 1763 stops the runner on most arguments. `lin_to_db` needs a correctly rounded base-10 logarithm.
- `string_pos_ext` and `string_last_pos_ext` on bytecode 17 before 2023 (recorded for 2022.1 and 2022.11, rules not fitted), and `sin`, `cos`, `tan`, `dsin`, `dcos`, `dtan` and `string_format` on 2022.1 (up to 63 units in the last place from bun's results; 0.5 formats as `1`, 2.5 as `2`). No corpus is on a 2022 runtime.
- `string_byte_at`, `ansi_char`, `base64_decode`: results that are bytes, not UTF-8 text, which an IR String cannot hold.
- Functions that take several types (`string`, `real`, `bool`, `int64`, `typeof`, `is_*`, `choose`), read state (`random*`), or need the time zone or `Value` signatures (`date_*`) were not attempted.

UNVERIFIED in the bodies there are:
- An argument outside the domain of `sqrt`, `arcsin`, `arccos`, `darcsin` and `darccos` stops the runner with an error (some runtimes accept one up to 0.00001 outside); the body returns a NaN, because the IR cannot raise a GML error. Refusing them would refuse most games.
- `sin`, `cos`, `tan` and their degree forms on Windows bytecode 15 from about 10^15 on: the x87 unit reduces the angle with its own approximation of pi, and the body does not.
- `string_delete` on 2024.14 writes `string_delete :: index is not within the string bounds.` to the debug output for a position outside the string. The body only returns the result.
- `power`, `exp`, the logarithms and the trigonometric functions use the mathematics of the JavaScript engine, whose precision ECMAScript leaves open. In bun some results are units in the last place off, all counted in `translate/function_results.rs` (at most 3; `power` 6; `sin` and `tan` on Windows bytecode 15 up to 13 for angles from about 10^13 to 10^15); V8 and SpiderMonkey were not run.
- `db_to_lin` uses `Math.pow`, whose precision ECMAScript leaves open: all 228 rows match in bun (JavaScriptCore); V8 and SpiderMonkey were not run.
- The bodies do not reproduce: a character above U+FFFF on bytecode 15 and 16 (decoded there as if it had three bytes), memory after the string returned by `string_copy`, results of `chr` that are not UTF-8 (U+FFFD stands for them), the sign of a NaN in `string_format`, and arguments that stop the runner (the body returns a value).

A runner that was not run gets no body from `function_bodies.rs`, so a program for it is refused at the first of these functions it calls. Versions still to run: every bytecode 17 runtime that is not in `WINDOWS_17_RUNTIMES` (`translate/runner.rs`), any Linux one, and the bytecode 15 and 16 builds other than 466, 1255, 1757, 1763 and 1539. The runtimes GameMaker publishes (`gms.yoyogames.com/Zeus-Runtime.rss`) are password-encrypted archives, so a runner has to come from a game that ships it.

The instructions (`translate/ops.rs`, `translate/runner.rs`) still choose their rule by the bytecode version and the platform alone, so a version that was not run gets the rule of one that was: `Runner::of` takes no runtime version. The runs of the instructions cover 1255, 1757, 1763, 1539, 2023.11.1.160, 2024.4.1.201, 2024.11.0.226 and 2024.13.1.242, not 466, 2022.1.1.483, 2022.11.1.75, 2024.4.0.168 or 2024.14.2.256. Bounty is a corpus on 466.

Bodies in `runtime_bodies.rs` that take a `Value` or an array of them were not compared with a runner: `array_length`, `array_length_1d`, `array_contains`, `array_copy`, `array_equals`, `array_get`, `array_set`, `array_height_2d`, `array_pop`, `array_delete`, `array_insert`, `array_resize`, `array_get_index`, `array_sort`, `is_bool`, `is_real`, `is_string`, `is_undefined`, `is_array`, `is_method`. `is_nan` and `is_infinity` were compared for numbers only.

Bodies whose types are not the declared ones, which the type checker does not see because they are inlined (`refuse.rs`, `bodies_have_the_declared_types`): `array_contains`, `array_get_index` and `array_insert` (optional arguments), `is_nan` and `is_infinity` (declared `Value`), `matrix_build` (an optional matrix argument, and a `Value` result).

`probes_build` takes about two minutes in a debug build since the function cases were added (110 s on 2026-12-25).

The Steam runtime copied with some Linux games lacks OpenSSL 1.0.0, which their runner links to; `scripts/prepare-gm-linux-runner.sh` takes `STEAM_RUNTIME_DIR` to point it at another copy.

### Removed with no replacement and no refusal

- Call-site arity widening (`call_site_arity_widen`): the number of arguments at a call is not checked against the callee in core (only for `InlineHint::Always` callees, `transforms/inline.rs:86`). The frontend's own syscall intrinsics are registered with one parameter and called with 3-4 arguments (`lib.rs:1676-1699`, `translate/variable_access.rs`). Whether a later stage flags it is UNVERIFIED.
- Optional-parameter default recovery (`default_arg`): `FunctionSig.defaults` is always `None` (`translate/mod.rs:316-318`, `:186`) and the `argumentN === undefined` body check stays in the output.
- `||` and `&&` normalization (`logical_op`): `translate_conditional_branch` (`translate/ops.rs:737-815`) emits the blocks literally. The order tests cover two tests that lead to one block (`a || b`, printed as one `if`); the output for the blocks of the GameMaker translation is UNVERIFIED, because no game reaches `emit`.
- Switch detection (`detect_switches`): nothing builds `Op::Switch` in the frontend. A switch on Variable-typed values is blocked by the `Cmp` refusal (`translate/ops.rs:603`); which types the common bytecode uses is SPECULATION.
- Bool and number interchange: `bool_arith_coerce` (Bool-returning callee used as a Double operand; Bool flowing through `Br`/`BrIf` arguments into Int/Float block params) and the backend `coerce_bool_args` have no replacement. `Conv` from Bool to Double falls to a plain `coerce` (`translate/ops.rs:1334-1337`); how the backend prints a Bool-to-Float coerce is UNVERIFIED.
- The parent type of GMS 2.3 constructor classes (`gml_constructor_parent`, `ConstructorStructInfer`). GMS 2.3 constructor scripts become `MethodKind::Constructor` functions (`lib.rs`); what is emitted for them is UNVERIFIED.
- Implicit return value (`implicit_return_value`): unterminated code does `fb.ret(None)` (`translate/mod.rs:275-277`); event handlers are fixed to Void (`translate/mod.rs:322-324`).
- Backend: the event-method-name shadowing guard (`is_event_method_name`) and the typed `global` cast (`GameGlobalState`) are gone. Whether the emitted `global` accepts arbitrary fields is UNVERIFIED (`type_definitions.GMLObject` is `open: true` in `runtime.json`).
- `GMLObject.z` and `sprite_name` were deleted (`95360920`); reads and writes of `z` become generic field accesses.
- `Type::Value` in builtin signatures is no longer replaced by a fresh variable (`freshen_unknown_types_in_sig` deleted); it stays `Value`.
- The `inf` alias constant was deleted (`translate/constants.rs:12` keeps only `infinity`); a bare `inf` becomes an instance-variable read.
- `BytecodeVersion::is_gms23_plus` was deleted (`4a274c11`). The equivalence "bytecode version 17 or later means GMS 2.3+" is still stated at `lib.rs:66-69`, `translate/mod.rs:82-83`, `translate/ops.rs:829-831` and gates the break signals at `translate/ops.rs:1535-1540`, `:1552-1557`.
- `GMLObject` initial values (x, y, depth, speed, direction and others) now throw when read before being set (`runtime/gamemaker/ts/object.ts:36`, `:109-155`); only `gravity`, `image_speed`, `image_blend` and `alarm` have defaults. This is a run-time throw, not a translate-time refusal.
- `datawin`: v13/v14 use a different opcode layout than `bytecode::decode` assumes (`version.rs` `has_new_instruction_format` is used nowhere) and decode wrongly (SPECULATION). (The earlier entries about `Error::UnsupportedVersion` never being constructed and skipped EXTN/SHDR/FONT fields were fixed by the typed-chunk rewrite.)
- Not refused by any site although the operation is unestablished: Int64 bitwise operations go through the 32-bit `*_i32` builtins (`translate/ops.rs:468-556`, also recorded above for the constant push); And, Or and Xor on String or Variable operands pass `datatype_to_ir_type` (`translate/mod.rs:509`); `Conv` to Double or Float from String, Variable or Bool is not refused (`translate/ops.rs:1334-1337`); `max`, `min`, `mean` with zero arguments fall through to a registry call (`translate/ops.rs:979-1019`, not verified).

### Bytecode 15 and 16 arrays have rows, the translation has none

On those runners an index is a row times 32000 plus a column: after `a[32000] = 7` on an array of 3, `array_length_1d(a)` is still 3, and `a[32000]` is reported as `[1,0]` (`array` rows, `docs/gamemaker-runner-probes.md`). `attach_body_array_length_1d` (`crates/frontends/reincarnate-frontend-gamemaker/src/runtime_bodies.rs:999`) returns the length of one flat array, which would be 32001. The index is not split into row and column anywhere in the frontend (no `32000` in its sources). Found by reading, not by running a game.

### `prepare-gm-linux-runner.sh` fails without the old Steam runtime

On 2026-12-25 `scripts/prepare-gm-linux-runner.sh` stopped because `~/.local/share/Steam/ubuntu12_32/steam-runtime/lib/i386-linux-gnu/libcrypto.so.1.0.0` and `libssl.so.1.0.0` do not exist there. A copy of a directory prepared earlier has them.

## Flash / AVM2

### Flash/AVM2 operators: refused case and unverified rules

Sources read: "Adobe ActionScript Virtual Machine 2 (AVM2) Overview" (instructions `add`, `add_i`, `subtract_i`, `multiply_i`, `negate_i`, `increment_i`, `decrement_i`, `inclocal_i`, `declocal_i`, `bitand`, `bitor`, `bitxor`, `bitnot`, `lshift`, `rshift`, `urshift`, `equals`, `strictequals`, `lessthan`, `lessequals`, `greaterthan`, `greaterequals`, `not`, and the `if*` branches) and ECMA-262 3rd edition (sections 9.2, 9.5, 9.6, 11.4.8, 11.6.1, 11.7.1-3, 11.8.5, 11.9.3, 11.9.6, 11.10). Translated in `crates/frontends/reincarnate-frontend-flash/src/translate.rs`; the operators on arbitrary values are the registered primitives in `primitives.rs` (no IR body: ToPrimitive can run user code and the IR has no ToPrimitive), which the TypeScript backend lowers to the native operators. Another backend must implement them.

- **`ifnlt` and `ifnle` are refused.** The Overview contradicts itself in each. `ifnlt`: the computation sentence says jump when `value1 < value2` is false (the same as `ifge`), while its Notes say "ifnlt will branch (undefined is not true), but ifge will not branch". `ifnle`: the computation sentence says jump when `value2 < value1` is true (the same as `ifgt`), while its Notes say "ifnle will branch (undefined is not false), but ifgt will not branch". `ifnge` and `ifngt` agree between sentence, Notes and name, and are translated as the negation of `ge`/`gt`. The likely intent of `ifnlt`/`ifnle` is the negation of `lt`/`le`; that is a reading of the Notes against the sentence, not an established rule. The ambiguity concerns NaN operands; settle it from the Tamarin/avmplus source.
- **XML and XMLList operands of `add` and `equals`/`ifeq`/`ifne`.** The Overview extends them with ECMA-357 (11.4, 9.2.1.6, 11.5.1: XMLList append, XML equality). The native `+` and `==` do not implement that, and ECMA-357 was not read. Nothing in the translated subset produces an XML value today (E4X instructions and property accesses are refused), but a parameter can hold one.
- **Conversion rules of the target.** `ToNumber`, `ToString`, `ToPrimitive` and `ToInt32` of a `Value` are the TypeScript target's (`Number(x)`, `(x) | 0`, `+`), assumed equal to ES3 9.x as the existing `convert_d`/`convert_i` translation already assumes; not checked against AVM2 for Date, XML or a numeric string's grammar.
- **ToPrimitive order for `lessequals` and `greaterthan`.** The Overview computes `value2 < value1`, so ES3 11.8.5 converts `value2` first; the emitted `a <= b` and `a > b` convert `a` first (ES2015 and later). Observable only when both operands are objects whose `valueOf`/`toString` have side effects. The same holds for `ifle`, `ifgt` and `ifngt`.
- **Overflow of the `_i` operations.** The Overview does not say what `add_i`, `subtract_i`, `multiply_i`, `negate_i`, `increment_i`, `decrement_i`, `inclocal_i`, `declocal_i` do when the exact result is outside the int32 range. They are translated as wrapping (two's complement) because the result is an `int`; no source states it.

### Flash method flags and closure bodies

- `check_method_flags` (`flash/translate.rs:29-41`) rejects only `NEED_ARGUMENTS` and `NEED_REST`, not `NEED_ACTIVATION`; such a method fails only if it reaches `newactivation` or declares body traits.
- Methods referred to only by `newfunction` are never translated (only class traits are, `class.rs:399-411`, `:448`); `newfunction` itself is refused (`translate.rs:1042-1043`).
- AS3 closure semantics (capture through the activation object, loop-variable sharing, `this` in function closures) are stated by no source in the repo (`docs/design/closures.md` §2).

### Flash corpus `flashcc` refuses with SWF header having no IR representation

Flash corpus `flashcc` refuses translation with the error `the SWF header (stage ..., 24 frames per second) has no IR representation`.

### Flash `Value`-operand primitives exist only in the TypeScript backend

`loose_eq_val`, `lt_val`, `add_val`, ... (`crates/frontends/reincarnate-frontend-flash/src/primitives.rs`) have no IR body (ToPrimitive can run user code), so every other backend must reimplement them (M x N). Undecided.

### Removed with no replacement and no refusal

- Duplicate object-literal keys: `flash/translate.rs` (`Op::NewObject`) checks only that keys are string constants other than `__proto__`. Duplicates reach the output. That this is a TypeScript error (TS1117) is SPECULATION.
- A program-defined `implements` is validated and then dropped (`flash/class.rs:61-64`; `ClassDef.interfaces` was deleted in `ea89a140`). It is masked today because `is` and `as` to a program class are refused (`translate.rs:815-840`).
- AS3 `null` under `strictNullChecks`: `NULL_ASSERT` (`null!`) was deleted (`6aa03edc`); `PushNull` is translated (`translate.rs:501`); the tsconfig has `strictNullChecks: true` (`scaffold.rs:292`); `ast_printer.rs:1276` prints bare `null`. Whether a currently accepted program reaches it is UNVERIFIED.
- `zero_initialized`: `reincarnate-core/src/ir/module.rs:318-320` says it is true for AS3, `emit/class.rs:309-313` emits `!` on it, and the Flash frontend sets it false (`flash/class.rs:712`), so that branch is dead for Flash.
- `isType` and `asType` printer paths (`ast_printer.rs:937`, `js_ast.rs:101`) have no runtime definition (removed in `f1098165`, `65e7fdb4`). The Flash frontend cannot produce them now (`translate.rs:802-824`). Whether any backend check catches an undefined call if another frontend produced one is UNVERIFIED.
- `ClassDef.is_dynamic` is produced (`flash/class.rs:233`, `:709`) and read by nothing.
- Flash `Vector`, `Dictionary`, XML and `Class` typing and the Alchemy domain-memory path have no IR representation (refused at `multiname.rs:199`, `:283-288`, `translate.rs:1319-1356`).
- Whether `ValidateNoEscapedTypeVars` stops nearly all Flash methods (any parameter, declared type or untyped local leaves an `InferVar`) is SPECULATION; nothing was run.
- Whether any output still avoids TS2365 and TS1345 after `bool_coerce.rs` was deleted (`adf16660`) is UNVERIFIED.

## Twine (SugarCube and Harlowe)

### SugarCube `clone` is refused

SugarCube 2.36.1 `clone(orig)` (format.js, `Util.clone`): returns non-objects and `null` unchanged; `String`/`Number`/`Boolean` wrapper objects become the primitive (`String(orig)` etc., they do not throw); calls `orig.clone(true)` when `orig.clone` is a function; calls `orig.cloneNode(true)` for DOM nodes; otherwise builds an `Array`, `Date`, `Map` (values cloned, keys not), `RegExp`, `Set`, or `Object.create(Object.getPrototypeOf(orig))`, then assigns `clone(orig[name])` for every `Object.keys(orig)` name. It is not translated for two reasons, both verified against the code:
- The IR has no generic types (`FunctionSig` has no type parameters), so "returns the type of its argument" cannot be declared; `(Value) -> Value` would drop the argument's type.
- The body needs host operations the IR has no primitive for (own-key enumeration, `Object.create`/`getPrototypeOf`, `Map`/`Set`/`Date`/`RegExp` construction, DOM `cloneNode`, dynamic `typeof`/method probing). Each would be a new backend primitive; which ones and their signatures is a design decision that has not been made.

Neither is decided: whether `FunctionSig` gets type parameters, and which host primitives are added and with what signatures.

### SugarCube calls of methods and widgets are refused

- A method is called only if its receiver is a string or a number, or a global such as `Math`. Any other (`$items.push(1)`, `setup.f()`) is refused: the IR has no call of a function value with a `this`, and the type of the receiver is not known.
- A call of a `<<widget>>` is refused: the widget reads its arguments from `_args` / `$args`, which the translation has no place for. On the SugarCube corpora this is an error in 17505 of the 20369 refused passages and widgets, and the only kind of error in 6579 (2026-12-26).

### SugarCube link and image text that parses as TwineScript is refused

SugarCube evaluates the text and the target of `[[text|target]]` and the source of `[img[source]]` as TwineScript unless a passage has that name, and shows the text itself if that fails (`Wikifier.helpers.evalText`). Text that parses as an expression or a program is therefore refused, but for one word with a capital letter first (`evaluates_to_itself`, `sugarcube/translate.rs`). UNVERIFIED: that no property of a browser's global object with such a name is a string, or a number that prints otherwise.

### SugarCube 2.31 differs from the 2.36 runtime

The runtime follows 2.36.1. Corpus `trc` is a 2.31.1 story: there `NaN` prints as nothing where 2.36.1 prints `[number NaN]`, and links get no `role="link"` attribute. Nothing refuses a story for its version.

### Harlowe: what the runtime draws differs from the real format in wrappers

Harlowe 3.3.7 wraps a macro's output in `<tw-expression>` and a passage in `<tw-transition-container>`, writes a `tags` attribute even without tags, and gives a hook with a `(background:)` a `display`; `(display:)` gets a `<tw-expression>` where the runtime draws a `<tw-include>`. The runtime does none of this (compared with the real format in Chrome, 2026-12-25). Text, elements, line breaks and links are the same. In 3.0.2 a link to an existing passage has an attribute named `"` (a mistake in its source) and no `data-raw`, which the runtime does not reproduce. CSS that selects these elements would not apply.

### Twine markup that is refused

Each is refused with an error that names it. Counts are functions on the corpora (2026-12-26).

- Harlowe: hidden hooks (`|x)[..]`, 97), an unclosed macro call, a macro, variable, link or hook in an HTML tag, `<<`, `<script>`, `<svg>`, `<math>`, `<template>` and `tw-*` tags of the author, a link whose text ends an element that it is in or whose passage name is computed, a changer or hook with a name on the same hook, and a hook in the arguments of a macro.
- Harlowe `{` `}`: whitespace between a macro and its hook, directly in a hook (34). Harlowe sorts the removed whitespace with the text (`collapse`, `textNodes`) by `compareDocumentPosition`, whose result for nodes that are not in the document is up to the browser, so what it shows is not determined.
- SugarCube: tables, CSS properties in `@@`, images with an alignment or title, linked images, `[[~x]]`, `<svg>`, `<style>`, `<script>` and `<html>` markup, tags without a closing tag or that a browser drops where they are, the attributes `data-passage` and `sc-eval:*`, and a heading, list or quote after a macro whose output decides whether it is at the start of a line.

### SugarCube versions and modified engines

- `<<for>>` does not stop at `Config.macros.maxLoopIterations` (1000), which is an error in SugarCube.
- The engine in the corpus `fc` says it is 2.36.1 and is modified: its `horizontalRule` is ``^----+`\n?``. The version of a story does not tell such a build from the released one, and the released one is what is translated.

### Harlowe: runtime calls that throw

`(text-style: $x)` and `(transition: $x)` of a computed name that the runtime does not implement throw when they run (`applyChanger`, `normalizeT8n` in `context.ts`), as does `(display:)` of a passage that does not exist, for which Harlowe shows an error. A constant style or transition that is not implemented is refused.

### Harlowe Audio Library: signatures come from the runtime only

The signatures of `audio_define_track` and the other `audio_*` functions of Harlowe are those of `runtime/twine/ts/harlowe/audio.ts`, not checked against the library's source.

### Harlowe: a write past the end of an array raises, Harlowe grows the array

`set_property` in `runtime/twine/ts/harlowe/engine.ts:366` resolves the position with `resolve_index`, which throws outside the array. Harlowe 3.3.5 and 3.3.8 assign `obj[prop] = value` after checking only that the position is a whole number (`js/internaltypes/varref.js:476`, `:502-520`): `(set: $a's 5th to 1)` on an array of 2 makes it 5 long with absent elements between, which then give an error when read. A position further from the end than the array is long silently sets a named property. Also, a Harlowe error is a value: the operation evaluates its other operands first and the passage goes on after the error is printed (`js/twinescript/operations.js:43-49`, `js/section.js:405-415`), where the runtime throws. See `docs/design/shared-backend.md` §2.

### Twine corpus `dol` refuses with "story JavaScript is not supported"

Twine corpus `dol` refuses translation with the error `user script 0: story JavaScript is not supported`.

### Engine errors and values the IR cannot express (2026-12-25)

- Harlowe raises an error for a non-boolean operand of `and`, `or`, `not` and `(if:)`, and for a non-number operand of `<` and its like. The IR cannot raise one, so an operand known to have the wrong type is refused. An operand of unknown type is left as it is: such a function is not emitted, but whatever later determines the type must not pick a type the engine rejects.
- Harlowe `(passage:)` is refused with a name that is not a literal, or that no passage has, and for a passage with metadata, storylet, exclusivity or urgency macros in versions after 3.0.2 (the datamap then has more entries).
- UNVERIFIED: Harlowe versions between those read. of 3.0.2 and 3.2.1, which were read, only the later has `is not in` and the macros that add to `(passage:)`. `is not in` is refused before 3.2.1, and the macros are taken to exist in every version after 3.0.2. How far 3.3.0 looks for the comparison in `$a > 1 and 5 or 6` is not known (3.2.2 and 3.3.1 differ), so it is refused where the two disagree.
- Harlowe operators the expression parser does not know (`matches`, `does not contain`) are refused as unexpected tokens.
- SugarCube: optional chaining (no `undefined` in the IR), bitwise operators whose operands may both be BigInts.

### Removed with no replacement and no refusal

- An unknown key in the options map is not rejected; only `hal_audio` is read (`twine/src/lib.rs:322`).
- The Harlowe temp-variable store (`runtime/twine/ts/harlowe/state.ts:8-9`, `:58-80`) is bypassed: emitted code keeps temps as IR locals (`harlowe/translate.rs:1345-1360`) and temp binds are refused (`:1465`). SPECULATION: the remaining `bind_ref` calls (`:1476`) feed only refused interactive macros.
- Harlowe `($var: args)` dynamic calls assume a `(macro:)` callee (`harlowe/translate.rs:656-672`, `:1449-1455`); `(macro:)` is refused, so such a value cannot be produced. SPECULATION: these calls can then fail only at run time.
- Runtime: `SugarCubeRuntime.start` reaches `renderPassage`, which always throws (`runtime/twine/ts/sugarcube/navigation.ts:201-212`, `runtime.ts:82`), and `HarloweRuntime.start()` always throws (`harlowe/runtime.ts:37-39`). A run-time throw, not a translate-time refusal.
- `translate_degrees_of_lewdity` and `translate_repurposing_center` were deleted (`48a2dfe8`); `tests/sugarcube_e2e.rs` only parses, so no test translates a real Twine corpus. `crates/reincarnate-cli/tests/twine_stories.rs` translates and runs two small stories.
- Special passages (StoryInit, PassageReady, PassageDone, header, footer, startup and similar) were not found in the Twine frontend sources by grep (UNVERIFIED). SPECULATION: they translate as ordinary named passages and get no special semantics.

## TypeScript backend, CLI, tooling

### TypeScript backend branches on source engine

`runtime.json` names the engine (`engine`), and the backend runs `rewrites/gamemaker.rs` when it is GameMaker. A backend that branches on the source engine conflicts with Law 2. The rewrites go when the runtime functions they rewrite have true signatures and bindings, which waits for `docs/design/gamemaker-instances.md`.

### Raw target text: the escape hatches found 2026-10-23 and what remains

Audit of core, the three frontends and the TypeScript backend for ways raw target-language text can reach the emitter. Closed in the commits of 2026-10-23: `JsExpr::Regex(String)` (only the C library lowering built it) and `ArrowFunction::cast_as` (never set), the printer's string `preamble` (`print_function`, `print_class_method`), the `"..."` object key that printed as a spread, the scaffold's `entry` template, `construct_class_fn`, `construct_class_init` and `tick` (runtime.json fields written into `main.ts` as code), unchecked names and paths of runtime.json written into import lines, and unescaped enum variant names, page title, asset and passage names, `Import.module`, and external import names and paths. Names that are written as identifiers or paths are checked by `validate_runtime_config`.

Remaining, none of them lets arbitrary text through as code, each is a design violation or a doubt:
- UNVERIFIED: how `type_definitions` keys and `function_signatures` names are printed was not checked; they are runtime.json text that may reach type annotations.
- `rewrites/gamemaker.rs` (`GameMaker.Instance.getField` etc., around `:111-117`) recovers a system and a method by splitting a builtin's name at its last `.`; the GameMaker frontend registers runtime functions under dotted names (`lib.rs`, `register_gml_syscall_intrinsics`). CLAUDE.md: "No string manipulation of builtin names. No fake namespacing via `.`".
- `rewrite_minmax` (`ast_passes/control_flow.rs`) puts the JavaScript names `Math.max`/`Math.min` into the core AST (above). It rewrites `a > b ? a : b` to `Math.max(a, b)` with no operand type check (`match_minmax`, read 2026-12-25), which differs when `a` is NaN (the ternary gives `b`, `Math.max` gives NaN) or the operands are `-0` and `+0`: emitted code is not equivalent to the source.
- `is_js_ident` in `reincarnate-core/src/ir/linear/mod.rs` decides in core whether a constant-string index becomes a field access: a JavaScript rule in core.
- `LoweringConfig::intrinsic_calls` is documented as read by the linear emitter and is not (`linear/emit.rs`); the arm that uses it in `emit/imports.rs` has no caller that passes `Some`.
- The backend names the GameMaker runtime type `GameRuntime` (`emit/mod.rs`, the import of the `_rt` type).
- Harlowe `create_changer(name, value)` makes a changer that the runtime applies by its name (`applyChanger`, `context.ts`), and the HAL functions take a command by name (`audio.ts`); CLAUDE.md says to avoid interpreters.
- The length of a string prints as `Number(s.length)`: the printer writes a conversion from `Int(32)` to `Float(64)` as a call, although both are numbers in TypeScript (`ast_printer.rs`, `Coerce` to `Float`).

### Removed with no replacement and no refusal

- Deleted AST passes with no replacement (`6aa03edc`): if-chain to `switch` recovery and the AVM2 ternary-discriminant form, `strip_redundant_casts`, `coalesce_text_calls`, `coalesce_array_strings`, `rewrite_compound_assign`, `rewrite_post_increment`, `promote_while_to_for`, stripping `return <expr>` in void functions, `dedup_object_keys`, `check_switch_duplicate_cases`. Only `simplify_boolean_returns` and `hoist_else_after_terminal` remain. `JsStmt::CompoundAssign` and `JsExpr::PostIncrement` are still printed and rewritten (`ast_printer.rs:562`, `emit/rewrites.rs:59`, `:69`, `rewrites/gamemaker.rs:188`) while their producers are gone (SPECULATION: from grepping constructors only).
- `RcDiagnostic::DuplicateCase` and `DuplicateObjectKey` are still defined (`reincarnate-core/src/pipeline/checker.rs:38-40`, `:48-49`) with no producer.
- Printer annotations that made the output typecheck are gone: `let x!: T`, `T | null` widening of null-initialized declarations, `Record<string, any>` and `unknown[]` annotations, `as any` casts. Overload signatures, struct index signatures, member-access validation warnings and `implicit_gml_return` are also gone. SPECULATION: `implicit_gml_return` was largely redundant with `ensure_trailing_unreachable` (`emit/class.rs:636-661`).
- GML call-site coercion `coerce_bool_args`, GML event-return discarding, the typed `global` cast, inferred create-event fields emitted as `declare`, and the statement-level `global.set` and `setOn` interception are gone.
- The backend originates no diagnostics of its own (`lib.rs:37-70` only forwards `module.diagnostics`).
- `RuntimeConfig` has no `deny_unknown_fields` (`reincarnate-core/src/project/runtime.rs`), so a removed top-level key left in a `runtime.json` is ignored; `ScaffoldConfig`, `EntryConfig` have it. No stale top-level keys were found in the four current files.
- The `__user_script_` non-public-function check added in `8e4056ac` was not located (UNVERIFIED).
- The commit-time `rustfmt` and `clippy` gate was removed (`4362d5fe`); CI still runs both (`.github/workflows/ci.yml:27`, `:30`). The per-code count gate and `scripts/corpus-baselines.txt` were removed (`3678f38b`); `scripts/check-corpora.sh` is a local script over corpora under the home directory and CI does not run it.
- The CLI flags `--dump-inference-failures` and `--show-specializations` and the functions behind them were deleted with the inference engine; whether clap rejects the old flags is UNVERIFIED (not run).

## Planned work

### Save editor, better than saveeditor.online (2026-10-17)

General save editor supporting formats saveeditor.online lists (ren'py .save, unity .dat/.data and easy save 3 .es3, rpg maker mv .rpgsave / mz .rmmzsave / xp .rxdata / vx .rvdata / vx ace .rvdata2, wolf rpg editor .sav, naninovel .nson, tyranoscript .sav, unreal gvas .sav, twine/sugarcube .save, qsp .sav, pokémon gen 3 .sav/.srm, json and gzipped json).
Criteria: not paywalled; editor is not just a list of fields. Lives in this repo: save-format readers as independent crates; editor/website as its own crate/app in workspace with per-crate CLAUDE.md.

### Additional planned engines from ReVN (2026-10-17)

Support for GSD, PJADV, and Valkyria engines, listed in github.com/Dir-A/ReVN as planned targets.

## datawin typed chunks (observed 2026-10-18 during the typed-chunk rewrite)

- Seven datawin corpus tests fail with `--include-ignored` on this machine, all on Chronicon, which was updated (local `data.win` of 2026-11-23, the tests of October): `chronicon_values` (7 rooms, not 6), `push_high_nibble_counts`, `reference_chains_resolve_on_corpora`, `code_ids_name_code_entries_on_corpora` (the file has no CODE chunk any more), `agrp_tags_feat_values`, `version_probes_of_this_group` (an AGRP path, runtime detected as 2024.14.1) and `uilr_values_on_corpora` (it has a UILR chunk). The tests pin a file that changes under them.
- `Push` (any of Push, PushLoc, PushGlb, PushBltn, PushI) with data type Float, Boolean, or a type nibble that is no data type (`DataType::Raw`). Float and Boolean are resolved by runner measurement (last sentences of this entry) and no longer refused; what follows is the evidence as it stood, and still holds for the `Raw` nibble. Their operand size was unestablished, so `bytecode::decode` and `bytecode::encode` refuse it (`bytecode/mod.rs`, `push_without_agreed_size`). UndertaleModTool (f43e12c4) contradicts itself: its reader has no case for them and reads no operand (`UndertaleModLib/Models/UndertaleCode.cs:742-770`, cases :749-766), its writer has none and writes none (:549-599, cases :562-596), while `CalculateInstructionSize` counts two words for every push that is not Int16 (`UndertaleCode.cs:1165-1185`, `Type1 != DataType.Int16` at :1177-1180). The instruction scan in `chunks/code.rs` refuses them through the same function, so it cannot disagree with `decode` about instruction starts. Checked on 2026-10-18: none of the 13 local corpora with data (all of those in `~/reincarnate/gamemaker/*/reincarnate.json` except chronicon, csd2, downwell, forager, momodora, whose data files are absent) contains such an instruction (scan of every root CODE entry with the reader's sizes, matching the type by the whole third byte and by its low nibble; riskofrain has no pushes at all), so the refusal blocks none of them; the five absent corpora are unchecked. Resolving it needs real-runner evidence. For every other type (Double, Int32, Int64, Variable, String, Int16) the reader, the writer and `CalculateInstructionSize` agree, for all five push opcodes including `PushI` (one `PushInstruction`, :105-107), and `decode`/`encode` implement that. Only Float and Boolean were scanned in the corpora; the `Raw` refusal rests on the same UMT reading and was checked by the corpus round trips only (an unknown nibble in a push would fail them). Runner measurement (2026-10-18, `docs/gamemaker-runner-probes.md`): all six local runners (bytecode 15, 16, 17) consume one 4-byte operand word for a Float or Boolean push, and a Float leaves two words on the stack; the refusal for Float and Boolean is lifted (`Operand::Word`); an unknown nibble and a third byte with bits outside the low nibble stay refused.
- `bytecode::types::VariableRef` documents the operand low 24 bits as a VARI index; in bytecode 15+ they are reference-chain data (next-occurrence offset in the low 27 bits; `UndertaleCode.cs:366-398`). `Operand::Call.function_id` is chain data too, and `CallV` decodes to `Call { function_id: 0 }`. The frontend does not depend on them (verified by measurement on Undertale, Bounty, VA-11 Hall-A, Dead Estate).
- `BytecodeVersion::func_first_address_is_operand` (bytecode >= 17) disagrees with UndertaleModTool, which keys it on runtime >= 2.3 (`UndertaleFunction.cs:52-55`); `FormatVersion` is used now, the method is dead.
- datawin recomputes the VARI/FUNC reference chains on write (`reference_chain.rs`, `FormWriter::finish`), following `SerializeReferenceChain` (UndertaleModTool f43e12c4, `UndertaleCode.cs:400-465`; last word `:543-633`, asset ids `:1317-1366`). `VariableEntry::references` and `FunctionEntry::references` are now the list of `CodeRef`s of the chain (`Reference` and `FunctionReference` are gone). Things this rests on, none verified against a runner: (1) the words are derived, so parsing refuses (`Error::Unsupported`) a chain that is not ascending in (entry, offset), since UMT would rewrite it in code order, and a last word that the writer would not reproduce; none of the 13 local corpora hits either. (2) The last word's low 24 bits (`NameStringID`) equal the owner's name index in every local corpus but one: in `maxmanos2` a function whose last occurrence is a `break` pushref holds the script asset id (1343, name index 2269), so the entries carry `name_string_id: Option<u32>`, `None` meaning the name's index. (3) The script asset id in the top byte of a `break`'s last word is 5 from 2024.4 and 6 before (`AdaptAssetTypeId`), taken from UMT, checked only by the corpora whose round trip passes. (4) The writer accepts as chain members only `pop` to a variable, `push` of Int32 or Variable, `call` and `break` with an Int32 argument. This is an unsourced restriction: UMT has no such check (`ParseReferenceChain` attaches the owner to whatever instruction the chain lands on, `UndertaleCode.cs:366-398`; `SerializeReferenceChain` patches any instruction with an owner at opcode address + 4, :400-465), and its own serialization only resets the name word for those instructions (:540-639), by owner kind (`pop` and `push.v` write `ValueVariable` and put 0xDEAD where there is none, `call` and `break` write `ValueFunction`, `push.i` either), so for any other instruction UMT would overwrite the word after the opcode, or an operand it does not own. The refusal in `reference_chain.rs` (`carries_reference`) is this crate's own; whether it should be narrower by owner kind (a FUNC chain on a `pop`, a VARI chain on a `call`) or wider is not established by UMT, and every local corpus passes with it as is. (5) UMT requires CODE before VARI and FUNC (`:403-404`); the writer patches at `finish` and has no order requirement.
- `reincarnate-frontend-gamemaker/src/code_refs.rs` walked the reference chains itself and refused bytecode 14 CODE (its address space was only defined for bytecode 15+). It now takes the lists from datawin (`build_func_ref_map(func)`, `build_vari_ref_map(vari)`), so that refusal is gone and bytecode 14 reaches the maps; no bytecode 14 game is in the local corpora, so that path is untested beyond the datawin fixture `v14_minimal`. Its walker tests were deleted with the walker (7 tests; datawin's `tests/reference_chains.rs`, `tests/code_fixtures.rs` and `tests/code_corpus.rs` cover the chains).
- The frontend wants `Code::entry_body(i)` (extent of a GMS2.3+ child entry, today re-derived from the preceding `b` in `reincarnate-frontend-gamemaker/src/code_refs.rs`) (the chain walker across blobs is gone: datawin gives the chains as lists); `entry_bytecode(i)` for a child returns to the end of the blob.
- UndertaleModTool quirks reproduced or noted: `CheckForTileCompression` tests the alignment of the layer's pointer slot (`UndertaleChunks.cs:1576-1580`) so detection of 2024.2 always becomes 2024.4; a single 2024.6 sound with `AudioLength` 0 is not detected (`:430-453`); `FunctionClassification.UNUSED5` overlaps `STEAM`/`CLOUD_SAVING`; `UndertaleUIFlexPanel.UnserializeChildObjectCount` skips 80 bytes but `Serialize` writes 136 (`UndertaleUINode.cs:738`); the room background alpha is forced to 255 on read (`UndertaleRoom.cs:309, 364`); UndertaleModTool writes object parent `-100` for the stored `-1` that Bounty has (`UndertaleGameObject.cs:188-195`) and deletes empty events on write (`:273`), so it does not round-trip those files, datawin keeps the stored values; room sequences are written by SEQN presence (`UndertaleRoom.cs:334`) and read by version >= 2.3 (`:388`), datawin uses the version.
- Unverified inferences: `GMClipMask_Mask`/`GMClipMask_Subject` tracks (mindwave) are read as having no keyframes (UndertaleModTool's switch has no case); the EXTN product-id block is data-driven in formats without chunk padding because UndertaleModTool's `ProductDataEligible` is wrong for build 1757 (Risk of Rain, VA-11 Hall-A); the real build threshold is unknown.
- UndertaleModTool probe order differs: it runs every chunk's real-pass probes after all counting-pass probes; datawin runs both per chunk in file order (`detect.rs`/`ChunkData::detect_version`). The 2024.11 rule for a resource id pointing at a null slot of another chunk (`UndertaleIO.cs:129-135`) is applied only to some chunks. Probes read within the file, UndertaleModTool within the chunk buffer (SEQN channel probe).
- Refused, with the reason in the error: null STRG slots; null entry pointers in CODE; `GMAssetTrack` (UndertaleModTool throws NotImplemented); SWF items other than shape/bitmap and vector fill type 0 in SPRT; unknown layer types (not 0,1,2,3,4,6,7), unknown UI node types, compressed tile layers with one zero dimension in ROOM; TXTR null entries; bytecode below 13 or above 17; ACRV/FEDS/TAGS/FEAT/SEQN before GMS2 (and PSEM/PSYS before 2023.2). No corpus file triggers any of them.
- Corpus gaps (covered by fixtures only): no bytecode 14 file; no UILR nodes, null slots, 2024.14 data, SWF/vector/DDS/external textures, non-empty ACRV, GMEN, legacy OPTN, pre-2023.2 GMS2 file; chronicon, csd2, downwell, forager and momodora data files are absent here, so their ported assertions (`tests/chronicon_corpus.rs`) never ran.
- `tests/kaitai_validate.py` fails on `lang.entry_count` (the spec reads word 0, which is Unknown1) and `game_maker_data.ksy` diverges from the sourced layouts for LANG, FONT glyphs, SPRT (masks), FUNC `first_address`, OBJT `managed`, TXTR entry selection, EXTN versions, SEQN padding, OPTN legacy layout, SOND flags/`audio_length`, CODE entry size (20 bytes, not 24). `cargo` does not run it.
- Fixtures accept shapes the format does not use: the typed CODE parser accepts child entries in a bytecode 15 file and LANG/GLOB at bytecode 15 (`v15_shared_blob`, `v15_simple_chunks`) although `version.rs` says LANG/GLOB start at 16 and shared blobs are GMS2.3.
- Frontend: removed OBJT slots (GM 2024.11+) are a loud extraction error because `obj_names` is a dense list; scripts with code id -1 (Undertale `scr_gotobattle`, 10 Second Ninja X `HubBackgroundDraw`) fail translation with "no CODE entry" (an empty script presumably should become an empty function); Risk of Rain is YYC (empty CODE).
- Dead Estate detects as runtime 2024.11 with bytecode 17; not independently verified.


## Stale text that describes deleted behavior

Comments, messages and docs that still describe code removed in the arc. Recorded by file; the line numbers are the audit's.
- The name "RC0006" does not exist: `RcDiagnostic` (`reincarnate-core/src/pipeline/checker.rs:34-51`) has only RC0001 to RC0003, and the failure `ValidateNoEscapedTypeVars` reports is `CoreError::UnresolvedInference` (`error.rs:23`). Sites that still say RC0006: `reincarnate-core/src/ir/ty.rs:52`, `ir/builder.rs:939`, `ir/module.rs:1009`, `pipeline/frontend.rs:36`, `crates/frontends/reincarnate-frontend-gamemaker/src/object.rs:70`, `CONTEXT.md:55`, `docs/design/type-inference.md:494`, `docs/design/exceptions.md:283`.
- `reincarnate-core/src/ir/ty.rs:52` and `ir/builder.rs:939`, `ir/module.rs:1009`, `pipeline/frontend.rs:36` (RC0006, see the first bullet); `ir/builder.rs:731-733`, `:875-877`, `:942`, `:986`, `:1118`, `:1147-1149` (a collector and an arena that no longer exist, "type inference resolves", `freshen_unknown_types_in_sig`, a solvable placeholder); `ir/ty.rs:150-152` (`TypeConstraint`); `ir/module.rs:259-268`, `:352` (`external_imports` "populated by frontends" with Flash examples), `:318-320` (`zero_initialized` true for AS3), `:625` (polymorphic `_any` stubs); `ir/structurize.rs:5` (irreducible subgraphs); `transforms/inline.rs:35` (runs after `builtin-overload-select`); `transforms/red_cast_elim.rs:15` ("after type inference refines types"); `transforms/mod.rs` and `pipeline/transform.rs:28` (type inference as an example transform); `project/runtime.rs:15`, `:34`, `:70`, `:84`, `:123`, `:154` (Flash system-module examples, "type inference will be incomplete", `ExternalTypeDef` "used by transforms to continue type inference"); `ir/ast_passes/control_flow.rs:512` (names `promote_while_to_for`).
- `crates/backends/reincarnate-backend-typescript/src/`: `rewrites/gamemaker.rs:598` (a `SugarCube.Engine.closure` rewrite to `ArrowFunction`), `:609`, `:747`, `:758` (statement-level `global.set` and `setOn` interception); `emit/mod.rs:734` (`_traits.ts`); `types.rs:214` and `emit/imports.rs:1093` (`normalize_struct_types`).
- `crates/frontends/reincarnate-frontend-twine/src/`: `sugarcube/translate.rs:1-14` (module header lists `eval` and `clone`), `:248-253` (bare names resolved through `globalThis`), `:1529-1532` (a sentinel the runtime throws), `:1634-1637` (offers a `Macro.add` registration), `:2026-2032` (`content_start`/`content_end`; the branch also looks unreachable because unknown macros parse with empty clauses, an inference from `sugarcube/parser.rs:285-296`); `sugarcube/macros.rs:37`, `sugarcube/ast.rs:141` (user-defined or custom macros); `harlowe/translate.rs:6` (the `h` parameter is `HarloweContext`); `harlowe/macros.rs:87-89` (`(output:)` inside `(macro:)` bodies), `harlowe/ast.rs:190-192` (callback takes `(item, acc)`).
- `crates/frontends/reincarnate-frontend-gamemaker/src/`: `translate/ops.rs:1057-1059` ("solved from the elements"), `object.rs:68-70` (RC0006), `lib.rs:1496` (the `extension_stubfunc_*` names are "already in the runtime"; they are in no builtin table or runtime file; see the GameMaker entry on `extension_stubfunc_real`), `lib.rs:66-69` and the other `is_gms23_plus` equivalence sites listed above; `tools/gen-gml-builtins/src/main.rs:261-263` ("typed by inference").
- `runtime/`: `gamemaker/ts/runtime.ts:224-225`, `:256-257` (the emitter injects casts "type inference resolved via ResolveInstanceField constraints"; that constraint kind was in the deleted `constraint_collect.rs`); `flash/ts/flash/utils.ts:1-4` (points at a deleted `runtime_bodies.rs`); `twine/ts/index.ts:9-10` (a scaffold importing `startStory`, which does not exist; whether this predates the arc was not checked).
- `docs/`: `docs/targets/harlowe.md:25` (dynamic `(macro:)` calls); `docs/adr/001-harlowe-h-parameter.md:66` (`h` is `HarloweContext`).
- Coroutine lowering: `CONTEXT.md:61-64` and `docs/architecture.md:44` describe the state-machine lowering removed in `d5bb07ff` as present.
- `crates/frontends/reincarnate-frontend-twine/src/harlowe/translate.rs:89`: orphaned doc comment "Nesting depth of closure bodies being lowered." above the `set_target` field.
