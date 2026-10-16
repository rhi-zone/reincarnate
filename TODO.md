# TODO

Completed items archived in [COMPLETED.md](COMPLETED.md).

Per-engine roadmaps (gaps, runtime coverage, open work) live in [`docs/targets/`](docs/targets/). This file tracks in-flight and near-term work across all active engines.

## Type inference redesign — implement `docs/design/type-inference.md` (2026-10-17)

The design replaces the equality-unification solver. Older inference entries below that assume the old solver (HasField narrowing, IntToBool, subtype lower bounds, LCA joins, "union on conflict") are context, not plans.

**Frontend boundary violations (design §3) — translation bugs, fix independently of the solver:**
- Flash: named class types erased to `Value` (`multiname.rs:269`, since `adb11ae8`); `coerce_s`/`convert_s` and `coerce_o`/`convert_o` merged (`translate.rs:952-997`); `*_i` arithmetic tagged `NullableCoerce` instead of a ToInt32 conversion; implicit typed-slot coercion on `setproperty`/`setslot` not represented as an op.
- GML: script args/returns pre-bound `Value` (`translate/mod.rs:304,350,360`); `with(expr)` `_self: Value` and unmatched `PushEnv` running the body on self only (`with_body.rs:340-349`, `ops.rs:1097-1113`); GMS ≥ 2.3.7 boolean type tags discarded (`pushi.e` → `const_float`, `conv.b.v` dropped); constant-name `variable_instance_get` not lowered to field access; `visible` declared three conflicting ways (struct `Bool`, runtime.json `unknown`, nullary builtin).
- datawin: GMS2.3+ code entry length cut at the next child's offset (`chunks/code.rs:113-135`) — parent code after the first child silently dropped (effect unverified on a real data.win).
- Core: `ResolveGlobalType`/`ResolveInstanceField` hardcode `_rt` argument positions (`constraint_collect.rs:552-567`), breaking SugarCube reads (Law 2) — `ResolveGlobalType` reads `args[1]` ("args[0] = _rt") while the Twine frontend registers `SugarCube.State.get`/`SugarCube.Setup.get` with `GlobalStore { name_arg: 0, … }` and emits the name at index 0 (docs/targets audit F22); `fresh_var()` always id 0 and placeholders reach the shared arena (`ir/ty.rs:73`, `constraint_collect.rs:866-870,948-951`) — this includes every `Type::Value` slot of the GML builtin table, which `freshen_unknown_types_in_sig` (gamemaker `lib.rs:149`, `1319-1327`) rewrites to `fresh_var()` at registration, so all such builtin args/returns share `InferVar(0)`; conflicts force-rebound to `Value` (`constraint_collect.rs:430-440`).

**Design open items (§10):** GameMaker runtime facts (does built-in `visible` normalise stored values; `string(true)` and `0 == false` in GMS ≥ 2.3.7; field read-before-write behaviour per version) — settle from runtime behaviour; integer recovery for engines whose numbers are doubles (§10.3 — needs a candidate source and a range/integrality analysis; until then such locations stay `Float`); exact-solver budget at corpus scale — measure once on one corpus when the solver exists; function duplication (§10.5 — whether per-type copies are ever more idiomatic; undecided, inference does not duplicate; see D5 below). §10.6 (code outside the analysed program) is out of scope; see D7 below.

**Owner decisions open in the design (D1–D7).** Each is marked `**OPEN (Dn)**` at the affected passages of `docs/design/type-inference.md` (e49bf072). None was chosen.
- **D1 — Does inference read declarations at all?** §1 ("Declarations: evidence of intent only"), §3.5, §5.5 rule 2, §10 Nullability; CLAUDE.md Law 4. On 2026-10-16 the owner said a declared type is not fixed and that runtime-enforced declarations "are not type annotations"; fa8bfcd8 followed that (inference never reads annotations). a93ec049 then made declarations rule-2 tie-breakers without owner input and tagged it [user]. Open question: beyond the runtime-enforced coercion ops, are declarations rule-2 tie-break evidence, or not read by inference at all?
- **D2 — What to emit when no named supertype passes all constraints.** §5.5 rule 3 (union fallback), §9 `scr_monstersetup` row; interacts with CLAUDE.md Law 4 ("then named types"). Owner (transcript 9e8bf1e4, 2026-04-25 15:09–15:10Z) rejected nearest common ancestor and union accumulation, and said "supertype is okay IF the supertype passes all constraints. but that has to include all e.g. field types". O1 option (c), a generated interface, was presented 2026-10-16 and not ruled on ("o1: not all options are equally valid"). Open question: union, generated interface, or something else? The code-side gap is recorded under "Call-site param type when callers disagree".
- **D3 — Rule-5 tie severity.** §5.5 rule 5, §7 Warnings. The doc calls a rule-5 tie "a type the evidence did not decide", breaks it by IR order, and reports only a warning; CLAUDE.md requires error severity for every location inference could not resolve. Open questions: warning or error? Is an IR-order tie-break acceptable under "never resolve a type from partial evidence"?
- **D4 — Is the rule-1 conversion count the owner's "majority wins"?** §5.5 rule 1 and CLAUDE.md Law 4 "Dropping evidence" bullet (the objective ranking; see "CLAUDE.md corrections pending user approval" below). Owner, transcript 75196e96, 2026-03-18 13:21Z: "i do think majority wins is correct fwiw, since occasionally there will be bugs". The pre-a93ec049 CLAUDE.md wording "never by vote, threshold" was assistant-written and removed in a93ec049; the owner did not ratify rule 1 afterwards. Open question: is fewest-inserted-conversions the intended conflict rule?
- **D5 — Function duplication / monomorphization of program functions** (§10.5). Owner, transcript a588a269, 2026-03-28 12:03–12:06Z, about builtin overloads: "but even TS benefits from monomorphization...", "at least on paper i think, monomorphization would be the 'right' call for handwritten-looking code?". The doc had claimed the owner's stated preferences don't decide this. Open question: does that preference extend to splitting program functions per type?
- **D6 — `noone` representation.** §9 `x = noone; x = instance_create(..)` row (it had stated "`-4` encodes null" as fact). O7 ("`noone`: `Null` or a numeric sentinel?") was put to the owner 2026-10-16 14:34Z, unanswered. `noone = -4` is sourced for GM8 only (OpenGMK `gm8emulator/src/gml/mappings.rs`, `NOONE: f64 = -4.0`). Open question: `Null` or a numeric sentinel? Related: the `noone`/`Option` question under "Instance-reference builtin params/returns now `Value`".
- **D7 — Producers from code outside the analysed program** (§10.6). Owner, 2026-10-16 14:39Z: "o12: out of scope but ideally we should be purely 'native'/type-safe as much as possible". The doc assumes `Value` until this is designed. Open question: is `Value` acceptable as the interim rule?

