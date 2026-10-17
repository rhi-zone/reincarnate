# TODO

Every item here is open and was checked against the code or comes from a direct user statement. Anything not listed is not known to be true.

## Native, strictly validated backend

Add a non-JavaScript backend (LLVM IR, WebAssembly, or similar) that rejects ill-typed or incomplete code. User's rationale: "the typescript backend is an excuse for claude to be sloppy". Variant, representation of `Type::Value`, memory management and which runtime bodies must exist in IR first are undecided.

## Type inference: implement `docs/design/type-inference.md`

The design is not implemented. The old inference engine is being deleted from `crates/` (see below). Owner answers to D1-D7 (2026-10-17) are in §10 of that document; its rule text is not yet revised to match. Only D5 (function duplication) is still marked `OPEN`.

## `Op::ArrayInit` element type has no inference rule

The GameMaker translator lowers `@@NewGMLArray@@` (array literal) to `Op::ArrayInit` typed `Array(InferVar)`, as the Twine frontend does for JS array literals. `docs/design/type-inference.md` does not yet state a rule joining the elements' types into that element variable. Until the solver exists, every such literal ends as an unresolved `InferVar` and stops the pipeline at `ValidateNoEscapedTypeVars` (RC0006).

## Old inference engine, frontend guesses, silent fallbacks: deletion in progress

An agent is deleting them and replacing unhandled cases with hard errors. The workspace does not compile while this is in progress. Its list of unhandled cases has not been delivered yet; add it here when it is.

## Engine names in `reincarnate-core` (CLAUDE.md Law 2)

Verified present in the working tree:
- `crates/reincarnate-core/src/ir/linear/emit.rs`: `system == "Flash.Object"` dictionary rewrite.
- `crates/reincarnate-core/src/ir/module.rs`: `typeof_gml` registered as a core builtin.
- `crates/reincarnate-core/src/ir/ast_passes/control_flow.rs` (`rewrite_minmax`): emits the JavaScript names `Math.max` / `Math.min` (target-language knowledge in core).

## SugarCube `clone` is refused

SugarCube 2.36.1 `clone(orig)` (format.js, `Util.clone`): returns non-objects and `null` unchanged; `String`/`Number`/`Boolean` wrapper objects become the primitive (`String(orig)` etc., they do not throw); calls `orig.clone(true)` when `orig.clone` is a function; calls `orig.cloneNode(true)` for DOM nodes; otherwise builds an `Array`, `Date`, `Map` (values cloned, keys not), `RegExp`, `Set`, or `Object.create(Object.getPrototypeOf(orig))`, then assigns `clone(orig[name])` for every `Object.keys(orig)` name. It is not translated for two reasons, both verified against the code:
- The IR has no generic types (`FunctionSig` has no type parameters), so "returns the type of its argument" cannot be declared; `(Value) -> Value` would drop the argument's type.
- The body needs host operations the IR has no primitive for (own-key enumeration, `Object.create`/`getPrototypeOf`, `Map`/`Set`/`Date`/`RegExp` construction, DOM `cloneNode`, dynamic `typeof`/method probing). Each would be a new backend primitive; which ones and their signatures is a design decision that has not been made.

## `instanceof_val` takes `Value` for the constructor

`crates/frontends/reincarnate-frontend-twine/src/sugarcube/mod.rs` registers `instanceof_val(Value, Value) -> Bool`, emitted as `value instanceof constructor`. A right operand whose static type is `Value` makes TypeScript report TS2359 (the right-hand side must be `any` or a function type). Whether that is the intended surface of a source-level dynamic constructor, or the primitive needs a narrower parameter type, has not been decided.

## `>>>` and `>>>=` on a non-`Int(32)` operand

`FunctionBuilder::ushr` coerces each non-`Int(32)` operand with `Cast(Coerce)` to `Int(32)` (ToInt32; same bits as ToUint32). Whether the TypeScript emission of that cast from a `Value`/`InferVar` operand performs ToInt32 has not been checked end to end.

