# TODO

Every item here is open and was checked against the code or comes from a direct user statement. Anything not listed is not known to be true.

## Native, strictly validated backend

Add a non-JavaScript backend (LLVM IR, WebAssembly, or similar) that rejects ill-typed or incomplete code. User's rationale: "the typescript backend is an excuse for claude to be sloppy". Variant, representation of `Type::Value`, memory management and which runtime bodies must exist in IR first are undecided.

## Type inference: implement `docs/design/type-inference.md`

The design is not implemented. The old inference engine is being deleted from `crates/` (see below). Owner decisions the design leaves open are marked `OPEN (Dn)` in that document.

## Old inference engine, frontend guesses, silent fallbacks: deletion in progress

An agent is deleting them and replacing unhandled cases with hard errors. The workspace does not compile while this is in progress. Its list of unhandled cases has not been delivered yet; add it here when it is.

## Engine names in `reincarnate-core` (CLAUDE.md Law 2)

Verified present in the working tree:
- `crates/reincarnate-core/src/ir/linear/emit.rs`: `system == "Flash.Object"` dictionary rewrite.
- `crates/reincarnate-core/src/ir/module.rs`: `typeof_gml` registered as a core builtin.
- `crates/reincarnate-core/src/ir/ast_passes/control_flow.rs` (`rewrite_minmax`): emits the JavaScript names `Math.max` / `Math.min` (target-language knowledge in core).