**IR changes the design needs:** `Instance(TypeId, args)`; persisted inferred type parameters (supersedes ADR 004's never-persisted rule for inferred parameters); frontend-declared conversion functions with inverse/injectivity metadata; consumer contracts stating what they observe.

## CLAUDE.md corrections pending user approval (2026-10-17)

The 2026-10-17 audit found CLAUDE.md passages that are wrong or state unsettled things as settled. A subagent may not edit CLAUDE.md; each change below needs the user's approval. Nothing here has been applied.

- [ ] **Law 4 `visible` example stated as settled while the design marks it open (D1 in the CLAUDE.md audit).** CLAUDE.md:49 has the parenthetical "(GML `visible = false` / `visible = 0` is `Bool`, not `Bool | Float`)". `docs/design/type-inference.md:552` and §10 item 1 (:570-571) mark built-in `visible` normalisation [unverified]; the example was introduced by the assistant (transcript 3fcdbf71, 2026-10-16T15:20:57), not stated by the user. Proposed edit: delete that parenthetical, keep the principle. The GML fact itself is settled from runtime behaviour (design §10.1; "Design open items" above).
- [ ] **Law 4 conflict-resolution objective has not been ratified (D2 in the CLAUDE.md audit).** CLAUDE.md:52: "Conflicting evidence is resolved by the design's stated objective (fewest inserted runtime conversions/checks/dispatches, then declarations, then named types, then specificity)". Added by a93ec049 (assistant-authored design §5.5). At transcript 3fcdbf71 2026-10-16T16:32:03 the assistant told the user that "CLAUDE.md now states a model that isn't settled yet"; the user's only replies on it were "does i = 0 not become false" and "irrelevant" (on the specificity tie case). No solver implements it. Proposed edit: mark the clause as not ratified. Open questions (user): should a Fundamental Law name this specific objective, or only point to the design doc? Is the §5.5 order right? Overlaps design D1 (declarations) and D4 (majority wins) above.
- [ ] **Unresolved-inference requirement is only partly met by RC0006 (D3 in the CLAUDE.md audit).** CLAUDE.md:21 names `ValidateNoEscapedTypeVars`/RC0006 as the mechanism. Proposed edit: say RC0006 is a partial mechanism. The gaps are tracked under "`ValidateNoEscapedTypeVars` — source-location granularity" below.
- [ ] **`Type::Value` example contradicts design §5.8.** CLAUDE.md:17 (the `Type::Value` paragraph) gives "`variable_instance_get` with a non-constant name" as a genuinely dynamic producer. `docs/design/type-inference.md` §5.8 (:521-540) and §3 item 3 (:126-130) say `Value` is written only for a reflective read "whose receiver is itself dynamic"; an unbounded-name read on a known or open key set is a dispatch over fields or a map component, "determinate, not `Value`". Open question: which is intended? If §5.8, the CLAUDE.md example needs rewording.
- [ ] **Law 5: the `rt` dead-parameter elimination pass does not exist.** CLAUDE.md:55: "An optional dead parameter elimination pass removes `rt` from functions that never use it." No such pass is registered in `crates/reincarnate-core/src/transforms/mod.rs`; `dce.rs` (~226-342) removes only block parameters. Nothing in TODO.md or docs mentioned it; the sentence came in with `8371e1fa` (2026-04-10). Also: the Flash frontend gives translated functions no `rt` param at all (no `_rt` in `crates/frontends/reincarnate-frontend-flash/src`; partly tracked under "Flash runtime: module-level singletons"). Open question (user): is the pass planned work, or should the sentence be dropped? If planned it needs a design: where `rt` is removed (IR pass vs backend) and how call sites are rewritten.
- [ ] **Crate prefix rule vs `datawin`** (CLAUDE.md:119). Tracked under "`datawin` crate name vs the `reincarnate-` prefix rule" in "Engine-Specific Logic in `reincarnate-core`".
- [ ] **Edits F1 and F2, and exact wording for the three edits above.** The CLAUDE.md audit fixer produced proposed text for edits it called F1, F2, D1 wording, D2 marker and D3 wording. That text was given in its report to the orchestrator and was not in the TODO proposal file, so it is not reproduced here. It needs to be recorded here verbatim (or re-derived) before the user can approve it.

## Flash `add_any`: object-operand ToPrimitive ordering (Law 3 edge) (2026-07-03)

The Flash `add_any` dispatch body (`reincarnate-frontend-flash/src/runtime_bodies.rs`)
branches on `TypeCheck(operand, String)` against the *original* operands. ECMAScript/AVM2
`+` applies ToPrimitive to both operands first and branches on the *primitives'* types.
For all primitive operands (Number, int, uint, String, Boolean, null, undefined) the two
are equivalent and the dispatch is spec-exact. For an **object** operand whose ToPrimitive
yields a String (e.g. `[1] + 1` → `"11"` in ES; Date), the dispatch takes the numeric arm
(`Number(obj)`) instead of concatenating. Expressing the spec ordering in IR requires a
ToPrimitive backend primitive (`to_primitive(Value) -> Value`, runtime valueOf/toString
reflection — a legitimate backend primitive per the invariants); the dispatch would then
be `p = to_primitive(x)` + `TypeCheck(p, String)`. Blocked on deciding to add that
primitive to every backend. Do not approximate at the dispatch level and do not
special-case in core.

## Structurizer silently mis-emits shared forward true-targets (2026-07-03)

Reproducer (since removed): the first Flash `add_any` dispatch body used one shared
`concat_block` as the *true* target of two `br_if`s (entry and check_b). The TS output
dropped the second edge into the `throw new Error("unreachable")` fallback and emitted the
remaining condition as `if (!typeof v1 === "string")` — a JS precedence bug (`(!typeof v1)
=== "string"` is always false), so `add_any(1, 2)` would have thrown at runtime. Two
defects: (1) a multi-predecessor forward true-target is valid CFG but is silently
mis-structurized — should either duplicate, merge correctly, or fail loudly; (2) negated
conditions print without parentheses around binary comparisons. GML's `_any` dispatch
bodies never trip this because they only share the *false*/fallthrough target; the Flash
body now follows the same single-predecessor discipline (duplicated concat arm). Fix the
structurizer/printer so the discipline is unnecessary.

## Flash `add_any`: Int/UInt operand pairs stay runtime dispatch (emit quality) (2026-07-03)

`BuiltinOverloadSelect` requires an exact arg-type match against `specializations` and
cannot insert coercions. AVM2 `add` on two ints produces a Number (no i32 wrapping), so
the correct specialization for `(Int(32), Int(32))` is `add_f64` *with Int→Float coercions
on the args* — not expressible in the pass today. Such call sites keep the inlined runtime
dispatch. Fix is a pass extension (specialization entries that carry coercion types), not
a semantic change.

## Flash `IncrementI`/`DecrementI`/`IncLocalI`/`DecLocalI`: i64 literal into `add_i32` (pre-existing) (2026-07-03)

`translate.rs` emits `one = const_int(1, 64)` (Int(64)) and passes it as the second arg of
`add_i32`/`sub_i32` (params Int(32), suffix derived from the first operand). Pre-existing
arg-type mismatch, discovered while fixing the `add_any` panic; not touched by that fix.
The literal should be `Int(32)`.

## setInstanceField argument-order reversal (Law 3, behavioral) (2026-07-03)

Unmasked by the TS2304 fix: some GML pattern (likely compound assignment) emits
`setInstanceField(value-expr, field, cls)` where the runtime signature is
`(cls, field, value)` -- e.g. Bounty `_init.ts:376`
`_rt.setInstanceField((_rt.getInstanceField(3.0, "cash") as number) + 100.0, "cash", 3.0)`
vs the correctly-ordered call at line 383 and the correctly-ordered inner
getInstanceField on the same line. The backend rewrite preserves IR arg order
uniformly, so the reversal originates in the frontend/lowering for that pattern.
Previously invisible behind TS2304 (`any`-typed callee); now part of the risen
TS2345 bucket. Behavioral wrong-writes at runtime -- high priority.

## `ValidateNoEscapedTypeVars` — source-location granularity (follow-up)

`ValidateNoEscapedTypeVars` (pass `validate-no-escaped-type-vars`) emits `EscapedTypeVar`
diagnostics with `line: 0, col: 0` and the function or type name as the file.  Improving
granularity to a specific `ValueId` or block location requires mapping from `ValueId` back
to a source span — work that is separate from the pass itself and not yet done.

When the IR gains stable value-to-source-span tracking, revisit this pass to emit precise
locations.

Related gaps in the same diagnostic (whether they are tracked here or as a separate entry
is open):
- The message names only the function plus `value_types`/`params`/`return`
  (`validate_no_escaped_type_vars.rs:118-185`); it does not name the `ValueId` or why the
  location is unresolved (which producer is missing or undeclared), which CLAUDE.md requires
  of unresolved-inference diagnostics.
- The pass `break`s after the first hit per function (`validate_no_escaped_type_vars.rs:132`,
  `:150`), so RC0006 counts are per-function, not per-location.
- Emit is not blocked on Error-severity diagnostics, and the TS backend lowers `InferVar` to
  `unknown` (`backend-typescript/src/types.rs:156`), so unresolved inference still reaches the
  output silently. RC1001–RC1005 are filtered out of `check` (`reincarnate-cli/src/main.rs`
  predicate at :621, filter at ~1140).
- **Open questions (user):** should Error-severity pipeline diagnostics refuse emit? What
  location granularity does the CLAUDE.md requirement need (per value, per source location)?
  The CLAUDE.md:21 wording change is under "CLAUDE.md corrections pending user approval".

## Adjacent finding: `ValidateNoEscapedTypeVars` closes a previously-unenforced invariant

The `InferVar` invariant (no `Type::InferVar` after inference) was true-by-construction
but never actively enforced until `ValidateNoEscapedTypeVars` was added.  The pass does
surface `EscapedTypeVar` (RC0006) diagnostics on real game input — see the undertale and
bounty counts in the next entry. Each one is a signal of a **real inference bug** — a value
that the solver failed to resolve.

Do NOT suppress these diagnostics, disable the pass, or widen a type to silence them.
Each fired diagnostic is a defect report: investigate the inference bug that allowed the
`InferVar` to escape, and fix the upstream solve or write-back.

## Two RC0006 sources: freshened builtin signature slots (undertale), broad per-function gap (bounty) (2026-08-29)

Investigated why the asset-name-reference fix (commit `64b60f10`, `Type::Int(32)` for
asset-name constants) had zero effect on the bounty and undertale corpora's RC0006 counts.
Confirmed via disassembly that neither corpus contains the GMS2.3+ `0xFFF5` pushref opcode
at all — both are pre-2.3 bytecode (version < 17), and pre-2.3 compilers bake asset-name
constants into plain integer literals at compile time instead of using a pushref opcode.
`64b60f10` only touches the `0xFFF5` path, so its zero effect on these two corpora is
expected, not a missed case. But it means their RC0006 counts are two separate,
still-unaddressed problems:

1. **undertale (9,667 RC0006s):** filtered `check` output shows the overwhelming majority
   are `InferVar escaped inference in <builtin> sig.params`/`sig.return_ty` for standard
   GML builtin functions — `shader_set_uniform_f`, `struct_get`, `tilemap_set`,
   `variable_instance_get`, `zip_create`, and others. The earlier diagnosis here ("builtin
   signature table gap; fix in the generator") was wrong. The table entries are written
   with `Type::Value` slots (e.g. `struct_get` at `builtins_generated.rs:28624`, `zip_create`
   at `:32626`); the generator emits `Value` deliberately for instance/object-asset refs
   (`tools/gen-gml-builtins/src/main.rs:96-109`). At registration,
   `freshen_unknown_types_in_sig` (gamemaker `lib.rs:149`, `1319-1327`) rewrites every
   `Value` param/return to `module.fresh_var()` — always `InferVar(0)` (`ir/ty.rs:73-76`) —
   and nothing resolves signature types, so the validator reports them. The comment at
   `lib.rs:140-147` ("`Value` in the generated table means the generator didn't have enough
   information") is contradicted by the generator's deliberate `Value` mapping.
   [unverified, suspected] Several named builtins (`struct_get`, `tilemap_set`,
   `zip_create`) are GMS2-era and likely never called by undertale's pre-2.3 bytecode,
   which fits signature-level reports on uncalled builtins — NEEDS-RUN:
   `check --manifest <undertale> --filter-code RC0006 --filter-message "sig." --examples -1`.

   **Open question:** is an unannotated slot in the GML builtin table a contract-level
   `Value` (engine contract per design §3.6) or a solvable placeholder (design §3.3)? If a
   placeholder, each needs a unique id plus a resolve-or-report path for builtins nothing
   calls. Either way, the shared id 0 (see "Core" in the redesign entry above) also ties
   together the args of every call to such a builtin (`constraint_collect.rs:866-870`,
   `948-951`). A fix touches gamemaker `lib.rs` and changes inference/emit.

2. **bounty (779 RC0006s):** filtered `check` output shows `InferVar escaped inference in
   <ClassName>::<method> value_types: type variable was not resolved` across nearly every
   method in the game (`AdvReader::step`, `ButtonBase::create`, `Bounty::draw`, etc.).
   Structurally different from #1 — not tied to specific builtin names, and pervasive
   rather than localized. **Root cause not yet understood; do not guess.** Needs dedicated
   investigation to find the actual common mechanism before any fix is proposed.

Verification method: disassembly (confirmed absence of `0xFFF5` in both corpora) plus
`cargo run -p reincarnate-cli -- check --manifest ... --filter-code RC0006 --examples -1`
against both manifests.

## Instance-reference builtin params/returns now `Value` — narrowing opportunity (2026-06-12)

Fixed a Law-4 leak: GML builtins typed their *instance* parameters/returns
(`Type_ID_Instance`, `Type_Asset_Object` in the manual) as `Type::Int(32)` — the VM
storage format (instance refs stored as numeric ids), not the source-language type. The
generator (`tools/gen-gml-builtins`) now maps these to `Type::Value` (honest "dynamic
instance reference of unknown concrete object type"). This eliminated the
`Equal(self, Int(32))` constraint that bound ownerless scripts' `self` to `number`
(`hurt`, `sayOtherExt`, etc. now narrow `self` to their caller-LCA instance type).

**Follow-up — instance-creating builtin return types.** The generated table types
`instance_create_depth`'s return as `Type::Value` (`builtins_generated.rs:15689`), but in
the IR it is not `Value`: registration freshens it to `InferVar(0)` (see the undertale
entry above). Flowing the object-asset argument's class into the return type already
exists as `GmlInstanceTypeFlow` Step B (`instance_type_flow.rs:138-170`, registered at
gamemaker `lib.rs:552`), covering `instance_create`/`_depth`/`_layer`, `instance_find`,
`instance_nearest`, `instance_furthest`. Problems with it:
- It overwrites `func.value_types` after inference (module doc: "Must be run after
  TypeInference", `instance_type_flow.rs:29`) — a type fixup outside the solver (Law 4).
- It only fires when the result is exactly `Type::Value` (`instance_type_flow.rs:164`).
- It narrows `instance_find`/`instance_nearest`/`instance_furthest` to plain
  `Instance(T)`. [unverified] Per the GML manual these return `noone` when no instance
  exists.

**Open question:** is Step B replaced by an argument-dependent return contract in the new
design (`docs/design/type-inference.md`), and is the `noone` case `Option`?

## Open questions left by the `Type::Value` split (2026-06-12)

The split itself is complete (`7bd1b624` rename, `d26cd95b` J0 → `InferVar`, `347349c0`
consumer classification, `03dcc4d7`/`b369cecc` cleanup). Two of its role decisions are
contradicted by the 2026-10-17 CLAUDE.md wording and need a decision:

- **J1 — conflicts rebound to `Value`.** `unify` (`constraint_collect.rs:430-440`)
  `force_rebind`s both type variables to `Type::Value` on any concrete mismatch; tuples and
  functions of different arity become `Union`, and unifying with a `Union` gives `Value`
  (`constraint_collect.rs:364`). The split folded "lattice top / poison" into `Value` and
  called that "correct for now". CLAUDE.md Law 4 now requires conflicting evidence to be
  resolved "by a stated deterministic rule … never by vote". **Open question:** which
  deterministic rule replaces conflict → `Value`? (The "Union on conflict" item under
  "After inference is solid" names one candidate; the CLAUDE.md rule — contracts win,
  otherwise the source runtime's kind with explicit conversions and check ops — is a
  different one. Neither is decided.)
- **J2 — declared "any" annotations mapped to `Value`.** AS3 `*`/`Object`/`Function`
  (`frontend-flash/src/multiname.rs:260`) and runtime.json `*`/`any`/`dynamic`/`Function`/
  `Object`/`Class`/`classref` (`ir/ty.rs:151`) produce `Type::Value`. The split called these
  "genuinely untyped in the source language". CLAUDE.md (`5b7b56e6`) now says "a
  `*`/`Object` annotation is not itself dynamic: its type is its producers". **Open
  question:** is such an annotation a producer of `Value`, or a slot whose type comes from
  its producers? If the latter, both mappings are wrong and fixing them changes inference
  and emit.

**RC0006 op breakdown — historical (2026-06-12, Dead Estate, not re-measured).** ~67,810
unresolved cells across ~4,878 functions: `Call` 35,541, `GetField` 16,933, `GlobalRef`
7,446, `CallIndirect` 4,478, `GetIndex` 1,616. The `Call` row's named cause, constructor
erasure via `@@NewGMLObject@@`, was since fixed for GMS2.3+ named constructors (`13ba7f4a`;
anonymous `___struct___` constructors still fall back to `new GMLObject()`). Current
per-code counts are in `scripts/corpus-baselines.txt`; re-measuring cells per op needs the
validator to report every hit (see the `ValidateNoEscapedTypeVars` entry above).

---

## `Type::Template` variant — deferred pending parametric-builtins feature

The `Type::Template(u32)` encoding is locked in [ADR 004](docs/adr/004-type-template-encoding.md).
The variant itself is NOT yet added to the `Type` enum — it has no producer until the
parametric-builtins feature is implemented.

**Prerequisite for landing the variant:**

- Add `Type::Template(u32)` to the `Type` enum.
- Add `FunctionSig.type_param_count: u32` (default 0, `#[serde(skip_serializing_if = "is_zero")]`).
- Extend `ValidateNoEscapedTypeVars` with one match arm for `Template` (the pass is arm-ready).
- Implement constraint-collector per-call-site instantiation: allocate `type_param_count` fresh
  `TypeVarId`s, emit `Equal(arg_var, T_i)` / `Equal(result_var, T_i)` constraints.

This entry supersedes/refines the parametric-FunctionSig design notes in the entry below
("Parametric FunctionSig `(T, T) → T` for `_any` builtins") — that entry records the
*motivation and constraint-collector mechanics*; ADR 004 records the locked *encoding decision*.
Do not delete that entry; the two are complementary.

## Risk 2: Parent-level `Value`/`InferVar` fields emit `: unknown` despite `RedundantInheritedFieldPrune`

`RedundantInheritedFieldPrune` prunes child fields that are redundant relative to an ancestor.
It does NOT fix a field that is unresolved on the PARENT itself — those are separate
inference-completeness gaps and emit `: unknown` on the parent class. Observed on Dead
Estate (not re-checked since the `Unknown` → `Value`/`InferVar` split, `7bd1b624`):
`declare height: unknown`, `declare maximumHp: unknown`, etc. on `WorldObject`.

Which diagnostic covers these (the earlier "RC1001/RC1005" attribution was wrong): RC1001/
RC1005 never inspect struct fields — they come only from Step 8 of the solver, which loops
over each function's `value_vars` (`constraint_solve_hm.rs:1673-1720`), and RC1xxx is also
filtered out of `check` output (`reincarnate-cli/src/main.rs:1140-1144`). Field types are
checked only by `ValidateNoEscapedTypeVars`, and only for `InferVar` (RC0006). A field typed
`Type::Value` gets no diagnostic at all; the TS backend prints both `Value` and `InferVar`
as `unknown`. Whether a `Value` field with determinable producers should be loud is open.
Do not widen or suppress; the fix path is inference that resolves these fields.

**Deferred debt — `visible`, `persistent`, `alarm`, `solid` type disagreement:**
`runtime/gamemaker/ts/runtime.json` declares `visible`, `persistent`, `alarm`, `solid` as
`"unknown"` (Law-4 suppressions masking real types).  The handwritten GMLObject class types
`visible`/`persistent` as `number | boolean` and `alarm` as `number[]`, while the IR
(`ensure_gml_object_struct`) types visible/persistent as `Bool` and alarm as
`Float(64)[]`.  Three sources disagree.  Honest type for visible/persistent (Bool vs
number|boolean vs numeric) is a modeling decision; fixing the runtime.json `unknown`s may
surface currently-masked errors.  Needs a deliberate pass with before/after error
measurement, not a blind edit.

---

## `Op::SystemCall` full elimination (HIGH PRIORITY)

`Op::SystemCall` (`ir/inst.rs`) remains in the IR because the Flash and Twine frontends still create it; GML no longer does (IntrinsicKind deleted in `b1a99833`). It must be eliminated from all frontends before the IR is clean.

- **Flash/AS3** (`frontend-flash/src/translate.rs`, 48 `system_call` sites): carries AVM2 runtime operations — systems `Flash.Scope`, `Flash.Class`, `Flash.Object`, `Flash.Iterator`, `Flash.Memory` (domain-memory load/store/sxi), `Flash.XML`, `Flash.Exception`, `Flash.Utils`. These become `Op::Call` to FuncIds registered by the Flash frontend. Virtual dispatch is not a SystemCall: it is `Op::MethodCall` (`fb.call_method`), whose `method: String` problem is tracked under "Incremental Rewrite Plan" Phase 3.
- **Twine:** SugarCube (`sugarcube/translate.rs`, 96 sites; systems `SugarCube.Engine`, `.Output`, `.State`, `.Navigation`, `.Widget`, `.Setup`, `.DOM`, `.Input`, `.Audio`) and Harlowe (`harlowe/translate.rs`, 122 sites; `Harlowe.Engine`, `.H`, `.State`, `.Navigation`, `.Audio`), plus 2 sites in `twine/lib.rs`. Must become ordinary `Op::Call` to typed FuncIds registered by the Twine frontend.

Until `Op::SystemCall` is gone from all frontends, the IR carries engine-specific calling-convention knowledge in core. `Expr::SystemCall` lowering (`ir/linear/emit.rs`, the `Op::SystemCall` arm) is live — it handles every Flash/Twine SystemCall — and contains engine-name branches (`SugarCube.Engine`, `Flash.Object` rewrites); it can be removed only after the op is gone. Already dead now (removal does not change emit): `LoweringConfig::intrinsic_calls` (`pipeline/config.rs:302`, only ever initialised empty at :340/:361, still read at `linear/emit.rs:1469-1474`) and the `intrinsic_calls` parameters of `emit/imports.rs` (:254, :666), plus comments claiming the map is populated (`emit/class.rs:174,712`, `emit/mod.rs:1571`). `build_intrinsic_calls_map` no longer exists (`b1a99833`).

**Blocked on:** Flash and Twine frontend migration.

## Inference Improvement Loop (ACTIVE)

**Workflow:** diagnose with `--dump-inference-failures` → identify next fix → implement → measure → repeat.
[unverified] RC1001 ("No constraints") may now be unreachable: Step 8 reports only values
whose type is `Value` with an unbound arena var (`constraint_solve_hm.rs:1690-1704`), but
every `Value`-typed value is pre-bound (`constraint_collect.rs:612-616`) and unresolved
`InferVar`s stay `InferVar`. NEEDS-RUN: `cargo run -p reincarnate-cli -- emit --manifest
~/reincarnate/gamemaker/deadestate/reincarnate.json --no-emit --dump-inference-failures`
and check whether the RC1001 count is 0.

Historical error counts and win logs that used to live here (March–April 2026, pre-HM
and pre-split) were removed; current per-code counts are in `scripts/corpus-baselines.txt`
and the history is in git.

**BuiltinOverloadSelect is devirtualization, not inference.** It replaces `add_any(a, b)` —
a real runtime dispatch — with the typed variant (e.g. `add_f64`) when static arg types
match an entry of `Function::specializations`. The typed variants exist for performance (no
runtime type check), not correctness. The pass (`transforms/builtin_overload_select.rs`)
stays in core — its logic is engine-agnostic; the data is frontend-supplied
(`register_arithmetic_any_builtins` in the GML frontend, Flash `runtime_bodies.rs`). Pass in
core, data in frontend — no Law 2 violation.

**Builtins are plain functions with FuncIds** (no `builtin.` prefix; `Op::Call { func:
FuncId }`, `330bed70`). Typed arithmetic variants have no IR bodies on purpose: `add_i32`
is `(a + b) | 0` in TS but `a.wrapping_add(b)` in Rust — the backend owns the
target-language emit form.

**Open — comparison negation in core (Law 3 / Law 2).** Core flips comparison kinds when
negating: `negate_expr` (`ir/ast_passes/mod.rs:148-153`, `kind.inverse()`) and
`negate_cond` (`ir/linear/emit.rs:890ff`, e.g. `cmp_lt` → `cmp_ge`). `!(a < b)` and
`a >= b` differ for IEEE floats with NaN (and for any type without a total order), so the
flip can change observable behaviour, and whether a type is totally ordered is
source-language knowledge. (The earlier text here claimed negation never flips and that
`Op::Cmp` was still a direct IR op; `Op::Cmp` became builtin calls in `75badde0`.)
`rewrite_minmax` also inspects `CmpKind` structurally. **Open question:** should core always
emit `Not(cmp)`, or should ordering totality be carried in the IR so core can flip only
where it is valid? Either fix changes emit.

**Open — `bitand_bool_*` encoding in core.** `build_builtin_expr` re-encodes Bool-operand
bitwise ops as `bitand_bool_i32` etc. for TS2447; the code carries `TODO(Law 2):
bitand_bool_i32 re-encoding is TS2447-specific — move to TS backend`
(`ir/linear/emit.rs:852`). It was listed as part of the completed core-AST migration
(`acc44f07`, `fb400e99`) but is still target knowledge in core.

**Open — type fixups outside the solver (Law 4).** Two mechanisms earlier logged as "wins"
are post-solver or emit-time type fixups:
- `mem2reg` `promote_multi_store` alloc refinement (`transforms/mem2reg.rs:398-434`): drops
  `Value`/`InferVar` stores as "abstentions" (dropping evidence), merges mixed
  `Int`/`UInt`/`Float` stores to `Float(64)` in core (a target/number-model assumption,
  Law 2), and writes `Type::Value` when no concrete store exists (an unresolved alloc
  becomes `Value`).
- `number | boolean` override widening (`13374cb5`;
  `backend-typescript/src/emit/class.rs:523-535`): overwrites the field type with
  `"number | boolean"` at emit time for `visible`/`persistent`/`solid`. The honest type of
  those fields is the modelling decision recorded under "Risk 2" (deferred debt) above.

**Open question:** should alloc/phi types come only from the solver, and what replaces each
mechanism? Any change affects inference and emit.

**`DataType::Variable`** is the GML VM's variant (RValue) slot tag (`translate/ops.rs:250`:
"Variable reads → RValue"). It is not type evidence either way; `datatype_to_ir_type` maps
it to `fb.fresh_var()` (`3bfddab9`) and arithmetic on it dispatches via `_any`
(`translate/ops.rs:355`, `9ba8b1e3`). An earlier claim here that "almost all
`Variable`-typed values are numbers" had no cited evidence.
[unverified] The `_any` dispatch bodies match only same-type operand pairs and end in
`ret(None)` ("unreachable in practice", gamemaker `lib.rs` `build_binary_any_dispatch`);
mixed pairs (e.g. `Float(64)` + `Int(64)`) or Bool operands would return nothing rather
than follow GML coercion/error behaviour — not checked against GML runtime semantics.

**Parametric FunctionSig `(T, T) → T` for `_any` builtins.**
`add_any`'s FunctionSig should be `(Type::Template(0), Type::Template(0)) → Type::Template(0)`.
The constraint collector instantiates fresh TypeVarIds per call site for each template index
and emits `Equal(arg_var, T)` / `Equal(result_var, T)`. Requires `Type::Template(u32)` (see
the `Type::Template` entry above, ADR 004); template types must never appear in
`value_types`. Also needed for array element types (`array_get(arr: Array<T>, i: Int) → T`).
The earlier note "Unknown inputs *conflict* with T" predates the split: `Value` is now
absorbing in `unify` (`constraint_collect.rs:362`), so a `Value` argument makes `T` `Value`
rather than conflicting. **Open:** the `Type::Template` entry says this entry is
complementary and must be kept; whether it should instead be merged into that entry is
undecided.

**TS2571 root cause** (as of 2026-04, not re-measured): `getInstanceField` on an unresolved
receiver → unresolved field type. NEEDS-RUN: `cargo run -p reincarnate-cli -- check
--manifest ~/reincarnate/gamemaker/deadestate/reincarnate.json --filter-code TS2571
--examples 30`.

**`getInstanceField`/`getAllField` return `unknown`** (`77b5782d`): `any` was removed from
those two return types only — `runtime/gamemaker/ts/gamemaker/runtime.ts` still has other
type-level `any`. The emitter injects `as number/boolean/string` (scalar) and `as TypeName`
(struct) casts at call sites where inference narrowed the field type via
`ResolveInstanceField` (`emit/mod.rs`, `cast_narrowed_syscall_results_for` /
`cast_struct_syscall_results_for`).

**GML constructor function struct types.** Structs like `Button`, `Menu`, `Section` are GML
2.3+ constructor functions, emitted as `export function Button(...)` plus
`export interface Button extends GMLObject {}` (`backend-typescript/src/emit/mod.rs`, "Structs → interfaces"). Status:
- Call sites: resolved named-constructor sites already lower `@@NewGMLObject@@` to
  `new <Ctor>(…)` (`13ba7f4a`). Because constructors are still interface + function, `new X()`
  lacks a construct signature (+266 TS7009, +108 TS2554 per `13ba7f4a`). Anonymous
  `___struct___` constructors still fall back to `new GMLObject()`.
- Field lookup through the parent chain is done: `HasField` on `Instance(id)` resolves via
  `build_all_fields`, which walks `TypeDecl::Object.parent` (`21ce264e`, `8d0df4ea`).
- All fields are emitted, including `unknown`-typed ones — TS2430 where a child field is
  `unknown` but the parent's is concrete is a correct inference-failure signal.

**Remaining fix:** emit GML constructor functions as classes. [unverified] The premise that
they should extend `GMLObject` (as `GmlConstructorParent` makes them do,
`gml_constructor_parent.rs`) may be wrong: GMLObject carries instance built-ins
(`x`, `sprite_index`, …) that GML constructor structs probably don't have — not checked
against the GML manual.

**Remaining known gaps** (Dead Estate per-code baselines in `scripts/corpus-baselines.txt`):

- **Array element types.** `HasIndex { container, index_ty, elem_ty }` exists (`d4b0dc36`;
  emitted for GetIndex/SetIndex in `constraint_collect.rs`, solved in
  `constraint_solve_hm.rs:342-366`). Remaining gap: when the container is an `InferVar` the
  constraint is only re-deferred and never builds `Array(elem)`; for any non-`Array`
  container type it is dropped. Whether arrays still end up `Array(Value)` needs a run
  (`--dump-function` on a function with an array literal).

### After inference is solid

- [ ] **Phase 8 — Core AST + reconstruction.** Structurizer → Core AST; forward
  substitution; `ForEach` lifting. Gate: emitted code measurably cleaner.
- [ ] **Phase 9 — Runtime as IR.** `RuntimeRegistry` (`4ce837b2`) and arithmetic ops as
  builtin calls (`05897df8`) are done; remaining: GML runtime functions as IR bodies (see
  "Incremental Rewrite Plan" → stdlib items).
- [ ] **Phase 3 — Ban `SystemCall` + `GlobalRef` + `MethodCall` (non-virtual).** No longer
  blocked on a registry; see "`Op::SystemCall` full elimination" and the Incremental Rewrite
  Plan's Phase 3.
- [ ] **Phase 5c — extend `NameTable`.** (5b `NameInterner` is done, `fdc4d1f3`.)
- [ ] **Row variables** (`Type::Row(RowVarId)`) for anonymous struct inference (GML
  `ds_map`, SugarCube state vars). High impact, high effort.
- [ ] **Conflict resolution rule.** `unify` currently `force_rebind`s conflicting vars to
  `Value` (`constraint_collect.rs:430-440`). "Union on conflict" (`Union(t1, t2)`) was the
  candidate recorded here; CLAUDE.md Law 4's rule (contracts win, otherwise the source
  runtime's kind with explicit conversions and check ops) is a different one. Which is
  adopted is undecided — see "Open questions left by the `Type::Value` split" (J1).
- [ ] **Constructor struct inference two-phase ordering** — attempted 2026-03-27,
  reverted (`adc64a1f` + `cf22f722`) after a 4-error regression on Dead Estate (1601→1605).
  That measurement predates Phase 7 (`485325d5` deleted `TypeInference` and
  `CallSiteTypeWiden`), and CSI today declares no `requires`/`invalidates`. **Open
  question:** is the two-phase ordering still wanted in the HM pipeline? If so it needs a
  fresh measurement. (The companion Int/Float "numeric-compatibility" change was a Law 2
  violation — target-language knowledge in core — and stays rejected.)
- [ ] **HasField receiver binding by field name.** The solver already binds an unresolved
  receiver when exactly one leaf type declares the field and no non-leaf type does
  (`constraint_solve_hm.rs:282-303`, multi-field path at `:1407-1413`; guard from
  `f1b87c33`). [unverified] Since `508f6715` CSI scans all events, so non-leaf types may own
  more fields and the guard may block more cases than when it was added. **Open
  questions:** is binding a receiver's type from a field-name match legitimate evidence
  under Law 4, or resolution from partial evidence? Should the multiple-match (union) and
  zero-match (diagnostic) cases proposed earlier be implemented?

## Incremental Rewrite Plan (ACTIVE)

Full design: `docs/rewrite.md` (on `rewrite-v1` branch). Executed incrementally — each phase completes fully before the next begins. No stubs. No deleting working code before its replacement is proven equivalent.

**Quality gate:** `scripts/check-corpora.sh` against the per-code baselines in `scripts/corpus-baselines.txt` (see CLAUDE.md "Cross-corpus gate"); `--dump-function <name>` before/after diffs for emit-shape changes. (An earlier "Dead Estate must stay at 0 TS errors" gate is contradicted by the baselines — Dead Estate TOTAL 19627 — and by Phase 5a's own 21110 gate below.)

### Three dimensions being addressed

1. **Structural ad-hoc → clean IR:** ban `SystemCall`, `GlobalRef`, `Copy`, `CoercingEq`/`CoercingNe`, `BoolAnd`/`BoolOr` as distinct ops; introduce `Terminator` enum; `NameInterner`/`NameTable`; declarative pass manager.
2. **Inference:** multi-phase heuristic stack → single-pass HM unification; `Dynamic` → `Unknown` (since split into `Value`/`InferVar`, `7bd1b624`/`d26cd95b`) with honest diagnostics; `IntToBoolPromotion` ported to first-class `Bool` type.
3. **Emit quality:** Core AST reconstruction pipeline; `ForEach` lifting; forward substitution; runtime as IR (M+N not M×N).

### Phases

- [x] **Phase 1 — Terminator enum.** Extract control flow from `Op` into an explicit `Terminator` per block.
- [x] **Phase 2 — Ban `Copy` + `CoercingEq`/`CoercingNe`.** `Copy` → eliminated by Mem2Reg or substituted inline. `CoercingEq`/`CoercingNe` → `SystemCall` routed through backend rewrite to `JsExpr::LooseEq`/`LooseNe`.
  > **Note:** `CoercingEq`/`CoercingNe` were replaced with `SystemCall("SugarCube.Engine", "loose_eq"/"loose_ne")` → `JsExpr::LooseEq`/`LooseNe` (`rewrites/twine/sugarcube.rs`) as an interim step. The correct long-term replacement is an ordinary `Op::Call` to a registered FuncId. Still open.
- [ ] **Phase 3 — Ban `SystemCall` + `GlobalRef` + `MethodCall` (non-virtual).** Engine API calls → typed `Op::Call(FuncId, ...)`.
  > **No longer blocked on a registry.** `RuntimeRegistry` exists and is FuncId-keyed (`Module::runtime_registry`, `register_runtime`/`lookup_runtime` in `ir/module.rs`; `4ce837b2`). GML `SystemCall`s were already replaced by `Op::Call` (`4f0b416c`, `e2d4645c`; `IntrinsicKind` deleted in `b1a99833`). Remaining: Flash and Twine `SystemCall` sites (see "`Op::SystemCall` full elimination"), `GlobalRef`, and non-virtual `MethodCall` (`Op::SystemCall`/`GlobalRef`/`MethodCall` all still in `ir/inst.rs`). No remaining blocker beyond that frontend migration is recorded in code.
  >
  > **`Op::MethodCall` design constraint (2026-04-05):** `Op::MethodCall { receiver, method: String, args }` is only valid for genuine runtime polymorphism (virtual dispatch). GML has no virtual dispatch — all GML `Op::MethodCall` uses are wrong and must become `Op::Call { func: FuncId, args: [receiver, ...] }` (receiver is just arg 0). Flash/AS3 has real virtual dispatch (`fb.call_method`), so the concept is valid there, but `method: String` still needs to become a proper dispatch key (vtable slot / method FuncId). The dispatch-key design must also cover JVM `invokevirtual` ([java-applets.md](docs/targets/java-applets.md) IR Mapping) and .NET `callvirt` ([silverlight.md](docs/targets/silverlight.md) IR Mapping), which point here (cb2ac994). For runtime calls (`_rt.method(...)`): these are not virtual dispatch — `_rt`'s type is always `GameRuntime`; they are `Op::Call { func: FuncId, args: [rt_param, ...] }` with `_rt` as explicit param 0.
- [x] **Phase 4 — `Dynamic` → `Unknown`.** `Type::Dynamic` removed from the IR. `Unknown` was later split into `Type::Value`/`Type::InferVar` (`7bd1b624`, `d26cd95b`); the TS backend emits `Value` as `unknown` (`a62a60c6`; `backend-typescript/src/types.rs`).
- [ ] **Phase 5 — `NameInterner` + `NameTable`.**
  - [x] **5a — `NameTable` for function names.** `NameTable` stores `PrimaryMap<FuncId, String>` on `Module`. All core transforms and pipeline code read via `module.func_name(id)`. `Function::name` kept for backward compat (frontends, backends still write it); `ModuleBuilder::add_function` populates both. `rebuild_name_table()` for deserialized IR. Gate: Dead Estate 21110 TS errors (unchanged).
  - [x] **5b — `NameInterner`** (`fdc4d1f3`): `ir/name_interner.rs`, used by `emit/sanitize.rs` and the GML frontend's `data.rs`.
  - [ ] **5c — Extend to other name fields.** Migrate struct, class, global, field, enum names into `NameTable`. Remove `Function::name` once all consumers read from `NameTable`.
    - [x] **5c part 2 — Type names in NameTable.** `NameTable` now stores `PrimaryMap<TypeId, Option<String>>` as the authoritative type name source. `Module::intern_type`, `Module::intern_enum`, `Module::intern_type_classref`, and `TypeInterner::intern`/`classref` all populate `name_table.type_names` on every push to `module.types`. `Module::rebuild_type_index()` also rebuilds `name_table.type_names`. `NameTable::type_name(TypeId)` and `type_name_expect(TypeId)` added. `Module::type_name(TypeId)` now reads from NameTable. `TypeInterner::name_of(TypeId)` migrated to read NameTable. `#[serde(default)]` on `name_table.type_names` handles old IR files. `TypeDecl::name`/`name_expect` remain as fallback read path; migrating call sites is deferred (below).
    - [ ] **5c part 1 — Remove `Function::name`.** Blocked by read sites still using `func.name` directly (`constructor_struct_infer.rs` already migrated to `module.func_name(id)`). Remaining blocked sites:
      - `coroutine_lower.rs` — constructs `Function { name: orig_func.name.clone(), .. }`; requires `Function::name` to exist for construction.
      - `linear/tests.rs` (20+ sites) — tests build standalone `Function` via `FunctionBuilder` with no module context; `func.name` is the only way to get the name. Unblocked only when tests use `Module`/`FuncId`.
      - `ir/builder.rs` — `add_function` pushes `func.name.clone()` into `NameTable`; a `debug_assert_eq!` and a test compare against `func.name`. Unblocked when `FunctionBuilder::build()` takes a name parameter instead.
      - `backends/` (~15 sites in `scaffold.rs`, `class.rs`, `emit/scaffold.rs`, `emit_flash_traits.rs`, `sanitize.rs`) — iterate `module.functions.values()` without FuncId; need to switch to `.iter()` or `.keys()`.
      - `frontend-gamemaker/call_site_arity_widen.rs` — iterates `.values()`.
      - `frontend-twine/lib.rs`, `harlowe/translate.rs` — use `func.name` in tests and logic.
      - `reincarnate-cli/main.rs` — debug/dump code.
    - [ ] **5c part 3 — TypeDecl::name field removal.** `TypeDecl::Object.name` and `TypeDecl::Enum.name` still exist; all call sites of `TypeDecl::name()` / `TypeDecl::name_expect()` use them. These can be removed once all call sites are migrated to `module.name_table.type_name(id)` / `module.type_name(id)`. Deferred because most sites lack clean access to `TypeId`. Globals, fields, and enum variants lack typed IDs and cannot migrate until `GlobalId`/`FieldId` are introduced.
- [x] **Phase 6 — Declarative pass manager.** `requires`/`invalidates` declarations replace implicit ordering.
  > **Fixpoint is correct but not efficient.** `--fixpoint` re-runs all passes on all functions until nothing reports `changed`. The correct design is function-level incremental invalidation: each pass declares which functions it dirtied, and subsequent passes only re-run on those functions. Currently fixpoint iterates the full module each round — cheap if convergence is fast (1–2 rounds), but O(N×passes×rounds) in the worst case. Tracked for a future phase.
- [x] **Phase 7 — HM inference** (`485325d5`). Single-pass constraint collection + solve replaces the coupled passes (`type_infer`, `call_site_flow`, `call_site_widen`, `constraint_solve`, `constraint_solve2` deleted); unconditional write-back; alloc/store/load cell constraints; void event handlers + `strip_void_returns`. Gate at the time: 13,496 → 8,102 errors. (Its "`is_concrete(Unknown) = true`; `Type::Var` for inference gaps" is now `is_concrete(Value) = true` / `InferVar`.)
- [ ] **Phase 8 — Core AST + reconstruction pipeline.** Structurizer → Core AST; forward substitution; `ForEach` lifting. Gate: emitted code measurably cleaner.
  > `rewrite_loop_to_while` wired up (`ir/linear/mod.rs`). `promote_while_to_for` already active.
- [ ] **Phase 9 — Runtime as IR.** GML stdlib expressed as IR *functions with bodies*; `RuntimeRegistry` maps stdlib names to `FuncId`s. Frontends emit the runtime the same way they emit game code — same `Function` struct, same pipeline. Backends emit runtime functions like any other function; no per-backend runtime package. Deletes `runtime/gamemaker/runtime.ts` as handwritten source (it becomes generated output). Gate: same output, M+N architecture (not M×N).
  > **Done:** arithmetic slice (`05897df8`: arithmetic/bitwise/bool `Op` variants removed, typed builtins registered); `BuiltinOverloadSelect` over `Function::specializations`; `RuntimeRegistry` (`4ce837b2`); core math leaf builtins (`register_core_builtins` in `ir/module.rs`: sin, cos, tan, asin, acos, atan, sqrt, exp, ln, log2, log10, abs, floor, ceil, round, trunc, sign, atan2, pow, hypot, min, max) with TS dispatch (`lower.rs`, e.g. `"sin_f64"`); math, string, color and many array stdlib bodies in `frontend-gamemaker/src/runtime_bodies.rs`; IR inliner.
  > **Three categories of builtin, by emit strategy:**
  > 1. **Operator builtins** (`add_f64`, `sub_f64`, `bit_and_i32`, …): backend emits as operator syntax at emit time — safe because args are already values, no body expansion needed. `add_f64(a, b)` → `a + b`.
  > 2. **Stdlib functions with IR bodies** (`lengthdir_x`, `hypot` if no native, …): IR body expressed using other builtins. The IR inliner (not the backend) handles them.
  > 3. **Leaf builtins** (`cos_f64`, `sin_f64`, `sqrt_f64`, …): **no IR body**. Backend provides the native implementation via a name-keyed dispatch table (`lower_builtin_opt` in `backend-typescript/src/lower.rs`: `"cos_f64"` → `Math.cos`). These are target-language primitives that cannot be expressed in IR without circularity — target-language knowledge in the backend, which is correct.
  > **`inline_hint`:** `Function::inline_hint: InlineHint` with variants `Always` and `Default` only (`ir/func.rs`), `#[serde(skip)]` — not serialized, rebuilt by the frontend each run. The inliner inlines only `Always` callees with exactly one block (`transforms/inline.rs`); multi-block `Always` bodies are emitted to `_runtime.ts` instead (`collect_runtime_body_fids`). **Not** a backend annotation.
  > **Monomorphic overload selection**: `_any` builtins resolved post-HM by `BuiltinOverloadSelect` via `Function::specializations`. GML-polymorphic stdlib functions (e.g. `int :: Real → Int | String → Int`) get separate monomorphic IR functions (`int_real`, `int_string`, …); unknown-arg fallback emitted only at genuinely unresolved sites.
  > **Stdlib bodies still missing** (no entry in `runtime_bodies.rs` as of this edit): `distance_to_point`, `distance_to_object`, `move_towards_point`, `array_create`, `array_push`, `array_reverse`, `array_concat`, `array_filter`, `array_map`, `irandom`, `irandom_range`, `choose`, `random_set_seed`, `median`. Each body should be checked against GML semantics (`gml-docs <fn>`) and the handwritten TS in `runtime/gamemaker/ts/gamemaker/`. Functions that need platform APIs (draw, file I/O, network) are backend primitives, not IR bodies.
  > **`_rt` migration design (2026-04-05, updated 2026-05-25):** The migration is largely complete. GML-translated user functions have `_rt: GameRuntime` as explicit IR param 0 (pushed unconditionally by `build_signature_with_args`). Stateful runtime stubs have `_rt` prepended to their param lists by the frontend (`STATEFUL_RUNTIME_FUNS` + `sig.params.insert(0, rt_ty)`); `lower_call` promotes it to the JS receiver (`_rt.method(rest_args)`). `rewrite_stateful_calls` and `prepend_rt_arg_to_free_calls` are deleted. Remaining hack: inside generated class methods, `_rt` comes from `this._rt` (a property set on GMLObject by `_instanceCreate` in handwritten `runtime.ts`) via `rt_via_this: true` in `LowerCtx` — this is necessary given TS class method calling conventions and is not blocking IR body work. The actual blockers for IR bodies of stateful functions are: (1) `GameRuntime` as IR struct with typed fields (so IR bodies can access `rt.rng`, `rt.audio`, etc.); (2) platform API design (functions calling browser APIs need a defined platform API to call into from IR).
  > **`int64`/`string` lowered at call site (2026-05-25, `7e9bda9a`):** the GML frontend intercepts `string(x)` → `Cast(x, String, Coerce)` (TS `String(x)`) and `int64(x)` → `fb.coerce(val, Type::Int(32))` (`translate/ops.rs`, TS `(x) | 0`). **The `int64` lowering is wrong (Law 3):** `int64` is GML's 64-bit integer conversion; coercing to `Int(32)` wraps every value ≥ 2^31. The IR target type must be `Type::Int(64)`. **Open (backend):** the TS printer's `Coerce` → `Int(64)` arm prints `Number(x)`, which neither truncates nor holds values beyond 2^53 — whether TS should use `bigint`, `Math.trunc`, or something else is undecided, and GML's truncation/rounding rule for fractional `int64` input is unverified against the manual. The `string` lowering is also wrong (Law 3): the GML manual's conversion rules (`.gml-manual/Manual/contents/assets/snippets/String_conversion_rules.hts`, included by `string.htm`) convert reals with a fractional part with two decimal places, while JS `String(1/3)` gives `"0.3333333333333333"` — see "GML real-to-string conversion".

### Immediate next steps (2026-05-25)

**IR formalization** — The IR currently has informal semantics that work for the TypeScript target but are undefined for others. Required before modeling complex mutable state and before adding non-JS backends:
- [ ] Formally define value vs. reference semantics for `Array`, `Map`, and `Instance` types
- [ ] Define mutation rules: when does `SetIndex`/`SetField` on a value obtained via `GetField` propagate back to the parent struct?
- [ ] Adversarial audit rounds specifically against the IR design once formalized

**XorGen / RNG IR bodies** — `XorGen` and `MathState` are `TypeDecl::Object`s; `GameRuntime._math: MathState`; `xorgen_next`, `random`, `random_range` have IR bodies (`13ff7bf2`). The generator is 8×32-bit state with shift constants 7/24/10/3/7/13/9 (`runtime/gamemaker/ts/gamemaker/math.ts` `next()`, mirrored by the IR body) — Brent's xorgens "xorshift7" (seedrandom.js `xor7`), not XorShift128 (4 words); the "xorshift128"/"XorShift128" labels in `math.ts` and `runtime_bodies.rs` are wrong. [unverified] Whether GameMaker's own runner uses this generator at all (WELL512a is suspected) is unchecked.
- [ ] **These bodies appear never to be emitted** (NEEDS-RUN to confirm). `xorgen_next`, `random`, `random_range` and `point_in_triangle` (`69c7d52a`) are built with raw `make_builder` and left at `InlineHint::Default` (`runtime_bodies.rs`, "InlineHint left as Default" comments); the TS backend emits runtime bodies only for `Always` and otherwise filters runtime FuncIds out; `random`, `random_range`, `point_in_triangle` are still in runtime.json `function_modules`, so the handwritten TS is what runs. **Open question:** should they go through `attach_runtime_body`/`Always` and leave `function_modules`, and how is a body that needs runtime state (`_rt._math`) routed? Check: emit Dead Estate and grep the output's `_runtime.ts` for those names.
- [ ] `irandom`, `irandom_range` — loops are expressible in IR bodies (header block with params + back-edge, e.g. `array_copy`/`array_equals` in `runtime_bodies.rs`, `1cb5a494`), so the earlier "loops not expressible" blocker does not hold. No other blocker is recorded.
- [ ] `random_set_seed` / `xorgen_init` — constructor with initialization loop + 256-call warmup; same: the loop blocker does not hold.
- [ ] `random_get_seed` — XorGen does not store the original seed; would need to add a `seed: i32` field to XorGen and thread it through `xorgen_init`
- [ ] `randomize` — blocked on platform API: needs `currentWallTimeMs()` which is a backend primitive (browser `Date.now()`)
- [ ] `choose` blocked on varargs — handle at call site once varargs design is settled

**`median`** — the only function left in the non-stateful `gamemaker/math` `function_modules` entry. The earlier blocker ("requires sorting") no longer holds: the `array_sort_arr` primitive exists (used by the `array_sort` body) and loops are expressible. Its real blocker is that `median` is variadic (`math.ts` `...nums`), like `choose`. **Open question:** fold at the call site (as `max`/`min` are, `translate/ops.rs`) or wait for the varargs design? [unverified] For an even count `math.ts` averages the two middle values; GML may return one of them — not checked against the manual.

### Out of scope until designed

- **Twine `State.get`/`State.set`:** banned by Phase 3 (`SystemCall` removal) but the replacement for temp vars (`_args`, `$vars`) passed between passages needs explicit design first. Tracked separately below.
- **Platform API design:** `shared/platform/` is the official platform API boundary. Any code in `runtime.ts` calling browser APIs directly (`canvas.getContext`, `requestAnimationFrame`, WebGL2, DOM events, etc.) is a bug — it bypasses the M+N boundary. Platform API design requires careful deliberate work before `runtime.ts` can be deleted.

## Pipeline Architecture Redesign — residual items

The 2026-03 redesign plan that lived here is done and was removed: declared
`requires`/`invalidates` pass manager (`01a98210`), `Type::Dynamic` removed (`5b14d1c6`),
`Type::Struct` removed (`adb11ae8`), the four heuristic inference passes replaced by the
single `ConstraintSolveHM` pass (`485325d5`), arithmetic as builtin calls (Phase 9,
`05897df8`), Load/Store/Alloc constraints (`cae4a95f`), `HasIndex` (`d4b0dc36`). Row
variables and the conflict rule are tracked under "After inference is solid" and J1 above.
What remains open from it:

- [ ] **Ops that produce no constraint.** `ArrayInit`, `TupleInit`, `Yield`,
  `CoroutineCreate`, `CoroutineResume` and `Spread` (`ir/inst.rs:139-155`) fall into the
  catch-all `_ => {}` in `constraint_collect.rs` (~line 1037), so their results get no
  evidence from the op itself. (`CoroutineCreate` is only used as a function reference by
  `constraint_solve_hm.rs:644`.) Whether these results end up unresolved needs a run.
- [ ] **Occurs-check failure binds `Value`.** `bind_var` binds a variable to `Type::Value`
  when the occurs check fires (`constraint_collect.rs:313-315`), e.g. a recursive shape like
  `x = Array(x)`. **Open question:** is a recursive type genuinely dynamic (then `Value` is
  the honest type), or is it an inference failure that must stay `InferVar` and be reported
  (RC0006) per CLAUDE.md's "unresolved inference is loud"? Not decided.
- [ ] **[unverified] `GmlLogicalOpNormalize` and merge-param types.** The pass runs after
  the solver (frontend passes are appended via `add_pure`, `pipeline/transform.rs:145`) and
  `logical_op.rs` rewrites branch args without touching `value_types`. Whether this
  produces a merge-param type mismatch is unverified — needs
  `emit --manifest <gml manifest> --no-emit --dump-ir-after gml-logical-op-normalize --dump-function <fn>`.
  See also the "GmlLogicalOpNormalize false positive" entry.
- [ ] **Unemitted inference-failure codes.** `--dump-inference-failures` and RC1001–RC1005
  still exist (`cli/main.rs:119`, `pipeline/checker.rs:89-93`), but only RC1001 and RC1005
  are emitted (`constraint_solve_hm.rs:1706-1714`); RC1002's path was removed in
  `7d2ea71f` and nothing emits RC1003/RC1004. **Open question:** delete the dead codes, or
  restore emitters for them?

---

## Planned Engines (not yet started)

Full roadmaps in `docs/targets/<engine>.md`. Summary of where each stands:

| Engine | Blocker / next step |
|--------|---------------------|
| [GameMaker 8.x](docs/targets/gamemaker8.md) | Reader for the game data embedded in the executable + a GML **source** parser → IR. Pre-Studio GameMaker stores GML as uncompiled source text, not bytecode (OpenGMK's GM8Decompiler recovers full projects from GM8 executables), so there is no opcode set to adapt and the GMS1 bytecode translator does not apply. No test data present: `~/reincarnate/gamemaker/hotlinemiami/` is empty. [unverified] The Hotline Miami `.wad` build named in `gamemaker8.md` may not be a GameMaker build at all, and Hotline Miami is reported (per Abstraction Games, per the audit; not re-verified) to have been made in Game Maker 7, not GM8. Open questions: test game and frontend split — see "GameMaker 5–8: frontend split and GM8 test game" below. |
| [GameMaker 5/6](docs/targets/gamemaker5.md) | Unpack data from PE exe, parse the GM5/6 format, then a GML **source** parser → IR (GML is stored as source, as in GM8; there is no bytecode) — test game: Seiklus (`~/reincarnate/gamemaker/seiklus/`). Note: `gamemaker5.md` scopes this page as GM5/6/7, not GM5/6; see the frontend-split question below. |
| GameMaker YYC | YYC-compiled games have no CODE chunk — logic is in native binary. Requires native decompiler pipeline (out of scope for now). Affects: Katana Zero, Picayune Dreams |
| [Director/Shockwave](docs/targets/director.md) | Format parsing (RIFX/Lingo bytecode) — ProjectorRays and ScummVM are references |
| [Ren'Py](docs/targets/renpy.md) | `.rpa` extractor → `.rpyc` decompile (unrpyc) → Ren'Py AST → IR |
| [RPG Maker VX Ace](docs/targets/rpgmaker.md) | `Scripts.rvdata2` extractor (Ruby Marshal) → Ruby AST → IR |
| [RPG Maker MV/MZ](docs/targets/rpgmaker.md) | JSON event command compiler → IR; engine/plugin JS route is an open question (below) |
| [Inform (Z-machine/Glulx)](docs/targets/inform.md) | Story file parser → bytecode decoder → IR; well-documented specs |
| [Ink by Inkle](docs/targets/ink.md) | `.json` container reader → IR (knots/stitches → functions, choices → Yield); cross-knot divert representation is open in `ink.md` (0cd3901d); use case and priority open (below) |
| [Visual Basic 6](docs/targets/vb6.md) | PE/VB6 header parser → P-Code decoder → IR |
| [Java Applets](docs/targets/java-applets.md) | JAR/class file parser → JVM bytecode decoder → IR; JVM spec is thorough |
| [Silverlight](docs/targets/silverlight.md) | XAP extractor → PE/CLI parser → IL decoder → IR + XAML parser |
| [HyperCard](docs/targets/hypercard.md) | Stack binary parser → HyperTalk text parser → IR (scripts are source, not bytecode) |
| [WolfRPG](docs/targets/wolfrpg.md) | `.wolf` decryption → event command compiler; `wolfrpg-map-parser` Rust crate exists |
| [SRPG Studio](docs/targets/srpg-studio.md) | `data.dts` decryption → game data + script extraction → IR; engine JS route (JS frontend vs reimplemented runtime) is an open question (below) |
| [RAGS](docs/targets/rags.md) | NRBF/SDF decryption → game data → frontend lowering to IR (not a data extractor that bypasses the IR; aggregate-data representation is open, see "Static aggregate data in IR" below); `rags2html` is the reference impl |
| [QSP](docs/targets/qsp.md) | `.qsp` decoder → QSP-lang parser → IR; open-source `libqsp` is reference |
| [PuzzleScript](docs/targets/puzzlescript.md) | Source parser → rule compiler → IR. [unverified] `puzzlescript.md` says rule semantics are formally specified; no specification is cited (marked unverified in the doc, 95f58ce6). Use case and priority open (below) |
| [TyranoBuilder](docs/targets/tyranobuilder.md) | Planned, no implementation — see doc |
| [KiriKiri / KiriKiriZ](docs/targets/kirikiri.md) | Planned, no implementation — see doc |
| [NScripter](docs/targets/nscripter.md) | Planned, no implementation — see doc |
| [Suika2](docs/targets/suika2.md) | Planned, no implementation — see doc |
| [Artemis](docs/targets/artemis.md) | Planned, no implementation — see doc |
| [Narrat](docs/targets/narrat.md) | Planned, no implementation — see doc |
| [Construct 2/3](docs/targets/construct.md) | Planned, no implementation — see doc |

### Planned-engine lifting strategies: open design questions (2026-10-17)

Found while auditing `docs/targets/` for strategies that only make sense if TypeScript is the only backend (IR bypass, bundling/patching/shimming the original engine, web-specific assumptions). The strategies were rewritten to frontend → IR → any backend; the points below need a design decision that the repo does not settle. Nothing here is decided; each is recorded in the relevant doc.

- [ ] **JavaScript as a source language** ([rpgmaker.md](docs/targets/rpgmaker.md) MV/MZ, [srpg-studio.md](docs/targets/srpg-studio.md), Snowman in [index.md](docs/targets/index.md)). Route A: a JS frontend lowers engine JS and plugin/game JS to IR (one frontend, untyped dynamic input). Route B: reimplement the engine's behavior as IR runtime bodies plus backend primitives and lower only events/plugins (engine surface recovered by hand from obfuscated source). Plugin handling depends on the answer (MV/MZ plugins commonly wrap engine methods; unverified here). TyranoScript `exp=` already needs a JS expression lifter, which is a partial instance of route A. Also relevant: the RPG Maker VX Ace "default scripts replaced with reimplementations" item is the Ruby counterpart. The SugarCube frontend already lowers `<<run>>` and expressions with oxc (`lower_raw_statement_str`, `lower_oxc_expr`), while carrying Story JavaScript and `<<script>>` through as runtime eval (see "User script eval failure" under Twine); whether that oxc lowering is route A in practice is open. Construct 3 also needs this: C3 has script actions in event sheets and JS/TS script files (`.c3p` is a ZIP of a folder project with `project.c3proj`, per construct.net "Construct's project format", via search excerpt; [construct.md](docs/targets/construct.md) "OPEN: JavaScript/TypeScript as a source language"). TypeScript input is a variant not covered by either route yet.
- [ ] **Static aggregate data in IR** ([rags.md](docs/targets/rags.md); also Inform object tree, RPG Maker/WolfRPG databases, SRPG Studio game data ([srpg-studio.md](docs/targets/srpg-studio.md) Lifting Strategy step 3)). `ir::Constant` and `Global.init` are scalar-only. Options not yet weighed: frontend-emitted init functions building objects with IR ops, versus an aggregate constant in core.
- [ ] **Python as a source language** ([renpy.md](docs/targets/renpy.md)). `$` / `python:` blocks and custom `renpy.Displayable` subclasses need Python lowered to IR; embedding Pyodide or any interpreter is excluded. Scope of a Python frontend is undecided.
- [ ] **Threading model for JVM sources** ([java-applets.md](docs/targets/java-applets.md)). Mapping `Thread`/`synchronized` onto the IR coroutine model vs a per-backend parallelism capability is not designed.
- [ ] **Parametric (generic) types in IR** ([silverlight.md](docs/targets/silverlight.md) "Generics"; [java-applets.md](docs/targets/java-applets.md):21 and the `Signature` attribute item). IR `Type` has no type parameters (`crates/reincarnate-core/src/ir/ty.rs`). .NET generics are reified at runtime. JVM generics are erased at runtime, but Java `Signature` attributes still carry static generic types (e.g. `List<String>` element type) that inference would otherwise have to recover, so the gap affects the Java frontend too (audit reasoning; not checked against any design). How the IR carries generics, and how backends that erase them present them, is not designed; a `Type::Value` fallback for generic type parameters is excluded by Law 4.
- [ ] **Capabilities with no portable platform-interface equivalent**: `Shell`, `Printer` ([vb6.md](docs/targets/vb6.md)), `HtmlPage` JS interop ([silverlight.md](docs/targets/silverlight.md)), NW.js window/OS facilities ([srpg-studio.md](docs/targets/srpg-studio.md)). Each needs an explicit per-backend decision (implement, stub with a loud diagnostic, or reject); not decided. Also: VB6 ADO/DAO database access ([vb6.md](docs/targets/vb6.md) Known Challenges "Database access"; "the mapping is not designed") — how it maps onto platform persistence/network, or whether it needs its own decision.
- [ ] **Native-code extensions: HyperCard XCMDs/XFCNs, Director Xtras** ([hypercard.md](docs/targets/hypercard.md) Known Challenges; [director.md](docs/targets/director.md) "Xtra plugins"). XCMDs are compiled 68k/PPC code and Xtras are native plugins, so neither can be lifted. The docs had treated shimming as settled, which conflicts with [index.md](docs/targets/index.md):68 (no shims or passthrough). Open questions: does the "Capabilities with no portable platform-interface equivalent" item grow to cover native extensions, with the same per-extension implement / stub-with-loud-diagnostic / reject choice? Could a well-known Xtra's surface (INetURL, FileIO) be implemented as engine-runtime functions?
- [ ] **Where mutable IR globals live (Law 5).** Tracked under "TS backend emits mutable IR globals as module-level `let`" in "Runtime Architecture — High Priority". Raised by [inform.md](docs/targets/inform.md) "IR Mapping" and [director.md](docs/targets/director.md):66, which had presented "module-level state" as the target mapping.
- [ ] **Ren'Py rollback representation** ([renpy.md](docs/targets/renpy.md) Lifting Strategy, IR Mapping "Rollback → open", Replacement Runtime, Python Integration; marked open in cb2ac994). The doc had said rollback is generator-based and maps to the IR coroutine model. Ren'Py's docs ("Saving, Loading, and Rollback") describe checkpoints at statement starts that revert store variables and revertable objects; an IR coroutine suspends and resumes but cannot rewind state. Open question: how checkpoint/restore of store state and revertable objects is represented (IR ops, runtime bodies, other). The doc's Save/load item ("serialize current yield point") depends on it.
- [ ] **Jump-to-label call-stack semantics** ([artemis.md](docs/targets/artemis.md) step 5, [narrat.md](docs/targets/narrat.md) step 2, [nscripter.md](docs/targets/nscripter.md) step 5 and What Needs Building, [suika2.md](docs/targets/suika2.md) step 4, [tyranobuilder.md](docs/targets/tyranobuilder.md) step 2; commit d35ea053; [renpy.md](docs/targets/renpy.md) `jump label` likewise). These had mapped `[jump]`/`goto`/`@goto` to `Op::Br`, which does not exist; `Terminator::Br` only targets a block in the same function, and these pages make each label its own function. The docs now say "tail transfer (`Op::Call` + `Terminator::Return`)" with the stack semantics marked open. Open question: with label-as-function lowering, a jump loop (e.g. `goto *start`) grows the native call stack on backends without guaranteed tail calls, and a jump must not let a later `return` return to the jumper. Should labels within one script file become blocks of one function, with only cross-file jumps crossing functions, or another representation? For Ren'Py, whether this matches jump-vs-call return-stack semantics in every case is also unchecked.
- [ ] **Construct instance picking and trigger dispatch** ([construct.md](docs/targets/construct.md) Runtime "OPEN (instance picking and triggers)" and the Lifting Strategy paragraph after step 7; 9b5f2b54). The page had said events are plain `if (cond) { action; }` chains mapping "directly to IR control flow with no ambiguity". Construct manual ("How events work", "Sub-events", via search excerpts; direct fetch returned 403): conditions pick (filter) instances and actions run only on picked instances; sub-events continue from the parent's picked set and sibling sub-events each start from that set; triggers fire when their event happens and are never checked on the per-tick pass, and a trigger in a sub-event also requires its parent conditions to hold. Open question: how does the IR represent a picked-instance set flowing through conditions, actions and sub-events, and how are triggers registered and dispatched?
- [ ] **KiriKiri: lift KAG system TJS2 or reimplement tags?** ([kirikiri.md](docs/targets/kirikiri.md) "Expression language: TJS2" "OPEN (TJS2 system scripts vs tag reimplementation)", Lifting Strategy step 8, What Needs Building `.tjs` lifter). The page had said `.tjs` files are "typically not needed", called TyranoScript's `eval()` a "shortcut", and omitted `[iscript]`, `[eval]`, `[emb]`. KAG3 `MainWindow.tjs` `getHandlers()` defines tag handlers as TJS2 functions; `onConductorScript` runs `[iscript]` via `Scripts.exec` and the `eval` handler runs `Scripts.eval(elm.exp)` (audit's scratchpad copy, ~2593–2605, 5787–5792); the KAG3 tag reference lists iscript/endscript, eval, emb. Open question: lift the KAG system TJS2 (tag handlers included) to IR, or reimplement tags as IR runtime bodies and lift only game-specific TJS2? [unverified] games may modify the system scripts, which bears on the choice. TJS2 as a source language is not otherwise listed here.
- [ ] **Lua as a source language** ([artemis.md](docs/targets/artemis.md) "OPEN: Lua as a source language", What Needs Building, Known Unknowns; [nscripter.md](docs/targets/nscripter.md) Expression Language). Artemis embeds Lua as a full programming language (official page ies-net.com/?page_id=24). ONScripter has `luasub`/`luacall` built with `USE_LUA` (SPC.cpp:711–731, ONScripter.cpp:914–916, audit's scratchpad copies). [unverified] whether commercial NScripter games use Lua. Open question: a Lua frontend lowering embedded Lua to IR, or something else (bundling an interpreter is excluded by the Goal)?
- [ ] **TyranoScript `mp.*` (macro parameters)** ([tyranobuilder.md](docs/targets/tyranobuilder.md):25 vs Lifting Strategy step 6, which maps only `f.*`/`sf.*`/`tf.*` to globals). kag.js `evalScript`/`embScript` bind `mp = this.stat.mp`; kag.js:67/213 say macro-passed variables go in `stat.mp`. `mp` is per-macro-call state. Open question: are macro parameters IR function parameters (macros as functions), or something else? The doc claims no mapping.
- [ ] **QSP embedded HTML in location text** ([qsp.md](docs/targets/qsp.md) "Format" and "Replacement Runtime" text output buffer line). The doc assumed an HTML-formatted output buffer, a web-only rendering. How HTML inside QSP strings is represented in IR and rendered on backends with no HTML surface is undesigned. Candidates, unweighed and illustrative only: a structured markup model in IR, or an opaque string with a per-backend renderer. Open question: should this join "Twine multi-backend rendering strategy" (under Future) as one cross-engine question?
- [ ] **Use case and priority for ink and PuzzleScript** ([ink.md](docs/targets/ink.md):3, [puzzlescript.md](docs/targets/puzzlescript.md):3, now marked open; also puzzlescript.md "Note: engine-as-is option" and ink.md "Note: Existing Interpreters", which keep the bundling comparison). Both pages justified value or priority by an existing web runtime; that only has force for a web target, and bundling interpreters is excluded by the Goal. Open question: what is each engine's use case and priority? Does PuzzleScript stay "low priority", and on what basis?
- [ ] **Coverage lists omit planned engines that have pages.** Artemis, Construct, KiriKiri, NScripter, Suika2, TyranoBuilder, GameMaker 5 and GameMaker 8 have pages but are absent from the `docs/targets/index.md` Implementation Status table and from the `docs/.vitepress/config.ts` sidebar (Narrat appears once in index.md, not in the sidebar). The Planned Engines table above does list them. Open question: list them as Planned, or as a lower tier?
- [ ] **GameMaker 5–8: frontend split and GM8 test game** ([gamemaker5.md](docs/targets/gamemaker5.md), [gamemaker8.md](docs/targets/gamemaker8.md) open-question callouts; 956de3c9). The docs plan two crates on a "GM5/6/7" vs "GM8" split. gm_reader treats GM 6.0–8.1 as one family and detects only 5.3/5.3A; OpenGMK reads 8.0/8.1 only. Which GameMaker version built Seiklus is not determined. Open questions: one frontend for the pre-Studio family, or several, and where does GM5 go? (The GML source parser would be shared either way.) Keep Hotline Miami as the GM8 test game (if so, which build: Windows exe or Linux `HotlineMiami_GL.wad`, whose contents are unknown), or choose another GM8.x game?
- [ ] **Docs outside `docs/targets/` still describe per-engine, per-target-language runtimes**: `docs/architecture.md` ("Three-layer runtime architecture", "Runtime ownership") and the README "Runtimes" section assume `runtime/<engine>/ts|rs` API-shim layers. These conflict with the `attach_runtime_body` convention but are sequenced behind the M+N item in the cross-engine generalization debts (later in this file), so `docs/targets/index.md` ("Engine runtimes") only states the intended shape and points here. `docs/introduction.md` "Tier 1: Native Patching" is now marked open (6e9ec0e2): it contradicts the same doc ("not native binaries"; "the original engine is never kept, hooked or patched"), no code implements it, and it dates from the initial scaffold (7d659253). Open question: is native patching in scope at all? If not, remove Tier 1 and make full recompilation the whole approach. The README "Runtimes" section is unchanged.

---

## Platform Interface Redesign

**Design phase complete** (2026-03-04 through 2026-03-04 follow-up). Canonical interface for all concerns is now in `architecture.md`: Timing, Input, Persistence, Images, Graphics 2D, Graphics 3D, Audio, Window, Clipboard, Network. Three audit rounds (consistency, gaps, devil's advocate × 2) applied.

**Implementation incomplete** (marked complete 2026-03-04, audit 2026-03-15 found extensive bypasses).

GML runtime (`runtime.ts`, `draw.ts`) still bypasses platform abstractions:
- [ ] **document.createElement** (3 remaining) — `_captureCanvas` (WebGL readback), `<video>` (draw_enable_drawtoblendstate), temp canvas (sprite_save) — part of the Canvas2D refactor
- [ ] **Canvas2D** (57 sites) — `this._gfx.ctx` raw `CanvasRenderingContext2D` access instead of platform `GraphicsState` handle-based API
- [ ] **fetch/Image** — `loadImage()` module-level function uses bare `new Image()` instead of `platform/images.ts` `loadImageUrl`

Done and removed: localStorage routed through `platform/persistence.ts` (`7fd6db33`); timing,
gamepad, system and window APIs routed through `shared/platform/` (session 29).

Flash runtime: platform threading via `FlashShims` was completed correctly.
[unverified] That claim may not hold: the audit saw direct browser API use in Flash runtime files —
`runtime/flash/ts/timing.ts` ~10-23 (`performance.now()`), `renderer.ts` ~77 (`new Image()`),
`flash/platform/persistence.ts` ~10-17 (localStorage). Open question: are these files themselves
the Flash platform layer (then the claim holds), or bypasses like the GML ones (then it is wrong)?
Not determined.

---

## docs/architecture.md open questions (2026-10-17)

Each heading below is the target of an "Open question — see TODO: …" pointer in
`docs/architecture.md` (commits 9adf6105, 254faa1e; backend/engine framing edits landed inside
d5f9560d). Nothing here is decided.

### Backend priority and per-backend platform stacks

- [ ] `docs/architecture.md` "Codegen Backends" and "Multi-Platform Strategy". The doc called a Rust
  backend "primary"; no Rust backend crate has ever existed (`git log --all --
  'crates/backends/reincarnate-backend-rust*'` is empty; the text dates from initial commit
  49d26c24). The Multi-Platform table covers only a Rust wgpu/cpal/winit stack and TS; Love2D,
  Godot and Android are absent, and it says "Mobile = wgpu+winit". Open questions: is any backend
  "primary"? For each planned backend (Love2D/Lua, Bevy/Rust, Godot, Android/Kotlin-Java), which
  platform stack belongs in the table (e.g. does Android mean the Kotlin backend or Rust-on-Android)?
  No user statement found.

### UI concerns: platform interface or engine shim

- [ ] `docs/architecture.md` "Relationship to current system traits". The old doc text said "Ui is
  removed — dialogue boxes and menus are engine-level". c687b3dc instead split Ui into
  Dialog/SaveUi/SettingsUi traits and added Layout (`crates/reincarnate-core/src/system/` — see the
  orphaned-`system/` entry under the 2026-03-11 audit); the Twine runtime has
  `runtime/twine/ts/platform/{dialog,save-ui,settings-ui,layout}.ts`. Open question: are UI
  concerns part of the platform interface (as the code has it) or per-engine shim concerns (as the
  doc had it)?

### Platform capability tables vs implemented signatures

- [ ] `docs/architecture.md` "Platform capabilities" and per-concern tables vs
  `runtime/{flash,gamemaker}/ts/shared/platform/*.ts`. Divergences: every implemented function
  takes a per-concern state first param (`GraphicsState` etc., Law 5);
  `createLinearGradient`/`createRadialGradient`/`measureText` take `canvas` (graphics.ts:295,305,522);
  `drawImage`/`canvasToImage` use `ImageBitmap` (graphics.ts:353,494), contrary to the doc's "no
  language-specific types" rule; persistence names are `initPersistence`/`storePersistence`/…
  (persistence.ts:58,95,128,152,165); `requestPointerLock(canvas: HTMLCanvasElement)` (input.ts:174);
  `has_capability`, the Graphics 3D API and `fetch_url` are unimplemented (only ad-hoc `initWebGL`
  and Flash `fetchResource`). Overlaps "Platform interface substrate" (item 5 of the 2026-06-12
  adversarial audit), which records the DOM-type leakage and the codify-the-contract fix order.
  Open questions: is the doc the contract (code must change) or a description (doc must change)?
  Does the cross-language contract include an explicit per-concern state/instance parameter?

### request_frame: recurring or one-shot

- [ ] `docs/architecture.md` "Timing" vs `runtime/{flash,gamemaker}/ts/shared/platform/timing.ts:46-48`:
  `requestFrame` is a one-shot `requestAnimationFrame` whose docstring claims recurring; the sole
  consumer, `runtime/gamemaker/ts/gamemaker/runtime.ts:4288`, re-registers every frame. A
  `cancelFrame` with one handle cannot cancel an rAF chain if it were made recurring. Open question:
  recurring (fix the implementation and the GML consumer) or one-shot (fix the doc and docstring)?
  Also: `timing.ts:47` `as unknown as FrameHandle` is a type escape (suspected; not changed).

### Coroutine lowering: core pass vs per-backend choice

- [ ] `docs/architecture.md` "Coroutines as First-Class". `coroutine-lowering` is a core pass, on by
  default (`pipeline/config.rs:129`), never disabled by the CLI; the old doc said backends choose
  (Rust async / TS generators). No frontend currently emits coroutine ops. Open question: keep a
  single core lowering for every backend, or make it selectable per backend?

### rewrite_minmax: JS names in core and NaN/±0 semantics

- [ ] `crates/reincarnate-core/src/ir/ast_passes/control_flow.rs:241-293` (tests ~1103-1162), enabled
  by `LoweringConfig::optimized()` (`pipeline/config.rs`, `minmax: true`). Core emits
  `"Math.max"`/`"Math.min"` (Law 2: target-language names in core). The rewrite changes results
  (Law 3): `(a >= b) ? a : b` with a=NaN gives b where `Math.max(NaN, b)` gives NaN; a=-0, b=+0
  gives -0 vs +0. Changes emit. Options recorded, not weighed: (a) rewrite to core min/max
  builtins with explicit NaN/±0 semantics that each backend emits, (b) restrict to integer-typed
  operands, (c) drop the pass. Related: "comparison negation in core" under "Inference
  Improvement Loop" (the pass also inspects `CmpKind` structurally).

### Frontend passes that rewrite types after the solver

- [ ] The CLI appends `frontend_passes` via `add_pure` after the whole standard pipeline
  (`crates/reincarnate-cli/src/main.rs:611-613`, also :800, :2326), i.e. after
  `validate-no-escaped-type-vars`. GameMaker's list is at HEAD gamemaker `lib.rs:546-558`. Passes
  that write types after the solver include `instance_type_flow.rs:160-162` (`Value` → `Instance`)
  and core `transforms/int_to_bool.rs:154,167` (sets `Bool`), plus others in those files. Law 4
  forbids type fixups after/outside the solver, and RC0006 validation runs before these passes, so
  it cannot see their output. Generalises the `GmlInstanceTypeFlow` Step B entry ("Instance-reference
  builtin params/returns now `Value`"), the `GmlLogicalOpNormalize` entries, and "Frontend-controlled
  pass ordering" (Future). Open question: move these type-changing passes into the solver as
  evidence/contracts, or keep them as frontend passes — and then where do the validators run?

## Save System — Generalize `HistoryStrategy` from List to Tree

Surfaced 2026-05-23 while mining `runtime/twine/ts/platform/{save,history}.ts` as prior art for a chub-stage-factory state-persistence redesign. Reincarnate's `HistoryStrategy` (`snapshotHistory()` / `diffHistory()`) is a linear push/pop stack — `Moment[]` with `pushMoment`/`popMoment`/`peekMoment`. That shape is a tree pruned to one path, not a distinct primitive. The linear restriction is hardcoded; making it a tree would not remove any existing functionality and would unlock branch-aware histories (alternate timelines, swipe-style undo, save-point exploration) at no abstraction cost.

**Proposed shape:**

```ts
type Moment<M> = { id, parentId?, payload: M | Diff<M> }
type History<M> = { moments: Map<Id, Moment<M>>, cursor: Id }
  commit(m)             // new child of cursor; advance
  navigate(id)          // jump cursor anywhere (tree nav)
  state(): M            // peek @ cursor (snapshot) or fold-from-root (diff)
  children/parent/siblings/root
```

The current `snapshotHistory` / `diffHistory` distinction becomes orthogonal payload encoding on `Moment`. The current linear behavior becomes a combinator: `forbidBranching(history)` rejects `commit` at a non-leaf (this is exactly the current `pushMoment` semantics — no behavior change for engines that don't opt in). Other combinators fall out: `bounded(h, n)` (evict old leaves — replaces the implicit collapse in `diffHistory`), `persisted(h, backend)` (survive across sessions).

**Why it matters for reincarnate specifically:** the lifted Twine engines (SugarCube, Harlowe) both have user-facing back/forward operations that are naturally a tree the moment a player goes back and makes a different choice. Today the engine silently discards the forward branch on the new commit; with tree history, it's preserved and navigable — closer to the "undo + redo + branch explore" model some modern IF engines (e.g. SugarCube's history dialog) gesture at but don't fully implement. This is also the right substrate if `history: "diff" | "snapshot"` in `PersistenceConfig` ever grows a `"tree"` third option.

**Out of scope here:** the multi-shard, chub-three-layer-backend, React-slot-UI adaptations live in chub-stage-factory; reincarnate's runtime stays linear by default (`forbidBranching` is the default wrapper). This TODO is just "don't bake the linear assumption into the data structure."

**Touch points:** `runtime/twine/ts/platform/history.ts`, `runtime/twine/ts/platform/save.ts` (commit/load wiring), `runtime/twine/ts/{sugarcube,harlowe}/state.ts` (engine adapters shouldn't need to change if `forbidBranching` is the default).

**Config drift to fix while we're here:** `PersistenceConfig.slot_count` in `crates/reincarnate-core/src/project/manifest.rs:77-122` is ignored by the TS `SaveManager` (hardcoded `static readonly SLOT_COUNT = 8` in `platform/save.ts`). Either wire it through the scaffold substitution, or remove the manifest field.

---

## Engine-Specific Logic in `reincarnate-core` (found 2026-03-09 audit)

CLAUDE.md rule: "Frontend/backend specific logic never belongs in `reincarnate-core`."
Resolved items removed: `SystemCallTypeRule` (`4e88003`; read by `constraint_collect.rs`),
`LoweringConfig::{scope_lookup_systems, wrap_class_refs_as_any, foreach_iterator_system,
output_node_system}` (`pipeline/config.rs`; note: config-gating moved the engine *choice* out of
core but not the knowledge — core still matches the AVM2 method name `hasNext2` and emits JS
`Object.values`/`Object.keys` (`ir/ast_passes/control_flow.rs:571,615-616`, open under "ForOf `Value`
binding" in "Remaining `as any`"), and `wrap_class_refs_as_any` is an engine-gated `as any` cast
(open under "`NullableCoerce + ClassRef` → `as any`"); `docs/architecture-audit-2026-03-12.md` §5/§8
verdicts on these are annotated as wrong in 7bba36a1), `CastKind::NullableCoerce`, `CoercingEq`/`CoercingNe`
(removed entirely in `8ec0b2c9`), Flash activation slots → `Alloc`/`Load`/`Store`
(`eliminate_dead_activations`, TS backend), Flash trait emission split out of the generic
emitter (`emit_flash_traits.rs`; `EngineKind::Flash` branches remain in the TS backend's
`emit/{class,imports,mod}.rs`, which is backend code, not core).

- [ ] **Flash Dictionary / `Flash.Object` handling in the core linearizer (Law 2).** A
  2026-03-11 entry recorded this as removed ("dead code … unreachable — Dictionary maps to
  `Type::Map`"). It was removed in `a4b7c31c` and re-added the same day by `73c10a1f` (the
  `linear.rs` → `linear/` split); the "unreachable" reasoning was also wrong, since
  `ce59764e` had added the `Type::Map` arm the day before. Current code,
  `crates/reincarnate-core/src/ir/linear/emit.rs`: `is_dictionary` (453) matches the type name
  `"Dictionary"` or any `Type::Map` (the comment at 461 justifies treating every Map-typed value as
  a dictionary by TS7052, a TypeScript diagnostic); `GetIndex` → `.get()` (563); `SystemCall` with
  `system == "Flash.Object"` → `dict.delete(key)` / `dict.has(key)` (715); `SetIndex` →
  `.set()` (1620). That is a Flash system name, a Flash class name, and JS `Map` method names
  in core. `docs/architecture-audit-2026-03-12.md` lists it as remaining Law 2 violation #2.
  `rewrites/flash/expr.rs` already handles `hasProperty`/`deleteProperty` generically (`:668-677`). **Open question:** does Map get/set/has/delete become a
  backend concern (typed Map access that each backend lowers), a Flash frontend IR normalization,
  a target-neutral core concept (e.g. map get/set/has/delete builtins each backend emits), or
  move into the Flash rewrites — and what replaces the TS7052-motivated "any Map-typed value is a
  dictionary" rule? Either changes emit.

- [ ] **`datawin` crate name vs the `reincarnate-` prefix rule.** A 2026-03-11 entry said the
  crate was "already named `reincarnate-datawin`". It is not:
  `crates/formats/datawin/Cargo.toml:2` has `name = "datawin"`. `02c1416a` added the prefix and
  `73c10a1f` removed it again on purpose (its TODO diff says "renamed from
  `reincarnate-datawin` to `datawin`"), with no recorded reason. CLAUDE.md:119 says "All crates
  use the `reincarnate-` prefix"; 7 of the workspace's 8 crates follow it. **Open question
  (user):** rename back (e.g. `reincarnate-datawin`), or state `datawin` as an intended exception
  in CLAUDE.md (e.g. a general-purpose format crate published on its own)?

- [ ] **IR lacks aggregate constants — root cause of all "data file" pipeline bypasses.**

  The IR `Constant` enum only has scalar values: `Null`, `Bool`, `Int`, `UInt`, `Float`,
  `String` (`ir/value.rs:11-18`). There is no array or map constant. Because frontends can't
  express structured compile-time data as IR, they fall back to writing raw TypeScript source
  blobs into `AssetCatalog` and bypassing the entire backend (GML: `generate_data_files` /
  `generate_objects`, `frontend-gamemaker/src/data.rs:27,454`, which write `data/objects.ts`
  etc.; `generate_objects` quotes keys like `"3platgen": 515` for names that aren't valid TS
  identifiers).

  **Open question — representation not decided.** The same question is recorded under
  "Planned-engine lifting strategies: open design questions" ("Static aggregate data in
  IR"). Candidates recorded so far, not weighed:
  1. Aggregate constants in core: `Constant::Array(Vec<Constant>)`,
     `Constant::Map(Vec<(String, Constant)>)` plus a typed constant-map type; frontends emit
     compile-time tables as module constants; each backend emits its native literal form
     (e.g. TS object literal `as const`, Rust `static` slice).
  2. Frontend-emitted init functions that build the objects with ordinary IR ops.

  Either way the goal is the same: `AssetCatalog` returns to binary-only (textures, audio),
  and `module.object_names` / `module.sprite_names` / `generate_data_files` and the TS blob
  files (`data/objects.ts`, `data/asset_ids.d.ts`, `data/textures.ts`, …) go away.

- [ ] **[unverified] TypeScript-diagnostic reasoning inside `ir/linear/` (Law 2).** An audit
  subagent counted ~37 lines in `crates/reincarnate-core/src/ir/linear/` mentioning TS/TypeScript
  diagnostics, plus `is_js_ident` (`ir/linear/mod.rs` ~286). Confirmed instances are tracked
  separately: `ir/linear/emit.rs:305-309` (TS2739/TS2322, "Out-of-SSA coalescing" below), `:461`
  (TS7052, Flash Dictionary entry above), `:690-702` (TS2571, SugarCube `Engine.new` cast under
  "SugarCube Bare Identifier Call Resolution"), `:852` (TS2447, `bitand_bool_*`), `:874-887`
  (TS1345, void conditions). Not audited item by item. Open question: which of the rest are genuine
  TS knowledge in core versus comments only?

- [ ] **Intra-workspace `path` dependencies vs the "No path dependencies in Cargo.toml" rule.**
  Every workspace crate depends on its siblings by `path` (e.g.
  `crates/frontends/reincarnate-frontend-twine/Cargo.toml:16` `reincarnate-core = { path =
  "../../reincarnate-core" }`; the same pattern in the TS backend, TS checker, Flash and GameMaker
  frontends, and the CLI). CLAUDE.md's rationale is that path deps "couple repos" and break
  independent publishing. Open question (user): does the rule cover intra-workspace path
  dependencies, or only paths into other repositories? If it covers them, every crate violates it.

- [ ] **`Module` struct is a per-engine kitchen sink — Fundamental Law 1 violated.**
  `ir/module.rs` has 4 GML-specific fields (`room_creation_code`, `initial_room_name`,
  `sprite_names`, `object_names`, lines 507-521) and 4 Twine-specific fields
  (`passage_names`, `passage_tags`, `passage_sources`, `passage_storylets`, 526-542). Each new
  engine adds more. The IR-as-sole-channel law is dead in practice once fields that only one
  engine reads start accumulating. Fix depends on the aggregate-data question above.
  (A `Module::metadata: HashMap<String, Box<dyn Any>>` slot was also proposed here; it is an
  untyped escape hatch and arguably conflicts with Law 4 — not evaluated.) Track: every new
  `Module` field added for a new engine is a regression.

- [ ] **Out-of-SSA coalescing widens conflicting types instead of reporting them (Law 4).**
  When two branch arms give different types to the same coalesced variable,
  `merge_coalesce_type` (`ir/linear/mod.rs:307-322`) returns `Float(64)` for any mix of
  Int/UInt/Float and `Type::Value` for anything else (commit `9f80254`, 2026-03-11). This
  commits to "dynamic" without distinguishing a genuine source-level union from an inference
  error or a coalescer naming collision; a type conflict is a diagnostic signal. The numeric
  merge also loses Int/UInt distinctions. `Type::Union` already exists (`ir/ty.rs`, since
  `4d64e962`), so nothing blocks producing a union. The justification comment at
  `ir/linear/emit.rs:305-309` cites TypeScript diagnostics (TS2739/TS2322), which is
  target-language reasoning in core. **Open question:** the fix recorded here was "produce `Type::Union` and let the
  backend emit a union annotation"; whether that or the Law 4 conflict rule (see J1) governs
  coalescer conflicts is not decided. Any fix changes emitted types.

---

## Output quality — open items from the 2026-03 Flash/GML/Undertale sweeps

The 2026-03-11..14 session logs that lived here ("Flash Output Quality", "Flash Output
Quality Audit", "Session 2026-03-12 (session 7)", "Undertale quality sweep") were mostly
completed `[x]` items and were removed. Their TS error counts ("15 TS errors", "Flash 18,
Bounty 0, Dead Estate 5, Undertale 8", "Remaining errors (8)") were March 2026 snapshots;
current per-code counts are in `scripts/corpus-baselines.txt` (at `f67991f2`: flashcc
TOTAL 79986, deadestate 19627, bounty 3311, undertale 94218). File:line citations below
are from those March snapshots and were not re-measured. Several diagnoses there named
passes deleted in `485325d5` (`TypeInference`, `CallSiteTypeFlow`; `string_method_return_type`
in `type_infer.rs`). What is still open or unverified:

- [ ] **Engine truthiness folded with JS rules in core (Law 3, Law 2).** The 2026-03-12
  log recorded "IR-level `Not` constant folding … using JS truthiness rules" as a fix. GML
  truthiness is not JS truthiness: the GameMaker manual (Data Types) says a real number
  `<= 0.5` is false and `> 0.5` is true, so in GML `!0.3` and `!(-4)` (noone) are `true`,
  while JS gives `false`. Code applying JS truthiness to all engines' IR:
  `transforms/const_fold.rs:375-382` (`"not"`: Int → `v == 0`, Float → `v == 0.0`),
  `const_fold.rs:575-586` (`is_constant_truthy`, branch folding), `transforms/dce.rs:31-41`
  (`is_truthy`); in the TS backend's GML rewrites, `rewrites/gamemaker.rs:2179-2207`
  (`coerce_to_bool` / `try_const_truthiness`, and `!!x` for non-constants). GML
  convert-to-Bool is a plain `Coerce` to `Bool` (`frontend-gamemaker/src/translate/ops.rs`
  ~1072), so nothing carries GML's rule. Law 3: behavioural divergence for any GML value in
  (0, 0.5] or negative. Law 2: core encodes one language's truthiness. **Open question:**
  how per-engine truthiness is represented in IR so that core folding (and backends) apply
  the source engine's rule. Not decided; any fix changes emit.
- [ ] **Type escapes recorded as fixes (Law 4).** Still in code:
  - AS3 `XML`/`XMLList` mapped to TS `any` (`backend-typescript/src/types.rs:38-39`,
    `176-195`), added to silence TS2538/TS2322 for AS3's implicit XML→string coercion.
  - GML event-method/field name collision emitted as `(this as any).create = 10`
    (`rewrites/gamemaker.rs`, `7de841a6`) — GML keeps event handlers and instance variables
    in separate namespaces; TS doesn't.
  - `instance_create_depth` `cls: any` catch-all overload
    (`runtime/gamemaker/ts/gamemaker/runtime.ts` ~1117).
  **Open question:** how the TS backend represents AS3 XML's implicit string coercion and
  GML's separate event/field namespaces without `any`. Not decided.
- [ ] **[unverified] TS2322 CoC.ts:11059 — `XML` assigned to `string` field.** The XML→`any`
  mapping above may have removed it. Needs
  `cargo run -p reincarnate-cli -- check --manifest ~/reincarnate/flash/cc/reincarnate.json --filter-code TS2322 --filter-file CoC.ts`.
- [ ] **[unverified] Parser.ts:603–610 dead assignments in switch arms** (Flash CC
  `recParser`, 2026-03-11). Not re-checked.
- [ ] **[unverified] TS2339 `.length` on number — `instancePlaceList3d` (Dead Estate).**
  Local `_meetingArray` (init `noone`/-4) had its array writes resolved to
  `self._meetingArray`, so the local stayed -4 and callers got a `number` return. Diagnosis
  then: the GML translator maps `localvar[index] = value` to a field write. Not re-checked;
  needs `emit --manifest ~/reincarnate/gamemaker/deadestate/reincarnate.json --no-emit --dump-function instancePlaceList3d`.
  (The other two cases in that entry blamed `CallSiteTypeFlow`, which no longer exists.)
- [ ] **[unverified] `_init.ts:7721` `argument1.length` on number** — callers pass numbers,
  body expects an array. Originally blamed on `CallSiteTypeFlow` (deleted); not re-checked
  under `ConstraintSolveHM`.
- [ ] **ByRef capture gap in `with` bodies (Dead Estate, OAnyaDoppelganger.ts:60,111).**
  Local `csa` initialised to `-1` is reassigned to an array inside a `with` block; IIFE
  by-value capture doesn't propagate it back. Session 22: stripping the IIFE fails because
  Mem2Reg removes allocs whose only loads are captures. Recorded options: wrapper objects,
  keeping capture-source allocs from Mem2Reg, or post-`with` write-back. Recorded as
  wontfix because the `-1` paths are dead at runtime. [unverified] whether `4f7d332e`
  (`with(self)` inlining) changed this.
- [ ] **[unverified] Stack-depth mismatches (Dead Estate, session 20):** 8 remaining
  (Barnacle::destroy, Barnacle::step_with, CsCharacter::draw, DevTool::step ×2,
  DiavolaEye::step_with, FinalLock::step_with, Player::step), all off by 1–3. Not re-checked.
- GMS1/GMS2 YYC builds (Chronicon, Katana Zero, Risk of Rain) have no CODE chunk — see the
  "GameMaker YYC" row under Planned Engines.

*Open threads from a previous session. Treat as starting context, not instructions — verify relevance before acting.*

---

## Open threads (sessions 25–30): `self` / field inference on Dead Estate

The session 25–30 logs that lived here were removed. What they recorded is now history:
- Subtype lower bound shipped (`7596a5c5`): `FunctionSig.param_lower_bounds`
  (`ir/ty.rs`), collected in `constraint_collect.rs`, applied as Step 4.6 after the
  fixpoint (`constraint_solve_hm.rs` ~1451-1477). Ownerless-script `self` is
  `Type::fresh_var()` plus a `GMLObject` lower bound (`frontend-gamemaker/src/translate/mod.rs`
  ~337, `7db18235`). `should_bind`/`has_lower_bound` were removed (`d26cd95b`); the collector
  pre-binds exactly when `is_concrete(ty)`. The `arg_ty != param_ty` conflict guard was
  removed (`69b4ee73`).
- Union prepending (`abd07dc`) and session 26's `Equal(Union([A, B]), param)` accumulation
  were deleted in `4de16db9`: call-site params are now resolved by a post-fixpoint `join()`
  (`constraint_solve_hm.rs` ~180-196, ~1271-1354) seeded from Call, MethodCall and
  MakeClosure (`seed_param_from_arg`). The `saw_unknown` gate became
  `ParamEvidence.incomplete`.
- `TypeConstraint::Subtype` exists and is consumed as equality
  (`constraint_solve_hm.rs` ~242-245) but is never generated.
- U5 (`withInstances(-9, …)` `_self: unknown`) resolved by `4f7d332e` (`with(self)` bodies
  inlined; "eliminates all 241 `_self: unknown`"). Note: in the datawin enum -9 is
  `Stacktop`, not `other` (`Other = -2`, `crates/formats/datawin/src/bytecode/types.rs`).
- `_rt.global` typed as `GameGlobalState` (`8c5e4c7`, `691e91a`); `InstanceType::Arg` writes
  to self (`9e12c2d`); script/event `self` from CODE entry name (`ac96a09`); determinism
  (sorted FUNC-index stub registration in gamemaker `lib.rs`, BTreeMaps in the solver);
  session 25 fixes (`try_promote_while`, `rewrite_global_assignments`,
  `coerce_noone_sentinel`). Bucket D (closure fields) addressed by `4ee2df5`.
- Error counts quoted in those logs (16,501 / 17,235 / 21,156 / 24,249) are history; see
  `scripts/corpus-baselines.txt`.

Still open:

- [ ] **Step 6.5 and CSI drop `Value` from field types (Law 4).** U1 was marked
  "ADDRESSED" by Step 6.5 (`0859d81`). That step (`constraint_solve_hm.rs` ~1605-1667)
  removes `Type::Value` from field-type unions after solving when a concrete alternative
  exists, and CSI's `merge_field_type` (`constructor_struct_infer.rs` ~44-50) likewise
  discards a `Value` side whenever the other side is concrete (its doc notes it treats
  `Value` and `InferVar` alike). No conversion op is inserted. CLAUDE.md Law 4 forbids a
  consumer removing a value a producer delivers and type fixups after the solver, and says
  `Value` is absorbing unless resolved "through an explicit checked conversion at the
  dynamic boundary". **Open question:** reopen U1 as a Law 4 violation to be replaced by
  the redesign (`docs/design/type-inference.md`), and remove Step 6.5 / the CSI `Value`
  drop now or only together with that replacement? Removing them changes emitted field
  types.
- [ ] **Call-site param type when callers disagree.** The old "key insight" here ("the
  correct param type is the union of call-site arg types, not the nearest common
  ancestor") is contradicted by the user (transcript `9e8bf1e4…`, 2026-04: "supertype is
  okay IF the supertype passes all constraints. but that has to include all e.g. field
  types"), which `docs/design/type-inference.md` rule 3 records, with the no-supertype
  fallback still OPEN (D2 there). Current `join()` returns the least common ancestor
  without checking that it has the fields/members the body consumes, then falls back to the
  lower bound or `Value` — matching neither. Tracked by the design doc; the code gap is
  recorded here.
- [ ] **`fresh_var()` aliasing reaches ownerless `self`.** The ownerless self sig param is
  `Type::fresh_var()`, which is always `InferVar(0)` (see the known-issues summary at the
  top of this file), so every caller's self argument is equated with arena var 0
  (`constraint_collect.rs` ~864-868). The effect on the lower-bound/join results above has
  not been measured.
- [ ] **Bucket C (~1,300 TS2339 at session 27):** fields set in sibling subclasses read from
  the shared parent (e.g. `OEmptySpaceController.makerStart`, set in 7 `LevelController`
  siblings). `ConstructorStructInfer` would need a common-ancestor lift; trigger condition
  undecided.
- [ ] **[unverified] Bucket F (~500 TS2339):** fields assigned in Step/Draw/Alarm events.
  Recorded as "CSI only walks Create", but CSI was extended to all `MethodKind::Instance`
  methods (session 26) and `508f6715` scans all events — may be resolved. An earlier
  attempt caused Union regressions.
- [ ] **[unverified] Bucket B:** GM built-ins reported missing from `GMLObject`
  (`object_index`, `bbox_*`, `sprite_width/height`, `image_blend`, `image_number`, `room_*`,
  `async_load`, `current_time`, `view_camera`). The GMLObject struct in gamemaker `lib.rs`
  has had `object_index`, `image_number`, `image_blend`, `bbox_*` since `21ce264e`; whether
  they reach the emitted class needs
  `check --manifest ~/reincarnate/gamemaker/deadestate/reincarnate.json --filter-code TS2339 --filter-message "object_index"`.
  [unverified] `room_width`/`room_height`, `async_load`, `current_time` and `view_camera`
  are GML global built-ins, not instance variables, so they may not belong on GMLObject.
- [ ] **Bucket G (~400 TS2339):** long tail (`event14_0`, reserved identifiers `__enum__`,
  `__class__`), not categorized.
- [ ] **U2:** `getInstanceField` lowered to direct typed access only sometimes (e.g.
  `_init.ts:3554` `_rt.getInstanceField(_rt.global, "destroy")()` vs `_init.ts:1048`).
  Not re-checked.
- [ ] **U3:** `GameGlobalState` fields all `unknown` — same failure as U1 for globals.
  Not re-checked.
- [ ] **U6:** array / ds_list element types `unknown` (e.g. `BloodController.ts:85`).
  See also "Array element types" above.
- [ ] **[unverified] U7:** `_other.*` field access typed `unknown` (54+ TS18046). `_other` is
  now typed as the enclosing class or GMLObject (`with_body.rs` ~367-375); needs
  `check --manifest …/deadestate/reincarnate.json --filter-code TS18046 --filter-message "_other"`.
- [ ] **Script SetFields on passed-in instances** (e.g. `_self.radius = 40.0` in a script
  called with `Gun` instances) are not attributed to any class by `ConstructorStructInfer`.
  Not re-checked since `self` became `InferVar` + lower bound.

---

## Adversarial Commit Audit (2026-03-14)

Automated review of 366 commits (2026-03-01 to 2026-03-14) by 6 parallel haiku auditors.
Each commit diff was read and evaluated against project principles. Findings below.

Resolved entries removed 2026-10-17 (re-audit at a04d1f37): `5788533` (`coerce_bool_cmp_operands`,
now `bool_arith_coerce.rs`), `b7d8c57` (`coerce_noone_sentinel`), `26708e7` (reverted in `c9e5096`).

### Suppressions (cast/widen to hide type errors)

- [ ] **`72cd19e` — instance_create_depth/layer overloads with `any` catch-all**
  Silences TS2362 from `Cls as any` arguments. Root cause: emitter passes class refs as `any`.

- [ ] **`9f8a89c` — addEventListener event type widened to `any`**
  AS3 events are covariant; TypeScript function params are contravariant. Needs proper typing.

- [ ] **`a329a8e` — `null as unknown as Type` for null→instance casts**
  Double cast hides that the IR produces `Coerce(null, Instance)` (`ast_printer.rs:1155–1160`).

- [ ] **`9419220` + `763c745` — param type widened at emit for default value mismatch**
  Two commits generalizing "if param type doesn't match default, widen". Now widens to `Value`
  (TS `unknown`) rather than `any` (`ast_printer.rs:465–494`); still an emit-time widening.
  Root cause: type inference doesn't account for GML's variadic calling convention default values.

### Workarounds (narrow fix instead of root cause)

- [ ] **`8ca4fff` — trailing `throw new Error("unreachable")` for TS2366 non-void functions**
  `ensure_trailing_unreachable` (`emit/class.rs:1300–1334`) runs for every engine before printing
  (`class.rs:381`, `:1231`) and appends a throw whenever a non-void body doesn't end in a terminal
  statement. Consequences: (a) the GML implicit-return emit in `ast_printer.rs` (`implicit_gml_return`,
  :206; uses at :330–335 and :426–436, the `051e5a9` fix) is unreachable — both printer entry points
  run after the throw is appended, so `ends_with_terminal` is already true; (b) the throw is injected
  as an empty switch's `default` based only on "all cases terminal" (`class.rs:1320–1331`), not on
  proof of exhaustiveness. Earlier this entry was marked "acceptable workaround". Open questions:
  is the throw reachable at runtime for real GML/AS3 functions (needs a run: grep emitted output for
  `throw new Error("unreachable")`, then `emit --dump-function` on candidates)? If reachable, what
  should a function that falls off the end emit — and where does that knowledge live (see
  `implicit_return_value` entry under the 2026-03-13 architecture audit)?

- [ ] **`ee0a98c` — `null as any` shims placeholder in static construct calls**
  Static methods have no `this` for shims. See the open entry under "Remaining `as any`" below.

- [ ] **`59c4c93` — downgraded debug_assert to warning for block arg count mismatch**
  Hides a real bug in `compute_block_stack_depths`. Should fix the CFG analysis. The warning is
  gated on `cfg!(debug_assertions)` (`builder.rs:580–655`), so it is completely silent in release.

### strictNullChecks preparation

- [ ] **`2167f85` — Flash getters made non-nullable; runtime values changed, not just types**
  The commit changed what the runtime returns: `getChildByName` (`display.ts:528`) now returns
  `find(...)!` — `undefined` when no child matches, where AS3 returns null; `get restrict()`
  (`text.ts:301`) returns `this._restrict ?? ""` although the backing field defaults to null
  (`text.ts:245`) — in AS3 null `restrict` allows all characters and `""` allows none, so
  `tf.restrict = tf.restrict` would block all input; `get parent` (`display.ts:249`) and `get focus`
  (`display.ts:1321`) use `!` though both are null in AS3 (off display list / nothing focused).
  Correct runtime behaviour: return null where AS3 returns null. Open question: how a nullable AS3
  return that source code dereferences without a check is typed honestly (`T | null` plus an
  explicit check op + diagnostic at use sites, or another model). AS3 null semantics above are from
  AS3 language knowledge, not a cited Adobe reference.

- [ ] **`d9477bd` — null-initialized fields widened to `T | null`**
  `widen_type_for_null` is applied to non-Flash fields (`emit/class.rs:537–541`). May be correct
  (fields ARE nullable) or may be hiding wrong zero-initialization inference.

- [ ] **`16f6696` — Flash fields without initializer emit `x!: T;` → runtime value `undefined`**
  Behaviour bug, not a style question. `emit/class.rs:555–559` emits `x!: T;` with no initializer
  when `zero_initialized` is set (`flash/class.rs:607`); when an ABC slot has no value,
  `flash/class.rs:247–249` leaves `FieldDef.default = None`. At runtime the field is `undefined`.
  AS3 slot defaults are per type, not "zero": int/uint → 0, Number → NaN, Boolean → false,
  String/Object/classes → null, `*` → undefined (AS3 language semantics, not re-checked against
  docs). The "zero-initialized" wording also appears in `ir/module.rs:394–396`. Open question:
  should the Flash frontend fill `FieldDef.default` with the per-type default (making
  `zero_initialized` unnecessary), or should the flag remain for each backend to interpret?

### Silent stubs

- [ ] **`5c2bb7e` — `irandom` returns 0 for negative/NaN input** [unverified]
  Previously marked "correct GML behavior: `irandom(-5)` returns 0". No source for that claim exists
  in the repo, transcripts, or commit message. The same guard style makes `irandom_range` return 0
  when max < min (`runtime.ts:937–938`, `math.ts:89–90`). Verify both against GML runtime behaviour.

### Conversation-log audit (2026-03-14)

Second pass: 10 parallel haiku auditors reviewed ~950KB of assistant messages from 40 sessions
(last 2 weeks). Extracts from `~/git/rhizone/normalize/target/debug/normalize sessions messages --days 14 --role assistant --limit 0`.
Items below are NEW findings not in the commit-diff audit above.

(Bracketed IDs below are session IDs, not commits.)

**tsconfig flag suppressions** — `noImplicitReturns` (`a085631`, `scaffold.rs:338`) and
`allowUnreachableCode` (`scaffold.rs:341`) are re-enabled; entries removed 2026-10-17.
- [ ] `noUncheckedIndexedAccess` — removed from the generated tsconfig in `dbea248a`
  (TS default: off). Previously justified as "AS3 arrays don't have `| undefined`"; that is wrong —
  an AS3 out-of-range array read yields `undefined` (AS3 semantics, not re-checked against docs).
  Open: enabling it would surface those reads honestly; decide whether to restore it.
- [ ] `exactOptionalPropertyTypes = false` — set by `941feb56` ("Flash CC: 164 → 85 TS errors";
  the same commit set `strictNullChecks = false`, later restored by `3ee855ee`). `dbea248a`'s message
  likewise gives "Fixes 32 TS errors in Flash CC (275 → 243 total)". Both argue from AS3 semantics,
  but the tsconfig (`backend-typescript/src/scaffold.rs` TSCONFIG) applies to every engine's
  output, and error-count reduction is not a valid reason per CLAUDE.md. Recorded in
  `docs/adr/002-typescript-strict-config.md` "Later changes" (278a94bd). Open question (covers both
  options): restore them, make the tsconfig engine-dependent, or keep them off with a stated
  semantic reason recorded in the ADR?

**Index signatures on all non-interface Flash classes** — since `e8e0138f` every non-interface
Flash class gets `[key: string]: any` (`flash/class.rs:673–688`), ignoring `is_dynamic`
(`ir/module.rs:390–393`). The real issue is the emitter generating dynamic property access on
statically-typed objects. Need to audit which classes genuinely need index signatures vs. which got
them as suppressions. (The comment at `flash/class.rs:680` reading "Unknown classes additionally
allow…" originally said "Dynamic classes" — garbled by the `5b14d1c6` rename.)

**`null!` / NULL_ASSERT thread-local** [883fa191] — Flash strictNullChecks: a thread-local flag
makes all `null` literals print as `null!`. This is a blanket suppression across all Flash null
assignments. Should instead: (a) emit explicit field initialization, or (b) use AS3-aware nullable
type inference.

**ClassRef → `any` in `ts_type`** [8823a47c] — `Type::ClassRef` emits `any` in function signatures
(was `typeof ClassName`). The `typeof` was wrong (propagated constructor type to callers), but `any`
is also wrong — it loses all type information. Root cause: ClassRef values are GML integer object
indices that should resolve to class types in the IR, not be carried as ClassRef to the backend.

**Runtime field accessor widening** [6099df2c] — `getInstanceField`/`setInstanceField`/
`setInstanceFieldIndex` accept `number` (object type index). 32 errors suppressed. The real fix:
resolve integer object indices to class references in the IR (partially done in `f3d3915`).

**XML/XMLList → `any`** [cebbfa87] — both `ts_type` and `flash_ts_type` map XML/XMLList to `any`
to avoid TS2538 (can't use as index) and TS2322 (not assignable to string). Should define proper
XML type with index signature and toString() coercion.

**AS3 `Class` → `any`** [b1df458e] — `Type::Instance` whose short name is `"Class"` is mapped to
`any` (`types.rs:34–36`, same check in the other Flash type functions) because `Function` doesn't
have index signatures. Should use a proper Class interface with index signature.

(Removed 2026-10-17: "`undefined as unknown as FlashShims`" — never existed in committed code;
`git log -S` finds only the TODO commit `b7243742`; what landed is `null as any`, tracked below.
"`return 0 as any`" — replaced in `051e5a9`; but that replacement is now dead, see `8ca4fff` above.)

### Remaining `as any` in TypeScript emitter (2026-03-18)

Every item below is a Law 4 / no-any violation in the emitter. Root causes tracked here; fixes
must close the inference gap, not widen further.

- [ ] **ForOf `Value` binding → `any[]` iterable cast** (`ast_printer.rs:859–861`)
  `for (x of (iter as any[]))` emitted when `binding_ty` is `Some(Type::Value)` (AVM2 for-each-in).
  (Commit `23bf784` narrowed this to `Value` bindings only; it did not remove it — the former `[x]`
  entry calling it fixed was removed 2026-10-17.)
  TypeScript disallows type annotations on for-of bindings (TS2483). Root cause: AVM2 for-each-in
  iterates over object values whose element type is not inferred. Fix: infer the element type from
  the iterable's IR type (e.g. `Array<T>` → `T`) so the cast can be narrowed to a specific type; or
  express the iterable as `Iterable<T>` and let TS infer the binding type without a cast.
  Related Law 2 question: core `ir/ast_passes/control_flow.rs` hardcodes AVM2 method names
  (`hasNext2` :571, `nextValue`/`nextName` :615–616) and the JS calls `Object.values`/`Object.keys`
  (:615–616), and the TS backend picks the engine (`emit/mod.rs:130` sets `"Flash.Iterator"`).
  Open: should the for-each pattern move to the Flash frontend / TS backend, or become config?

- [ ] **Switch literal discriminant → `as any`** (`ast_printer.rs:923–927`)
  `switch (0.0 as any) { case 1: ... }` — constant folding leaves a literal discriminant, causing
  TS2678. The previously proposed fix ("fold `0.0` to integer `0` so types agree") cannot work:
  TS has a single `number` type, so `switch (0) { case 1: }` still fails comparability (TS
  knowledge; NEEDS-RUN to confirm: `tsc` on a scratch file with `switch (0) { case 1: break; }`).
  Open question: what replaces the cast — e.g. folding a switch on a constant down to the taken
  case at IR level, or another approach?

- [ ] **`NullableCoerce + Value` → `as any` on void conditions** (`ast_printer.rs:1194`)
  `(voidExpr as any)` when a void-typed value is used as a boolean condition (TS1345). Not an
  inference failure: core `ir/linear/emit.rs:874–887` (`build_bool_cond`) and Flash
  `bool_coerce.rs` create the cast for conditions that are genuinely `Type::Void` (AS3 `:void`
  functions). Core emit.rs:875–876 also names TS1345 and `as any` — target knowledge in core
  (Law 2). (Commit `7b74dc9` was earlier marked `[x]` "valid translation per Law 3"; that entry was
  merged here 2026-10-17 — the open question is whether the cast is a Law 4 type escape.)
  Open question: what does the condition become instead — e.g. a constant-false condition with the
  call hoisted as a side-effect statement, or a truthiness helper?

- [ ] **`NullableCoerce + ClassRef` → `as any`** (`ast_printer.rs:1201`)
  GML OBJT class refs (integer object indices) are widened to `any` at use sites so they can
  appear in numeric/arithmetic contexts. The cast is created in core, not only printed:
  `ir/linear/emit.rs:503–511, 525–533`, behind core config flag `wrap_class_refs_as_any` —
  target-language knowledge in core (Law 2). Root cause: `Type::ClassRef` carries the class
  constructor where the IR should carry an integer ID. Fix: resolve OBJT integer indices to a typed
  `ObjectIndex` IR type (or `Int(32)`) so the backend never sees `ClassRef` in arithmetic context.
  Tracked separately under `ClassRef → any` below.

- [ ] **`TypeCheck instanceof` → `(expr as any) instanceof T`** (`ast_printer.rs:1451`)
  GML objects can change type at runtime, so `this instanceof OwnClass` can genuinely be false.
  TS control-flow narrows the else-branch to `never`. The `as any` prevents the spurious
  narrowing. (Commit `f9b5159` was earlier marked `[x]` "valid translation per Law 3"; merged here
  2026-10-17 since the cast is still emitted.) Proposed fix: use a type predicate function
  (`isInstance(this, Wall)`) that TS treats as opaque, removing the need for `as any` while
  preserving runtime semantics.

- [ ] **Flash `null as any` shims placeholder in static construct calls**
  (`rewrites/flash/expr.rs:597–614`, commit `ee0a98c`)
  Static factory methods (`cinit`) have no `this._shims`; a `Cast{Null, Value, NullableCoerce}`
  (printed `null as any`) is injected as a placeholder. The code comment's justification ("those
  objects typically never call shim-dependent methods… so null is safe") is unverified.
  Root cause: shims are threaded through `this`, unavailable in static context. Open question:
  how does a class's static initializer receive the runtime? Law 5 prescribes an explicit `rt`
  parameter; how that reaches static/cinit context is undecided.

- [ ] **Flash XML/XMLList construct → `as any`** (`rewrites/flash/expr.rs:625–634`)
  `new XML(...)` wrapped in `as any` so the result is assignable to string-typed fields (TS2322).
  AS3 XML has implicit `toString()` coercion on string assignment; TypeScript's XML class does
  not. Fix: define a proper `XML` runtime class with implicit string coercion via `toString()`
  and an appropriate union/interface type so no cast is needed. Also tracked as `XML/XMLList →
  any` above.

- [ ] **GML variable named like an event method overwrites the event** (`rewrites/gamemaker.rs:1204–1215`)
  Behaviour bug, not only typing. When a game variable name matches an event method (e.g.
  `self.create = 10`), the rewrite emits `(this as any).create = 10`, which in JS overwrites the
  instance's `create` method. The runtime calls events by property name — `instance.create()`
  (`runtime.ts:1076`, `room.ts:165`), `instance.step()` (`room.ts:100`), `instance.draw()`
  (`room.ts:126`) — so the event breaks. GML keeps event handlers and variables in separate
  namespaces, so the source game is unaffected. A `GMLObjectEvents` mixin (previously proposed)
  keeps the same JS property namespace and cannot fix this; event methods and variables must live
  under different JS property names. Open question: the naming scheme (mangled event-method names
  vs. another separation). A fix changes emit.

- [ ] **`Type::ClassRef` → `any` in `ts_type()`** (`types.rs:121–127`)
  Function signatures with `ClassRef` parameters emit `any` because `typeof ClassName` propagates
  the constructor type misleadingly to callers. Root cause is the same as `NullableCoerce +
  ClassRef` above: ClassRef should be an integer ID in the IR, not a type-level class reference.
  Fix: resolve to `ObjectIndex` / `Int(32)` in the IR; remove the ClassRef arm from `ts_type`.

---

## Adversarial Architecture Audit (2026-03-13)

Review of ~175 commits (2026-03-06 to 2026-03-13). The error-count reduction campaign
(Dead Estate 228→16) introduced suppression patterns that weaken output quality.

Resolved entries removed 2026-10-17 (re-audit at a04d1f37): `noImplicitReturns` /
`allowUnreachableCode` re-enabled (`scaffold.rs:338,341`); `strictNullChecks` enabled
(`scaffold.rs:336`); switch `as any` restricted to literal discriminants (`ast_printer.rs:923–931`,
remaining case tracked under "Remaining `as any`" above); `CallSiteArityWiden` moved to the GML
frontend (`c8124066`); ForOf `any[]` (still emitted for `Value` bindings — tracked above).

### Critical

- [ ] **Flash strictNullChecks follow-ups (Phase B).** Phase B (2026-03-13) made Flash runtime
  getters non-nullable (`parent`, `getChildByName`, `applicationDomain`, `bytes`, `content`,
  `loader`, `focus`, `restrict`) — that is a narrowing, and it changed runtime return values
  (see the `2167f85` entry above). Remaining items:
  - `this.field = null` assignments where zero-initialized fields use `T!`. Widening ALL
    zero-init reference fields to `T | null` reportedly caused 12K+ cascading errors (count from
    2026-03-13, not re-measured). Depends on the AS3 slot-default question (`16f6696` entry above).
  - `RegExp.exec` nullable returns (TS2531). The earlier proposal "need `!` in emitted code" is a
    Law 4 type escape and is not an option; a null guard must come from an explicit check op.
  - Game-author patterns (nullable used as non-null).
  Error counts in the original entry (21/39, ~40, 3, 3) are from 2026-03-13; NEEDS-RUN to
  re-measure: `reincarnate check --manifest <flash manifest> --filter-code TS2531` (and TS2322,
  TS18047).

- [ ] **`implicit_return_value` has no reader since the HM solver (`485325d5`).**
  The 2026-03-13 fix added `Module::implicit_return_value` (`ir/module.rs:576`, default :889, set by
  GML at `lib.rs:512`) to replace a hardcoded GML rule in `type_infer.rs`. `485325d5` deleted
  `type_infer.rs`; nothing reads the flag now (`git grep implicit_return_value`). The doc comment at
  `module.rs:568–575` ("type inference keeps `Unknown` return types… Flash narrowed to Void") is
  false. Meanwhile the TS backend's GML implicit-return emit (`ast_printer.rs:202–212`) is gated on
  type only, not on the flag, and is itself unreachable (see `8ca4fff` entry above).
  Open question: should the HM solver read the flag, or should the GML frontend put the implicit
  return-0 into the IR as an explicit return (after which the flag is deleted)?
  NEEDS-RUN: how no-return functions are typed today for Flash and GML
  (`emit --no-emit --dump-function <fn>` on each).

### Concerning

- [ ] **`visible`/`solid`/`persistent` widened to a dynamic type to avoid TS2322.**
  The 2026-03-13 change (alongside `build_external_numeric_fields()`, `bool_arith_coerce.rs:515`)
  set these runtime.json field types to dynamic "to prevent TS2322 regressions"; they are now
  `"unknown"` (`runtime/gamemaker/ts/runtime.json:96,108,109`) with `number | boolean` in
  `object.ts:35,39`. That is widening a runtime type to match emitter output (prohibited).
  Open question: what type does the source runtime give these fields per GM version (GM8 reals vs
  GMS2.3 bool)? That decides the honest IR type.

- [ ] **Accumulated guards in PushI -9 skip (3 commits widening same guard).**
  `translate/ops.rs:198–219` has 8 preceding-opcode variants, 2 conditions, and a
  `global_scope_on_stack` flag. The underlying issue: translator doesn't model -9 as a stack-machine
  scope marker. Each new pattern adds another guard instead of fixing the abstraction.

---

## Next Session: Remaining Refactors

(Completed module splits — `translate/`, `emit/`, `rewrites/flash/`, `ir/linear/` — removed
2026-10-17. `ir/linear/emit.rs` is 1917 lines; no size threshold for further splitting is stated.)

**Remaining splits:**
- [ ] `translate/variable_access.rs` (1251 lines, GML) — `translate_push_variable` (~619 lines,
  :96–714) and `translate_pop` (~537 lines, :715–1251) each need internal refactoring (shared
  stacktop resolution, 2D array access, instance dispatch helpers). Prerequisite:
  `TranslationState` struct (does not exist yet) to bundle the 10+ function parameters.

**Also remaining:**
- error handling consistency redesign (save for dedicated session)
- test coverage (Flash translator: 14 tests; GML rewrites: 9 tests in 2544 lines; no GML/Flash
  e2e snapshots — the only e2e test is Twine's `tests/sugarcube_e2e.rs`)

---

## Architecture & Adversarial Audit (2026-03-11) — mostly complete

Ran 3 parallel Opus subagents. 15/18 findings fixed. Remaining items below.

Resolved entries removed 2026-10-17 (re-audit at a04d1f37): `GlobalStore` rule (`module.rs:436`,
set at GML `lib.rs:2055`); `callback_return_calls` (`module.rs:560`); `construct_string_coerce`
(`linear/emit.rs:1326`); `call_site_flow.rs` (deleted in `485325d5`); `_any` registrations moved
out of core to the GML frontend (`f3ddf81c`, `1b7c0bf6`, `b3bba3f0`; `module.rs:857`);
`VALID_PASS_NAMES` (removed in `fb52795a`); `--skip-pass` fixes (`config.rs:158–171`);
`take_arg` (`rewrites/mod.rs:15`); Flash translator `Result` returns; `CoreError` cleanup
(`error.rs:9`); `sanitize_ident` via `unicode_ident` (`emit/sanitize.rs:69–74`); visibility
tightening; datawin/Preset/Linker minor items.

The former open entry "`transforms/builtin_overload_select.rs` — GML-specific pass in core" was
wrong and is removed: the Flash frontend also populates `specializations`
(`flash/src/runtime_bodies.rs:115`, `026b362f`), so the pass is engine-neutral (pass in core,
data in frontend).

### Structural — Dead Code

- [ ] **`reincarnate-core/src/system/` deleted, then re-added as orphans.**
  `07784b67` deleted the 12 dead system traits and `pub mod system`. `520cb28a` (an unrelated type
  fix) re-added all 13 files. `crates/reincarnate-core/src/lib.rs` has no `mod system`, so they
  never compile. Fix: delete `crates/reincarnate-core/src/system/` again. No emit/inference effect.

### Code Quality — Monster Functions (MEDIUM)

| File | Function | Lines | Status |
|------|----------|-------|--------|
| `structurize.rs` | `structurize_region_inner` | ~491 (:607–1097) | Recursive CFG recovery |
| `translate/variable_access.rs` (GML) | `translate_push_variable` | ~619 | GML variable access |
| `translate/variable_access.rs` (GML) | `translate_pop` | ~537 | GML variable store |
| `emit/class.rs` (TS) | `emit_class` | ~440 (:394–833) | Class emission + field layout + methods + traits |

(Sizes as of a04d1f37. Completed splits removed 2026-10-17.)

### Code Quality — Inconsistent Error Handling (MEDIUM)

- Frontends still use `Result<_, String>` internally. The 5 error sites (1 Flash, 4 GML)
  produce bytecode-offset messages; a typed `TranslateError` per frontend would add
  structure but the benefit is marginal given so few sites.
- Transform panics are deliberate ICE-style assertions (same pattern as LLVM/rustc).
  These guard internal invariants assumed from prior passes — converting to `Result`
  would propagate error handling through the entire pipeline for bugs that should never
  reach users. Correct as-is.

### Duplicated Platform Directories — diverged again

- [ ] **Flash and GML `shared/platform/` copies are no longer identical.** The 2026-03-11 unification
  ("all 7 platform files now byte-identical") no longer holds: comparing
  `runtime/flash/ts/shared/platform/*.ts` with `runtime/gamemaker/ts/shared/platform/*.ts`,
  `audio`, `graphics`, `index` and `input` differ; `images`, `persistence`, `timing` match.
  Divergence began with `0586af86` (gamepad API added to GML `input.ts` only) and continued in
  `ad6ed69e`. Open question: should both engines share one copy (symlink / build-time copy), or is
  the GML gamepad API allowed to diverge?

### Test Coverage Gaps (LOW)

- GML translator: 13 tests (`translate/tests.rs`) for ~5192 non-test lines in `translate/`
- Flash translator: 14 tests in `flash/src/translate.rs` (2823 lines)
- GML rewrites: 9 tests in `rewrites/gamemaker.rs` (2544 lines)
- No GML/Flash end-to-end snapshot tests (tracked at "Snapshot tests for both frontends" under
  "End-to-End Regression Tests" below)

### Minor

- `eprintln!` diagnostics in `builder.rs:586–650` — debug-only (`cfg!(debug_assertions)`),
  for stack-depth mismatches (see `59c4c93` entry: silent in release builds).
- Bool-coercion passes — Flash and GML passes solve different root causes
  (Flash: bool comparisons + void handling; GML: bool arithmetic + block param mismatches).
  Only the `insert_cast_before` helper is duplicated (Flash `bool_coerce.rs:94`, GML
  `bool_arith_coerce.rs:250`). Not worth extracting until a third similar pass emerges.

---

## Warning Diagnostics for Game-Author Bugs

(Done and removed 2026-10-17: diagnostic infrastructure — `Severity { Error, Warning }`,
`pipeline/checker.rs:96–99`; `dedup_object_keys` / duplicate-case checks — TS
`ast_passes.rs:57,650,719`, RC0001/RC0002 at `checker.rs:79–80`.)

- [ ] **Emit diagnostics from more passes** — Audit existing passes for similar
  opportunities (dead code, type mismatches that are game-author bugs not inference failures).
- [ ] **Switch recovery pass placement (AVM2 table-jump recovery in the TS backend).**
  Investigated 2026-03-12 and declared correct because core `Stmt::Switch` cases are
  `(Constant, …)` only (`ir/ast.rs:147–151` — still true). But `try_recover_switch_discriminant`
  explicitly undoes "AVM2 table-jump encoding" (TS `ast_passes.rs:49–53`) — source-engine
  knowledge in a backend (Law 2); the Lua/Rust/Godot/Kotlin backends would each need to
  reimplement it. Open question: extend core switch-case labels so the recovery can happen before
  the backend, or move the AVM2 pattern recovery into the Flash frontend?

---

## Developer Experience / Tooling Gaps (HIGH PRIORITY)

(Done and removed 2026-10-17: session tooling review; `--dump-function` matching
(`pipeline/config.rs:52` `should_dump`); `list-functions`, `disasm`, `stress` subcommands
(`reincarnate-cli/src/main.rs:194,213,227`); `--dump-ir-after` (`transform.rs:267–296`; pass names
validated against `"frontend"` + `transforms::all_passes()` at `main.rs:2920–2932` since
`VALID_PASS_NAMES` was removed in `fb52795a`); `check` workflow and filters (`main.rs:154–166`).)

- [ ] **TypeScript error archaeology tool** — No way to go from a specific TS error (file + line) back to the IR value that caused it. An `explain-error <file> <line>` subcommand could resolve the error back to the IR value ID and the GML bytecode offset that produced it.
- [ ] **Complexity ratchet baseline is stale and the tool is not runnable here (2026-10-17).**
  `.normalize/ratchet.json` (last changed `b71edda4`, 2026-06-05) lists five deleted files
  (`call_site_flow.rs`, `call_site_widen.rs`, `constraint_solve.rs`, `constraint_solve2.rs`,
  `type_infer.rs`) and omits `constraint_solve_hm.rs`, `builtin_overload_select.rs`, `inline.rs`
  and `redundant_inherited_field.rs`. `normalize ratchet check` only re-measures entries already in
  the baseline (`normalize-ratchet/src/service.rs:524-528`, normalize repo), so the main solver
  is unchecked and the CLAUDE.md:68 workflow step currently checks nothing for it.
  **Blocker:** `normalize` is not runnable: `~/git/rhizone/normalize/target/debug/normalize`
  (CLAUDE.md:86) does not exist, `~/.local/bin/normalize` is a symlink to the missing
  `~/.local/share/normalize/normalize`, and the project flake does not provide it. Needs a built
  binary, then a baseline add/remove for the listed paths. Open question (user): is adding
  `constraint_solve_hm.rs` at its current complexity acceptable as its baseline?

## API / Interface Tech Debt Audit (HIGH PRIORITY)

Audit the entire codebase for awkward APIs, fragmented interfaces, and places where the right fix was avoided in favor of an easier one. The bar: if a fresh reader would reasonably ask "why does this exist separately?" or "why does this take this parameter?", it's a candidate. Specifically look for:

- Methods that exist only because callers were too numerous to update (e.g. `foo_variant()` alongside `foo()` that should have replaced it)
- Parameters added to avoid breaking existing callers instead of updating them
- Parallel data structures that should be unified (e.g. two maps that always move together)
- `Option<&T>` parameters that are always `Some` or always `None` in practice
- Traits with a single implementor (abstraction that never paid off)
- Builder methods that silently assume defaults (width, depth, kind) that callers should be forced to state
- Any `_v2`, `_new`, `_impl`, `_inner` suffix naming

For each finding: state the correct API, estimate the refactor scope, and add as a tracked item. Do not add workaround items — only correct-fix items. Flag anything where the scope is large enough to warrant its own phase in the Incremental Rewrite Plan.

(The 2026-03-11 "TODO.md Staleness Audit" entry was removed 2026-10-17: its claim that "remaining
open items are genuinely unimplemented" was falsified — e.g. the DataWin-narrowing item it left open
was already done in `a7db5125`, and the 2026-10-17 re-audit found many more.)

---

## Documentation: open decisions (2026-10-17 audit)

Doc passages below are marked open in the docs (commits named per item). None is decided.

- [ ] **[DECISION] Inference policy: is use-site (consumer) evidence permitted?** `CONTEXT.md`
  "Constraint Solving / HM Unification" and "Law 2" entries (marked open in 7cf73d2b). CONTEXT.md
  had said backward/use-site inference is "explicitly forbidden"; CLAUDE.md (5b8628e2, 2026-10-17)
  says inference solves from "all program evidence jointly … producers, consumers". 5b8628e2 came
  from the same session and is not itself settled. User, transcript 3fcdbf71: "its a conditional
  ban or something iirc because our architecture was so fucked … 'from uses' might be inconsistent
  between uses". Code fact (settled): unification is symmetric (`constraint_solve_hm.rs` module doc;
  `constraint_collect.rs` "bidirectional return-type propagation"). Open question: is "all evidence
  (producers and consumers) under a deterministic conflict rule" the settled policy, so CONTEXT.md
  copies the CLAUDE.md wording — or is the 5b8628e2 rewrite still open? Related: design D1/D4 and
  the CLAUDE.md pending-corrections entry.
- [ ] **[DECISION] docs/persistence.md: lifted save defaults vs Law 3.** `docs/persistence.md`
  (status/open-question block, "Default Configurations", "Migration from Original Engines"; marked
  open/planned in fd2df55c; `docs/architecture.md` ~1077 points here). The doc framed lifted
  persistence as "always an upgrade" with continuous autosave as default, which changes observable
  behaviour relative to the source engine (Law 3). Most of the architecture is unimplemented
  (GameMaker/Flash have no SaveManager/commit; no retention policies; no filesystem/cloud backends).
  Open questions: (a) keep it as a labelled planned-design doc, or split into current-state +
  design? (b) should the lifted default be the source engine's own save behaviour with
  autosave/slots as deployer opt-ins, or is persistence deliberately outside Law 3?
- [ ] **[DECISION] ADR 001: the rejection of `using` rests on a false premise.**
  `docs/adr/001-harlowe-h-parameter.md` alternative 4 (marked open in 278a94bd) says `using` "would
  force a TypeScript compilation step … conflicts with the goal of emitting plain JavaScript that
  runs without a build step". The backend emits `.ts` + tsconfig (`scaffold.rs`) and the runtimes
  are TS, so a compile step already exists. [unverified, suspected false] the ADR's claim that no
  browser/Node supports `using` as of 2026 (V8/Node 24 reportedly shipped explicit resource
  management — not fetched). Open question: rewrite the rejection with valid reasons (e.g. backend
  portability: `using` is TS/JS-only), or reconsider `using`?
- [ ] **[DECISION] tooling/claude-hooks: source of truth and propagation drift.**
  `tooling/claude-hooks/SUMMARY.md` (marked open in 454a76fa) says files are propagated by
  github-io `tooling/propagate-harness.sh`. In github-io, `tooling/claude-hooks` was deleted in
  d40cf6b ("strip behavioral scaffolding for output-quality test"; `git ls-files
  tooling/claude-hooks` = 0). `propagate-harness.sh` HOOK_FILES (lines 46-58) lists files absent
  here (`block-runaway-find.sh`, `enforce-cost-tier.sh`, `block-list-agents.sh`,
  `subagent-context-start.sh`) and omits files present here (`subagent-decomposition-check.sh`,
  `verify-hooks.sh`). Related: `orchestrator-rules.md` line 2 and `orchestrator-workflows.md` tell the
  main session to read Workflow lessons, but `block-mainsession-exploration.sh:154-156` denies
  Workflow unconditionally ("owner directive 2026-07-03"). Open questions: is this copy maintained,
  and where is its source of truth (doc fixes here would be overwritten by a re-propagation)?
  Should the Workflow references be removed while Workflow is disabled? Script-level items (not
  edited): `post-history.sh` is misnamed — it records no history, it injects a reminder
  (:23-51); `lib/smoke` has leftover `.json` fixtures beside `.payload` files although
  `verify-hooks.sh:16-19` says `.json` is avoided on purpose ([unverified] whether verify-hooks
  reads them).
- [ ] **Re-judge the 2026-03-12 audit's Law 4 "PASS" under current law (D-AU2).**
  `docs/architecture-audit-2026-03-12.md` §5 "Law 4: Honest Representation — ✅ PASS" and
  recommendation 9 ("`Dynamic` means 'truly dynamic' (e.g., GML `var`)"). At the time
  `Dynamic`/`Var` were emitted as TS `any` (`657e0761^:crates/backends/reincarnate-backend-typescript/src/types.rs:80`);
  current CLAUDE.md says an untyped variable "is not itself dynamic" and any type escape violates
  Law 4. Annotated "judged under the pre-June law text; open" in 7bba36a1. Open question: is the
  annotation sufficient for this dated snapshot, or should the verdict be rewritten? (No code
  action implied — `Dynamic` no longer exists.)
- [ ] **COMPLETED.md pre-HM inference items (D-COMP1).** COMPLETED.md "Known Bugs" item
  "TypeInference: circular block params stay Dynamic", the first "Completed Future Items" bullet,
  the "Type System — Completed Items" section and the "Type Inference Results" `: any` table
  describe code deleted in 485325d5 (`type_infer.rs`, `constraint_solve.rs`, `constraint_solve2.rs`,
  `call_site_flow.rs`, `call_site_widen.rs`) and `Type::Dynamic` (removed 5b14d1c6); the "skip
  Dynamic args at join" behaviour drops evidence under current Law 4. Minimal "[Annotation
  2026-10-17: superseded …]" markers were added in fef20127. Open question: keep inline annotations,
  or move these items under a "Historical (pre-HM)" heading?
- Note (informational): commit d5f9560d (titled "chore(core): delete orphaned
  bool_literal_return.rs") actually contains `docs/architecture.md` fixes, and 6e9ec0e2
  ("docs(readme)") contains the `bool_literal_return.rs` deletion — use `git show`, not the titles,
  when tracing either change.

## Stale code comments (2026-10-17 audit)

Comment-only fixes; no emit or inference effect.

- [ ] `crates/reincarnate-core/src/ir/ty.rs:155-157` (`parse_type_notation`, `"classref"`) says "the
  backend rewrite resolves integer literals to class-name Var references". The backend
  `resolve_classref_args` was removed; resolution is the GML frontend IR pass `GmlClassRefResolve`
  (`crates/frontends/reincarnate-frontend-gamemaker/src/classref_resolve.rs`, registered in gamemaker
  `lib.rs` ~555 at HEAD). Fix: name `GmlClassRefResolve`. (ty.rs had uncommitted edits by another
  agent on 2026-10-17; coordinate.)
- [ ] `crates/reincarnate-core/src/transforms/validate_called_stubs.rs:9` says "argument types
  remained `Unknown`" (now `Value`/`InferVar`).
- [ ] `runtime/flash/ts/audio.ts:9-13` TODO says the audio shim is a "module-level singleton via
  initFlash()". `initFlash` exists nowhere else; `AudioShim` is per-instance
  (`runtime/flash/ts/index.ts:31-52`). Fix: delete or correct the comment.
- [ ] `runtime/{gamemaker,flash}/ts/shared/platform/persistence.ts:17` (byte-identical) says store
  "Throws on failure" (line 19 makes the same claim for remove; [unverified] whether remove also
  swallows); `storePersistence` (~95-120) catches the localStorage error with
  `console.warn` and swallows OPFS errors with `.catch(() => { … })`. Settled correction: "Does not
  throw: localStorage quota errors are logged and swallowed (data stays in the in-memory cache);
  OPFS write failures are swallowed." Whether silent swallowing is acceptable is a separate question
  (cf. the architecture.md rule that unsupported operations fail explicitly); likewise
  `runtime/twine/ts/platform/save.ts` `SaveManager.commit()` swallows all errors ("Silent fail —
  autosave is best-effort").

## End-to-End Regression Tests

- [ ] **Snapshot tests for both frontends** — No snapshot infrastructure yet.
  - **Flash**: 15 new vN identifiers regressed in `91fe86ed` (MethodCall
    refactor). Pre-existing 5 vN (hasNext2 one-shot, split-path phi). Counts from the time of that
    commit; NEEDS-RUN to re-measure (emit `~/reincarnate/flash/cc/reincarnate.json`, grep output
    for `\bv[0-9]+\b`).
  - **GML**: Reference decompilation at `~/git/bounty/`.

(Unit Test Infrastructure items removed 2026-10-17 as done: `DataWin` dependency removed from
`TranslateCtx` in `a7db5125` (only `string_table` remains, `translate/mod.rs:53`); 13 GML
translator tests (`translate/tests.rs`); 14 Flash translator tests (`flash/src/translate.rs`).)

## Type System

### Open

- [ ] **GML instance ID type propagation** — When `instance_create_depth(x, y, d, OFoo)` is
  called, the result should be typed as an instance of `OFoo` (`Type::Instance`), not `Value`.
  This type must flow through assignments and field accesses — `let enemy = instance_create(..., OEnemy);
  enemy.health -= 1` should type `health` as a field of `OEnemy`. Also: `withInstances(inst, cb)`
  should type `_self` in `cb` as the same type as `inst`.
  Current state: `GmlInstanceTypeFlow` (GML frontend, registered via `add_pure` at HEAD
  `lib.rs:552`, so it runs after all core passes — `transform.rs:145–147`) overwrites
  `func.value_types[vid]` from `Value` to `Instance` for `instance_create*` / `instance_find` /
  `instance_nearest` / `instance_furthest` results with an OBJT argument
  (`instance_type_flow.rs:138–165`). That is a type fixup outside the solver (Law 4), and the new
  type does not propagate to consumers. Its doc comments (:7, :30–31) still say
  `Unknown → Struct(class_name)` / "after TypeInference". Open question: how is "`instance_create*`
  returns an instance of its class argument" expressed as a builtin contract the solver consumes?
  The current signature language has no form tying a return type to an argument's ClassRef
  (`instance_create_depth` returns `Value`, `builtins_generated.rs`).
  Related: `with_body.rs:334–351` types `_self` (unknown with-target) and the closure return as
  `Type::Value`, while its comment says this lets "the constraint solver resolve the type from field
  accesses". `Value` is concrete and pre-binds (`constraint_collect.rs:486–488`, `:604–617`), so the
  solver cannot resolve it; per CLAUDE.md the solvable placeholder is `Type::fresh_var()`. Changing
  this changes inference, and interacts with the known `fresh_var()`-always-`InferVar(0)` issue.

- [ ] **Flow-sensitive narrowing** — Narrow types after guards
  (`if (x instanceof Foo)` → `x: Foo` in then-branch). Requires per-block type
  environments rather than the current single `value_types` map (`ir/func.rs:93`).
- [ ] **Flash frontend: class-typed annotations erased to `Value`** — AVM2 bytecode has type
  annotations on locals, parameters, fields, return types. These are not `resolve_type` failures:
  `type_from_name` deliberately maps every named class/interface to `Type::Value`
  (`flash/src/multiname.rs:265–269`), introduced in `adb11ae8` when `Type::Struct(String)` was
  deleted; a test in `multiname.rs` pins `MyClass → Value`. It also maps `"*" | "Object" |
  "Function"` to `Value` (:260), contradicting CLAUDE.md ("a `*`/`Object` annotation is not itself
  dynamic: its type is its producers"). A fix changes emit and inference.
- [ ] **Untyped frontend validation** — Test the inference pipeline against a
  fully-untyped IR (simulating Lingo/HyperCard).

(Removed 2026-10-17: "Remaining `:any` analysis (Flash cc-project, 541 total)" — measured
2026-02-08 against TypeInference/ConstraintSolve/Alloc refinement, all deleted in `485325d5`; `Value`
now emits as `unknown`. NEEDS-RUN to re-measure: `reincarnate check --manifest
~/reincarnate/flash/cc/reincarnate.json`. Also removed: CockTypesEnum `[x]` (code at TS
`emit/class.rs:686–694`); its `null` shims placeholder is tracked under "Remaining `as any`" in the
2026-03-14 audit section.)

### Known Issues

- [ ] **Multi-typed locals** — Some Flash locals are assigned different types in
  different branches (e.g. `race` initialized to `0.0` as a sentinel, then
  assigned `this.player.race()` which returns `string`). Today the HM `join` falls back to the
  declared lower bound or `Type::Value` and never produces `Union`
  (`constraint_solve_hm.rs:181–197`), emitting TS `unknown`. This was previously described as
  "correctly stays Dynamic"; that contradicts Law 4's conflict rule ("otherwise the source
  runtime's kind with explicit conversions"). For Rust emit this is a hard blocker. Open question:
  which rule implements Law 4 conflict resolution here. Candidate shapes listed earlier:
  - **Split into separate variables** per SSA def when types disagree
  - **Enum wrapper** — tagged union for the specific types observed
  - **Sentinel elimination** — recognize sentinel-then-overwrite → `Option<T>`
  - Emit union type annotation (`number | string`) instead of `any`

## API coverage docs: what [x] measures

`docs/API-COVERAGE-FLASH.md` (caveat note, 0b45043b) and `docs/API-COVERAGE-GML.md` (legend note,
44b6fba9) point here.

- [ ] **[x] conflates three things.** (a) An IR runtime body usable by every backend
  (`runtime_bodies.rs`); (b) a handwritten TS placeholder (`runtime/flash/ts/**`,
  `runtime/gamemaker/ts/gamemaker/*.ts` — headed as temporary placeholders to be replaced by IR
  bodies; the only Flash IR body is `add_any`, frontend-flash `runtime_bodies.rs:30-116`) or a
  TS-backend rewrite (e.g. GML `array_push`, `rewrites/gamemaker.rs:964`); (c) "a member with this
  name exists" (e.g. Flash stored fields the renderer never reads). Most `[x]` marks also mean "a
  non-throwing body exists", not "behaviour matches the manual/reference". Both docs implicitly
  assume TS is the only backend. Open question: track status per layer (IR body / backend
  primitive / TS placeholder), per backend, and API-surface vs behaviour-verified as separate axes —
  or some other scheme?
- [ ] **Flash JS-global functions — NEEDS-RUN.** `API-COVERAGE-FLASH.md` "Global Functions":
  `decodeURI*`, `encodeURI*`, `escape`/`unescape`, `isFinite`, `parseFloat`/`parseInt` are `[ ]` but
  probably emit as bare JS globals (`rewrites/flash/scope.rs:183-215` falls through to `Var(name)`).
  Confirm with `emit --dump-function` on a Flash game that uses them, then mark.

### GML API coverage: what [x] measures

- [ ] Same three-way conflation as above for `docs/API-COVERAGE-GML.md`.
- [ ] **The GML coverage file is stale against `runtime.ts`.** It lists `variable_instance_*`,
  `variable_struct_*`, buffers, DS functions, shaders, `instance_(de)activate` and paths as not
  started or type-signature-only, while `runtime/gamemaker/ts/gamemaker/runtime.ts` has bodies for
  most of them. `docs/targets/gamemaker.md` notes this and carries its own table (c42d6589). The
  coverage file needs regenerating, under whatever status scheme the question above settles.

## Flash runtime correctness (2026-10-17 coverage audit)

Runtime-only bugs found while correcting `docs/API-COVERAGE-FLASH.md`. Each is settled by the cited
code plus the AS3 reference unless marked; implementation is mechanical unless a decision is named.

- [ ] **`_getConcatenatedMatrix` composes in the wrong order** — `runtime/flash/ts/flash/geom.ts:579-595`
  walks root→leaf calling `result.concat(local)`; by `Matrix.concat` (geom.ts:297-310, "apply this,
  then m") that applies the root first. Root scaleX=2, x=100 + child x=10 → 110 instead of 120.
  Breaks `globalToLocal`/`localToGlobal`/`hitTest*`. Fix: compose leaf→root (or prepend).
- [ ] **`hitTestObject` compares bounds in two coordinate spaces** — `display.ts` (~336-340)
  compares `this.getBounds(this)` with `obj.getBounds(obj)`. Fix: compare in one common space (stage).
- [ ] **Capture listeners fire at target** — `events.ts:81-103`: `dispatchEvent` runs all listeners
  in phase 2; `_fireListeners` skips capture listeners only in phase 3. AS3: `useCapture`
  listeners run only during capture. Fix: at target, run only non-capture listeners.
- [ ] **`SoundChannel.stop` dispatches `SOUND_COMPLETE`** — `media.ts:77-79`. AS3 fires
  `soundComplete` only on natural completion. Fix: delete the dispatch.
- [ ] **`ByteArray.compress` leaves position 0** — `utils.ts` (~655). AS3 sets position to the end.
  Fix: `position = length`.
- [ ] **`ByteArray` `[]` access reads `undefined`** — `utils.ts:388-389` declares
  `[index: number]: number` with a comment claiming `ba[i]` works; no Proxy backs it. DECISION:
  which mechanism — a Proxy wrapper (as for Dictionary) or an emit-side rewrite?
- [ ] **BitmapData** — `getPixel`/`getPixel32` have no x bounds check; `copyPixels` ignores the alpha
  arguments and does not clip (`display.ts` ~642-695).
- [ ] **Display list errors are silent** — `removeChild`/`getChildAt`/`removeChildAt`
  (`display.ts:524-546`) do nothing on bad input where AS3 throws ArgumentError/RangeError.
  `ADDED`/`REMOVED` are never dispatched (only constants at `events.ts:126,147`).
- [ ] **MovieClip unknown frame label silently stays on the current frame** (`display.ts` ~908-910);
  AS3 throws ArgumentError. Separately, timeline data is not extracted at all (no
  DefineSprite/ShowFrame handling in the crates) — a larger gap.
- [ ] **`Stage.frameRate` is never read** — the loop runs per `requestAnimationFrame`
  (`runtime/flash/ts/flash/runtime.ts:102-117`); the SWF header frame rate is not passed to the runtime.
- [ ] **Bitmap and TextField nodes are never rendered** — the renderer handles only `.graphics` and
  containers (`runtime.ts` ~270-285).
- [ ] **`Loader.load` discards the fetched blob**; `COMPLETE` fires with `content` null
  (`display.ts:1169-1198`).
- [ ] **`Graphics.beginBitmapFill` passes BitmapData to `createPattern`** (`runtime.ts:349-356`) —
  will throw.
- [ ] **`URLLoader`** — `close` is a no-op; `load` ignores data/headers/contentType; BINARY yields an
  ArrayBuffer, not a ByteArray (`net.ts:136-164`).
- [ ] **`FileReference`** — `cancel` is a no-op; `save` JSON-stringifies non-strings (`net.ts:204-215`).
- [ ] **`Capabilities.version` / `playerType` values** — `runtime/flash/ts/flash/system.ts:84`
  (`playerType = "PlugIn"`), `:93` (`version = "Reincarnate 1,0,0,0"`). The AS3 format is
  "PLATFORM MAJOR,MINOR,BUILD,INTERNAL" (e.g. "WIN 32,0,0,0"); games that parse the major version
  (`>= 9` checks) fail on "Reincarnate". Open question: which platform string and player version
  should the runtime report?
- [ ] **`trace` is declared but never defined** — `runtime/flash/ts/globals.d.ts:7` only declares
  it; the backend emits bare `trace` (`rewrites/flash/mod.rs:280-283`, `scope.rs:150`); no
  definition exists in `runtime/flash`, so emitted calls should throw ReferenceError. NEEDS-RUN:
  emit and run a Flash game that calls `trace`. Open question: `trace` is platform/debug output —
  runtime body or backend primitive (console.log on TS)?
- [ ] **(UNVERIFIED) AS3 function-style cast `ClassName(obj)`** —
  `crates/backends/reincarnate-backend-typescript/src/rewrites/flash/scope.rs:219-221` says it
  "returns obj if instance, null otherwise" and emits `asType(arg, ClassName)`. Suspicion, not
  confirmed against a source: AS3 function-style casts throw TypeError #1034 on failure and only
  `as` returns null. If so, this is an emit-changing Law 3 bug. Needs an AS3 reference citation
  before acting.

## Runtime Audits (Evergreen)

These are recurring health-checks, not one-off fixes. Run them periodically and update the "last audited" date.

### Module-level mutable state — last audited 2026-03-09

State at module scope prevents two game instances from coexisting on the same page. Any `let` or lowercase-named singleton `const` at the top level of a `.ts` file is a smell.

```bash
# Top-level let declarations (mutable by definition)
grep -rn "^let \|^export let " runtime/ --include="*.ts" | grep -v node_modules

# Top-level singleton instances (underscore-prefixed names included)
rg -n '^(export )?(const|let|var) \w+(: [^=]+)? = new ' runtime/ --glob '*.ts'
```

(The previous grep `^const [a-z].* = new ` could not match `_`-prefixed names, which is why the
2026-03-09 audit missed the Flash singletons below.)

Known violations as of 2026-10-17 (re-audit):
- `runtime/flash/ts/flash/display.ts` — `_displayState` (:1258), `_timelineFactories` (:1002)
- `runtime/flash/ts/flash/text.ts` — `_textState` (:24)
- `runtime/flash/ts/flash/deflate.ts` — `_deflateState` (:119)
- `runtime/flash/ts/flash/utils.ts` — `_interfaceRegistry` (:78), `_classRegistry` (:137),
  `_traitRegistry` (:208) (see "Runtime Architecture" below)
(`flash/memory.ts` was fixed in `52462ddb` — `FlashMemory` class, created per runtime in
`runtime/flash/ts/index.ts:52`.)

### GML runtime stubs — silent returns audit — last audited: 2026-03-09 (partial)

Many GML built-in stubs added in 2026-02 silently return `0`, `""`, `false`, or `-1` for
functions that require real implementations (collision, path-finding, particle systems,
video, vertex buffers, DS operations, etc.). Per `docs/architecture.md:384` ("unsupported calls
must fail explicitly rather than silently no-op"), these should throw
`Error("name: not yet implemented")` instead of returning wrong values silently.

```bash
# Find suspicious silent-return stubs in GML runtime
grep -n "{ return 0; }\|{ return \"\"; }\|{ return false; }\|{ return -1; }" \
  runtime/gamemaker/ts/gamemaker/runtime.ts | grep -v "// genuine"
```

Re-audit 2026-10-17: most of the earlier partial list now has real implementations in
`runtime.ts` (`mp_grid_create`/`mp_grid_path`, `collision_point/circle/ellipse`, `path_get_length`,
`instance_deactivate_all`, `instance_position`, `instance_furthest`, `ds_priority_create`,
`surface_copy`, `vertex_create_buffer`, `buffer_load_async`/`buffer_save_async`), and
`layer_get_depth`/`layer_x`/`layer_y` now throw. Still silent no-ops:
- [ ] `path_start` (`runtime.ts:4039`) — no-op, path following not implemented
- [ ] `layer_set_visible` (`runtime.ts:3821`) — no-op
- [ ] `matrix_set` (`runtime.ts:3915`) — no-op "in 2D canvas mode"
- [ ] `directory_exists` (`runtime.ts:2829`, `badc4a4c`) — returns `false` ("no filesystem in
  browser; callers use this as a precondition guard"): a silent wrong answer against
  `docs/architecture.md:384`. Open question: was returning `false` an explicit user decision?
- [ ] `tile_layer_delete` (`runtime.ts:4664`) — no-op
- [ ] `tile_set_position` (`runtime.ts:4666`) — no-op
- [ ] `camera_set_view_angle` (`runtime.ts:4976`) — no-op
- [ ] `camera_set_view_target` (`runtime.ts:4984`) — no-op (also `_target: any`)
  Open question for these four, as for the rest of this list: implement, or make them throw like
  their getters (`camera_get_view_angle`/`camera_get_view_target`/`tile_*` now throw)?
- [ ] `draw_path` (`runtime.ts:3160`) — `/* no-op: path system not implemented */`
- [ ] `buffer_get_surface` (`runtime.ts:5027`) — `/* no-op — surface pixel readback not implemented */`
  (the other-docs audit listed these two as throwing; they are silent no-ops at HEAD.)
Silent fabricated values (wrong answer instead of a failure):
- [ ] `sprite_get_name` (`runtime.ts:3234`) returns `` `sprite_${spr}` ``; manual: the asset name
  (same shape as `room_get_name`, tracked under "Straightforward stubs").
- [ ] `string_width` (`runtime.ts:2101`) returns 8 px × length and `string_height` (`:2106`)
  returns 16 ("Approximate — requires canvas font metrics").
- [ ] `event_perform` (`runtime.ts:3098`) dispatches only user (10) and alarm (7) event types;
  every other type silently does nothing.
(`asset_get_tags`/`asset_has_tags`, `file_find_first`/`file_find_next`, `buffer_async_group_end`
now throw — removed as done.)

### Runtime type widening — last audited: (never)

Review runtime files for type signatures widened to silence TypeScript errors from game code (e.g. `string` → `any`, required param made optional). Such changes hide real bugs.

```bash
# Hunt for any-typed params/returns that shouldn't be
grep -rn ": any\b" runtime/ --include="*.ts" | grep -v node_modules | grep -v "Record<string, any>"
```

Audit targets: `runtime/twine/ts/harlowe/`, `runtime/twine/ts/sugarcube/`.

The rule: never widen types to accommodate buggy game code — TypeScript catching game author mistakes is correct behavior.

---

## GML Runtime Stub Remediation — Critical

Audit all `throw Error("X: not yet implemented")` stubs in the GML runtime. For each:
1. **Implement fully** if the function is straightforward (math, string, data structure ops).
2. **Categorize by system** if the function needs design work before implementation.

### Throw-stubs added
- `event_inherited()` — runtime fallback; normally rewritten to `super.eventName()` at compile time. Only hit if backend rewrite doesn't fire (e.g. arrow function context). See `rewrites/gamemaker.rs`.
- `draw_healthbar()` — needs proper canvas 2D rendering with gradient interpolation between mincol/maxcol, background/border drawing, and directional fill.

### Systems requiring design before stubs can be implemented

Re-audit 2026-10-17: several of these now have real implementations in `runtime.ts` — particles
(`part_system_create` :1611, `part_particles_create` :1657; 43 of 44 `part_*` don't throw),
surfaces (`surface_create` :1300), shaders (`shader_set` :1361, WebGL), buffers (`buffer_create`
:2380), cameras (`camera_create` :4970), vertex (`vertex_submit` :3500), ini (`ini_open` :828).
The list below is the original design inventory; check the runtime before treating an item as
unimplemented.

- **Particles** — `part_system_*`, `part_type_*`, `part_emitter_*`. Needs a particle system
  architecture (emitter/type/system hierarchy, integration with draw loop).
- **Surfaces** — `surface_*`. Needs offscreen canvas management, texture lifecycle.
- **Networking** — `network_*`. Needs socket abstraction, async integration.
- **Physics** — `physics_*`. Needs physics engine integration (Box2D equivalent).
- **Shaders** — `shader_*`. Needs WebGL shader pipeline.
- **Buffers** — `buffer_*`. Needs typed ArrayBuffer wrapper with GML's type system (u8/s8/u16/s16/u32/s32/f16/f32/f64/bool/string).
- **Cameras** — `camera_*`. Needs camera/viewport matrix system.
- **Tiles** — `tile_*`, `tilemap_*`. Needs tile layer rendering system.
- **Paths** — `path_*`. Needs path point/interpolation system.
- **Timelines** — `timeline_*`. Needs timeline moment scheduling.
- **Steam API** — throw stubs done in `410bb4a5`. Remaining long-term item: proper
  extension/adapter interface where a browser adapter returns no-op values *opt-in*, not by default.
- **OS/Platform** — `os_*`, `file_*`, `ini_*`, `directory_*`. Needs platform abstraction (browser vs native).
- **3D / Primitives** — `d3d_*`, `vertex_*`, `matrix_*`. Needs WebGL 3D pipeline.

### Known type/emit gaps requiring prerequisite work

- **`int64` bigint**: since `7e9bda9a` the GML translator lowers 1-arg `int64(x)` at the call
  site to `fb.coerce(val, Type::Int(32))` (`translate/ops.rs:787–794`) — a lossy 32-bit truncation
  in the IR itself. The builtin signature returns `Type::Value` (`builtins_generated.rs`), and the
  TS function `runtime/gamemaker/ts/gamemaker/math.ts:125` (`n | 0`) still exists. The correct
  type is a 64-bit integer. Blocked on a design decision: 64-bit integer representation across
  all backends (TS `bigint`, Lua, Rust `i64`, Godot, Kotlin) and how GML arithmetic mixes int64
  with real. Do not close this gap with a widened `number` — that silently loses the upper bits.

- **`string` format lowering**: The multi-arg form `string(fmt, v1, v2, ...)` uses GML
  format-string placeholders (`{0}`, `{1}`, ...). The frontend should lower format-string calls
  to explicit IR string operations at the call site (same pattern as `with`-inlining in Phase
  B/C). The 1-arg form `string(val)` is lowered to `fb.coerce(val, Type::String)`
  (`translate/ops.rs:796–803`, `7e9bda9a`); `to_string_unknown` is registered in core
  (`ir/module.rs`) but not emitted by the GML frontend. Whether that cast reproduces GML's
  real-number formatting is unverified. No IR body is attached to `string` because the stub has
  `has_rest_param: true` — attaching a 1-arg body would silently produce wrong output for
  multi-arg calls (extra args ignored). The correct fix is to lower format-string calls to
  explicit IR at the frontend before any body is attached.

### IR runtime bodies that diverge from the manual (2026-10-17)

- [ ] **`round` uses half-up rounding, GML uses banker's rounding** — `attach_body_round`
  (`crates/frontends/reincarnate-frontend-gamemaker/src/runtime_bodies.rs:801-814`) calls
  `round_f64` → `Math.round` (`crates/backends/reincarnate-backend-typescript/src/lower.rs:563`).
  Manual (`.gml-manual/Manual/contents/GameMaker_Language/GML_Reference/Maths_And_Numbers/Number_Functions/round.htm`):
  "2.5 would be rounded to 2, while 3.5 will be rounded to 4". `Math.round(-2.5)` = -2, and the
  body's comment ("round-half-away-from-zero") is also wrong. Fix (settled behaviour): implement
  round-half-to-even in the body from existing builtins (floor, compare, select) and correct the
  comment; adding a new leaf builtin instead would be a design decision. [unverified] whether
  GM8/GMS1 runners round differently from the current manual. Changes emit.
- [ ] **`string_char_at` returns `""` for index ≤ 0** — `runtime_bodies.rs:1457-1471` subtracts 1
  and calls `string_char_at_str` (JS `charAt`); `charAt(-1)` is `""`. Manual (`string_char_at.htm`):
  "if the given index is equal to or smaller than 0, then the first character of the string is
  returned". Fix (settled): clamp the index to ≥ 1 in the body before subtracting. Changes emit.

### GML real-to-string conversion

- [ ] `crates/frontends/reincarnate-frontend-gamemaker/src/translate/ops.rs:796-803` lowers 1-arg
  `string(x)` to `Cast(x, String, Coerce)`, printed as JS `String(x)` (backend
  `ast_printer.rs:1181-1184`). The manual's conversion rules
  (`.gml-manual/Manual/contents/assets/snippets/String_conversion_rules.hts`, included by
  `string.htm`): reals with a fractional part convert with two decimal places; arrays and structs
  have their own rules. `String(1/3)` = `"0.3333333333333333"`. The generic `Cast(String)` is shared
  across engines, so the GML rule cannot go there (Law 2). Open question: lower GML `string(x)` —
  and implicit real→string in GML concatenation — to a GML runtime body (e.g. a `to_string_gml`),
  or something else? `docs/API-COVERAGE-GML.md` points here.

### Straightforward stubs (implement immediately when encountered)

New runtime library bodies go into IR via `attach_runtime_body` (GML frontend
`runtime_bodies.rs`), not as hand-written TypeScript. Already implemented (removed from this list
2026-10-17): `point_direction`, `lengthdir_x`, `dot_product`, `string_pos`, `string_count`,
`merge_colour`, `colour_get_red` (IR bodies in `runtime_bodies.rs`); `array_*`, `ds_*_create`,
`instance_nearest`, `instance_position`, `instance_furthest`, `room_goto_next`,
`room_goto_previous` (in `runtime.ts`). Remaining:
- Any other math/string/DS/array/colour functions found missing when encountered.
- [ ] **`room_get_name` returns a fake name** — `runtime.ts:3347` (`ab5c22b6`) returns
  `` `room_${room}` `` instead of the room's real name. The runtime already stores names
  (`_roomDatas[i].name`, used at `runtime.ts:1223`). Correct behaviour for valid indices: return
  `this._roomDatas[room].name`. Result for an invalid index: unverified against the GML manual.

---

## Runtime Architecture — High Priority

### Flash runtime: module-level singletons (multi-instance blocker)

All mutable state in the Flash runtime lives at module scope, which means two Flash games cannot run on the same page and a second `createFlashRuntime()` call would stomp on the first. All of the following need to move onto the `FlashRuntime` instance (analogous to how `GameRuntime` was designed from the start).

Done (removed 2026-10-17): drag state (`display.ts` `WeakMap<Stage, …>`), timing, input, audio,
renderer, `memory.ts` (`52462ddb`), Twine platform singletons.

The following four were marked "fixed (2026-03-09)" by `ec27265e`, but no code change was made:
`51b53ed0` (same day) only added `TODO(multi-instance)` comments, with the message "Fixes are
deferred pending emitter changes". They are still module-level at HEAD:
- [ ] **`flash/display.ts` — `_displayState` singleton** (`display.ts:1258`)
- [ ] **`flash/display.ts` — `_timelineFactories` map** (`display.ts:1002`)
- [ ] **`flash/text.ts` — `_textState` singleton** (`text.ts:24`)
- [ ] **`flash/deflate.ts` — `_deflateState` singleton** (`deflate.ts:119`)

### TS backend emits mutable IR globals as module-level `let` (Law 5)

- [ ] `emit_globals` (`crates/backends/reincarnate-backend-typescript/src/emit/mod.rs` ~623-641)
  writes every `module.globals` entry as a top-level binding: `let` when `global.mutable` or
  there is no initializer, else `const`. A mutable top-level `let` is module-level mutable
  state, which CLAUDE.md Law 5 forbids ("No module-level mutable variables. Multiple game
  instances must be able to coexist on one page"). Not previously tracked. Raised by the
  `inform.md`/`director.md` global-variable mappings (see "Planned-engine lifting strategies").
  Open question: where do mutable IR globals live in emitted code — fields on the root runtime
  instance reached through `rt`, another per-instance holder, or something else — and does the
  IR `Global` need to change for that?

### `flash/utils.ts` — module-level class registries (multi-instance, emitter change required)

`_interfaceRegistry` (`Map<Function, Set<Function>>`, `utils.ts:78`) and `_traitRegistry`
(`Map<Function, ClassTraits>`, `utils.ts:208`) — plain `Map`s (strong references, not `WeakMap`;
`_interfaceRegistry` has been a `Map` since `92b221d0`) — are keyed by constructor identity and thus effectively per-game. But `_classRegistry` (Map<string, Function>) is keyed by qualified name string, meaning `getDefinitionByName("com.example::Foo")` would return whichever game registered that name last.

- [ ] **`flash/utils.ts` — `_classRegistry` string-keyed map** (`getDefinitionByName` returns wrong class if two games use the same qualified name). Fix requires the emitter to generate per-runtime registration calls (`_rt.registerClass(Foo)` instead of module-level `registerClass(Foo)`) — non-trivial emitter change. Low priority: Flash games running simultaneously is rare.
- [ ] **`flash/utils.ts` — `_bindCache` WeakMap** — `as3Bind()` caches bound functions globally across all games. Since it's keyed by `(function, thisArg)` pairs which are game-specific objects, no cross-game pollution occurs in practice. Safe to leave.

### `flash/vector.ts` — `Array.prototype` mutation

- [ ] **Prototype pollution** — `vector.ts` adds `removeAt` and `insertAt` to `Array.prototype` (prototype assignments at lines 23–33, `declare global` at 16–21) as a side effect of import. This bleeds across the entire page. Correct fix: either use a typed `Vector<T>` wrapper class (correct but invasive), or at minimum scope the side effect to only apply when the Flash runtime is initialized rather than on module load.

---

## Third-Party Engine Libraries

Many real-world games embed third-party macro/plugin libraries alongside the engine.
These appear as `unknown_macro` warnings (Twine) or unresolved calls (other engines)
but are *not* missing built-ins — they are authored libraries distributed alongside
the game. Each needs to be identified, understood, and either implemented against the
platform layer or stubbed with a clear diagnostic.

**General strategy:** For each library, read its source embedded in the game, understand
its API, and decide:
1. **Implement** — map to the platform layer (e.g. audio library → platform audio)
2. **Stub** — no-op with a runtime warning (purely visual effects, dev tools)
3. **Warn at compile time** — emit a named diagnostic instead of per-call-site noise

**Detection:** During extraction, scan for library registration patterns
(e.g. `Chapel.Macros.add(` in Harlowe, `Macro.add(` in SugarCube) and record
discovered library names + macro lists in `FrontendOutput` metadata. This enables
precise warnings ("uses HAL audio — implement platform audio shim") rather than
generic unknown-call spam.

**Known libraries observed in the wild:** HAL (Harlowe Audio Library) — done; all 7 macros
dispatched in `harlowe/translate.rs:745–749` (entry removed 2026-10-17).

## Format Spec (game_maker_data.ksy)

- [ ] **Submit to kaitai_struct_formats** — PR to `kaitai-io/kaitai_struct_formats`
  under `game/game_maker_data.ksy`. This is the "never RE it again" step — the spec
  is only findable by the community once it's in the format gallery.
  *Low priority — gated on polish (full chunk coverage, fixture-validated, clean doc strings).*
  Also gated on two open correctness questions in the spec itself (see below): CODE entry
  length model and the GMS2.3 discriminator.

- [ ] **CODE entry length model may truncate GMS2.3+ parent code** [unverified]
  `crates/formats/datawin/src/chunks/code.rs:104–135` gives each entry the length "gap to the next
  entry's offset", so a parent at blob offset 0 ends at its first child's offset.
  `game_maker_data.ksy:292–306` ("This gap-based computation is intentional") and :340–345 state
  this model as fact, and the fixture pins it: `v15_shared_blob` (`fixture_tests.rs:748–784`,
  builder `gen_fixtures.rs:1496–1580`) asserts `parent.length == 8` and
  `child.bytecode_offset == parent.bytecode_offset + 8`. `translate/cfg.rs:24` `filter_reachable`
  silently drops branch targets outside the slice. Earlier debug output showed `PushEnv` targets far
  outside entry ranges and tiny stub functions ending in `PushEnv; B` — consistent with truncation
  but not proof. Open question: in a real GMS2.3+ blob, does the parent's code continue after its
  child bodies? If yes, the range model, the ksy docs and the fixture all change (affects every
  GMS2.3+ game), and the right per-entry range model must be chosen. NEEDS-RUN: on a GMS2.3+ corpus
  game, `reincarnate disasm <manifest> --function <last child of a gml_GlobalScript_ blob>` and the
  matching parent; a raw hex dump from `bytecode_offset` across `blob_length` is the cleaner check.
  Related: the `gml_GlobalScript_*` "empty legacy stub" skip (HEAD `lib.rs:930–940`) may be an
  artefact of this truncation, in which case global-scope script code is being dropped [unverified].

(`gml_bytecode.ksy` exists at `crates/formats/datawin/gml_bytecode.ksy` — entry removed
2026-10-17. Note: the v14 opcode numbering it documents is not implemented by the decoder; see the
`decode.rs` entry under "GameMaker — Version-Gating Audit".)

- [ ] **datawin fixture tests (ongoing — goal: 100% format coverage)** — 15 synthetic
  fixtures covering all 20 chunk types now exist in `crates/formats/datawin/tests/fixtures/`
  (57 Rust tests, validated by Kaitai). The goal is complete coverage of every variant the
  format specifies: every field, every conditional branch, every version difference. Keep
  expanding when there's time: GMS2 TXTR entries (currently only GMS1 format tested),
  OBJT with actual events + event actions, ROOM with object instances, physics vertices,
  BC≥17 OBJT `_managed` field, SPRT with multiple tpag entries, multi-entry FONT with
  multiple glyphs, SEQN with GMS2.3+ full entries, etc. Each new case: add builder in
  `gen_fixtures.rs`, regenerate (`cargo run -p datawin --bin gen_fixtures`), add tests in
  `fixture_tests.rs`, update `kaitai_validate.py`. Real-game tests in `tests/read_files.rs`
  still provide broader coverage when run with `--include-ignored`.

(Removed 2026-10-17 as done: CLI project registry (`registry.rs`); feature-gated frontends,
backends and checkers (`reincarnate-cli/Cargo.toml` `[features]`).)

## Future

- [ ] **Flash game icon → favicon** — Phases 1–2 (favicon in scaffold, `icon` in manifest) are done
  (`672ac8a9`), and GameMaker icon extraction is done (`5b76b2df` — the icon comes from the runner
  `.exe`'s PE resources, not OPTN; OPTN contains no icon data; `AssetKind::Icon`). Remaining: Flash.
  Flash icons are regular image assets (DefineBits/DefineBitsLossless) with no semantic distinction
  from sprites; the Flash extractor does not mark any asset `AssetKind::Icon`. Earlier heuristic
  idea: smallest/first image.

- [ ] **Split OPFS out of localStorage backend** — `runtime/gamemaker/ts/shared/platform/persistence.ts` currently bakes OPFS in as a fire-and-forget side effect of localStorage writes. Per the persistence design, OPFS should be its own backend composed via `tee(localStorage, opfs)`. Split into `persistence/localstorage.ts` + `persistence/opfs.ts`, wire with `tee()` in `platform/index.ts`. Twine platform (`runtime/twine/ts/platform/persistence.ts`) is localStorage-only and will benefit from the same split.

- [ ] **Cloud save backends** — Platform persistence interface already abstracts save/load/remove; swapping the backend is just a different platform implementation. Candidates: OneDrive, Google Drive, Dropbox, S3/R2/B2. Design: `platform/onedrive.ts`, `platform/gdrive.ts`, etc., each re-exporting the same persistence interface. Config: deployer switches backend by changing re-export in `platform/index.ts`.

- [ ] **Closure representation gaps** — `Op::MakeClosure` is implemented and used by the SugarCube,
  Harlowe and GML frontends (entry for the representation itself removed 2026-10-17 as done).
  Remaining: (1) Flash closures still use `MethodKind::Closure` + TS lexical closure rather than
  `Op::MakeClosure` (`flash/class.rs:206`; comment at `flash/translate.rs:152–156`) — see "Inline
  closures" below; (2) `CaptureMode::ByRef` is defined (`ir/func.rs:44`) and only compared
  (`rewrites/gamemaker.rs:1632`); nothing constructs it.
- [ ] **`GmlDefaultArgRecovery` doc comments contradict the code** — the pass exists
  (`default_arg.rs:41`). The earlier `[x]` entry said it sets type-matched defaults (`""`/`false`/`0`
  from narrowed `value_types`); it does not: `set_variadic_defaults` always uses
  `zero_for_type(&Type::Value)` = `Float(0.0)` (`default_arg.rs:177`, `:192`), and the comment at
  `:173–176` says type-derived defaults were deliberately removed. Further: `:131` says missing
  args are "`undefined` (GMS2.3+) or 0 (GMS1)" but the code always emits 0.0; `:174` says the param
  type "stays a fresh inference Var", but GML params are seeded `Type::Value`
  (`translate/mod.rs:304`). Open question: does the missing-argument sentinel need to be
  version-gated (`undefined` on GMS2.3+)? Depends on the GMS2.3 discriminator question in the
  Version-Gating section and on how `undefined` is represented in IR.

(Removed 2026-10-17: "cross-function call-site narrowing" `[x]`, "HM solver: Alloc handler
aliased frontend TypeVarIds" `[x]` (fix at `constraint_collect.rs:1003–1013`; its "remaining" notes
named `Type::Var`/`Unknown`, which no longer exist), "CallSiteTypeFlow: union type narrowing", and
"GML fixpoint + CallSiteTypeFlow: instance ID narrowing causes TS2339 spike" — all describe
`CallSiteTypeFlow`/`ConstraintSolve`, deleted in `485325d5`. If a union-typing or `--fixpoint`
TS2339 problem remains it must be restated against ConstraintSolveHM; NEEDS-RUN to re-measure:
`reincarnate check --manifest ~/reincarnate/gamemaker/deadestate/reincarnate.json --filter-code
TS2339`, with and without `--fixpoint` (`main.rs:91–93`).)
- [ ] **Derive `function_signatures` from `runtime.ts` at build time** — `runtime.json` function
  signatures are manually maintained and drift from `runtime.ts` as the source of truth. The fix:
  add a build step (e.g. `bun` script or `build.rs`) that parses `runtime.ts` with `oxc` or
  `ts-morph`, extracts all public method names + parameter/return types, and generates the
  `function_signatures` section of `runtime.json` automatically. The manual entries then become
  the generated baseline; overrides for special cases (e.g. `classref` params) can be a separate
  `function_signature_overrides` map. This eliminates the gap where new runtime methods are
  untyped until someone notices.

- [ ] **Frontend-controlled pass ordering** — `frontend_passes` (`reincarnate-cli/src/main.rs:611,
  799`) are currently appended via `add_pure` (`transform.rs:145`) after the entire topologically
  sorted default pipeline (`from_descriptors`, `transform.rs:161–177`). Frontends should be able to specify where their passes run (e.g.
  "after constraint-solve but before mem2reg"). Current approach works for IntToBoolPromotion
  and GmlLogicalOpNormalize which are fine running last, but won't scale.
- [ ] **LÖVE/love2d backend** (emit Lua files targeting LÖVE 2D framework) — HIGH priority after
  getting CC gameplay working. LÖVE provides game loop, graphics, audio, input — maps well to
  GameMaker's runtime model. Lua is dynamically typed so many IR→TS pain points (union types,
  `any` widening) vanish. Good forcing function for second-backend readiness. Would need:
  `reincarnate-backend-lua` crate, Lua AST types, LÖVE-specific scaffold (`main.lua`, `conf.lua`),
  runtime package in `runtime/gamemaker/lua/` (or shared). Key design question: does the runtime
  port as Lua modules, or do we emit self-contained Lua with inlined runtime?

- [ ] **Twine multi-backend rendering strategy** — Twine output is HTML-centric (DOM nodes, CSS
  styling, `<tw-link>` elements). Web backend (TypeScript) handles this natively. Non-web backends
  (LÖVE, native) need a different approach. Options:
  1. IR captures passage structure semantically (text, link, styled-span, conditional) — each
     backend decides rendering. Harlowe already works this way (hooks are IR nodes). SugarCube's
     wikifier mode processes HTML at runtime — inherently needs an HTML engine.
  2. For non-web: strip HTML, emit plain text + structured menu choices. Loses visual formatting
     but preserves interactivity and story logic.
  3. Embed lightweight markup renderer per platform (e.g., LÖVE text layout).
  Design work needed before implementing a non-web Twine backend.

- [ ] Rust codegen backend (emit `.rs` files from typed IR — **blocked on multi-typed locals**)
- [ ] wgpu + winit renderer system implementation
- [ ] Web Audio system implementation
- [ ] Native binary decompilation (C/C++, DirectX games with no scripting layer) — requires disassembly + decompilation pipeline rather than bytecode decoding; far harder than any current target; no timeline

(Removed 2026-10-17 as done: `reincarnate check` subcommand and `--baseline`/`--save-baseline`
(`checker-typescript/src/lib.rs`; CLI `Check {…}` in `main.rs`).)

## Diagnostics

- [ ] **External type member validation** — 90 member warnings from types
  inheriting Flash stdlib classes. Need structured member metadata from runtime
  type definitions to validate these.

### Discarded AVM2 Metadata

The Flash frontend discards several categories of ABC metadata that could
improve output fidelity:

- [ ] **Exception handler metadata** — `from`/`to` byte offsets,
  `variable_name`, `type_name`. No try/catch in IR yet.
- [ ] **Class flags** — `is_sealed`, `is_final`. [unverified: possibly partly stale —
  `is_sealed` is already read at `flash/class.rs:223`.]
- [ ] **Protected namespace** — Per-class protected namespace for `protected`
  member visibility. [unverified: possibly partly stale — protected visibility already comes from
  the trait namespace kind (`flash/class.rs:385`), though the TS printer maps `Protected` to ""
  (`ast_printer.rs:1582`), and `NsKind::Explicit → Private` (`class.rs:386`) may be wrong for
  custom namespaces such as `mx_internal`.]
- [ ] **Trait metadata annotations** — `[Embed]`, `[Bindable]`, custom.
- [ ] **Trait `is_override` / `is_final` flags** — `override` keyword in TS.
- [ ] **Slot/dispatch IDs** — AVM2 vtable layout, irrelevant to decompilation.
- [ ] **`DebugLine` source line info** — Could emit `// line N` or source maps.

## Flash Output Quality

### Correctness

- [ ] **Complex loop decompilation** — Some while-loop bodies have unreachable
  code after `continue`, wrong variable assignments.

### Optimizations — Safe (no semantic change)

- [ ] **Constant `rand(n)` where n <= 1** — `rand(1)` always returns 0. Only 1
  known instance (PhoukaScene).
- [ ] **Dead store elimination** — Remove assignments whose values are never
  read. Requires liveness analysis.
- [ ] **Condition inversion** — Structurizer sometimes inverts conditions.
  Heuristic to match original branch polarity.

### Optimizations — Requires alias/purity analysis

- [ ] **Cross-side-effect const sinking** — Sink `const v = expr` past
  side-effecting statements when `expr` is provably pure and unaliased.
- [ ] **Method reference inlining** — `const v = this.method; ... v(args)` →
  `this.method(args)`. Only safe if `method` is not a getter.
- [ ] **Field read deduplication** — `this.x` read twice → read once, reuse.

### Optimizations — Requires control flow analysis

- [ ] **Inline closures** — Some Flash closures still fall back to
  `this.$closureN` field references when `compile_closures()` fails to
  compile them (e.g. dynamic features). These should be diagnosed and fixed
  case-by-case. Twine closures are now fully inlined as of `26ecc6a`.

(Removed 2026-10-17 as done: redundant type casts (`strip_redundant_casts`), loop variable
promotion (`match_compound_assign` / `is_var_update`), both in TS `ast_passes.rs`.)

## GameMaker — Version-Gating Audit (HIGH PRIORITY)

`BytecodeVersion` is threaded into `TranslateCtx` (`53e98cbc`, `translate/mod.rs:92`) with
`is_gms23_plus()` (`datawin/src/version.rs:54`) and guards for chknullish/pushref
(`translate/ops.rs:1265–1285`). Remaining work: the per-file items below, where behaviour still
runs unconditionally or the version is not honoured. Applying a version-specific behaviour to the
wrong version can produce silent wrong output.

**What to audit** — the GML frontend (`crates/frontends/reincarnate-frontend-gamemaker/src/`) and
the `datawin` crate:

- [ ] **`lib.rs`** (HEAD) — `gml_GlobalScript_` skip (HEAD `lib.rs:930–940`; added for the GMS2.3+
  migration pattern; no version guard). See also the [unverified] note under "CODE entry length
  model" in the Format Spec section: the "empty stub" diagnosis may be an artefact of truncation.
  Also: FUNC chunk translation, GLOB chunk translation, `scan_code_refs` — all may need version
  guards.
- [ ] **`lib.rs:75–77` (HEAD) silently assumes BC15 when GEN8 has no version** —
  `dw.bytecode_version().unwrap_or(datawin::BytecodeVersion(15))`: the whole frontend (FUNC
  addressing in `build_func_ref_map`, every `TranslateCtx.bytecode_version`) runs as BC15 without
  any report. A fallback that hides a parse failure; correct behaviour is to fail loudly when the
  version is unavailable. Effect limited to files whose GEN8 lacks a version.

- [ ] **v14 bytecode decodes with the v15+ opcode table** (`crates/formats/datawin/src/bytecode/decode.rs`;
  there is no frontend `decode.rs`). `decode(bytecode: &[u8])` (`decode.rs:57`) takes no version
  and always calls `Opcode::from_u8` (`decode.rs:88`, v15+ numbering). `Opcode::from_v14`
  (`opcode.rs:106`) has no callers, so on v14 the Ret byte 0x9D decodes as v15 `Exit`
  (`opcode.rs:37/88` vs `:126`). The doc at `opcode.rs:3–4` ("When decoding v14 bytecode, old
  opcodes are translated to these values at the boundary") is false. `from_v14` also maps
  0x11–0x16 all to `Cmp` (`opcode.rs:122–123`), discarding the comparison kind. Test
  `v14_code_entry` (`fixture_tests.rs:452–474`) checks only the raw byte and never decodes it.
  Fix: decoding must take the bytecode version. Open question: how the v14 comparison kind is
  represented once decoded. A fix changes emit for BC≤14 games only.

- [ ] **`is_gms23_plus()` = `bc >= 17` vs "17 = GameMaker Studio 2.x"** — `version.rs:8` and
  `game_maker_data.ksy:22` describe BC17 as all of GMS2, and the ksy also defines GMS2.3+ as "IDE
  version major >= 2" (`:25`, `:82`, `:292`), which includes GMS2.0–2.2. If BC17 covers GMS2.0–2.2,
  the chknullish/pushref guards (`ops.rs:1265,1282`) and every "2.3+" claim misclassify pre-2.3
  GMS2 games. Open question: what is the authoritative GMS2.3 discriminator (a GEN8 field, a
  chunk's presence, the IDE version string, something else)? No engine source for the BC↔version
  mapping is cited in the repo; a primary source such as UndertaleModTool's version detection is
  needed. Once settled, fix `version.rs`, the ksy, `docs/targets/gamemaker.md` and this section
  together.

- `translate/` (formerly `translate.rs`) — done items removed 2026-10-17: `bytecode_version` on
  `TranslateCtx` (constructed at HEAD `lib.rs:433, 965, 1094, 1215`, `object.rs:149`,
  `with_body.rs:497`), `is_gms23_plus()`, chknullish/pushref guards, Dup swap-mode comment.
  Remaining items still open:
  - [ ] `filter_reachable` (`translate/cfg.rs:24`, called unconditionally at
    `translate/mod.rs:170`) — only needed for GMS2.3+ shared CODE entries
  - [ ] `scan_body_argument_indices` + `argument` captures in with-body — may not apply to GMS1
  - [ ] `InstanceType::Stacktop` (-9) as struct method self-reference — GMS2.3+ construct
  - [ ] `args_count & 0x7FFF` masking — 0x8000 flag meaning differs between versions
  - [ ] Negative instance IDs below -9 (e.g. -16 for `Arg`) — confirm range is version-stable

- [ ] **`object.rs`** — Event type encoding may differ between GMS1 and GMS2; object/event
  structure differences (e.g. `persistent`, `visible` fields, parent indices).

- [ ] **`data.rs`** — Sprite/texture/audio asset structures differ between versions. TXTR
  external textures (GMS2.3+), SEQN/TAGS/ACRV/FEDS chunks — guard against parsing these on
  older versions.

**Action** (remaining): replace implicit version assumptions in the items above with explicit
version guards, once the GMS2.3 discriminator question is settled.

## GameMaker — New Game Failures (discovered 2026-02-22)

Batch-emitting 7 new games from the Steam library exposed several distinct bugs. Resolved entries
were removed in the 2026-10-17 re-audit (argument-in-with 86fa9396; TXTR external textures
6cc82957; PE-embedded FORM / YYC empty chunks 64cdb873 + 2d147f77; sprite bracket notation
9e1b5d7d; pushac capture fb273e7b; GMS1 classref resolution — `GmlClassRefResolve`).

### 4. Forager parse error at EOF

- [ ] **Forager `game.unx` hits unexpected EOF while parsing** — the reader reaches absolute
  file offset 81446624 (= EOF) and attempts a 4-byte read. All top-level chunks parse correctly;
  the failure is inside a chunk's content parser. Likely the CODE chunk bytecode decoder reading
  a function entry whose stated length extends to exactly EOF, then attempting to read past.
  Needs `--dump-ir` + targeted investigation. CookServeDelicious2 reported the same failure.
  [unverified since 2026-02 — needs run: `cargo run -p reincarnate-cli -- emit --manifest ~/reincarnate/gamemaker/forager/reincarnate.json --no-emit`]

### 7. Dead Estate / GML open bugs

- [ ] **GmlLogicalOpNormalize false positive (3 instances: OAdultLevi:98, MainMenu:381, _init.ts:3428)**:
  else_target ≠ merge_target so the guard doesn't fire, but the pattern is still an if-then-else
  not `||`. The underlying problem: frontend passes, including GmlLogicalOpNormalize, are appended
  after the core pipeline (`pipeline.add_pure`, `transform.rs:145`), so they run after
  `ConstraintSolveHM`; replacing a block arg changes the arg's type without the solver seeing it.
  (The entry originally named `TypeInference`, which `ConstraintSolveHM` replaced in 485325d5.)
  Open question: should the pass run before the solver, or should the solver run after it?
  Patching `value_types` inside the pass would be a post-solver type fixup (Law 4).
  [unverified whether the 3 instances still reproduce — needs run: `cargo run -p reincarnate-cli -- check --manifest ~/reincarnate/gamemaker/deadestate/reincarnate.json --examples -1`]

- [ ] **Bool producer flowing into a number-contracted field (3 instances: PassageGate:27, NewCharacterSelect:551, ParentMenu:204)**:
  Game code assigns a comparison result to a runtime field whose contract is `number`
  (e.g. `image_index = y > height/2`). The original proposal, widening the runtime field types to
  `number | boolean`, is prohibited (no widening runtime types to match emitter output; Law 4).
  Open question: under Law 4's conflict rule (contracts win; otherwise the source runtime's kind
  with explicit conversions), what explicit conversion op does the solver emit when a `Bool`
  producer meets a `number` field contract, and what does the GML runtime actually store in
  `image_index` when assigned a comparison result (needs source-runtime evidence)?
  [unverified whether still reproducing — needs run: `… check --manifest …/deadestate/… --filter-code TS2322 --examples -1`]

- [ ] **`return X` / `break` inside `with` does not have GML semantics** — Partly addressed by
  be83c733: an exit PopEnv with the sentinel branch offset now makes the with-body closure return
  the value, and the outer function emits `ret(withInstances(...))`
  (`translate/mod.rs:1085–1126`, `translate/ops.rs:1115–1146`). Remaining Law 3 defects (code at
  HEAD):
  1. `withInstances` (`runtime/gamemaker/ts/gamemaker/instance.ts:65–89`) keeps iterating every
     instance after a callback returns and returns the *last* callback result.
  2. When the body contains `return X`, the outer function returns `withInstances(...)`
     unconditionally (`translate/mod.rs:1124–1125`): post-with code is dropped even when zero
     instances matched, or when the `return` path was not taken.
  3. Normal PopEnv (break) emits `fb.ret(None)` with the comment "withInstances handles loop
     termination" (`translate/ops.rs:1125–1137`), but `withInstances` has no termination logic,
     so `break` inside `with` behaves like `continue`.
  4. A second `withInstances` on the runtime class (`runtime.ts:1015`) is typed
     `callback: … => void` / returns `void`.
  Open question: how is early exit from a with-loop represented in IR and the runtime — the
  closure returns a status the runtime loop acts on, or the with body is inlined as a loop in the
  outer function? (The Phase A/B/C with-inlining commits 4f7d332e/829c15d7/455ce60e may bear on
  this; not settled.)

- [ ] **Undeclared variables — `vNNN` and named vars (TS2304)** — Three sub-patterns:
  1. SSA register names in ternary chains — structurizer's ternary/select lowering doesn't ensure
     all referenced values have declarations in the enclosing scope.
  2. `spd` in with-body (Barnacle.ts:142-143) — linearizer or translator lost the assignment target.
  3. `pass` in controller objects (OAnya*Controller.ts) — same category as `spd`.
  All are correctness bugs — emitted code references variables that don't exist.
  [unverified since 2026-02 — needs run: `… check --manifest …/deadestate/… --filter-code TS2304 --examples -1`]

- [ ] **Object-reference values typed as `number` (TS7053 `v['fieldName']`)** — The original
  premise ("`instance_create_depth` results are typed `number`") is outdated: runtime.json declares
  its return as `"unknown"` (→ `Type::Value`), and `GmlInstanceTypeFlow` rewrites it to
  `Instance(class)` when the object argument is an OBJT GlobalRef. Whether any TS7053 of this shape
  remains, and from which producer, is unknown.
  [unverified — needs run: `… check --manifest …/deadestate/… --filter-code TS7053 --examples -1`]

- [ ] **TS2304: `dynamic` identifier (Dead Estate)** — GML `dynamic` keyword used as an identifier
  in GML 2.3+ struct definitions. Translator emits `dynamic` as a bare identifier which TypeScript
  doesn't recognize. Needs investigation — may be a translator keyword lookup bug.
  [unverified since 2026-02 — needs run: `… check --manifest …/deadestate/… --filter-code TS2304 --examples -1`]

- [ ] **TS2345: OBJT class constructors passed to user scripts whose param is `number`** —
  User scripts whose `argument0` is used arithmetically receive a class reference. (The original
  "future: CallSiteTypeFlow could propagate…" names a pass replaced by `ConstraintSolveHM` in
  485325d5.) This is the same object-index-is-both-classref-and-int question as the
  "GML object indices in arithmetic" entry below.
  [unverified — needs run: `… check --manifest …/deadestate/… --filter-code TS2345 --examples -1`]

- [ ] **TS2552: `sarr` in with-body** — `sarr.length` on `_init.ts:6198` should be `self.sarr.length`.
  Adjacent references correctly use `self.sarr[...]` — one reference dropped the `self.` prefix.
  With-body codegen bug; needs investigation in GML translator.
  [unverified since 2026-02 — needs run: `… check --manifest …/deadestate/… --filter-code TS2552 --examples -1`]

- [ ] **TS2308/TS2300/TS2440: struct constructor / object class name collision in barrel** —
  `_init.ts` exports `function TextEffect(...)` (GML struct ctor) and `objects/TextEffect.ts` exports
  `class TextEffect extends GMLObject`. Same for `___struct___127/128`.
  [unverified — likely resolved: 06a9392b ("IR-level rename for free functions colliding with
  class/global names", message reports TS2308/TS2300/TS2440 → 0) landed 27 min before this entry
  was written (2b775527); the rename was later replaced by NameInterner (fdc4d1f3). Needs run:
  `… check --manifest …/deadestate/… --filter-code TS2308`]

- [ ] **GML object indices used both as class references and as integers (~80 TS2345/TS2322/TS2365, 2026-03-12)** —
  GML object indices are integers; the game uses them in arithmetic (e.g. `return Game - self.cameraX`)
  and in comparisons, while the same values are also typed as class references. Example:
  `getUIMouseX` returns `typeof Game` instead of `number`.
  The original entry named `Struct(ClassName)`, `Dynamic`, `CallSiteTypeFlow` and `ConstraintSolve`,
  none of which exist now (`Type::Dynamic` removed 5b14d1c6; the inference passes replaced by
  `ConstraintSolveHM` in 485325d5). Its proposed fixes — narrow to `Dynamic`, widen Struct→Dynamic in
  the backend, or `as any` casts at call sites — are prohibited (Law 4; no widening, no casts).
  Attempted 2026-03-12: not narrowing in arithmetic operand positions did not help, because the
  class types propagate through field accesses and assignments.
  Open question: what is the solver-level model for a GML object index — a value that the source
  runtime treats as an integer but that also denotes a class (`Instance`/`ClassRef` in current IR)?
  Candidates the evidence does not decide between: a distinct object-index type with explicit
  conversions to number and to class reference, or something else. Needs a design decision.

### 8. RunLoader::step stack underflow on Popz at 0x19c — Dead Estate translation error

- [ ] **`RunLoader::step` fails with `0x19c: stack underflow on Popz`** — The original diagnosis
  ("`compute_block_stack_depths` uses `or_insert`, first path wins") is no longer the code:
  since 59c4c93c `record_depth` takes the minimum depth across predecessor paths
  (`translate/cfg.rs:213–220`). Whether the underflow still occurs is unknown; if it does,
  investigation needs a bytecode dump of RunLoader::step to see which join point has
  inconsistent depths.
  [unverified — needs run: `cargo run -p reincarnate-cli -- emit --manifest ~/reincarnate/gamemaker/deadestate/reincarnate.json --no-emit --dump-function RunLoader`]

### 9. Pushref type_tag layouts collide in a single keyspace

The pushref (`Break -11`) type_tag mapping is version-dependent (UndertaleModTool
`AdaptAssetType`). Since 12b0df33, `build_asset_ref_names` (gamemaker `lib.rs`, ~1653–1710 at HEAD)
registers each asset chunk under **both** the pre-2024.4 and the 2024.4+ tag in the same
`HashMap<u32, String>`, because the game's IDE version is not detected (`crates/formats/datawin`
has no version detection). `generate_asset_ids` (`data.rs:486`) never uses type tags; it only
emits `declare const <name>: number` per asset, so it needs no mapping.

Overlapping tags therefore resolve to the wrong asset kind for one of the two layouts
(index-dependent: only when an index exists in both chunks):
- tag 6: pre-2024.4 SCPT is overwritten by 2024.4+ FONT (inserted later; the 12b0df33 message
  itself notes "[wins at type 6]") — a pre-2024.4 script pushref resolves to a font name.
- tag 5: pre-2024.4 PATH resolves to a script name (PATH is not registered).
- tag 4: 2024.4+ PATH resolves to a background name.
- tag 7: 2024.4+ TMLN resolves to a font name.
- tag 8: pre-2024.4 TMLN resolves to a shader name.
- tags 10/11: 2024.4+ AnimCurve/ParticleSystem resolve to a shader/sequence name.
- tag 13: pre-2024.4 ParticleSystem resolves to a background name.

The `lib.rs` doc comment's "Name collisions are harmless in practice" is unsupported by evidence.
- [ ] Version detection (UTMT `IsVersionAtLeast(2024, 4)` equivalent) so one layout is used.
  Open question: which data.win evidence determines ≥2024.4 (UTMT's detection heuristics need to
  be read; not yet done).

Reference: UndertaleModTool `AdaptAssetType` / `AdaptAssetTypeId` in `UndertaleCode.cs`.

- [ ] **Format spec and translator disagree on tag 0.** `crates/formats/datawin/gml_bytecode.ksy:237`
  documents tag 0 as FUNC; the translator treats tag 0 as OBJT (`translate/ops.rs:1288` "Type 0 =
  OBJT", :1319-1333; `translate/with_body.rs:160,172`; HEAD gamemaker `lib.rs` ~1618-1628). Tags 4
  and 5 have no primary source. `docs/targets/gamemaker.md` carries an open-question bullet
  (c42d6589). Open question: what is the authoritative tag table? Needs a primary source (UTMT's
  `UndertaleInstruction` / GMS runner behaviour) checked against Dead Estate disassembly.

### New game inventory

Error counts are from 2026-03-14/15 and predate the HM solver (485325d5) and later changes.
[unverified — all counts need re-running with `cargo run -p reincarnate-cli -- check --manifest ~/reincarnate/gamemaker/<game>/reincarnate.json`]

| Game | Source | Status |
|------|--------|--------|
| 10 Second Ninja X | `data.win` 134MB | ⚠️ 272 TS errors (2026-03-14) |
| 12 is Better Than 6 | `game.unx` 179MB | ⚠️ 21 TS errors (2026-03-14, was panicking) |
| Cauldron | `data.win` 169MB | ❌ YYC |
| CookServeDelicious2 | `game.unx` 805MB | ❌ EOF parse error in CODE (same as Forager) |
| Dead Estate | `data.win` 192MB | ⚠️ 5 TS errors + 1 translation error (2026-03-14) |
| Downwell | `data.win` 27MB | ⚠️ parses since 6cc82957; error count not recorded |
| Forager | `game.unx` 78MB | ❌ EOF parse error in CODE |
| Just Hit The Button | `data.win` 1MB | ⚠️ 2 TS errors (2026-03-14) |
| Max Manos | `data.win` 47MB | ⚠️ 6 TS errors (2026-03-14) |
| Max Manos 2 | `data.win` 10MB | ⚠️ 30 TS errors (tilemap/skeleton stubs, vNN scoping) |
| MINDWAVE Demo | `data.win` 324MB | ⚠️ ~26k TS errors (runtime API gaps) |
| Momodora RUtM | `.exe` 36MB | ⚠️ PE-embedded FORM parses since 64cdb873; error count not recorded |
| Nova Drift | `data.win` 415MB | ❌ YYC |
| Nubby's Number Factory | `data.win` 66MB | ⚠️ ~77k TS errors (runtime API gaps) |
| Risk of Rain | `game.unx` 34MB | ❌ YYC (empty CODE chunk parses since 2d147f77; no bytecode to translate) |
| Rocket Rats | `data.win` 2MB | ❌ YYC |
| Schism | `data.win` 77MB | ⚠️ 367 TS errors (2026-03-14, was 793) |
| Shelldiver | `data.win` 2MB | ❌ YYC |
| Soulknight Survivor | `data.win` 35MB | ❌ YYC |
| Undertale | `data.win` 5MB | ⚠️ 8 TS errors (6 unreachable + 2 game-author — all wontfix) |
| VA-11 HALL-A | `game.unx` 212MB | ⚠️ 5 TS errors (2026-03-15, was 56; −51 FS_* extension stubs fixed) |

---

## GameMaker — Remaining TS Error Categories (compiler-level)

After runtime function coverage is comprehensive, remaining errors fall into these categories.
These need compiler/emitter/IR fixes, not runtime additions. Resolved categories were removed in
the 2026-10-17 re-audit (`action_if_variable` signature; TS2300 duplicate class names 947feed7;
TS1117 duplicate `data/objects.ts` keys a20941fc; extension auto-stubbing ce7706a7; TS2540 room
setter b825e009).

### 1. GML auto-coercion (TS2345, TS2322) — partially fixed, ~20 remaining across games (2026-03)
GML silently coerces between types: `bool→number`, `number→string`, `string→number`,
`GMLObject→number` (instance ID). The emitted TypeScript has strict types, so these produce
TS2345 "argument not assignable" errors.

**Status**: Phase 4b in `GmlBoolArithCoerce` handles call-site coercion using both internal
(`callee_param_types`) and external (`external_function_sigs`) param types.
`peel_dynamic_coerce` (`bool_arith_coerce.rs:220`) looks through `Value`-typed coerce wrappers
(originally `coerce(val, dyn)`; `Type::Dynamic` is now `Type::Value`) that hid the real arg type.
`Cast(x, Int(64), Coerce)` emits `Number(x)` (`ast_printer.rs`).

**Remaining issues**:
- **GMLObject→number** (instance ID): `this.id` is now typed `GMLObject` (commit `91e327aa`).
  However, zero new numeric-id-misuse errors surfaced because numeric uses of `id` flow through
  `unknown`-typed intermediates — TypeScript never sees comparisons like `GMLObject === -4`.
  A dedicated `InstanceId` type is still needed for full static verification; see open threads.
- **Script calls with wrong arg types**: `SpriteFromName(rt, self, 531)` where param is `string`
  but caller passes number. ~6 errors in 10SecNinjaX.
  [unverified since 2026-03 — needs run: `… check --manifest ~/reincarnate/gamemaker/10secninjax/reincarnate.json --filter-code TS2345 --examples -1`]

### 2. Dangling SSA references (TS2304 `v*` variables) — ~25 errors in Schism/MaxManos2 (2026-03)
Variables like `v17`, `v23`, `v48` appear as TS2304 "Cannot find name". Investigation
(MaxManos2 `funcGAMEenemiesAndObjectsCreate`) shows these are **dangling SSA references**:
values used in block-terminator arguments (e.g. `switch v482, [..., "pentagonFloor" ->
block33(v48), ...]`) but with NO definition instruction anywhere in the IR function.
This is a GML frontend translation bug — the translator created a reference to a value
that was only defined in a different function's scope (or not at all).

**Fix**: Audit `translate_push_variable` / GML bytecode Br/BrIf/Switch emission in the
frontend to ensure all block-argument values have definitions in the current function.
The `v48` in MaxManos2 appears to be a coerce of the constant `1` that should be a direct
constant, suggesting the front end lost track of the value's origin when building block args.
[unverified since 2026-03 — needs run: `… check --manifest ~/reincarnate/gamemaker/maxmanos2/reincarnate.json --filter-code TS2304 --examples -1`]

### 3. Instance ID as number (TS7053) — ~32 errors in Schism, ~2 in Dead Estate (2026-03)
GML instance IDs are numbers that can be used to index into instance fields via
`getInstanceField`. When type inference narrows a variable to `number` (from an instance ID
return), using it as `arr[id]` produces TS7053 "can't index type Number".

**Fix**: Track instance ID types separately from plain numbers (a dedicated `InstanceId` type
in the IR). The original alternative, "widening to `any` when a value flows through both
instance-ID and number contexts", is prohibited (Law 4) and was removed. Design of the type is
open; see the "GML object indices used both as class references and as integers" entry above.
[unverified since 2026-03 — counts need re-running]

### 6. Unresolved function pointers (TS2304 `func_ref_unknown_*`) — Schism
Obfuscated games have function references that can't be resolved to known functions.
These are `func_ref_unknown_0x...` identifiers. 12b0df33 (dual pushref layout registration)
resolved 169 of them in Schism; the remaining count is unknown. Note that the dual registration
itself can resolve to a wrong name (see GameMaker — New Game Failures #9).

**Fix**: Better function pointer resolution in the GML translator. (The original alternative,
"generate stub declarations for unresolved references", would hide unresolved references
rather than fix them and was removed.)
[unverified — needs run: `… check --manifest ~/reincarnate/gamemaker/schism/reincarnate.json --filter-message func_ref_unknown`]

---

## GameMaker — Runtime Platform Layer (HIGH PRIORITY)

Audio (f22d1dab), surfaces (7b0262b3), shaders/GPU (09925c7b) and particles (2b0e1707) are
implemented. Remaining throwing stubs in these families (`surface_save`, `surface_save_part`,
`view_get_surface_id`, `part_particles_count` — runtime.ts:4876, 4877, 4994, 4951) are tracked
under "Codebase-Wide Correctness Audit — 2026-03-15" Track 1.

### GML Simulation Correctness Bugs (found 2026-03-09 audit)

**Built-in motion model is wrong (implemented in a44af339, `runtime/gamemaker/ts/gamemaker/room.ts:51–75`):**

- [ ] **`speed`/`direction` are not coupled to `hspeed`/`vspeed`.** In GML, setting `speed` or
  `direction` updates `hspeed`/`vspeed` and vice versa. Here all four are plain fields
  (`object.ts:40–46`) and the motion step builds movement only from `hspeed`/`vspeed`
  (`room.ts:53–58`), then overwrites `speed` from them. Code that sets only `speed`/`direction`
  gets no movement and has `speed` reset to 0 — e.g. `action_create_object_motion`
  (`runtime.ts:4492`: `inst.speed = speed; inst.direction = dir;`).
- [ ] **Friction step reuses the overwritten `hs`.** `room.ts:66` assigns `hs = cos(atan2(-vs, hs)) * spd`
  and then computes `vs = -sin(atan2(-vs, hs)) * spd` with the *new* `hs`. Both components must
  use the direction computed from the original `hs`/`vs`.
- [ ] **[unverified] Event order.** `room.ts:51` says motion runs "before begin-step, per GML
  semantics", and alarms run before begin step (`room.ts:35–47`). Not checked against the GML
  manual's documented event order.

**WARN — `clipboard_get_text()` returns stale internal cache:**
Only updates from `clipboard_set_text()` calls within the game (`runtime.ts:3320–3323`). External
clipboard content (e.g. user copying a save code from elsewhere) is never read.
`navigator.clipboard.readText()` is async — needs a pre-fetch mechanism or async init path for
games that use clipboard save codes.

- [ ] **Implement `clipboard_get_text()` with async clipboard read + cached result**

**WARN — `collision_circle` ignores `prec=true`:**
Uses AABB-vs-circle test regardless of the `prec` parameter. When `prec=true`, GML uses
pixel-precise sprite masks. Documented in source (`runtime.ts:2557`, 5c2bb7e2); still unimplemented.

- [ ] **Implement pixel-precise `prec=true` for `collision_circle`**

**DECISION — field access on mixed-type values loses type info (under the HM solver):**
The original entry described `type_infer.rs` `infer_result_type` returning `Dynamic` for
`GetField` on a `Union`. That code is gone (`type_infer.rs` deleted in 485325d5; `Type::Dynamic`
removed in 5b14d1c6). Today `GetField` emits a `HasField` constraint
(`constraint_collect.rs:737–742` at HEAD), and the unifier collapses any `Union` operand to
`Value` (`constraint_collect.rs:364` at HEAD: `(Type::Union(_), _) | (_, Type::Union(_)) => Ok(Type::Value)`).
Open question: is collapsing a union to `Value` at unification the correct join, or must the
solver keep the union so a field read over union members resolves per-member? If the collapse is
correct, delete this entry; if not, it is a solver change, not a `GetField` arm.

## GameMaker Frontend

### Other GML Logic Bugs Found in Bounty Comparison

- [ ] **`save_game` missing INI writes** — The following fields are not written to the save file:
  `name`, all `a_*` appearance fields (`a_eye_color`, `a_skin_color`, `a_height`, `a_weight`,
  `a_hair_color`, `a_hair_length`, `a_hair_straightness`, `a_hair_style`, `a_other`, `a_racial`),
  `o_prostitution`, `o_self_defense`. Reference is `~/git/bounty/scripts/main.js:save_game`.
  [unverified — needs run: `cargo run -p reincarnate-cli -- emit --manifest ~/reincarnate/gamemaker/bounty/reincarnate.json --no-emit --dump-function save_game`]

- [ ] **`roll_d6` hardcoded Y-coordinate** — Reference: `y = 480 - 20 * size` (scales with
  dice size). Emitted: hardcoded `460`. Dice render at wrong Y position when dice size ≠ 1.
  [unverified — needs run: same command, `--dump-function roll_d6`]

- [ ] **Stats::create broken advantages/inventory loop** — The loop initializer in create()
  emits `i = i < 20` (assigns boolean comparison result to counter) instead of the loop
  running properly. All 20 advantages slots and inventory entries may not initialize correctly.
  Also missing: `negotiate_*` fields (6 bool fields), `o_prostitution`, `o_self_defense`,
  and all 12 `a_*` appearance fields. Also missing `user0()`/`user1()` events and debug
  `keypress70`/`keypress72`/`keypress76`/`keypress77` handlers.
  [unverified — needs run: same command, `--dump-function Stats`]

- [ ] **Location::create scroll condition inverted** — Reference: `if (i > 440)` sets
  `scroll = true` and skips destroying LocationScroll; `else` destroys LocationScroll.
  Emitted: condition is `<= 440` (inverted) and `scroll` is set to 1 unconditionally after
  the branch. Also text width for scale computation is 380 instead of 390.
  [unverified — needs run: same command, `--dump-function Location`]

- [ ] **Location::step/draw debug check missing** — Reference: `if (instance_exists(obj_location_scroll) && obj_stats.debug)` before drawing debug overlay. Emitted: missing the `&& obj_stats.debug` guard.
  [unverified — needs run: same command, `--dump-function Location`]

- [ ] **DECISION — cross-object writes inside `with`-bodies reported as going to `_self`** —
  Reported symptom: `EquipReader::step` (`_self.type = _self.type` → should be `this.type = _self.type`),
  `RaceReader::step` (`_self.advantage = _self.number`), `OptionsReader::step` (`_self.type = _self.number`),
  `MainLocMain::step` (`_self.no_use = 1`).
  The original diagnosis ("the with-body translator doesn't distinguish `InstanceType::Other`")
  is contradicted by the code: c956f800, which predates the entry, captures the outer self as
  `_other` when the body uses `InstanceType::Other` (`translate/with_body.rs:218–227, 366–391`).
  The headline example `obj_race_reader.advantage = …` is a write through an object index, which
  goes through `GameMaker.Instance.getOn`/`setOn` (`translate/variable_access.rs:141–153, 192–201`),
  not through "outer self", so the proposed fix (`captured_self.field`) does not apply to it.
  Open question: does current emit still produce the `_self.*` writes above? If yes, the root
  cause must be re-diagnosed from the bytecode of those four handlers.
  [unverified — needs run: same command, `--dump-function RaceReader` (and EquipReader, OptionsReader, MainLocMain)]

- [ ] **GeneralGotoMain::step missing debug mode cleanup** — Reference sets `obj_stats.debug = false`
  and deletes `obj_stats.alarm[0]` when navigating from the debug room. Both ops are absent.
  Additionally TS has an extra `save_config()` call not in the reference.
  [unverified — needs run: same command, `--dump-function GeneralGotoMain`]

- [ ] **`a && b` reported as compiled to `a ? b : 0` ternary instead of logical AND** — Reported in
  `StoreButton`, `TravelButton`, `TravelMain` in Bounty. The diamond-CFG normalization is
  `GmlLogicalOpNormalize` in `crates/frontends/reincarnate-frontend-gamemaker/src/logical_op.rs`
  (not `rewrites/gamemaker.rs`). The original diagnosis — that the pass misses the 3+ operand
  case where the second guard shares the first's else-target — is contradicted: b1324bf9
  (committed 23 minutes before this entry) handles exactly that shared-else case with a bypass
  block (`logical_op.rs:134–146`). Whether the ternary still appears, and if so why, is unknown.
  [unverified — needs run: same command, `--dump-function StoreButton` (and TravelButton, TravelMain)]

### GML `static` variables run their initialiser on every call (Law 3) (2026-10-17)

- [ ] `isstaticok` (0xFFFA) is lowered to a constant `false` and `setstatic` (0xFFF9) is a no-op
  (`crates/frontends/reincarnate-frontend-gamemaker/src/translate/ops.rs` ~1250-1258;
  `crates/formats/datawin/gml_bytecode.ksy:228` "pushes false (static init not yet done)"), so a
  function's static initialiser block runs on every call. The GameMaker manual (Static_Variables)
  says static initialisation runs once per function. `docs/targets/gamemaker.md` "Frontend
  completeness — GMS2.3+" carries an open-question bullet. Open question: how does the IR
  represent a per-function persistent static and its init-once guard? Law 5 bars module-level
  mutable state, so the storage has to hang off the runtime instance somehow. No design exists.

### Boolean / Short-Circuit Detection (open)

- [ ] **Numeric booleans: `=== 1` / `=== 0` instead of boolean tests** —
  GML compiles `if (self.active)` as `push self.active; pushi 1; cmp.eq; bf`.
  Requires heuristics to identify fields only assigned 0/1/true/false across
  all functions, then replace `=== 1` with bare test and `=== 0` with `!`.

- [ ] **Enum detection (string and numeric)** — Many GML games use string
  constants as enum values. Could extract into `const` objects during type
  inference. The reference code uses `Advantages.none`, `MouseButtons.pressed`,
  etc., showing these were originally named constants.

### Runtime Signature Verification Against GML Docs (HIGH PRIORITY)

The proposed tooling exists: `scripts/gml-manual-sigs.ts` (with `--diff` against `runtime.json`,
bab61d6b) and `tools/gen-gml-builtins`, which generates `builtins_generated.rs` from the manual
HTML (96a1ca8a).

Open question: has the `gml-manual-sigs.ts --diff` output against `runtime.json` been triaged?
If yes, delete this entry; if not, the remaining work is triaging that diff (known-wrong
examples at the time of writing: `action_if_variable`, guessed `psn_*`/`xboxone_*` param counts;
platform functions without public docs need manual triage).

## Eliminate `any` from Emitted Code and Runtime (HIGH PRIORITY)

`any` is unacceptable in emitted TypeScript and runtime code per CLAUDE.md. Current
producers of `any` (verified 2026-10-17 at a04d1f37):

### TS backend (`crates/backends/reincarnate-backend-typescript/src/types.rs`)
- `Type::ClassRef(_)` → `any` (:127), with a comment saying ClassRef values "are always widened
  to `as any` at their use sites"
- `Type::Array(_)` → `any` in the Flash mappings (:175, :190, :261, :291)
- AS3 `Class`, `XML`, `XMLList` → `any` (:36, :40, :196, :236, :239, :267, :273)
- AS3 `Object` → `Record<string, any>` (:32, :233, :270)

### Runtime
- `runtime/gamemaker/ts/gamemaker/runtime.ts`: 183 lines containing the word `any`, e.g. the
  `action_create_object*` params (:4490–4494) and `withInstances`' `new(...args: any[])` (:1016)
- `runtime/gamemaker/ts/runtime.json`: 8 `"any"` signature entries

Already removed: `GMLObject`'s `[key: string]: any` index signature (ba08b311); `global` is typed
`GMLObject` (runtime.ts:225). Untyped GML values emit as `unknown` (`Type::Value`, types.rs:157),
not `any`.

[unverified — needs run] whether `argument0: any = 0.0` or `(this as any)` patterns still appear
in emitted GML output: emit Dead Estate and grep the output.

### Strategy
Replace `any` with:
- Specific types where inference can determine them
- `unknown` where the value truly is unknown (requires narrowing at use sites)
- Union types for known finite sets of types (e.g. `number | string | boolean`)
- Generics for container patterns (e.g. `ds_map`, `ds_list`)

## Custom Type Checker

Currently `reincarnate check` runs `bunx @typescript/native-preview` (tsgo) on the emitted output
(`crates/checkers/reincarnate-checker-typescript/src/lib.rs:25–30`). We want a high-quality,
general-purpose type checker that operates on the IR (not emitted code), since TypeScript is not
our only backend:
- Catch arity mismatches, missing functions, and type errors before emission
- Backend-agnostic — validates IR-level types, works regardless of target language
- Engine-agnostic — engine-specific coercion belongs in IR transforms, not the checker
- Existing IR-level diagnostics: RC0001–RC0006 and RC1001–RC1005
  (`crates/reincarnate-core/src/pipeline/checker.rs`); the general IR type checker does not exist

Prior art: [crescent](https://github.com/rhi-zone/crescent) (`~/git/rhizone/crescent/`) — our own Lua type checker (useful reference for type-checking algorithms and infrastructure).

## IR Architecture

### Class Representation Audit (HIGH PRIORITY)

The IR's class-level types have accumulated design debt. A dedicated audit session should
review these holistically rather than fixing them piecemeal:

- **`StaticField.default: Option<Constant>`** — Only represents compile-time literals.
  Non-constant initializers (constructor calls, method calls) live in a separate cinit
  `Function` body. The emitter should at minimum inline simple cinit assignments as field
  initializers (`static HUMAN = new CockTypesEnum(...)`) instead of emitting a `static { }`
  block. Question: should the IR carry richer initializer info, or is this purely an emitter
  pattern-match?
- **Instance fields in `module.types`, static fields on `ClassDef`** — Instance fields live in
  the `TypeDecl::Object` for the instance-side TypeId (`StructDef` storage / `struct_index`
  removed in 8d0df4ea); static fields remain on `ClassDef.static_fields`
  (`crates/reincarnate-core/src/ir/module.rs:379`). Open question: should static fields move to
  the `classref::Foo` `TypeDecl::Object` so both sides of a class are described by `module.types`?
- **Flash-specific fields on engine-agnostic `ClassDef`** — `is_interface`, `interfaces`,
  `is_dynamic`, `zero_initialized`, `needs_index_signature` (`module.rs:382–405`) are Flash
  concepts on a core type. Law 2 violation? Or are these general enough to justify?
- **cinit as `Function` with `MethodKind::StaticInit`** — Is a method body the right
  representation for class-level initialization, or should it be a distinct concept?

### IR Invariant Violations (found 2026-03-09 audit)

- [ ] **`FunctionBuilder::br()` / `br_if()` only warn on arg count vs target block param count.**
  Since 59c4c93c a mismatch prints a `WARN` in debug builds only
  (`crates/reincarnate-core/src/ir/builder.rs:580–620`); release builds accept it silently, and
  there is no assertion and no IR verifier pass. A mismatch causes index-out-of-bounds panics or
  wrong-value assignments when `branch_assigns()` zips params with args during structurization.
  The warning text and comment also name a GML-frontend function (`compute_block_stack_depths`)
  inside core.

- [ ] **`ValueId`s are unscoped — a value from function A can be silently embedded in function B.**
  `ValueId` is a plain `u32` newtype with no function-scope binding. If a frontend accidentally
  passes a foreign `ValueId` into `fb.br(target, &[foreign_id])`, it silently accesses the wrong
  value (or an in-range-by-coincidence value). Consider a debug-mode `FuncId`-tagged `ValueId`
  wrapper, or at minimum document this invariant as caller responsibility and add a verifier check.

- [ ] **`null_sentinel_values` is `#[serde(skip)]` — lost across IR serialization.**
  If IR is ever serialized post-Mem2Reg (e.g. for incremental builds, caching, or `print-ir`
  roundtrip), sentinel information is lost and the emitter would emit spurious null-initialization
  assignments. Not a current bug (no serialization roundtrip of transformed IR exists), but
  the field should either be serialized or the sentinel logic should be reconstructable from
  the IR itself.

## Twine Frontend

- [ ] **Passage rendering strategy** — Implement `passage_rendering`
  manifest option (`auto`/`compiled`/`wikifier`). In `wikifier` mode,
  Rust emitter emits passage source as string constants instead of compiled
  functions. `auto` mode scans scripts for `Wikifier.Parser` references.
  Not implemented (no code references `passage_rendering`). **Open question
  (user decision):** does emitting passage source as strings for the runtime
  Wikifier fall under the CLAUDE.md prohibition on bundling an existing
  interpreter, or is it an accepted fallback for games that call
  `Wikifier.Parser` themselves?

### SugarCube Runtime Errors (DOL)

- [ ] **User script eval failure / user scripts are not translated** — Every
  `:: JavaScript` user script is emitted as a single string constant passed to
  `SugarCube.Engine.eval(...)` (`translate_user_script`,
  `crates/frontends/reincarnate-frontend-twine/src/sugarcube/translate.rs:2499`),
  which the runtime runs via `new Function` (`eval()` in
  `runtime/twine/ts/sugarcube/engine.ts:575`). For DoL this is ~45k lines in one
  eval; if it fails (SyntaxError or runtime error), all subsequent
  `window.X = X` assignments inside it are lost — `resolve("allClothesSetup")`
  returns `undefined`, and `get("NPCNameList")` in `widget_npcPregnancyUpdater`
  returns `undefined` because StoryInit didn't complete. `eval()` splits
  SyntaxError vs runtime errors in its console logging (`[evalCode]` log tag) —
  the root cause in DoL has not been observed (**needs testing in a browser**).
  **Open question (user decision):** should Twine user scripts be translated to
  IR like passage JavaScript (which is already parsed with oxc), or is runtime
  eval of story JavaScript an accepted boundary? The earlier fix directions
  ("split into smaller eval chunks", "find the failing pattern") keep the eval
  model, which conflicts with the CLAUDE.md goal that emitted code is the
  artifact. Phase 3 type inference and Phase B direct-call resolution below
  depend on this answer.
  `<<script>>` takes the same route: `lower_script` emits `SugarCube.Engine.eval(code)`, run by
  `engine.ts` `eval` (`new Function`) and `Scripting.evalJavaScript/evalTwineScript`; backend test
  `rewrites/twine/sugarcube.rs` `passthrough_engine_eval` pins it. `docs/targets/index.md` "Rules
  for Every Lifting Strategy" says source-language material, JavaScript included, is lowered into
  the IR and never carried through; both index.md and `sugarcube.md` (Format, `<<script>>` row) now
  mark this Open (705226be, 0ebb67a7). The same frontend already lowers `<<run>>` and expressions
  with oxc (`lower_raw_statement_str`, `lower_oxc_expr`). Open question: tracked violation to be
  removed, or accepted exception? If removed, is that oxc lowering route A of "JavaScript as a
  source language" (Planned-engine lifting strategies)?

### SugarCube Translator Bugs

- [ ] **CRITICAL: eliminate per-function runtime service aliases** — Every exported function
  emits one `const SugarCube_X = _rt.X;` line per stateful system module it uses
  (`runtime/twine/ts/runtime.json:3–11` marks 9 modules stateful: Setup, State, Output,
  Navigation, Engine, Audio, DOM, Input, Widget). Collected in
  `crates/backends/reincarnate-backend-typescript/src/emit/imports.rs:141–151`, emitted in
  `emit/class.rs:373–377`. These aliases are unnecessary — all call sites
  should use `_rt.State`, `_rt.Output`, etc. directly. The aliases add noise to every function,
  make diffs harder to read, and cause TypeScript to allocate extra locals for every call frame.
  Fix: emit `_rt.State.get(...)`, `_rt.Output.break()`, etc. at every call site; drop the
  alias-emission block entirely. This is a TypeScript backend emitter change.

- [ ] **Multi-value `<<case>>` joined with bitwise OR** — `lower_switch_chain`
  (`crates/frontends/reincarnate-frontend-twine/src/sugarcube/translate.rs:2019–2045`,
  introduced in 6477513e) combines the per-value equality tests of a multi-value
  `<<case a b c>>` with `self.fb.bit_or(prev, eq)`. SugarCube 2.36.1 (bundled in the DoL
  HTML) matches a case with `this.payload[i].args.some(val => val === result)` — a logical
  OR. Emitted DoL shows the defect: `((v280 === "alwaysBackToShopButton") | 0) | ((v280 ===
  "color") | 0)` from `<<case "alwaysBackToShopButton" "color" ...>>`. This is the source of
  the DoL TS2447 "`|` on booleans" errors (1610 at last count), previously misattributed to
  game authors: the DoL source contains only 4 `) | (`, all genuine bitwise ops inside an
  md5 helper. Fix: join with `self.fb.bool_or(prev, eq)` (`crates/reincarnate-core/src/ir/builder.rs:572`);
  the operands are already-evaluated `cmp_eq` Bools, so non-short-circuit evaluation is
  equivalent. Changes emit.

- [ ] **Deferred macro bodies run once, inline, at render time (Law 3)** — `<<timed>>`,
  `<<repeat>>`, `<<type>>`, `<<done>>`, `<<stop>>`. `sugarcube/translate.rs` `lower_timed_macro`,
  `lower_done`, and the `"stop"` arm (`self.fb.ret(None)`); `runtime/twine/ts/sugarcube/output.ts`
  `timed_*`/`repeat_*`/`type_*`; `engine.ts` `done_start`/`done_end` (`doneBuffering` is set and
  never read; nothing pushes to `doneQueue`, so `flushDone` never runs anything);
  `sugarcube/macros.rs` `clause_parent` (no `next` clause). SugarCube runs these bodies later
  (after a delay, on each tick, or after the passage renders). `<<repeat>>` clones the rendered
  DOM where SugarCube re-executes the contents; `<<stop>>` returns from the whole passage
  function where SugarCube terminates the enclosing `<<repeat>>`; `<<next>>` is not a clause.
  `sugarcube.md` Display/Miscellaneous rows and "Deferred macro bodies" are marked Open. Open
  question: how is a deferred body represented in IR (callback function value? coroutine?), and
  what does `<<stop>>` lower to?

- [ ] **`undefined` lowered to `null` in `<<case>>` and other parseArgs positions (Law 3)** —
  `sugarcube/translate.rs` `lower_case_arg` (`CaseArg::Null | CaseArg::Undefined => const_null`);
  `crates/reincarnate-core/src/ir/value.rs` `Constant` has no undefined. `<<case>>` matches with
  `===`, so `undefined` and `null` differ in SugarCube. Open question: does the IR get an
  undefined constant, or does this become a runtime-library value? The answer must hold for all
  frontends and backends (Law 2). Related: the GMS2.3+ missing-argument sentinel question under
  "`GmlDefaultArgRecovery` doc comments contradict the code".

- [ ] **`<<createplaylist>>` / `<<createaudiogroup>>` drop `<<track>>` children** —
  `sugarcube/translate.rs` `lower_audio_macro` lowers only the macro's own args and ignores
  clause bodies; `runtime/twine/ts/sugarcube/audio.ts` `createplaylist(name, ...tracks)` /
  `createaudiogroup(name, ...tracks)` expect the tracks.

- [ ] **Stale comment names removed `TypeInference::build_global_types`** —
  `crates/frontends/reincarnate-frontend-twine/src/lib.rs:193-197` (line 195). `TypeInference` was
  replaced by the HM solver in 485325d5. Comment-only fix: describe the current
  `constraint_collect.rs` collection of `GlobalStore`/`ResolveGlobalType` constraints ([unverified]
  exact current mechanism).

- [ ] **`concatUnique(...items: any[])`** — `runtime/twine/ts/sugarcube/extensions.ts:49`; not
  tracked under "Eliminate `any`". [unverified] whether this is the only remaining Twine runtime
  `any`.

### SugarCube Type Inference (Root Cause of TS2571/TS18046)

Phase 1 (`184c090`) and Phase 2 (`e52be15`) — GlobalStore/ResolveGlobalType
cross-passage inference for `State`/`Setup`, array element propagation, use-site
inference — are done. They were written against `TypeInference` and `Type::Dynamic`,
both since removed (HM solver 485325d5; Value/InferVar split).

- [ ] **Phase 3: Struct use-site inference** (DoL 21,709 TS2571 remaining as of Phase 2
  — [unverified — needs run: `cargo run -p reincarnate-cli -- check --manifest ~/reincarnate/twine/dol/reincarnate.json --filter-code TS2571`])
  — Remaining TS2571 in DoL come from state variables that are struct-typed objects
  (e.g. `$navigation`, `$worn`) with nested property chains like `.stack.last()`.
  Producers: DoL user scripts write story variables via `V.x = {...}` and
  `State.variables` (61 occurrences in the DoL HTML; the SC1 `state.active.variables`
  API appears 0 times). `$worn` also has passage-level set sites
  (`<<set $worn to clone($real_worn)>>`, many `<<set $worn.upper to ...>>`);
  `$navigation` has no set site in the source outside user scripts.
  **Open question:** the user-script producers are inside eval'd strings (see "User
  script eval failure" above), so they are outside the analysed program. Unless user
  scripts are translated, are these variables honestly `Value` (dynamic producers)? The
  previous proposed fix — type them from use-site GetField accesses only — uses
  consumer-only evidence, which Law 4 prohibits.

### SugarCube Bare Identifier Call Resolution

- [ ] **Bare identifier calls go through Engine.resolve instead of direct dispatch** — In
  SugarCube scripts, any bare function call (`foo(args)`) is translated as
  `Engine.resolve("foo")(args)` via `CallIndirect` (translate.rs:403–425).  This is wrong in two cases:

  1. **SugarCube stdlib** (`visited`, `random`, `either`, `tags`, etc.) — These should be
     translated at parse time to typed `SystemCall`s directly.  The translator already has
     all the information it needs; it just doesn't specialize on known identifier callees.

  2. **Compiled game-author functions** — `<<widget>>` definitions and passages are IR
     functions. Functions defined in `:: JavaScript` user scripts are **not**: they live
     inside the `Engine.eval` string (see "User script eval failure"). Any
     `SystemCall("SugarCube.Engine", "resolve", [const_string(name)])` whose result feeds a
     `CallIndirect` should be replaced with `Op::Call(func_id, args)` when `name` resolves
     to a known IR function. [unverified] whether any bare-call target is an IR function
     today; if not, this case has no targets until user scripts are translated.

  **Current workaround**: `LoweringConfig::cast_unknown_indirect_callee` (enabled for Twine,
  `emit/mod.rs:167`) wraps the `Engine.resolve` result in a function-type cast at emit time.
  This suppresses TS2571 but loses all argument and return type information — exactly the
  kind of emit-level cast that masks a real inference gap.
  The same flag also drives a core branch that matches a SugarCube system name:
  `crates/reincarnate-core/src/ir/linear/emit.rs:690-702` checks `system == "SugarCube.Engine" &&
  method == "new" && self.config.cast_unknown_indirect_callee` and wraps a `Type::Value` callee in an
  `Expr::Cast`, commented as avoiding TS2571 for `new (Engine.resolve("DateTime"))()`. That is a
  Twine system name and a TypeScript-diagnostic motivation in core (Law 2), and the cast is a type
  escape (Law 4). Open questions: should this cast be removed together with Phases A–C? Until then,
  where does the engine knowledge belong (a frontend-provided IR fact vs a backend rewrite), and
  what does Twine emit for a genuinely dynamic `new` callee? Needs a design decision.

  **Correct fix order**:
  - Phase A: recognize stdlib identifiers in `lower_oxc_expr` → `Identifier` arm and emit
    typed `SystemCall`s (no IR changes needed). **Attempted and reverted** (commit b24f88d,
    reverted 8f2f055, same day). Reason (session transcript `75196e96-…jsonl`): after a
    fresh emit DoL went from 0 to 14,047 errors — `lower_stdlib_call` built all args before
    deciding whether the name was stdlib, so non-stdlib calls built their args twice and
    corrupted translator temp state; separately 1,697 TS2571 appeared on
    `new (Engine.resolve("DateTime"))()`. Reverted as "too many issues to patch
    incrementally".
  - Phase B: add a link/transform pass that resolves `Engine.resolve(name) → CallIndirect`
    to `Op::Call` for all names present in the module's function table. **Blocked on Phase A**
    (and see case 2 scope above).
  - Phase C: remove `cast_unknown_indirect_callee` once Phase A+B cover all cases in DoL/TRC;
    remaining genuine unknowns (`globalThis` functions not in IR) are the only legitimate
    remaining use of Engine.resolve.

### SugarCube Type Emission Bugs (DoL)

- **`never[]` errors in DoL** — previously attributed to game-author bugs (`[][_namecontroller]
  = x`, `[].pushUnique(...)`, `[].pluck(...)`, `traits: never[]` from inconsistent object
  shapes). [unverified] The cited `[][...]`, `[].pushUnique` and `[].pluck` patterns appear 0
  times in the DoL source and in the current output; `.pluck` calls in the source are on
  non-empty literals. The "game author bug, no fix warranted" verdict is unsupported until
  the actual sites are identified
  [needs run: `cargo run -p reincarnate-cli -- check --manifest ~/reincarnate/twine/dol/reincarnate.json --filter-message "never[]" --examples -1`].

- **`Property '0'/'1' does not exist on type '{}'`** — originally explained as the
  `Record<string, unknown>` object-literal annotation making field reads `unknown`. That
  mechanism is gone: eccac0e7 switched the TS backend to `Record<string, any>`
  (`ast_printer.rs:703,732,1086`; `types.rs:32`) — itself an `any` emission (see
  "Eliminate `any`"). [unverified — needs run whether any of these errors remain:
  `cargo run -p reincarnate-cli -- check --manifest ~/reincarnate/twine/dol/reincarnate.json --filter-message "does not exist on type '{}'" --examples -1`]

### SugarCube Remaining Stubs

- [ ] **Scripting.parse()** — Returns code unchanged (identity function).
- [ ] **L10n.get()** — Returns key as-is. Low impact.
- [ ] **SimpleAudio.select()** — AudioRunner returned is a no-op stub.
- [ ] **Engine.forward()** — No-op (`engine.ts:282`). Not deprecated: SugarCube 2.36.1 defines
  `forward` as `engineGo(1)` (moves forward one moment in history).

### SugarCube oxc Parse Errors

Status as of last measurement: DoL 290→4, TRC 974→0 [unverified — needs run: emit DoL and
count "oxc parse error" warnings on stderr]. Fixed: default-to-Raw, LinkTarget, preprocessor
context (identifiers, property names, object literals), HTML entity decoding (html-escape
crate), UTF-8 preservation in preprocessor, template literal `${...}` preprocessing, `<<run>>`
statement parsing, trailing comma stripping in case values, `settings.x`/`setup.x` and
`[[...]]` case tokens (de9c32bc).

- [ ] **Audio macros receive their whole argument string as one argument** — `<<audio>>`,
  `<<cacheaudio>>`, `<<masteraudio>>`, `<<playlist>>`, `<<createplaylist>>` etc. get
  `MacroArgs::Raw` from the parser, and `lower_audio_macro`
  (`crates/frontends/reincarnate-frontend-twine/src/sugarcube/translate.rs:2199–2203`) lowers
  them via `collect_macro_args`, which turns `Raw(s)` into a single `const_string(s.trim())`
  (translate.rs:2293–2298). The runtime takes discrete arguments
  (`runtime/twine/ts/sugarcube/audio.ts`: `cacheaudio(name, ...sources)` :42,
  `audio(name, action, ...args)` :48, `masteraudio(action, ...args)` :114,
  `playlist(name, action)` :157), so e.g. `<<audio "x" play>>` becomes
  `audio("\"x\" play")` and silently warns "track not found". In the SugarCube 2.36.1 bundle
  these macros have no `skipArgs`, so they use `parseArgs()` token semantics (discrete values:
  track ID, command string, volume). Fix: route them through the `split_case_values()` →
  `MacroArgs::CaseValues` path already used for case values and input macros. Changes emit.
  Also (code reading, not run): the runtime `audio()` takes one track id and one action, where
  SugarCube takes a track-id list and an action list; and `<<waitforaudio>>` lowers to a `Void`
  call of a promise-returning method, so nothing waits on it.

### Harlowe Correctness Bugs

- [ ] **`(sorted: via lambda)` — `$dm's (it)` inside via lambda** — e.g.
  `(sorted: via $players's (it), ...(dm-names: $players))` uses `(it)` as a
  property key inside a `via` lambda. Our translator lowers `(it)` as a variable
  reference. Need to verify `$dm's (it)` translates correctly in lambda context
  (should produce `get_property(dm, it)`).

- [ ] **Story JavaScript silently dropped** — `crates/frontends/reincarnate-frontend-twine/src/lib.rs`
  `extract_harlowe` never reads `story.user_scripts` (only HAL config passages via `hal_audio`), so
  no `__user_script_*` function is emitted and `{userScripts}` in `runtime.harlowe.json`'s scaffold
  is always empty. No diagnostic — contrary to "unresolved is LOUD" and "no consumer may drop
  evidence". `harlowe.md` Format is marked Open (b95bc0da). Open question: emit a loud diagnostic
  now? How Story JS is lowered depends on the SugarCube user-script question above and on
  "JavaScript as a source language".

- [ ] **Macro-name dash mismatch between frontend and runtime (F18)** — `harlowe/macros.rs`
  `normalize_macro_name` (used at `parser.rs:211,574`) strips all non-alphanumerics, while the
  runtime switches on dashed names: `runtime/twine/ts/harlowe/engine.ts` `value_macro`
  (current-date, current-time, rotated-to, some-pass, all-pass, none-pass, sorted-by,
  str-*/string-*, digit-format, dm-*/data-* dashed forms, saved-games), `click_macro`
  (click-replace/-append/-prepend/-rerun), `input_macro` (input-box); `context.ts` `applyChanger`
  (text-colour, text-color, text-style, text-size, text-rotate-z, hover-style, b4r-colour, b4r-color)
  and `applyChangers` (transition-arrive/-depart/-time/-delay/-skip). `translate.rs`
  `lower_changer_as_value` passes the normalized name to `create_changer` for every changer outside
  its explicit builder list and every hook-less changer. Missing even after normalization: `bg`,
  `size`, `t8narrive`, `t8ndepart`, and `rgb`/`rgba`/`hsl`/`hsla`/`text`/`hook`/`hooksnamed`/`gradient`
  in `value_macro`. Effect: dashed changers do nothing when composed with `+`, stored, or passed
  as arguments; top-level dashed value macros return `undefined`; `(input-box:)` renders nothing;
  `click-*` variants act as plain `(click:)`. Blocker: needs one canonical name form shared by
  frontend and runtime; which side owns it is a decision.

- [ ] **Value macros in expression position fall to `Engine.call` (F19)** — `harlowe/translate.rs`
  `lower_call` has no arms for visited, cond, nth, text, current-date, current-time, weekday,
  monthday, monthname, yearday, passages, source, metadata, save-game, load-game, prompt, confirm;
  `engine.ts` `call` warns and returns `undefined`. `(if: (visited: "X"))` is always false;
  `(set: $n to (prompt: …))` sets undefined; `(if: (save-game: "A"))` is always false. The
  `unknown_macro` counts in `harlowe.md` "Correctness status" do not count these. No known blocker:
  `lower_call` should route Value-kind macros the way `lower_macro_as_value` does (subject to the
  F18 naming fix).

- [ ] **Smaller macro-semantics defects (docs/targets audit, code reading, not run).** Evidence is
  the Harlowe 3.3.8 manual (audit's scratchpad `harlowe-manual.txt`):
  - `(weekday:)` returns a number (`engine.ts` `value_macro` `getDay()+1`); manual: `(weekday: ) → String` (:3587).
  - `(link-repeat:)` lowered as `(link-rerun:)` (`emit_macro`/`lower_macro_as_value`,
    `"linkrerun" | "linkrepeat" => lower_link_rerun`; `engine.ts` `link_rerun` clears output before
    each run). Manual: link-repeat appends the hook on each click; link-rerun replaces it.
  - `(alert:)` lowered to `Engine.alert` (`window.alert`); manual lists `(alert:)` as an alias of
    `(dialog:)`, which is lowered via `lower_dialog_macro`.
  - `(source:)` returns the current passage's source (`engine.ts` `value_macro`); manual:
    `(source: Any) → String`, the source code of its argument.
  - `(hook:)` classified as Value (`harlowe/macros.rs`); manual: `(hook: String) → Changer`.
    `value_macro` has no `hook` case. [unverified] `styled(undefined, …)` may throw in
    `applyChangers` (`c.name` on undefined).
  - `(transition-skip:)` argument passed as a hook child: builder `transitionSkip` is not in
    `lower_changer_as_value`'s args-dropping list, so `[arg, ...children]` reaches `context.ts`
    `transitionSkip(...children)`. Effect not run.
  - `(b4r:)` called "third-party" in `harlowe/macros.rs` and `context.ts`; Harlowe 3.3.8 documents
    `(border:)` as built-in with alias `(b4r:)`. `border`, `border-colour`, `border-color`,
    `border-size`/`b4r-size`, `out`, `out-data`, `link-append`, `sequence-link`, `v6m` are missing
    from `macros.rs`.

- [ ] **`(action:)` sets a `data-action` attribute** — `context.ts` `applyChanger` `case "action"`
  (comment: "post-populate wiring would be needed"). Possible conflict with the hard constraint "No
  DOM data attributes as state-passing mechanism". [unverified] whether it counts as state passing,
  since nothing reads the attribute yet.

- [ ] **Unreachable code after `(goto:)`/`(stop:)` (equivalent-exchange, 8 errors)** —
  Code emitted after `goto`/`stop` IR returns is flagged as TS7027 unreachable by
  TypeScript. The structurizer or emitter should suppress statements following a
  guaranteed-terminating call. Alternatively, the frontend should mark blocks after
  unconditional goto/stop as dead and DCE should prune them.
  [unverified — needs run: `cargo run -p reincarnate-cli -- check --manifest ~/reincarnate/twine/equivalent-exchange/reincarnate.json --filter-code TS7027`]

- [ ] **Unresolved temp vars / used-before-assigned (equivalent-exchange, DoL)** —
  Two related TS errors from temp var scoping gaps. Note: DoL is SugarCube, not Harlowe;
  for SugarCube, `init_temp_vars_from_state` (translate.rs:2414) now seeds temps from State
  in block0 and ca0e7c29 addressed closure captures. The `_args`-without-`let` sub-case was
  fixed by the non-block-param `VarDecl` path in `emit_or_inline` (6eadd380;
  `crates/reincarnate-core/src/ir/linear/emit.rs:1090–1105`).
  [unverified — needs run whether the rest remains: `cargo run -p reincarnate-cli -- check --manifest ~/reincarnate/twine/dol/reincarnate.json --filter-code TS2304,TS2454 --examples -1`, and the same for equivalent-exchange]
  - **TS2304 "Cannot find name `_x`"** — `_enemycockz`/`_cockz` (equivalent-exchange),
    `_swarmamounts`/`_arrayClothes`/`_clothing` (DoL): temp vars referenced in passage
    bodies but not declared in scope at the reference site. Likely a closure capture
    ordering problem — the lambda captures the var before its alloc is visible.
    Also: `_slot`/`_tentacleColour`/`_ii`/`_outfit`/`_kylar`/`__part` etc. (21 errors).
  - **TS2454 "Variable `_x` used before being assigned"** — `_hooks`/`_them` (DoL):
    var IS declared (hoisted by `hoist_allocs()`) but has no initializer, and a code
    path reaches the use before the `(set:)` assignment. Fix: initialize hoisted allocs
    to `undefined` (or the Harlowe undefined sentinel) so no path is "unassigned".

- **TS2872 in artifact (game author error)** — `(set: $cond to (cond: ...))` where
  `(cond:)` is used as a value macro. This is a game author misuse of `(cond:)` —
  Harlowe's `(cond:)` is a value macro that picks between two values, not a
  condition object. Reincarnate correctly emits the call; the TS error reflects the
  type mismatch in the source. No fix warranted.

- **TS2363/TS2367 game author comparison errors** — Boolean or type-mismatched operand
  in a comparison that TypeScript rejects. Observed in the-national-pokedexxx (TS2363)
  and equivalent-exchange line 44703 (TS2367: `boolean` vs `number`). Game author errors
  in the original source. No fix warranted.
  [unverified — attribution to game authors not re-checked; needs run: `--filter-code TS2363,TS2367` on the-national-pokedexxx and equivalent-exchange]

### Harlowe DOM Fidelity — `tw-*` Custom Elements

All structural, content, dialog and transition `tw-*` elements are implemented in
`runtime/twine/ts/harlowe/*.ts`; format CSS is extracted to
`assets/styles/format_harlowe.css` and the Harlowe scaffold uses a `<tw-story>` root.

- [ ] **Verify macro-driven elements against real games** — `<tw-verbatim>`,
  `<tw-enchantment>`, `<tw-columns>`/`<tw-column>`, `<tw-meter>`, `<tw-colour>`,
  `<tw-dialog>`/`<tw-backdrop>`/`<tw-dialog-links>`, `<tw-transition-container>` were added
  without being exercised against real games. The corpus already uses them (counts inside
  `<tw-storydata>`): artifact — `(enchant:)` 173, `(meter:)` 430; rogue-time-agent —
  `(dialog:)` 6; the-outlands-anchor-horizons — `(enchant:)` 36, `(verbatim:)` 1;
  `(transition:)` appears in most Harlowe games. Verify output against those.

**Error/debug (skip):** `tw-error`, `tw-debugger`, `tw-eval-*`, etc.

**Data (extraction input only):** `tw-storydata`, `tw-passagedata`, `tw-tag`

---

## Codebase-Wide Correctness Audit — 2026-03-15

Five parallel audit tracks run against the full codebase. Open findings below; resolved items
removed in the 2026-10-17 re-audit (resolving commits cited in that commit's message).

---

### Track 1: Unimplemented runtime functions (throw)

Re-audit 2026-10-17: every function below now throws `"<name>: not yet implemented"`
(`runtime/gamemaker/ts/gamemaker/runtime.ts`; the last silent ones converted in 00dffe5b), so
the silent-stub violation is gone. What remains is unimplemented functionality.

**Layer system:** `layer_get_x`, `layer_get_y` (:3169–3170), `layer_depth` (:3171),
`layer_exists`, `layer_vspeed`, `layer_background_sprite` (:3433–3435), `layer_get_depth`,
`layer_get_visible` (:3819–3820), `layer_x`, `layer_y` (:3822–3823)
- [ ] implement (needs layer state tracking)

**Tile system:** `tile_layer_find` (:4663), `tile_get_x`, `tile_get_y`, `tile_exists`
(:4668–4670), `tile_add` (:4672)
- [ ] implement

**Camera system:** `camera_get_view_angle` (:4975), `camera_get_view_speed_x`,
`camera_get_view_speed_y` (:4980–4981), `camera_get_view_target` (:4983),
`view_get_surface_id` (:4994)
- [ ] implement

**Joystick input:** `joystick_check_button`, `joystick_xpos`, `joystick_ypos`,
`joystick_exists`, `joystick_direction`, `joystick_pov` (:4645–4650), `joystick_has_pov` (:4704)
- [ ] implement

**Path system:** `path_exists` (:3108), `path_end` (:3430)
- [ ] implement

**Particles:** `part_particles_count` (:4951)
- [ ] implement

**Background / sprite / font info:** `background_get_width`, `background_get_height`
(:4640–4641), `os_get_info` (:4902), `font_get_info`, `font_get_texture` (:5008–5009),
`sprite_get_info`, `sprite_get_speed_type` (:5011–5012)
- [ ] implement

**Command-line parameters:** `parameter_count`, `parameter_string` (:3357–3358)
- [ ] implement

**Skeleton / Spine:** `skeleton_animation_get` (:5037)
- [ ] implement

**Sprite creation:** `sprite_add` (:3779)
- [ ] implement (sprite loading from URL)

**Extension stubs:** `extension_stubfunc_real`, `extension_stubfunc_string` (:4710–4711)
- [ ] generic fallbacks for missing extension functions; now throw

**Movement / collision / misc (throwing, previously untracked; 2026-10-17 other-docs audit):**
`place_free`, `place_empty` (:4558, :4561), `move_wrap`, `move_bounce_*`, `move_contact_*`,
`move_outside_*` (:4383–4401), `move_random` (:4409), `script_execute` (:4360), `mp_linear_step`,
`mp_potential_step` (:4570, :4576), `draw_getpixel` (:4688), `file_copy` (:5032), `file_rename`
(:4699), `font_add` (:2114), `font_add_sprite` (:5007), `sprite_replace` (:4414)
- [ ] implement

---

### Track 2: Type Looseness — `any` Is Never Acceptable

Per CLAUDE.md Law 4: no type escape. Every `any` below is open.

**GML `input.ts` event dispatch:**
- [ ] `(obj as any)[id]` / `(obj as any)[id]()` still at `runtime/gamemaker/ts/gamemaker/input.ts:216–217`
  (the earlier "typed intermediate variable" fix covered other sites, not this one).

**GML `runtime.ts` `getInstanceField`/`getAllField`:**
- [ ] **Open question.** 77b5782d (2026-04-12) changed both to return `unknown`
  (`runtime.ts:970`, `:999`) and made the emitter inject `as <type>` casts at each call site
  (`crates/reincarnate-core/src/ir/linear/emit.rs`, `crates/backends/reincarnate-backend-typescript/src/emit/mod.rs`).
  That resolution is itself a cast, which Law 4 prohibits ("no cast … is correct"). Open:
  is the call-site as-cast acceptable, or must field reads carry the solved field type through
  the IR so no cast is needed (and if so, by what mechanism)?

**Flash `events.ts` / `platform/input.ts` — listener parameter `any`:**
- [ ] **Open question.** `runtime/flash/ts/flash/events.ts:26,29,38,49,70` and
  `runtime/flash/ts/flash/platform/input.ts:12,20` use `listener: (event: any) => void`.
  The earlier justification here ("`any` is REQUIRED … the only option") is wrong: per the
  TypeScript 2.6 release notes, `strictFunctionTypes` applies to all function types *except
  those originating in method or constructor declarations*, so a listener declared with
  method syntax is checked bivariantly and accepts `(e: MouseEvent) => void` without `any`.
  (Measured earlier: changing to `unknown` as a function-type parameter caused ~191 Flash CC
  errors — that measurement stands; it does not show `any` is the only option.) Open:
  method-signature bivariance (no `any`, but still unsound), per-event-type generics, or
  another typing — user's call given Law 4.

**Flash `utils.ts`:**
- [ ] `cachedBind<T extends (...args: any[]) => any>` (`utils.ts:26`) — `any[]` in the generic
  constraint; return type could be improved to `Parameters<T>`.

**Flash remaining `any`:**
- [~] `DrawCommand.args: any[]` (`display.ts:52–60`) — renderer reads per-command-kind at
  specific indices; proper fix is a tagged union per command kind. Not done.
- [~] `Sprite/MovieClip [key: string]: any` (`display.ts:762`, `:835`) — AS3 dynamic classes;
  TypeScript index signatures with `unknown` interact poorly with declared properties; not changed.

---

### Track 3: Platform Bypass — re-audit 2026-10-17

See "Platform Interface Redesign". 2026-03-15 counts are superseded. Current non-comment sites
in `runtime/gamemaker/ts/gamemaker/*.ts`:
- localStorage: 0 (routed through `shared/platform/persistence.ts`, 7fd6db33)
- `navigator.*`: 0 (moved to `shared/platform/system.ts` / `input.ts`, 2e815825, 0586af86)
- `performance.now()` / `Date.now()`: 0
- `document.*`: 5 — `runtime.ts:1372` (capture canvas), `:2138` (`window_get_fullscreen` reads
  `document.fullscreenElement` directly although `shared/platform/window.ts` exists), `:3574`,
  `:3577` (video element), `:3772` (temp canvas)
- `fetch()`: 1 (`runtime.ts:2871`, `buffer_load_async`)
- `setTimeout()`: 1 (`runtime.ts:2891`)
- `new Image()`: 1 (`runtime.ts:15`, module-level `loadImage`)

- [ ] Route the remaining `document.*`/`fetch`/`setTimeout`/`new Image` sites through the platform layer.
- [ ] [unverified] Gamepad state is still queried live via `navigator.getGamepads()` in
  `shared/platform/input.ts:33,279–331` rather than read from cached `InputState`. Since this is
  now inside the platform layer, whether it is still a bypass is not settled.

---

### Track 5: Signature Arity / Type Bugs

From `bun scripts/gml-manual-sigs.ts --diff` vs GameMaker Manual (local copy: `.gml-manual/`).

**Wrong signatures (reopened 2026-10-17):**
- [ ] `audio_play_sound_at` — parameter order wrong. Manual
  (`.gml-manual/…/Audio/audio_play_sound_at.htm`): `(index, x, y, z, falloff_ref, falloff_max,
  falloff_factor, loop: Boolean, priority: Real, [gain], [offset], [pitch], [listener_mask])`.
  `runtime.json:941` has 8 `number` then `boolean`; `runtime.ts:1550` has
  `(…, _min, _max, _priority: number, loop: boolean)` — GML `loop` lands in `_priority` and
  `priority` is read as `loop`. 029e44ab ("now 9 matching runtime.ts impl") matched the runtime,
  not the manual. Correct: 8th param `boolean` loop, 9th `number` priority, then 4 optional
  numbers — in both runtime.json and runtime.ts.
- [ ] `shader_set_uniform_f` / `shader_set_uniform_i` — manual:
  `shader_set_uniform_f(handle, value1 [, value2, value3, value4])`. `runtime.json:5137,5151`
  have exactly 2 params, so 3–4-value calls (as in the manual's own example) don't match.
  Correct: handle + value1 + 3 optional values.

**Variadic functions treated as fixed-arity:**
- [ ] `choose(v1, v2, ...)` — `runtime.json` `{"returns": "unknown"}`; tracked under the
  stdlib-bodies list ("`choose` blocked on varargs").
- [ ] `median(...)` — see the `**median**` entry in the stdlib-bodies section (the "requires
  sorting" blocker no longer holds; the real blocker is varargs).
- [ ] `script_execute(script, arg1, arg2, ...)` — `runtime.json` `{"returns": "unknown"}`, no
  params; should be `(script: number, ...args)`; return type depends on the callee.

**Remaining `any` in `runtime.json`** (Law 4):
- [ ] **Phase 7 (deferred):** `__NewGMLObject__`, `__NullObject__`, `__This__`, `global`,
  `other`, `getInstances`, `getInstancesOf` — the 8 `"any"` occurrences; pending instance/scope
  type resolution.
- [ ] 15 `"any[]"` occurrences, previously untracked: `__NewGMLArray__`, `array_copy` (×2),
  `array_delete`, `array_insert`, `array_shuffle_ext`, `array_sort`, `matrix_build`,
  `matrix_multiply` (×3), `matrix_set`, `matrix_transform_vertex` (×2), `video_draw`.

**Partial-implementation stubs:**
- [ ] `array_shuffle` / `array_shuffle_ext` — no IR body; handwritten TS at `runtime.ts:1256–1263`
  (listed in `stateful_funs.rs:76–77`). Gaps against the manual
  (`.gml-manual/…/Variable_Functions/array_shuffle.htm`, `array_shuffle_ext.htm`):
  - `array_shuffle` must return a *new* array (of the range's length when offset/length given)
    and leave the input untouched; the runtime shuffles `arr` in place and returns it.
  - `array_shuffle_ext` shuffles in place and returns N/A; runtime returns the array,
    `runtime.json:749` types it `(any[]): void` with no offset/length params.
  - `offset`/`length` (including negative offset counting from the end) are ignored.
  - `builtins_generated.rs:912`/`:931` default `offset`/`length` to `0.0` with
    "TODO: actual default … must be filled in manually"; the manual's `length` default is
    based on `array_length(array)`, not 0.

**Return type mismatches:**
- [ ] `display_reset` — manual returns Real; `runtime.json:1585` returns `void`.
- [ ] `surface_reset_target` — manual returns Boolean ("Whether the render target was reset
  successfully"); `runtime.json:6541` returns `void`.
- [ ] `buffer_peek`, `buffer_read` — return type depends on `buffer_type` runtime param;
  known limitation requiring dependent types to express precisely — document as such.

**String-or-handle parameters (open question):**
- [ ] db042f34 narrowed `layer_get_visible`'s param from `any` to `"number"`
  (`runtime.json:3861`), but the manual gives `layer_id: String or Layer` ("the layer name as
  a string"), so the string-name producer is now rejected by the contract. Other layer
  functions have the same shape, and `tag_get_assets` takes "String or Array of Strings"
  while `runtime.json` has `["string"]` (its return is `unknown`; manual says Array).
  Open: how does `runtime.json` express "layer name (string) or layer handle" — a union
  notation in the signature format, or a distinct layer-ref type? Then audit every layer
  function for which form it accepts.

---

## Future Backends (POST-PHASE-9 BACKLOG)

After all rewrite phases are complete and the IR is clean.

- **`reincarnate-backend-love2d`** — Lua + Love2D target. Validates cross-language IR design (different calling conventions, no classes, `for` loops over iterables). Shared Lua AST crate (`reincarnate-ast-lua`) if other Lua targets follow (PICO-8, plain LuaJIT).
- **`reincarnate-backend-bevy`** — Rust + Bevy target. Strongest validation of "no TypeScript assumptions in IR" — Rust's type system will reject any emit-form leakage immediately.
- **`reincarnate-backend-godot`** — GDScript or C# target via Godot. Natural GML migration path given similar architecture (nodes/objects, signals, game loop).
- **`reincarnate-backend-android`** — Kotlin/Java target for native Android. Eliminates WebView dependency for JoiPlay-class deployments; pairs naturally with Love2D (Android is a first-class Love2D target).

## Native Strictly-Validated Backend (2026-10-17 DECISION)

Add a non-JavaScript backend (LLVM IR, WebAssembly, or similar) as a validation gate before the pipeline's quality bar is production-ready. **Rationale:** "the entire point is that typescript backend is an excuse for claude to be sloppy" — typescript accepts `any`/`unknown`, structural typing, and output that runs despite type errors, so sloppy emit goes unpunished; a strict native target removes that escape hatch. The pipeline can emit garbage because no stage refuses — the parser silently drops truncated code, frontends take silent fallbacks (`with` → self) and emit `Value` when they give up, the solver force-rebinds conflicts to `Value`, RC0006 doesn't stop emit, and the TS emitter writes `unknown`/lets tsc report errors after the fact. A target whose validator rejects ill-typed or incomplete code makes garbage emission *impossible* rather than something counted afterward. **Bar:** If emit has errors, the compiler has failed.

**Unresolved design questions** (prerequisites, not implementation details):
- How are genuinely dynamic values (`Type::Value`) represented natively?
- Memory management/GC strategy for objects and closures.
- Which runtime bodies must exist in IR (runtime_bodies.rs) before a non-JS target runs anything?
- Which variant (LLVM IR dialect, WebAssembly flavor, other)?

---

## Open threads (session 31 close)

*Open threads from a previous session. Treat as starting context, not instructions — verify relevance before acting.*

### `unknown`-inference gap (likely the highest-leverage thread)

Dead Estate TS2345 was later re-measured as 2101 (see "Dead Estate inference work" item 1 below, which supersedes the ~1877 TS2345 figure recorded at session 31 close); ~31 TS2416 at session 31 close. The dominant remaining cluster appears to be values typed `unknown` where a concrete source-language type should be inferable.

**Why it matters:** the TS `unknown` here is the emitted form of `Type::Value` (named `Type::Unknown` at the time; renamed to `Type::Value` in `7bd1b624`. The separate solver variable `Type::Var` was renamed to `Type::InferVar` in `0bb06399`). `Value` is a concrete, honest type for genuinely dynamic producers; emitting it where the source value has a determinate type is an inference-quality defect. It is also the shared root behind a second observation: when `id` was retyped as `GMLObject` (commit `91e327aa`), zero new numeric-id-misuse errors surfaced — because `id`'s numeric uses flow through `unknown`-typed intermediates, so TypeScript never sees comparisons like `GMLObject === -4`. Improving inference of these values may both shrink the TS2345 cluster AND unlock the static verification benefit the `id` retyping was meant to provide.

**Open question:** Where the `unknown`s originate (frontend translation gap? a specific transform abstaining? builtin signatures registered as `Value`?) — needs investigation before any approach is chosen. The per-commit work this session (`RedundantInheritedFieldPrune` pass, `z` field fix, `id` retyping) removed band-aids and made the genuine inference gaps visible; the error counts now reflect real gaps.

### Possible future API tightening (low priority, noted, not urgent)

The runtime instance-handle APIs (`instance_exists`, `getInstanceField`, `withInstances`, `collision_*`) accept a `number` arm for the object-index (class-as-integer) case (`instance_destroy` no longer does: `runtime/gamemaker/ts/gamemaker/runtime.ts:4198` takes `typeof GMLObject | GMLObject | null`). With instance `id` now `GMLObject`, that `number` arm could potentially be narrowed to only the object-index type for stronger static verification. Uncertain whether worth it; flagged because the `id`-as-`GMLObject` direction makes it conceivable. No action warranted until the `unknown`-inference gap is substantially closed.

---

## Ad-hoc dispatch findings (2026-05-29)

From an ecosystem-wide investigation of ad-hoc dispatch architecture (2026-05-29). The recurring anti-pattern: N parallel dispatch tables keyed on a closed name/enum set where one registry/trait/visitor belongs — strongest tell is DRIFT (parallel tables disagreeing). Each finding names the general mechanism it should have been.

- **I1 — `EngineOrigin`→string match duplicates trait identity.** `reincarnate-cli/src/main.rs:509-514` (`resolve_runtime`) maps `EngineOrigin::{Flash,GameMaker,Twine}` to dir-name strings; the `Frontend` trait has no `runtime_name()`/`name()` method (the `Backend` half correctly uses `backend.name()`). SHOULD BE: a display/dir-name method on `Frontend`/`EngineOrigin`.

- **I2 — `disasm` bypasses the Frontend→IR→Backend pipeline.** `main.rs:1876` guards `if manifest.engine != EngineOrigin::GameMaker` then calls `datawin::DataWin::parse` directly; no `disassemble()`/`bytecode_reader()` on `Frontend`. Judgment note: disasm operates on pre-IR binary, so whether it belongs on the trait is a design call — but the manual `EngineOrigin` guard in CLI is the structural signal.

- **NOT a smell (do not "fix" this):** `find_frontend`/`find_backend`/`find_checker` (`main.rs` ~462, 553, 1033) are feature-gated registry constructors — the correct place for per-type match arms.

---

## Dead Estate inference work — corrected baseline & measurement hygiene (2026-06-05)

*Open threads from a previous session. Treat as starting context, not instructions — verify relevance before acting.*

1. **Authoritative Dead Estate error baseline: TS2345 = 2101, total = 25446 errors** (0 warnings). Reproduced 3× — with a clean `cargo build`, a forced emit cache MISS, and two independent ways of obtaining the total (the `--filter-code TS2345` run header "Showing 2101 of 25446 diagnostics", and an unfiltered `check --examples=0` → "Total: 25446"). This SUPERSEDES other figures used earlier this session: the "~1,877 TS2345" and a transient "763 / 87,279" measurement were both contaminated (stale binary / broken-emit state). Use 2101 / 25446 as ground truth.

2. **Measurement hygiene (the cause of this session's wasted effort):** numbers were repeatedly contaminated by running a STALE BINARY — hand-copied binaries, or `cargo build` no-op'ing while an old binary got run. Durable rules:
   - (a) Always invoke via `cargo run -p reincarnate-cli -- …` so it rebuilds-then-runs; never hand-copy/run `target/debug/reincarnate-cli`.
   - (b) Use `--examples=-1` (the space form `--examples -1` fails clap parsing — `-1` is read as a flag — and exits with empty stdout, which can be misread as "zero errors"). Consistent with the code: `examples: i32` (`crates/reincarnate-cli/src/main.rs:154`) has no `allow_negative_numbers`/`allow_hyphen_values`. [unverified — needs run: `cargo run -p reincarnate-cli -- check --manifest ~/reincarnate/gamemaker/deadestate/reincarnate.json --no-emit --examples -1 > /dev/null; echo $?` vs `--examples=-1`]
   - (c) `emit` cleans `output_dir` (`fs::remove_dir_all`) only on a cache MISS; a cache HIT returns early and skips cleanup, so leftover/foreign files in `out/` survive a cached emit.
   - (d) `check --no-emit` type-checks whatever is on disk and does no cleanup — sharpest footgun for reading stale/foreign files.

3. **Emit cache change (commit `0376151c`):** `emit_cache_key` now incorporates the running binary's mtime instead of a content hash. NOTE: this is a conservative policy (any relink invalidates the cache) but does NOT address the real contamination vector — running a stale binary — since any cache key derived from `current_exe()` describes whichever binary is actually executing. The procedural rules in (2) are the real safeguard. The cache-hit-skips-cleanup hazard in (2c) also remains.

4. **Diagnosis of the `unknown → number` flood** (against the true 2101 baseline; approximate proportions — RE-MEASURE before relying):
   - Dominant sources are unknown-typed script params (`argumentN: unknown = 0.0`, TODO U4) and a smaller slice of genuinely-`Value` builtin returns.
   - A separate large bucket — `this → SpecificType` receiver mismatches (~26% of TS2345) — is a distinct method-dispatch problem, not a `Value` gap.
   - ADR-004's Template/parametric-builtins feature addresses only a small slice (~5–10%); it is NOT the top lever.

5. **Phase 1 done (committed, `fe19f330`):** fixed the gen-gml-builtins HTML parser to match `<h4>Returns</h4>` (no colon); 31 builtins flipped Unknown→concrete; also fixed generator drift (missing `param_lower_bounds` emission). NET Dead Estate impact: ~zero (none of the affected builtins are exercised in ways that surfaced the Unknown on this corpus). Correct fix regardless; helps other corpora.

6. **Phase 2 (U4 param inference) — IMPLEMENTED (correct, but low payoff on this corpus).** The redesign landed in two commits:
   - **Phase 1 (`5ab379d4`, refactor(gamemaker)):** removed the default-literal TYPE FLOOR in `default_arg.rs`. `recover_defaults` no longer overwrites a param's type from its default literal, and `set_variadic_defaults` no longer widens non-scalar arg params to Unknown. The pass now records only the default VALUE; the param type is left as a fresh inference Var. The floor was a "propagate types by guessing" monkeypatch (a default value does not constrain a param's type), so removing it is correct.
   - **Phase 2 (`e48b488c`, fix(core)):** added an evidence-completeness gate to the HM solver's call-site param inference (`constraint_solve_hm.rs`). `ParamEvidence` tracks per-param concrete call-site types, the default, and `saw_unknown`. A freed param narrows only when all contributing call sites are concrete and consistent; incomplete evidence (`saw_unknown`) or a call-site-free param stays free. The default is one piece of evidence, never a floor. Duplicated seeding bodies were extracted into one `seed_param_from_arg` helper (ratchet stayed green for that file).

   **Measured outcome on Dead Estate (pre = `1c5a3b75`; post = `e48b488c`):** TS2345 2101 → 2092 (−9); total 25446 → 25476 (+30). The change RELOCATED unknowns rather than closing gaps: the TS2345 −9 turned into TS18046 +28 / TS2322 +9 / TS2769 +2 — honest surfacing of inference failures, not new defects ("TS error counts are not a goal"). Both phases are correct under the rules; they just do not close the unknown gap on this corpus.

   **Why the payoff is bounded (verified):** of the ~1316 "unknown → X" TS2345 errors, only ~270 are freed `argumentN` params at all. Of the freed-param positions (178 across 133 functions), **~~66% (117)~~ have NO static call sites** — ~~library/dead/dynamically-dispatched functions that call-site inference can never type (honest Unknown)~~. The DOMINANT "unknown → X" source is `self` / `this.<field>` reads typed unknown (hundreds of positions), which U4 never touches. A small genuine residual (~8 positions with all-concrete-literal call sites, e.g. `wave/arg0..2`) is correctly bounded by the `saw_unknown` gate when other call sites pass unknown args.

   > **CORRECTED 2026-06-12 (re-derivation against Dead Estate corpus):** the subset figures above (133 functions / 178 positions) were restricted to TS2345-producing call positions. Full population: **645** `_init.ts` script functions carry `argumentN: unknown` params; **393 (60.9%)** have zero direct call sites in the emitted TS. Of those 393, only **~50 (~13%)** are genuinely dead: 10 embedded GIF-library functions (`gif_std_*`, `format_gif_*`, `read_anon_*`, entry point `sprite_add_gif`) and ~40 dead game scripts (PS5/PSN platform stubs, unused map-gen/draw/audio helpers) — confirmed dead in bytecode (no `Call.i`, no `pushref` at their SCPT indices). The remaining **~343 (87%) ARE called** via mechanisms the pipeline doesn't statically resolve: 258 GMS2.3 anon closures + 50 `___struct___` constructors + 7 named constructors (`ColorSwap`, `cutscene`, `InventorySection`, `OptionsSection`, `OutlineTextSurface`, `SpriteButton`, `Tunneler`) + 5 method()-stored functions + 23 `live_*` hot-reload-framework functions dispatched via `live_call()`. (`script_execute` has zero uses in this game's bytecode.) The "information doesn't exist" conclusion was wrong — the evidence exists in the bytecode and is destroyed or obscured before the solver sees it. Two root-cause defects are recorded below.

   **Corrected invariant (now law in CLAUDE.md, `ad31f37a`):** `Type::Value` (named `Type::Unknown` when this was written; renamed in `7bd1b624`) is CONCRETE — a terminal type, not a free variable. `is_concrete(Type::Value) == true` is correct by design, and the `saw_unknown` gate correctly blocks narrowing a param when any call site supplies a genuinely-`Value`-typed value. An earlier diagnosis this session mislabeled both as "solver bugs"; that framing was wrong — do not re-open it.

   **Deferred prerequisite (multi-call-site UNION narrowing):** a consistent 2+ call-site param emits `Equal(Union([...]), var)`, but `unify`'s `(Union, _) => Value` arm (`crates/reincarnate-core/src/transforms/constraint_collect.rs:361`) collapses it to `Value`. Fixing that arm (its own ratchet check) also unblocks the self/this.field → SpecificType receiver bucket; it is the shared prerequisite.

   CONFIRMED facts to reuse:
   - Intentional-any params (select, `_any` builtins, runtime-library sigs) are STRUCTURALLY EXEMPT because `Module::register_runtime` builds them with EMPTY entry-block params, so the seeding loops (which key off entry-block param ValueIds) never reach them.

   **Next lever:** receiver-typing arc LANDED (item 9 below). Successor lever: TS2339 authored-field inference on now-narrowed receivers (item 10 below).

7. **`@@NewGMLObject@@` constructor erasure — Law 3 behavioral correctness bug (2026-06-12; named-constructor half resolved 2026-08-29).**

   **Resolved for named constructors by `13ba7f4a`:** the GML frontend resolves the GMS2.3+ named-constructor reference and threads it as a leading `MakeClosure(ctor_name, [])` operand; the TS rewrite (`crates/backends/reincarnate-backend-typescript/src/rewrites/gamemaker.rs:857-903`) emits `new <Ctor>(args)` for it.

   **Remaining:** the 50 anonymous `___struct___` constructors in Dead Estate still fall back to `new GMLObject()` — the frontend does not resolve them because they route the constructor reference through a `method()`-bound closure value, not a bare literal (rewrite comment at `rewrites/gamemaker.rs:865-872`, `13ba7f4a` message). Their construction is still erased (Law 3), and their params get no call-site evidence.

   **Open questions:**
   - How should the `___struct___` constructor reference be recovered through the `method()`-bound closure value? This is the same closure/method-var FuncId threading as item 8; is it one piece of work or two?
   - The registration in `crates/frontends/reincarnate-frontend-gamemaker/src/lib.rs` (HEAD ~219-227) still declares `@@NewGMLObject@@` with `params: vec![]`, no `has_rest_param`, and return `Instance(GMLObject)`, while named-constructor call sites now pass a ctor operand plus args. Is that signature intended (the op treated as opaque by inference), or should the registration model the operand/args and the per-constructor return type? Undecided; it affects what the solver sees at every constructor call site.

8. **Indirect-call evidence loss for GMS2.3 closures and method-vars (2026-06-12, HIGH PRIORITY).**

   `CallV` lowers to `call_indirect` with an opaque callee value. `Break.i pushref` resolves the function name (`asset_ref_names` includes SCPT), but the callee value's connection to the concrete FuncId/signature is not carried through IR, so: (a) call-site arg types never reach the callee's params in the HM solver — the `saw_unknown` gate is starved of call-site evidence; and (b) emit performs an indirect call where a direct typed call is possible — the emit-quality defect class named at the top of CLAUDE.md.

   **Scope in Dead Estate:** 258 GMS2.3 anon closures + 5 method()-stored functions. The 23 `live_*` hot-reload-framework functions dispatched via `live_call()` are a separate dynamic-dispatch case (runtime string dispatch, not a constant pushref).

   **Fix direction — open question:** this item originally proposed lowering constant-pushref `CallV` to a direct `Call`. Item 11 below found ZERO constant-pushref-SCPT `CallV` sites in Dead Estate (all 2269 `CallIndirect` sites are struct method-vars or dynamic helpers), so that lowering does not reach this item's 263 Dead Estate functions. What remains is threading the FuncId of a closure value (`MakeClosure`, `method()`-bound) to its indirect call sites, which `13ba7f4a`'s message and the `rewrites/gamemaker.rs:865-872` comment both point to. Is that the restated scope of this item, and by what IR mechanism (the value's FuncId carried on the value's type, a dataflow pass, or other)? Undecided.

9. **Receiver-typing inference arc — LANDED (commit chain on master, 2026-06-12).**

   **RESOLVED.** Five commits closed the self/this.field receiver-typing lever, which was the
   dominant `unknown`→X source. The Equal-link propagation leak and the LCA-blocked framing are
   both resolved by `4de16db9`'s post-fixpoint join design (see that bullet below).

   Commit chain:
   - **`7db18235`** — ownerless-script `self` re-spelled as a fresh `InferVar` (was mis-spelled
     `Type::Value` after the Unknown→Value rename; `is_concrete(Value)==true` caused the solver to
     skip call-site seeding entirely). Restored call-site seeding + GMLObject lower-bound fallback;
     `self: unknown` 979 → 92.
   - **`b369cecc`** — evidence gate enforces true caller completeness. `ParamEvidence.incomplete`
     now fires on ALL dropped-caller paths (silent `usage_suppressed` early-return and the
     non-concrete-arg link path were both bugs). Single-caller and union/LCA narrowing require
     complete caller enumeration. Fixed −22 unsound `this`-not-assignable TS2345.
   - **`864cddf7`** — address-taken analysis bounds indirect-call incompleteness. `compute_address_taken`
     enumerates all FuncId-escape routes (`MakeClosure`, `CoroutineCreate`, `GlobalRef`→SCPT). A
     function is marked `incomplete` only when address-taken AND an opaque `CallIndirect` exists (or
     name collision). Non-address-taken funcs stay sound. Unit-tested; no metric moved (sound
     foundation only).
   - **`4de16db9` — THE root fix:** call-site param inference is a JOIN (LCA over the object-parent
     hierarchy) of the complete caller set, not equality unification. Three parts: (1) completeness
     distinguishes genuinely-dynamic callers (`Type::Value`/opaque → `incomplete`) from not-yet-
     resolved linked param-vars (recorded as directional lower bounds, not poison — removes the
     Equal-link propagation leak); (2) post-fixpoint join over the complete lower-bound set, iterated
     to a fixpoint; (3) the sound call-site join takes precedence over the HasField single-owner
     heuristic (a fallback for evidence-less values only). Result: `getPlayerX.self → GMLObject`
     (supertype of all 319 callers incl. `BossKey`, not the heuristic's wrong `Enemy`);
     `drawSelfNormally → WorldObject`; `hurt`/`sayOtherExt.self → concrete instance`. `this`-not-
     assignable 1451 → 236; `this`-not-assignable-to-`number` 112 → 0.
   - **`950f5e4a`** — instance-reference builtin params (`instance_destroy`/`instance_exists`/…
     "Object Instance or Object Asset") were mistyped `Int(32)` by the signature generator (VM
     storage format leaking into source type, Law 4); now `Type::Value`. Fixed in the frontend
     generator (`tools/gen-gml-builtins`, Law 2). This eliminated the `Equal(self, Int(32))`
     constraint that was typing 16 ownerless scripts' `self` as `number`.

   **Session result:** `this`-not-assignable 1451 → 236; `this`-not-assignable-to-`number` 112 → 0;
   total ~22,445 (from pre-loud baseline ~25,446, while carrying the deliberate ~4,935 RC0006 loud
   backlog). Also landed in the same session: TS1243 declare-override 926→0, TS7053 stranded
   native-dispatch reconnected ~9k→~37, TS2322 void event-returns 727→0, TS2339 GML builtin
   instance vars/globals ~1,961 fixed, rest-param default syntax. (The ~22,445 figure was later
   found to contain ~3,899 TS2304 from bare `getInstanceField`/`setInstanceField` emission, fixed
   in `b59144c0`.)

   **Follow-up (instance-creating builtins, emit quality) — open question:** `instance_create_depth`
   and family return `Type::Value` from their signatures. A human port would type the result as the
   created object's type. A mechanism already exists but is a post-solver fixup:
   `GmlInstanceTypeFlow` (`crates/frontends/reincarnate-frontend-gamemaker/src/instance_type_flow.rs`,
   Step B; `INSTANCE_CREATE_FUNCS` = `instance_create*`, `instance_find`, `instance_nearest`,
   `instance_furthest`, …) rewrites `func.value_types[vid]` from `Type::Value` to
   `Type::Instance(class)` when the last argument is an OBJT `GlobalRef` (`instance_type_flow.rs:160-162`).
   It is registered as a frontend pass (HEAD `lib.rs` ~552) and appended after the core pipeline
   (`crates/reincarnate-cli/src/main.rs:799-801` → `Pipeline::add_pure` pushes to the end,
   `crates/reincarnate-core/src/pipeline/transform.rs:145`); its doc says it "Must be run after
   TypeInference". Law 4 prohibits type fixups after/outside the solver, and the narrowed type does
   not propagate to the result's consumers through the solver. [unverified: whether fixpoint mode
   re-runs the solver after it.] Open question: should the classref→instance contract of the
   `instance_create_*` family be given to the solver as evidence (e.g. a signature-level relation
   between the object-asset argument and the return type) and `GmlInstanceTypeFlow` Step B removed —
   and if so, how is that relation expressed in a `FunctionSig` without engine knowledge in core?
   (Step C, `object_index` comparison → `TypeCheck`, is an op rewrite, not a type fixup, and is not
   part of this question.)

10. **Next levers — current landscape (post-arc, 2026-06-12).**

    - **TS2339 (~7,355) — authored fields on now-narrowed receivers.** Receiver narrowing honestly
      un-masked field accesses that `unknown` was swallowing: `self.<authored_field>` now needs the
      field to resolve on the receiver's concrete type. This is the per-object field-inference lever
      (ConstructorStructInfer / struct-field inference from all events, not just `create`). The
      largest remaining bucket; the natural next target now that receivers are typed.

    - **RC0006 (~4,935) — the deliberate loud inference backlog** (Call/GetField/closure results
      that genuinely don't resolve). Reducing it needs the closure/method-var FuncId threading (the
      call-graph-completion lever — items 7 and 8 above) and continued field/return inference.

    Key files: `crates/reincarnate-core/src/transforms/constraint_solve_hm.rs` (the join/drain/
    post-fixpoint machinery), `crates/reincarnate-core/src/transforms/constructor_struct_infer.rs`
    (field inference — next lever), `tools/gen-gml-builtins` (Law-2 boundary for instance-ref
    builtin types).

11. **Constant-pushref `CallV`→direct `Op::Call` lowering — NO VALID TARGETS IN DEAD ESTATE.**

    Investigated 2026-06-12: of 2269 `Op::CallIndirect` sites in Dead Estate, ZERO are constant-
    pushref-SCPT idioms (all are genuine struct method-vars or dynamic helpers). The canonical
    `getPlayerX` case was always reached via direct `Call.i` ops — its call graph was already
    complete. The Equal-link propagation leak that blocked LCA has been fixed by `4de16db9`'s
    directional lower-bound design (item 9). Phase-1 lowering remains correct in principle for
    corpora that DO emit constant-pushref-SCPT `CallV`, but is a no-op for Dead Estate. Re-evaluate
    against a corpus that actually contains the idiom before building. (Item 8's remaining scope is
    closure-value FuncId threading, not this lowering.)

## Adversarial audit findings (2026-06-12)

All items verified empirically or by direct code reading. Ordered by severity.

1. **HIGH — solver: collector `Equal(arg_var, InferVar(0))` path is defective and
   redundant.** `constraint_collect.rs` `Op::Call`/`MethodCall` arg handling (~866-877,
   ~948-957) emits `Equal(arg_var, param_ty.clone())` when the callee sig param is
   `InferVar` — but the sig placeholder is the raw `Type::fresh_var()` = `InferVar
   (TypeVarId(0))`, which the arena dereferences as REAL slot 0 (`module.globals[0]`).
   Verified on Dead Estate: 18,506 such constraints; effect today is mild (2 params degraded
   GMLObject→unknown: `gif_std_Std_stringify`, `gml_std_enum_toString`) only because slot 0
   happens to resolve to `Value` — if `globals[0]` were concrete this is a mass-aliasing
   hazard. The path also silently pre-empts the post-fixpoint join (Dead Estate item 9's
   `4de16db9`) for any param with ≥2 direct callers: binds first-caller, poisons to `Value` on
   disagreement, and the join then skips the now-non-free var — so the join currently fires
   mostly for self/receiver params (the one path that doesn't emit this `Equal`). Fix: remove the
   path (seeding/join is the sound interprocedural channel) and/or make `fresh_var`
   non-colliding; re-measure.

2. **MEDIUM — solver: join-precedence gate tests the wrong predicate for `incomplete`
   params (active, currently benign).** The HasField single-owner gate and the Step-4.5 gate
   test `join_param_vars` membership; `incomplete` params are excluded from `join_param_vars`
   by construction, so they PASS the gates and can be heuristic-bound despite a known-
   incomplete caller set. Verified: 3 incomplete params bound on Dead Estate
   (`increaseAnyaSpeed`→`OAnya` etc.) — all currently body-consistent, zero wrong emitted
   code today, but unsound in principle. Fix: gate the guessers on `!incomplete` (or an
   explicit has-any-caller-evidence check); decide policy for the 3 affected.

3. **MEDIUM — solver structural debts (code-verified):**
   - `unify`'s `(Union, _) => Value` catch-all destroys all unions — blocks union support
     structurally (same arm already flagged as the multi-call-site UNION narrowing
     prerequisite above).
   - `MAX_JOIN_PASSES = 3` uses `assert!` — panics in release on deep join chains; should
     degrade to fallback, not crash.
   - Occurs-check failure silently binds `Value` — a loud-posture violation (CLAUDE.md); should
     diagnose instead.
   - The `ConstraintCollect` `Transform` is dead relative to the solver (the solver
     re-collects itself; the `Transform`'s `RefCell` output is never read), and the two
     collection paths diverge on `runtime_registry` handling — remove or reconcile.

   **Prognosis:** the equality-arena + outside-join accretion (11 interacting mechanisms, no
   statable single invariant) points toward an eventual biunification-style solver (native
   lower/upper bound sets) as the long-term direction. Track, do not build yet.

4. **Cross-engine generalization debts (Law 1/2 design audit):**
   - Runtime-bodies M+N is ~3.5% real (40/1139 GML functions use `attach_runtime_body`;
     Flash's 9,968 LOC and Twine's 8,580 LOC handwritten TS used it zero times at audit time) — a
     second backend currently implies rewriting ~everything by hand, the exact M×N the design
     (CLAUDE.md, Hard Constraints) forbids. [Since `026b362f` (2026-07-03) Flash has one IR body,
     `add_any` (`crates/frontends/reincarnate-frontend-flash/src/runtime_bodies.rs:55`); Twine still
     has none.] [unverified: the GML runtime_bodies.rs has 111 `attach_runtime_body(` call sites at
     HEAD; the distinct-function count behind "40" was not re-derived.]

     **Corrected reading of the 3.5% / zero-usage figures (git-dated, 2026-07-03):** Flash's
     runtime was written Feb 10–Mar 15 2026 and Twine's Feb 15–Mar 18 2026, both frozen since;
     the IR-bodies mechanism first existed Mar 29 (`b76028c3`, raw FunctionBuilder) and
     `attach_runtime_body` only landed May 23 (`e234d739`). So zero Flash/Twine usage is NOT a
     rejection of the design — the runtimes predate the mechanism, no migration was ever
     attempted (already tracked as blocked, separate scope), and the deeper blocker is that
     runtime bodies flow through the same inference/lowering/emit pipeline as game code, which
     is not yet capable of carrying runtime-grade code faithfully (see this same audit: the RC0006
     backlog, item 3's union destruction; at the time also the non-compiling bare
     `getInstanceField` dispatch emission, since fixed in `b59144c0`). The 40 functions that DID
     get bodied are the pure-logic slice the pipeline can already express — adoption tracks the
     capability boundary, not designer intent.

     **Sequencing decision (2026-07-03):** M+N is neither dropped nor defended — it is
     SEQUENCED BEHIND pipeline soundness. Unblock criterion: the pipeline can express and
     faithfully emit a representative slice of the GML runtime (state-touching + dispatch-
     touching functions, not just pure logic). Once that gate passes, evaluate the authoring
     format empirically: hand-authored IR bodies (`attach_runtime_body`) vs self-hosting
     (author runtimes in TS and translate them with Reincarnate itself via a TS-subset
     frontend — currently forbidden by the CLAUDE.md runtime-bodies constraint; that
     prohibition's rationale (IR churn) should be re-examined at gate time, not now). Until the
     gate passes, new-backend planning must assume per-pair handwritten runtimes (lazy
     materialization: only demanded (engine, backend) pairs, not the full matrix) — and the
     platform interface is the load-bearing portability boundary under EVERY branch of this
     decision, which raises the priority of item 5's codify-and-enforce fix.

     **Owner clarification (2026-07-03): M+N is CRITICAL, not optional — M×N is intractable.**
     Each (engine, backend) runtime pair is ~9k LOC of behavioral-equivalence-critical code
     (cf. Flash's 9,968 LOC and Twine's 8,580 LOC above), with cross-copy drift and no
     conformance suite to catch it; the 25×5 target-matrix premise this file's frontend/backend
     lists imply is unviable without an M+N mechanism. Per-pair handwritten runtimes are a
     bridge for at most a pair or two while the gate is unmet — never a scaling strategy, and
     the "lazy materialization" language above must not be misread as sanctioning
     handwritten-per-pair at scale. Consequently the runtime-slice emit gate is ON THE CRITICAL
     PATH, not merely a prerequisite to sequence behind: pipeline-quality work (the RC0006
     backlog, item 3's union destruction) should be aimed at passing this gate, not just
     understood as preceding it. The at-gate evaluation (hand-authored IR bodies vs
     self-hosted-TS translation) chooses the M+N *mechanism* — it does not choose whether to
     have one.
   - `TypeDecl::Object.parent: Option<TypeId>` (single parent) cannot represent AS3
     interfaces — neutrality is currently bought by discarding source info (Law 2/4). Honest
     form is multi-parent; join/LCA (Dead Estate item 9's `4de16db9`) must generalize to a
     common-ancestor-*set*.
   - `param_lower_bounds` has exactly one producer (GML `self`) — general-in-name-only until
     a second engine populates it.
   - The completeness/address-taken machinery (`864cddf7`, Dead Estate item 9) assumes
     closed-world enumerable callers. This holds for narrative engines (Twine by-name passages,
     Ren'Py labels, HyperCard message sends) ONLY IF their frontends emit those dispatch forms as
     opaque indirect calls — nothing in core enforces that frontend discipline today.

5. **Platform interface substrate (autopsy, docs/architecture.md:358-473).** The documented
   handles/primitives/enums design is sound and Love2D-implementable, but: no codified
   contract exists (loose module functions, no interface/trait, no build gate — bypasses are
   free); DOM types leak through realized signatures (`ImageBitmap`, `Document = document`
   defaults, `HTMLCanvasElement`, `CanvasRenderingContext2D`, `DOMRect` — un-portable by
   construction); graphics migration never happened (52 raw ctx sites in
   `gamemaker/runtime.ts` alone; frozen since 2026-03-15); `setColorTransform` and
   `beginTextPath` are silent no-ops (`runtime/{flash,gamemaker}/ts/shared/platform/graphics.ts:412-415,
   603-605`; fail-loud violation — until implemented they should throw an explicit "unsupported"
   error per the doc rule "unsupported calls must fail explicitly"; correct `setColorTransform` impl
   already specified at architecture.md:455);
   consumer call sites bypass the abstraction and bind page-global `document`/`window`
   directly (breaks Law 5 multi-instance). Fix order: codify the contract as real
   interfaces + a build-failing bypass lint FIRST, then purge DOM types from signatures, then
   migrate graphics.

## Adversarial audit findings (2026-07-03) — follow-up

Three audits (backend rewrite layer, Flash arithmetic, runtime/generator). No monkeypatches
found in any of the three; findings are drift-prone seams and untracked gaps. Fix directions
are by-construction (fewest decision points), not guards policing two things that can drift.

**Backend rewrite layer (`crates/backends/reincarnate-backend-typescript/src/rewrites/gamemaker.rs`)
— consolidating, no monkeypatches, but drift-prone seams:**

1. HIGH — `try_rewrite_system_call`'s match table can silently drift from
   `module.runtime_registry`: an unmatched dotted stateful op falls through to broken
   `_rt["System.method"]` bracket dispatch (the exact TS7053 class just fixed in `b59144c0`).
   Fix: each stateful runtime registration carries its own native-lowering descriptor — the
   parallel match table stops existing; no exhaustiveness check needed because there's
   nothing left to drift.
2. MED — `stateful_dotted_system_method` recovers `(system, method)` by sniffing "field
   string contains a dot," sound only by unenforced convention with `lower_call`/
   `build_dotted_path`. Fix: `lower_call` emits a typed marker node for stateful dotted
   calls; delete the sniff.
3. MED — `event_name: Option<&str>` does double duty (in-class receiver flag via
   `.is_some()` + literal event name for `event_inherited()` rewriting). Fix: split into
   `in_class: bool` + `enclosing_event: Option<&str>`.
4. LOW — `rewrite_introduced_calls*` hardcoded to `&[]`, manually synced with the rewrites'
   actual import behavior. Fix: derive from the lowering definitions (subsumed by item 1's
   descriptor).
5. LOW — `("SugarCube.Engine","closure")` system-call encoding is produced by the TS backend's
   generic lowering for every `Expr::MakeClosure`, regardless of source engine
   (`crates/backends/reincarnate-backend-typescript/src/lower.rs:311-326`), and consumed by the
   GameMaker rewrites (`rewrites/gamemaker.rs:880` for `@@NewGMLObject@@` ctor operands,
   `:1603` for with-body closures) — an engine-named encoding used cross-engine (Law 2 naming
   defect, located in backend lowering, not the GameMaker frontend). Fix: rename to an
   engine-neutral closure encoding at the producer and all consumers.

**Flash arithmetic (`026b362f` audit — no monkeypatches):**

6. Track: revert the duplicated-concat-arm CFG shape in `add_any` (and the GML `_any`
   bodies using the same single-predecessor contortion) to the natural shared-block form
   once the structurizer shared-forward-true-target defect (already tracked above) is
   fixed — otherwise the workaround calcifies as house style.
7. Pre-existing, untracked: the `*I` integer opcodes use `fb.cast` (`CastKind::NullableCoerce`
   — AS3 `as`-cast semantics) for ToInt32 arithmetic coercion; should be a real numeric
   coercion kind.
8. Pre-existing, untracked, Law 3: `Op::Equals` and `Op::StrictEquals` both lower to
   `CmpKind::Eq`, collapsing AVM2 `==` (coercing) vs `===` (non-coercing).

**Runtime (`4e5505a0` audit — all getters verified backed by real runtime state):**

9. `view_camera` setter is inert (nothing in the render path reads the array;
   `view_set_camera` is a no-op) — assignment type-checks and silently does nothing. Either
   drop the setter until camera retargeting exists or note the no-op inline. (Camera system
   already tracked separately.)
10. `async_load` is a Law 3 behaviour gap, not just a doc-comment imprecision. Per the GameMaker
    manual (`.gml-manual/…/Buffers/buffer_load_async.htm`), `buffer_load_async`/`buffer_save_async`
    return an Async Request ID; on completion the Save/Load Asynchronous event fires with
    `async_load` holding a ds_map with keys `"id"` (the request ID) and `"status"` (success);
    outside async events `async_load` is an invalid handle (-1). The runtime
    (`runtime/gamemaker/ts/gamemaker/runtime.ts:2867-2893`) instead assigns the raw request ID
    to `async_load` (via `this.global.async_load`, which the `GMLObject` accessor at
    `object.ts:139-140` forwards to `GameRuntime.async_load`, `runtime.ts:208`), fires no
    Save/Load async event, never builds the id/status map, leaves the value set indefinitely, and
    on `!r.ok` does nothing at all (no `status: false` event). Open question: how the runtime
    dispatches GML asynchronous events to instances (a general async-event queue serving all
    `*_async` builtins, or per-builtin handling) — a runtime design decision not settled by the
    manual.
11. The TS2339 "Bucket B" entry (GM built-ins reported missing from `GMLObject`, in "Open threads
    (sessions 25–30)") no longer carries the "Blocked — `06cc501`" framing this item objected to;
    it is now an open [unverified] needs-run item. It does not mention `4e5505a0` ("declare GML
    built-in instance properties and globals on GMLObject", the runtime `object.ts` class), which
    is the evidence for whether those names resolve. Reconcile that entry with `4e5505a0` when it
    is re-run; the stopgap-vs-IR-generation question (handwritten fields vs the IR-generation
    direction of `06cc501`) remains open if that direction is still the plan.

**Tooling:**

12. Replace `scripts/check-corpora.sh`'s awk parse of `check` stdout with structured
    output — `reincarnate-cli check` already has `--json` ("Output results as JSON.",
    `crates/reincarnate-cli/src/main.rs:136-138`, since `48d2ce6c`); have the script consume it
    and delete the awk parser AND its sum-consistency assertion (the assertion is a stopgap
    guarding a parse that shouldn't exist). [unverified: whether the `--json` output carries the
    per-code counts the script needs.]