## GameMaker bytecode operators refused because a source does not establish them

Semantics were read from GameMaker-HTML5 (https://github.com/YoYoGames/GameMaker-HTML5, commit 60e51be5, `scripts/functions/Function_Maths.js`, `scripts/yyTypes.js`), UndertaleModTool (commit f43e12c4, `UndertaleModLib/Models/UndertaleCode.cs`) and Underanalyzer (commit 4ff50a86, `Underanalyzer/VMDataTypeExtensions.cs`, `Compiler/Nodes/BinaryChainNode.cs`, `Compiler/Bytecode/BytecodeContext.cs`). The HTML5 runner executes compiled JavaScript, not bytecode: it has no integer or single-precision stack types, so it cannot establish what the typed bytecode operations do. UndertaleModTool documents only the opcode mnemonics; Underanalyzer documents the stack result type of a binary operation (`BinaryResultWith`), which is what the `Double` with `Int32`/`Int16` promotion rests on. No source for the native VM/YYC runners was available; every rule translated from HTML5 is unverified against them. Translated: `Cmp` on two numbers (`Double`/`Int32`/`Int16`) or two strings, arithmetic on a `Double` with an `Int32`/`Int16`, `Conv` to Int32 from Double/Bool/Int32/Int16, to Bool from Double/Int32/Int16, to String from Int32/Int16. Refused, each with the reason in the translation error:

- **Any operand of type `Variable` (`Cmp`, `Add`/`Sub`/`Mul`/`Div`/`Mod`, `Conv` to Int32/Bool/String).** For two values of the same kind (both numbers, both strings) every source agrees. For values of different kinds, HTML5 `yyCompareVal` coerces (a string is parsed as a number by a regular-expression prefix match, a boolean becomes 0 or 1) while its `yyfless` family contains a check meant to raise "unable to compare" that the paths read never reach; `yyfplus` raises "unable to add string to ..."; `yyGetInt32`/`yyGetBool`/`yyGetReal` raise "unable to convert ..."; comparing an array in an ordering raises "illegal array use". The native VM's rule for different kinds is not established, and the IR has no primitive that raises a GML error (a runtime body cannot refuse at run time). Both are needed before a `Value`-taking builtin can be written. This blocks `bounty` (`button_click`, `Cmp Equal` on `Int32` and `Variable`) and `undertale` (`SCR_TEXT`) at translation, as it did before.
- **`Rem` (GML `div`, Underanalyzer `GMLDivRemainder`).** HTML5 `yyfdiv` raises "divide by zero" for a zero divisor and divides after truncating both operands to int32 (so `7 div 0.5` is 0, not an error); no other source confirms either for the native VM.
- **Arithmetic on two `Int32`/`Int16` operands.** 32-bit wraparound and integer division are established by no source (HTML5 computes every number as a double). Also `Float` (no single-precision type in HTML5), `Int64` (the TypeScript backend represents it as a `number`) and `Bool` operands.
- **`Conv` to Int64 and Int16, and from String/Int64/Variable to the other targets, and `Conv` of a non-whole Real or a Bool to String.** Int16 has no source. Int64: the compiler follows `Conv` to Int64 with 64-bit bitwise operations (`And`/`Or`/`Xor`/`Shl`/`Shr` with `Int64` operands), and `translate_bitwise_cmp_op` lowers those through the `*_i32` builtins, which is 32-bit; that existing path is wrong for values above 32 bits and is reachable from an `Int64` constant push today. Real to String: HTML5 `yyGetString` prints two decimals for a non-whole number, no other source states the format. String sources need HTML5's string-to-number parsing.
- **`Cmp` with `Bool`, `Int64`, `Float` operands, and a String against a number.**

Unverified rules that are translated, taken from HTML5 only:
- `Cmp` of two numbers: `|a - b| <= epsilon` is equality, ordered comparisons are against ±epsilon, a NaN operand makes every test false (`!=` true), equal infinities are equal (`yyCompareVal`). Whether the native comparison uses `<` or `<=` at the boundary is not established. The epsilon is `math_get_epsilon()` of the runtime instance; `math_set_epsilon` is still not implemented (HTML5 ignores a value outside [0, 1) and maps 0 to 1e-11; the 0 mapping is HTML5-only), so programs that call it are still refused by `refuse_unimplemented_runtime_calls`.
- `Cmp` of two strings is the target's string order (JavaScript compares UTF-16 code units, as HTML5 does); the native VM's order for characters outside the Basic Multilingual Plane is not established.
- `Conv` of a Real to Int32 is ToInt32 (`~~v`, `(v) | 0`): modular for values outside the int32 range and 0 for NaN. The native VM's result for those is not established.
- `Mod` of two Reals is `%`; HTML5 `yyfmod` raises "unable to mod with zero" for a zero divisor, where the emitted `%` yields NaN (existing behaviour, not changed).
- `array_equals` (`runtime_bodies.rs`) compares elements with strict `!=`; HTML5 `array_equals` compares two numbers with the comparison epsilon (`yyfequal`).
- Several GameMaker 2.3+ games stop after translation with "call to `extension_stubfunc_real` has no entry in the function registry" (`deadestate`, `justhitthebutton`, `maxmanos`, `nubbys`, `schism`, ...); not investigated.

## Flash/AVM2 operators: refused case and unverified rules

Sources read: "Adobe ActionScript Virtual Machine 2 (AVM2) Overview" (instructions `add`, `add_i`, `subtract_i`, `multiply_i`, `negate_i`, `increment_i`, `decrement_i`, `inclocal_i`, `declocal_i`, `bitand`, `bitor`, `bitxor`, `bitnot`, `lshift`, `rshift`, `urshift`, `equals`, `strictequals`, `lessthan`, `lessequals`, `greaterthan`, `greaterequals`, `not`, and the `if*` branches) and ECMA-262 3rd edition (sections 9.2, 9.5, 9.6, 11.4.8, 11.6.1, 11.7.1-3, 11.8.5, 11.9.3, 11.9.6, 11.10). Translated in `crates/frontends/reincarnate-frontend-flash/src/translate.rs`; the operators on arbitrary values are the registered primitives in `primitives.rs` (no IR body: ToPrimitive can run user code and the IR has no ToPrimitive), which the TypeScript backend lowers to the native operators. Another backend must implement them.

- **`ifnlt` and `ifnle` are refused.** The Overview contradicts itself in each. `ifnlt`: the computation sentence says jump when `value1 < value2` is false (the same as `ifge`), while its Notes say "ifnlt will branch (undefined is not true), but ifge will not branch". `ifnle`: the computation sentence says jump when `value2 < value1` is true (the same as `ifgt`), while its Notes say "ifnle will branch (undefined is not false), but ifgt will not branch". `ifnge` and `ifngt` agree between sentence, Notes and name, and are translated as the negation of `ge`/`gt`. The likely intent of `ifnlt`/`ifnle` is the negation of `lt`/`le`; that is a reading of the Notes against the sentence, not an established rule.
- **XML and XMLList operands of `add` and `equals`/`ifeq`/`ifne`.** The Overview extends them with ECMA-357 (11.4, 9.2.1.6, 11.5.1: XMLList append, XML equality). The native `+` and `==` do not implement that, and ECMA-357 was not read. Nothing in the translated subset produces an XML value today (E4X instructions and property accesses are refused), but a parameter can hold one.
- **Conversion rules of the target.** `ToNumber`, `ToString`, `ToPrimitive` and `ToInt32` of a `Value` are the TypeScript target's (`Number(x)`, `(x) | 0`, `+`), assumed equal to ES3 9.x as the existing `convert_d`/`convert_i` translation already assumes; not checked against AVM2 for Date, XML or a numeric string's grammar.
- **ToPrimitive order for `lessequals` and `greaterthan`.** The Overview computes `value2 < value1`, so ES3 11.8.5 converts `value2` first; the emitted `a <= b` and `a > b` convert `a` first (ES2015 and later). Observable only when both operands are objects whose `valueOf`/`toString` have side effects. The same holds for `ifle`, `ifgt` and `ifngt`.
- **Overflow of the `_i` operations.** The Overview does not say what `add_i`, `subtract_i`, `multiply_i`, `negate_i`, `increment_i`, `decrement_i`, `inclocal_i`, `declocal_i` do when the exact result is outside the int32 range. They are translated as wrapping (two's complement) because the result is an `int`; no source states it.

## Flash corpus `flashcc` refuses with SWF header having no IR representation

Flash corpus `flashcc` refuses translation with the error `the SWF header (stage ..., 24 frames per second) has no IR representation`.

## Exception model: implement `docs/design/exceptions.md`

Not implemented; until it is, these refuse: SugarCube `throw` and `try`; GameMaker runtime faults (refusal at `crates/frontends/reincarnate-frontend-gamemaker/src/translate/ops.rs` ~403-410) and GMS 2.3+ `try`; Flash exception handlers.

## AVM2 `ifnlt` / `ifnle` refused on NaN ambiguity

The AVM2 Overview is ambiguous on NaN for both (see the Flash/AVM2 section). Settle it from the Tamarin/avmplus source.

## TypeScript backend branches on source engine

`detect_engine` (`crates/backends/reincarnate-backend-typescript/src/emit/mod.rs`) finds GameMaker only by a `GameMaker.` system-module key prefix, which the GameMaker frontend no longer produces (per user: a dead stub prefix). A backend branching on source engine conflicts with Law 2. Undecided: delete the GameMaker backend path, or add a detection input to the IR.

## Flash `Value`-operand primitives exist only in the TypeScript backend

`loose_eq_val`, `lt_val`, `add_val`, ... (`crates/frontends/reincarnate-frontend-flash/src/primitives.rs`) have no IR body (ToPrimitive can run user code), so every other backend must reimplement them (M x N). Undecided.

## Exception model open questions

`docs/design/exceptions.md` lists open questions: reference runtime, stack traces, resource exhaustion, caught-value typing in the TypeScript and Kotlin backends.

## SugarCube `clone`: undecided design

Needs signature type parameters and new host primitives (see "SugarCube `clone` is refused"); neither is decided.

## Twine corpus `dol` refuses with "story JavaScript is not supported"

Twine corpus `dol` refuses translation with the error `user script 0: story JavaScript is not supported`.

## Code violates the builtins-as-FuncIds rule

CLAUDE.md Hard Constraints: builtins are functions with FuncIds, no separate path. The Flash, SugarCube and Harlowe frontends still emit string-keyed `Op::SystemCall` (`system_call` in their `translate.rs`). The rule stands; the code is wrong.

## Save editor, better than saveeditor.online (2026-10-17)

General save editor supporting formats saveeditor.online lists (ren'py .save, unity .dat/.data and easy save 3 .es3, rpg maker mv .rpgsave / mz .rmmzsave / xp .rxdata / vx .rvdata / vx ace .rvdata2, wolf rpg editor .sav, naninovel .nson, tyranoscript .sav, unreal gvas .sav, twine/sugarcube .save, qsp .sav, pokémon gen 3 .sav/.srm, json and gzipped json).
Criteria: not paywalled; editor is not just a list of fields. Lives in this repo: save-format readers as independent crates; editor/website as its own crate/app in workspace with per-crate CLAUDE.md.

## Additional planned engines from ReVN (2026-10-17)

Support for GSD, PJADV, and Valkyria engines, listed in github.com/Dir-A/ReVN as planned targets.

- type-inference.md rule 2 does not specify how declaration evidence is weighed against other evidence (open).
