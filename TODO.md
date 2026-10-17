# TODO

Every item here is open and was checked against the code or comes from a direct user statement. Anything not listed is not known to be true.

## Native, strictly validated backend

Add a non-JavaScript backend (LLVM IR, WebAssembly, or similar) that rejects ill-typed or incomplete code. User's rationale: "the typescript backend is an excuse for claude to be sloppy". Variant, representation of `Type::Value`, memory management and which runtime bodies must exist in IR first are undecided.

## Type inference: implement `docs/design/type-inference.md`

The design is not implemented. The old inference engine is being deleted from `crates/` (see below). Owner decisions the design leaves open are marked `OPEN (Dn)` in that document.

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
