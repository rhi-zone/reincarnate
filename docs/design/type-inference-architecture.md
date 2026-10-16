# Type inference architecture: producer-driven whole-program flow inference

Status: **design, not implemented.** This document supersedes `docs/design/solver-biunification.md`;
§9 explains why and what carries over. It was derived from the laws in `CLAUDE.md`, the source
languages' semantics as the frontends actually see them, a complete attribution of current corpus
errors, the transcript history, and a survey of prior art.

**Labels.**
- Code facts cite file:line at HEAD.
- **[unverified]** marks claims that were not checked.
- **[analysis]** marks reasoning rather than measurement.

**Provenance of the numbers.** Corpus counts, instrumentation counts and transcript quotes come
from independent investigation agents run for this document. Their working files (IR dumps,
per-diagnostic tables, the instrumented scratch copy, transcript extracts) lived in a session
scratchpad and are **not retained in the repo**. They carry the same reproducibility caveat this
document applies to the prior design's probes (§9): re-measure before building on a specific
number. The categories and mechanisms are cited to code and are reproducible from it.

The design was then attacked by a refuter. §3–§4 incorporate its corrections, and the branches
it showed to be open are in §10.

Measured at HEAD `14a17151` with the prebuilt `target/debug/reincarnate` (built 2026-08-29). That
binary includes the uncommitted struct-literal change to
`crates/frontends/reincarnate-frontend-gamemaker/src/lib.rs` (§8). Bounty and Undertale numbers
match the committed baselines exactly. Dead Estate's do not, and §8 separates the struct-literal
effect from the rest.

---

## 0. Conclusion

1. **Most corpus errors are not caused by the inference model.** Every diagnostic on all five
   gated corpora was attributed, not sampled. Things the model cannot express account for:
   - about **5–7%** on the three GameMaker corpora;
   - about **1.5%** on Flash CC;
   - about **23–26%** on DoL, almost all of it story state initialised with object or array
     literals that nothing types.

   The large majority come from frontend decoding and seeding defects and from backend/runtime
   typing defects, plus a few solver *implementation* bugs (§2.1). No genuine
   source-level type violations (Law 4's "should surface" case) were found among the errors.
   Neither were any honestly-dynamic values that a human port would also leave untyped. The
   model share is a **floor**: frontend losses currently hide model demands. For example, all
   script returns on Dead Estate are seeded `Value`. Once un-seeded, the 2,164 escaped call
   results of scripts that return several types would need real joins.
2. **The current solver's model is still the wrong shape, for a reason the error counts do not
   show.** It is monomorphic *equality* unification. Equality is bidirectional, so it makes every
   use a type source. That is the backward propagation Law 4 forbids. **[analysis]** The
   solver's special-case mechanisms read as compensations for equality: poisoning, wildcard
   skips, evidence gates, joins outside the arena, single-owner field narrowing, re-solving. The
   use-driven parts also produce wrong concrete types that the error counts don't reveal, such
   as 8,573 consumer-typed values on Dead Estate and 114 declared AS3 returns overwritten
   (§2.2, §2.5).
3. *(Revised by §14: inference solves for each value's intended type from producers, consumers and contracts jointly, with an explicit policy for conflicting evidence, §14.6. What follows describes the value-set half.)*
   **What the problem requires is a forward, producer-driven, whole-program flow analysis over a
   finite lattice.** Each storage location's type is the join of everything that flows into it:
   SSA values, parameters, returns, fields, globals and container element cells. The call graph is
   resolved inside the same fixpoint. Instance values are *sets of classes*, not a single
   ancestor. Containers and closures are abstracted by allocation site. Uses are never
   constraints: violations surface in the target checker, which is exactly what Law 4 asks for.
   Every surveyed whole-program compiler for a dynamic language uses this family of model (§5).
   **[analysis]** Simple-sub restricted to lower bounds coincides with it. The parts of
   Simple-sub that go beyond it are either use-driven (forbidden) or duplicate the target
   checker (§9). Several pieces need user decisions before they can be specified: container
   variance, instance cones, the presentation of class sets, and polyvariance (§10).
4. **The architecture is mostly a contract between frontends and core**, not just a solver. The
   frontend must spell solvable things as solvable and dynamic things as `Value`, and declare
   every producer's effect. It must also preserve the type information the source has. A solver
   swap without these contract changes would move little of the error mass (§2.1, §6).
5. **The pending struct-literal change should not land as it stands.**
   - Its self-typing half is correct under any architecture.
   - But it references a type the emitter never declares. That adds 226 TS2552/TS2304 and
     disables checking inside all 233 helpers, so its measured −582 TS2339 can't be
     distinguished from masking.
   - Its types also can never reach a use site, because the construction sites are never
     translated.

   §8 has the details and what has to land first.

6. **Does it work for every IR construct and every planned engine and backend?** Only the
   lattice core holds universally: producer sets, a join inside the analysis, and the call graph
   inside the fixpoint. Around that core, the design as first written **breaks** in these places:
   - **Unknown code.** `eval`, `do`, `execute_string`, plugins, runtime-loaded assemblies.
   - **Dynamic delegation and runtime class creation.**
   - **Flat-memory VMs** (Inform).
   - **Exceptions.** There is no IR representation.
   - **mem2reg.** Its typed sentinel falsifies R11.
   - **Unspecified IR constructs.** `SystemCall`, the three meanings of `GlobalRef`, `Spread`,
     and the coroutine ops.
   - **Extraction.** One `Type` per location can't serve Rust, Kotlin or GDScript.

   It also **needs** several things it doesn't yet have: method tables as cells, several
   supertypes, by-ref parameters, value types, user-level generics, exception flow and more
   scalar kinds. §12 has the per-construct, per-engine and per-backend verdicts, separated into
   what was checked and what was reasoned.

The decisions first listed as open in §10 and §12.5 are resolved in §13. §13.7 lists what remains open and why.

---

## 1. What the laws determine before anything is designed

These constraints come from `CLAUDE.md` and from user-certified statements in the history
(§2.4). They are applied first so no option below violates them.

- **L4a — producer determination.** "Backward type propagation (inferring a value's type from
  how it is used downstream)" is prohibited. A value's type is therefore a function of its
  *producers* only: the op that creates it, and for storage locations the values written into
  them. **[analysis]** Any constraint generated at a use site that can change a type is ruled
  out. That covers an argument equated to a parameter type, a stored value equated to a field
  type, a receiver narrowed by which fields are accessed, and a phi input equated to its
  consumer.
- **L4b — violations surface.** "Source-level type violations surface as target-language type
  errors — that is correct behavior." So the inference engine does not need to check uses at
  all. The target checker does that, and a mismatch it reports is a correct output when the
  producers are right.
- **L4c — no type escape.** No casts, `as any`, widening or suppression in emitted code.
- **V/I — `Value` vs `InferVar`.** `Value` is the honest top type of a genuinely-dynamic
  producer and is concrete. `InferVar` is solvable and must never escape silently. A solvable
  thing spelled `Value` is a defect. So is an unresolved thing lowered to `Value`. User-certified
  repeatedly (Mar 20, Apr 22, Jun 5, Jun 11; §2.4).
- **U — unresolved inference is surfaced, never silently emitted.** This is the *requirement*;
  diagnostic codes are mechanisms that may change.
  - Every location inference couldn't resolve must be reported as an error-severity diagnostic
    that names the location and why it is unresolved: which producer is missing or undeclared.
  - Such a location must never be emitted as a concrete or dynamic type without that report.
  - User basis: "loud please :/ soft failures allow sloppiness" (Jun 11); "the moment we allow
    an unknown from our own failure to slop through to emit silently, we have failed" (Mar 19).
  - RC0006 (`ValidateNoEscapedTypeVars`) is today's mechanism. Its counts below are
    *measurements* of that mechanism. Where this document says "RC0006" normatively, read
    "the U diagnostic".
- **L2 — neutrality.** Core may not know GML or TypeScript. In particular core may not decide that
  Int and Float join to Float because "they're both `number`". That is target knowledge, and
  `mem2reg.rs:425-429` and `ir/linear/mod.rs:300-322` currently do it. The design must hold for
  AS3's declared nominal types with interfaces, SugarCube's by-name state, and planned Rust,
  Lua and Kotlin backends.
- **L5 / L1** — nothing specific. The IR is the only channel, so any frontend fact the solver
  needs must be in the IR.
- **User-certified design statements** (history agent; quotes in §2.4):
  - Call sites are the primary evidence for parameters: "if a function has a callsite, we know
    the types. if it doesn't, it's dead code."
  - When soundness needs a complete call graph, complete it ("then complete it, hello???").
  - A subtype relation belongs in the constraint language ("a new 'subtype' constraint type …
    non-strict subtype").
  - A supertype for a multi-producer location is acceptable only "IF the supertype passes all
    constraints. but that has to include all e.g. field types".
  - No heuristics.
  - Fewest decision points.
  - Minimise the time the codebase spends poisoning itself.

---

## 2. Evidence

### 2.1 Where the corpus errors come from

Each GameMaker corpus was attributed in full by an independent agent. Every diagnostic was
classified mechanically, and representative ones were traced by hand through IR, disassembly
and emitted TS. Categories:

- (a) model cannot express it
- (b) bug or collection gap inside the existing model
- (c) frontend decoding, seeding or information loss
- (d) backend or runtime typing
- (e) genuine source violation
- (f) honestly dynamic
- (g) cascade

| Corpus (diagnostics) | (a) model | (b) solver bugs / gaps | (c) frontend | (d) backend/runtime | (e) | (f) |
|---|---|---|---|---|---|---|
| Bounty (3,311) | ~7% | ~21% | ~33% | ~26% | 0 | 0 |
| Undertale (94,218) | ~5% | ~7% | ~34% | ~41% | 0 | none clearly |
| Dead Estate (19,300)¹ | ~4–6% | ~15–20% | ~60–65% | ~10% | 0 confirmed | ≈0 |
| Flash CC (79,986) | ~1.5% | (mostly in RC0006) | ~84% | ~0.3% visible² | ≈0 | ~0.9% |
| DoL (139,920) | ~23–26%³ | ~15% | ~15–17% | ~22% | ≈0 | (inside a) |

¹ Includes the uncommitted struct-literal change. Remainders are cascades, phantom RC0006
entries (5% on Undertale) and undetermined cases.

² Plus errors hidden by `any`: the Flash TS mapping emits every `Array`/`Vector` and XML as
`any` (911 declarations, 322 `as any`).

³ Mostly story variables written only with object or array literals (`struct_init "Object"`
gets no type). That is exactly what R5's allocation-site cells cover. Whether per-literal record
types suffice or row types are needed is **[unverified]**.

The Flash CC and DoL attribution is in §2.5.

**The largest single causes have nothing to do with inference:**

- **Undertale**
  - `GameGlobalState` emitted with every member `unknown` (`emit/mod.rs:747`): ~35.3k errors.
    `_globals.ts` has 145 `number` members for the same globals.
  - GMS1 global arrays decoded as `self` fields (`variable_access.rs:269-278, 854-863`): ~26.7k.
  - Missing `GameRuntime` import in object files: 2,934.
- **Dead Estate**
  - Code after the first nested function in a GMS2.3 entry is never translated: ~2.7k TS2339 and
    ~3.8k unresolved values. It also breaks Law 3, since behaviour is lost.
  - `with(expr)` decoded as `with(self)` (`with_body.rs:104`): ~1.2k. Also a Law 3 break.
    - The Dead Estate agent saw it in `getPlayerX`'s IR: `global_ref "Player"` is left unused
      and the result emits as `return self.x`.
    - The refuter confirmed the code path (`find_self_with_indices` matches a preceding `-9`) but
      did not reproduce it on Bounty.
  - Stack-instance arrays mis-decoded: 815+.
- **Bounty**
  - `static instances: GMLObject[]` in the runtime: 549.
  - `"Stats"` string passed as a receiver because of an arity mismatch in a rewrite rule: 299.
- **All GameMaker corpora**
  - `with`-closure `self` bound to the captured `_rt`. Self accesses use `fb.param(1)` but the
    closure's params are `[_self]` followed by captures, `_rt` first (`with_body.rs:352-407`;
    `variable_access.rs:458-463`). Undertale: all 3,033 with-closures.
  - Every user script's `argumentN` and return is seeded `Type::Value` (`translate/mod.rs:304`,
    `:346-361`). `Value` is concrete, so it is pre-bound (`constraint_collect.rs:613-619`) and
    call-site seeding skips it (`constraint_solve_hm.rs:514`). Dead Estate: all 1,617 script
    params and 1,835 of 1,837 returns end `unknown`, and 41.5% of RC0006 values trace here.

**Behavioural (Law 3) defects found along the way.** None of these is a type error, and all
would invalidate any type measurement built on top:

- `instance_create` is an empty `void` stub in GMS1 games (4,956 call sites on Undertale).
- `script_execute` throws "not implemented".
- Values are swapped in ~372 `setInstanceField` calls.
- `throw new Error("unreachable")` at the end of falling-off scripts (124 of 240 scripts on
  Undertale, 1,774 functions on Dead Estate).
- Writes to `argumentN` are lost.
- GMS1 v14 opcodes are never decoded with the v14 table (`Opcode::from_v14` has no callers).

The per-corpus agent reports list these with citations. All are outside this document's scope
except as prerequisites (§6).

### 2.2 What the current solver actually is

This section rests on code reading by two independent agents, plus an instrumented scratch copy
run on two GMS2.3 corpora (nubbys, 12betterthan6). The real tree was not touched.

**The unifier.** It is first-order, equality-only unification over one module-wide arena. It has
no generalisation: `enter_level`/`exit_level` are never called. It has no per-call
instantiation and no subtyping. `TypeConstraint::Subtype` is never constructed anywhere. Its
only handler, at `constraint_solve_hm.rs:242-245`, treats it as equality.

**How `Value` and conflicts behave in `unify`** (`constraint_collect.rs:299-442`):
- A `Value` or `Union` operand returns `Value` without binding the other side.
- A concrete mismatch force-rebinds both variables to `Value`, silently.
  - Measured: 5,588 mismatches on nubbys and 2,310 on 12betterthan6. Every inference target
    that ended `Value` got there this way (1,965 and 1,168).
  - 68% (nubbys) and 91% (12betterthan6) of mismatches are Bool/Int/Float against each other.
    One verified cause: integer constants carry a declared width (`Int(32)`), but their own
    constraint uses `Constant::ty()` = `Int(64)` (`value.rs:46`).
- RC1002 ("conflicting types") is defined but never emitted.

**Placeholder aliasing.** `Type::fresh_var()` always returns `InferVar(TypeVarId(0))`
(`ir/ty.rs:73-76`). The collector passes callee parameter placeholders through raw
(`constraint_collect.rs:866`, `:948`). Arena var 0 is the first declared global.
- Measured `Equal(arg, var0)` constraints, nubbys / 12betterthan6:

  | Callee kind | nubbys | 12betterthan6 |
  |---|---|---|
  | Bodiless runtime functions | 6,944 | 2,848 |
  | Runtime functions with bodies | 239 | 2 |
  | User functions (via the ownerless-script `self` placeholder) | 6,074 | 1,975 |

- **A bigger second channel.** ConstructorStructInfer runs before the solver and stores
  placeholder field types. Those are also var 0, and Step 6.5 resolves them through it. Result:
  **every placeholder-typed field became `Value`**: 1,015 of 1,015 on nubbys, 1,201 of 1,201 on
  12betterthan6. Dead Estate shows the same: 823 fields emitted `unknown` even though their
  final IR is concrete, e.g. `BossIntroEffect.bossPartBig` (`i32` in IR).
- On Bounty, the call-argument channel gives 18 scripts `self: number` that no caller passes a
  number to.

**The ordering problem.** Frontend type passes run after the whole core pipeline, including both
solver runs and RC0006 validation. They are appended via `add_pure`
(`reincarnate-cli/src/main.rs:797-801`). The affected passes are IntToBool, InstanceTypeFlow,
ClassRefResolve, GmlConstructorParent and others. Their types never feed inference, and the
solver sees a different class hierarchy (constructor `parent: None`) than the one emitted.
`--fixpoint` re-runs the pipeline but is off by default and never used by `check`.

**Four separate join rules exist, none inside the unifier.** Rule 1 is inside the solver pass,
but outside its arena.
1. The parameter LCA join after the fixpoint (Step 4.4, `constraint_solve_hm.rs:1287-1354`).
2. ConstructorStructInfer's field `Union` (`constructor_struct_infer.rs:43-63`).
3. mem2reg's phi rule: numeric gives `Float(64)`, anything else gives `Value`, and **InferVar
   with no evidence gives `Value`** (`mem2reg.rs:402-432`).
4. The lowering coalesce rule: numeric gives `Float(64)` (`ir/linear/mod.rs:300-322`).

Rules 3 and 4 encode "Int and Float are both number" in core, which is an L2 violation. Rule 3
silently lowers unresolved to `Value`, which is a V/I violation.

**Backward propagation.** All agents, independently, found these use-driven typing sites:

| Site | Location |
|---|---|
| Call argument ≡ concrete parameter type | `constraint_collect.rs:871-876` |
| Stored value ≡ field type | `constraint_solve_hm.rs:258` |
| HasField single-owner receiver narrowing | `constraint_solve_hm.rs:282-317` |
| Multi-field intersection (Step 4.5) | `constraint_solve_hm.rs:1365-1448` |
| "Usage suppression" that reads the callee body and hardcodes `"length"` | `:374-450` |
| IntToBool's demand tracing | the whole pass |
| Symmetric phi equality | `constraint_collect.rs:1072-1127` |

Measured consequences:
- Dead Estate: **8,573 values typed only by a consumer.**
  - `live_result` became `void` at 2,466 sites.
  - `self: OLightParticle` on unrelated `InventorySection` methods (137 errors).
- Undertale: `scr_gettext`'s `ds_map_find_value` result is typed `string` from the block
  parameter it flows into.
- Bounty: `getOn` results are typed per use.

**What the special-case mechanisms compensate for.** The inventory agent's mapping, re-read
here:
- Poisoning, wildcard skips, the evidence/completeness/address-taken/name-collision gates,
  join precedence, the 3-round join loop and `param_lower_bounds` exist because the relation is
  equality and joins live outside it.
- The second solver run exists because mem2reg invalidates it (`mem2reg.rs:670`). mem2reg
  rewrites types outside the solver.
- HasField narrowing, usage suppression, InstanceTypeFlow and IntToBool exist because frontends
  spell solvable things as `Value` and the solver has no forward evidence.

### 2.3 What the source languages and frontends actually provide

**GameMaker** (GML agent; `crates/frontends/reincarnate-frontend-gamemaker`):

- **The language is dynamically typed, but the bytecode carries per-instruction type tags.**
  Tags are i32/i64/double/bool/string/variable (`formats/datawin/src/bytecode/types.rs:6-32`).
  - The frontend uses them for constants and arithmetic results. For constants, Int64, Double,
    Bool and String are kept, but Int16 and Int32 become `Float`.
  - It discards them on loads, stores, `Ret`, `Cmp`, `Call` and `Conv.type1`
    (`ops.rs:471-551, 1054-1077`).
  - Int16 and Int32 constants become `Float(64)`.
  - These tags are *producer* evidence, so using them is not backward propagation.
  - Whether the int-vs-real distinction is GML *source* semantics (`is_int32`/`is_real` exist)
    or VM storage format is not settled. Law 4 forbids typing by storage format.
    **[unverified]**; §10 O7.
- **One location really does hold several types.** This was confirmed in bytecode on
  10secninjax:
  - `global.LeaderboardIndex` holds a number and a string.
  - `selectedScreen` holds `noone` (-4), `self.id` and an instance.
  - Fields start as `-4` and later become surfaces.
  - `visible` is assigned both `false` and `0`.
  - Script params receive strings at some call sites and numbers at others.
  - On Dead Estate, 2,164 escaped values come from scripts returning multiple types, and
    `challengeWave` goes from `0` to an array.
- **Whole-program and closed-world.** Every function is in `data.win`. Entry points are events
  invoked by the runtime, plus callbacks passed to builtins.
- **Instances: one script, many `self` types.** Scripts run with the caller's `self` and
  routinely create fields on it. On Undertale, `scr_monstersetup` writes `self.myself` and is
  called from 71 `Monsterparent` subclasses, 7 `Dogeparent` subclasses and `DoodlebugBody`, so
  the nominal common ancestor is `GMLObject`. This is the largest genuine model gap found
  (~4k Undertale errors).
- **Handles and identities.** ds_* handles are integer counters at runtime. Object indices,
  instance ids, asset indices and `noone` (-4) all travel as numbers and get used in arithmetic
  (`room - 35`, `255 + irandom(3)`). The frontend has three inconsistent representations of
  `noone`.
- **What is never parsed or read.** Room per-instance creation code, timelines, enum and macro
  names, VARI `instance_type` for BC<15.
- **Builtin signatures** come from the manual generator (`tools/gen-gml-builtins`). There are
  2,285 functions. The manual's "Any", "Instance", "Struct" and unparsed types all map to `Value`,
  and `freshen_unknown_types_in_sig` (`lib.rs:1346-1360`) then turns every top-level `Value` into
  the var-0 placeholder. Four different meanings collapse into one.

**Flash / AS3** (AS3 agent; `crates/frontends/reincarnate-frontend-flash`):

- **ABC declares types** for fields, method parameters and returns. It declares none for local
  registers.
- **The frontend maps every named class and interface type to `Value`**
  (`multiname.rs:251-271`, `_ => Type::Value`), because no TypeId is available at that point.
  It does the same for `coerce <Class>`, `istype` and `astype`.
- **Result on the CC corpus:** 11 class-name annotations in ~351k lines of output, e.g.
  `camp!: unknown; bog!: unknown`.
- **Interfaces** are stored as strings and never read by core. The type model has a single
  parent (`module.rs:178`). Parent links are probably keyed by qualified name against types
  keyed by short name (`builder.rs:1055` vs `class.rs:57-58,76`) **[unverified: read, not run]**.
- **Method calls** resolve by name string, never by receiver type. Getters and setters are
  functions, but property reads lower to field access, so accessor types never reach inference.

**Twine** (SugarCube and Harlowe):

- **Story variables** are by-name runtime lookups (`State.get(name)`).
- **The SugarCube read rule is broken.** The collector reads the name from `args[1]`
  (`constraint_collect.rs:553-555`, introduced for GML's `_rt` in c67eacd4e), but SugarCube
  passes `[name]`. The solver's pre-scan uses index 0. Verified by unit test in the scratch copy.
- **Harlowe registers no type rules at all.**
- **Large amounts of state are written by uninterpreted JS** (`Engine.eval`, `Macro.add`
  bodies; trc's user script is 323 KB). Evidence is incomplete by construction.
- **The frontend loses meaning before inference.** Link setters become text, a failed parse
  becomes `false`, and computed keys become `"__computed__"`.
- **Harlowe still selects operator builtins before inference**, which panics on
  rogue-time-agent.

### 2.4 History: what the user certified, and what was assistant paraphrase

The history agent reconstructed this from 410 transcripts and `git log`. Its full report is not
reproduced here; these are the load-bearing points.

**Two designs were never chosen by the user.**
- "Biunification" first appears in an orchestrator prompt on 2026-07-02. **No user message
  anywhere mentions biunification, Simple-sub or algebraic subtyping.**
- The prior design's "Owner-decided and not relitigated" header was written into its brief by
  the orchestrator.
- What the user actually said, on 2026-08-29: "we should have a proper inference engine like
  HM/algo w or something like that". Their approval answered a model-tier question.

**The user asked for subtyping, and something else was built.**
- On Apr 25 the user asked for "a new 'subtype' constraint type … (non-strict subtype)".
- On Jun 12 the user picked "Subtype/join constraints (root fix)".
- The assistant then built "the join *outside* the equality arena" without asking again.

**The user stated a conditional on supertypes, which was later lost.**
- Apr 25: "supertype is okay IF the supertype passes all constraints. but that has to include
  all e.g. field types."
- The later "LCA, owner-decided" framing dropped the condition, and the prior design's D5 does
  the opposite.

**The user's goal statements have been stable since March.**
- "proper type inference … no compromises"
- "having heuristics at all means more bbugs"
- "unknown *is* concrete and unbound *isn't* unknown"
- "loud please :/ soft failures allow sloppiness"
- "if a function has a callsite, we know the types"

**Unresolved tension: use-site inference.**
- From Feb to Apr the user asked for typedef-driven "bidirectional" inference and for
  use-site → return flow ("used in arithmetic → propagate the numeric constraint all the way
  back"). The latter was said to be GML-specific and not for core.
- CLAUDE.md has banned backward propagation since `4ead53cd` (Mar 22).
- These were never reconciled. This is §10 O3.

**Recurring failure pattern.** Every need for direction (a bound or a join) was bolted on
outside the equality relation. Adding more interprocedural `Equal` links repeatedly caused
transitive poisoning (Feb 27; Bounty 0→3,965; LCA attempts #3 and #4).

### 2.5 AS3 and SugarCube corpora

Both corpora were attributed by matching every TS2571/TS18046 site to its cause. For Flash that
meant matching against the declared types read from the SWF's ABC with a separate reader.
`bunx tsgo` reproduced both baselines exactly.

**Flash CC (79,986)**
- **The game is almost fully typed in the source.**
  - Slots: 5,119 primitive, 1,044 class, 76 `Object`, 6 `*`.
  - Parameters: 274 game-class, 152 flash-class, 214 `*`.
  - Only 39 methods declare a `*` return.
- **Class erasure dominates.** ≥95% of error mass sits in code whose declarations are concrete,
  and ~84% of all errors are class erasure (`multiname.rs:251-270`). Examples:
  - `this.player` alone accounts for 37,084 TS2571.
  - ABC `kGAMECLASS:CoC` emits as `unknown`.
- **Inference conflicts with declarations.** 114 declared concrete returns were overwritten with
  `Value` by conflict poisoning. `Creature::findPerk` is declared `Number` and returns both an
  `i64` literal and an `i32` local. Declared parameters never changed.
  - AS3 int literals come out `i64`, the same constant-width defect as §2.2.
  - This is direct evidence for R9 (declared types are fixed producers) and against equality.
- **Method-call results are never linked to the callee.** Lookup is by bare name, and Flash
  functions are named `Class::method`: 0 of 149,209 `call_method` sites link
  (`constraint_collect.rs:919`, `constraint_solve_hm.rs:997`).
- **Lexical lookups stay dynamic.** `findPropStrict`/`findProperty` lookups that the ABC binds
  statically remain dynamic: 183k RC0006 root values in 7,737 functions.
- **The IR types `this.player` as `Creature` while the ABC says `Player`.** The likely
  mechanism is HasField single-owner narrowing over a broken parent chain (`super_class` is
  qualified, classes are interned short) **[unverified at runtime]**.

**DoL (139,920)**
- **The `args[1]` bug (§2.3) is the largest single cause.**
  - There are 3,285 story variables; 2,163 have one concrete type at every `State.set`.
  - 316,402 `State.get` results still escape, and 19,883 TS2571 come from reading those
    single-typed variables.
- **About 31k TS2571 are variables written only with object or array literals** (a, R5).
- **Runtime definitions.** 25,575 TS2339 are `add/sub/…` missing on `SCEngine` in the runtime
  definitions. Arithmetic is emitted as untyped SystemCalls rather than builtin FuncIds, which
  is also an L2 issue per CLAUDE.md's operator rule.
- **Bitwise emit.** ~5.5k TS2362 are boolean `||` emitted as `| 0`.
- **Story JavaScript is never lifted.** It goes to `Engine.eval`, so ~8k `Engine.resolve`
  results are opaque. This is a genuine openness producer (R7) unless the JS is translated.

Across all five corpora the pattern is the same: the dominant mass is information the frontend
or backend loses, and the model share is small but real. The Flash data adds one more thing:
once declarations are seeded, the equality relation's poisoning is already overwriting them.

---

## 3. What the problem requires

Each requirement below is derived from §1 and tied to evidence in §2.

**R1 — Types flow forward from producers, through an inclusion relation, not equality.** *(Superseded by §14. The producer join gives the **value set**. The type is the solution over all evidence, with §14.6 for conflicts.)*
- *Why:* L4a, plus the evidence that equality is both use-driven and the generator of the
  compensating mechanisms (§2.2).
- *What it means:* a write `x ← v` adds `type(v)` to `type(x)`; nothing flows from `x` back to
  `v`. This applies to locals via SSA phis, parameters from arguments, results from returns,
  fields from stores, globals from stores, and container cells from element writes.

**R2 — The join is real and lives inside the analysis.**
- *Why:* locations genuinely hold several types (§2.3). The join must be associative and
  monotone, or the fixpoint is order-dependent. That was the prior design's LCA-fold problem.
- *Shape:* the result of joining differing scalars is a union of IR types. Joining `Value` with
  anything gives `Value`.
- *What it rules out:* core does not collapse Int ∪ Float to Float (L2). The backend lowers a
  union to `number` where its target makes them identical.

**R3 — Instances are sets of classes inside the analysis.**
- *Why:* field ownership is per concrete class. The Undertale `scr_monstersetup` case is the
  evidence: collapsing the receiver set to its nominal ancestor (`GMLObject`) *during*
  inference loses which classes acquire `myself`. Palsberg–Schwartzbach and RPython key fields
  per class for the same reason (§5).
- *Presentation is separate:* how a class set is written in the target (union, ancestor, or a
  structural interface) is decided at emit, from the solved sets. That choice is §10 O1.
- *Exact class vs cone.* A creation site produces an exact class. Several producers stand for
  "this class or any descendant" (a cone):
  - an inherited event's `self` in `Parent::create`;
  - `with(obj)` iterating `obj` and its descendants;
  - `other`;
  - a declared AS3 type `p: Monster`, or an interface type.

  The world is closed, so a cone can be expanded to a finite class set. But expanding it is a
  choice with costs, so it is §10 O8. AS3 interfaces need interface links in the IR, which core
  does not read today (§2.3).

**R4 — The call graph is computed inside the fixpoint.**
- *Why:* parameters are joins over callers, so missing callers make them unsound. That was the
  lesson of LCA attempts #3 and #4, and the user's "then complete it".
- *How:* function values (script ids, method variables, closures, `script_execute` targets)
  are abstract values: sets of FuncIds or closure-creation sites. An indirect call contributes
  argument flows to every callee in its callee set, and return flows back. Method calls dispatch
  over the receiver's class set. These are Palsberg–Schwartzbach's conditional constraints.
- *What it replaces:* the address-taken analysis, the opaque-indirect gate and the
  name-collision gate become unnecessary. A function reachable only through an unresolved
  dynamic call is an explicit openness case (R7), not a gate.
- *Prerequisite: references must be references.*
  - GML carries script ids, object indices, instance ids and asset indices as plain numbers.
    GMS1 pushes them as `Float(64)` constants (`variable_access.rs:52-53`), and 64b60f10 types
    GMS2.3 non-object asset refs, scripts included, as `Int(32)`.
  - A number gives R3 and R4 nothing to dispatch on: `script_execute(n)`,
    `with(global.target_obj)`, or `inst.id` later used as a receiver.
  - The frontend must therefore produce typed reference values for constant references:
    `ClassRef`, a function reference, an asset-reference kind.
  - Whether arithmetic on such references (`room - 35`) is modelled, and how, is a frontend
    representation question (§10 O7).

**R5 — Containers and handles have element cells keyed by allocation site.**
- *Why:* Bounty `inventory` and `advantages`, Undertale `text_data_en` through ds_map handles,
  and Dead Estate `Array(Value)`.
- *Rules:*
  - Each allocation site owns its cells: element, or key and value.
  - An element write through any value whose site set contains site A is a producer for A's
    cell.
  - Reads contribute nothing.
  - Sites are **not** merged. Merging (RPython's `ListItem.merge`) would make one site's element
    type depend on what another site receives at a shared consumer. That is the "phi input
    equated to its consumer" pattern L4a rules out. A draft of this document proposed merging;
    the refuter showed it reproduces the prior design's Example 1 (§9).
- **[analysis]** Soundness doesn't need merging, since a write through an alias already reaches
  every site in the alias's set. Only *extraction* to one declared `Array(T)` raises a question:
  - `x` holds `{A}` and `y` holds `{A, B}`.
  - Is `Array<cA>` assignable to `Array<cA ⊔ cB>`?
  - TypeScript arrays are covariant; Kotlin and Rust are invariant.

  That is a target property. Core can't decide it (L2), so how element types are extracted for
  locations that hold several sites is §10 O9.

**R6 — Builtin and runtime signatures are transfer functions, including parametric ones.**
- *Why:* `choose`, `ds_list_find_value`, `instance_create(obj)` (result is an instance of the
  class passed) and `array_push(a, v)` cannot be typed by a monomorphic signature. Today they
  are approximated by `Value` or by post-solver passes.
- *Mechanism:* generic signatures whose type parameters are instantiated **per call site**,
  from that call's argument flows. A type parameter that sits inside a container or handle type
  (`DsList<T>`) binds to that container's cell. Examples:
  - `choose<T>(...xs: T[]): T` — the result is the join of the arguments.
  - `instance_create<C>(x, y, obj: ClassRef<C>): C`.
  - `ds_list_add<T>(l: DsList<T>, v: T)` — `v` flows into `l`'s cell.
- *Parameter roles.* A type-parameter occurrence needs a **role**. "Parameters receive argument
  flows" is only right for write positions:

  | Role | Example | Flow |
  |---|---|---|
  | Write into a cell | `v` in `ds_list_add` | argument → cell |
  | Read key or probe | `k` in `ds_map_find_value<K,V>(m, k: K)`, `v` in `ds_list_find_index` | none; letting the probe flow into the key cell is the prior design's Example 2 |
  | Source/destination pair | `array_copy(dest, src)` | src cell ⊆ dest cell only |
  | Callback argument | `array_foreach(a, f)`, sort comparators, `with` bodies, `addEventListener` | the builtin is the *caller*: the cell flows into the closure's parameter cells |

  The callback role is forward, because the builtin is the caller, but it is a flow from the
  signature into a value. The roles have to be part of the signature language.
- **[analysis]** With roles, the mechanism is producer-driven. It is engine-neutral: generic
  signatures with roles are a type-language feature, not GML knowledge.
- *IR extension.* `ir/ty.rs` has no type parameters and no opaque handle types today. Its
  variants are Void, Bool, Int, UInt, Float, String, Array, Map, Option, Tuple, Instance,
  ClassRef, Function, Coroutine, InferVar, Union and Value. R6 therefore requires an IR
  extension (L1): type parameters, roles, and handle types that carry a cell (§6).
- *Operator transfer functions* (`add_any` over operand sets) must be stated in that same
  signature language: an overload table whose entries the frontend declares. Named-function
  logic in core would violate L2.
- *What it replaces:* `select`-by-name special-casing (`constraint_collect.rs:896-910`),
  InstanceTypeFlow and BuiltinOverloadSelect's post-pass. Operator specialisation becomes the
  transfer function of `add_any` and friends over operand sets.

**R7 — Openness is declared by producers, not guessed by gates.** *(Incomplete as written: R7
covers an unknown callee and dynamic values. It does not cover unknown **code**, which can write
any global or field and define classes. §12.2 adds the boundary that requires.)*
- *Why:* some producers are genuinely dynamic: AS3 `Object` (`*` is §10 O4),
  `variable_instance_get` with a non-constant name, `json_parse`, SugarCube state written by
  `Engine.eval`. They produce `Value`.
- *Rules:*
  - A function that may be invoked from outside the analysed program (runtime callbacks, event
    handlers) has its parameters produced by the invoker's declared signature.
  - A dynamic call whose callee set can't be resolved still has concrete *arguments*; only the
    callee is unknown. It flows its actual argument sets to every candidate callee, by arity
    or by the frontend's dispatch rule. **It does not inject `Value`.** Injecting `Value` would
    spell an unknown callee as a dynamic producer, which is the defect §9 identifies in the
    prior design.
  - No completeness gate is needed.
- *Cost of an unresolved call.* Under monovariant parameters (§10 O2), one unresolved
  `script_execute(asset_get_index(...))` adds its arguments to every arity-compatible script.
  GML scripts have no declared arity, so that is potentially every script. This is the
  "polymorphic code poisons precision" failure SpiderMonkey reports (§5).
  - **[analysis]** Resolving reference values (R4's prerequisite) and constant-string lookups
    keeps such sites rare.
  - How many remain after that is unmeasured.
- *Writes by computed name* are unspecified so far:
  - GML `variable_instance_set(inst, expr, v)`;
  - AS3 `this["btn" + i] = v`;
  - SugarCube computed keys.

  Writing to every field is sound but useless. Ignoring the write is unsound. The choice is
  §10 O10.

**R8 — An empty producer set at a reachable point is a U diagnostic (§1), with a cause.**
- *Why:* V/I. In a forward analysis an unresolved location means nothing reached it. That is
  one of four things:
  - a frontend information loss (a producer with no declared effect);
  - an untranslated writer (Dead Estate F1);
  - dead code;
  - **a genuine source bug**: a read of a variable nothing ever writes. In GML that is a runtime
    error, and Law 3 says to preserve it **[GML semantics unverified]**.

  The last one is not an inference failure. Should it be RC0006, a separate diagnostic, or
  emitted as-is? That is §10 O11.
- *"Loud".* CLAUDE.md calls RC0006 a hard error. Today it exits 0 as a "pipeline warning" on
  Twine and does not abort GameMaker runs either. Whether "loud" means abort is a policy question
  (§10 O11). Every corpus has hundreds or thousands of RC0006 today.
- *What the diagnostic should say:* name the location and the producer-less chain.
- *Two current RC0006 artifacts to fix:*
  - The validator must check only live values. 4,528 of Undertale's RC0006 and 75 of Bounty's
    come from `value_types` entries whose instruction was deleted.
  - Uncalled bodiless builtin stubs should not carry unresolved signatures. 552 of Bounty's
    RC0006 and 554 of Undertale's are signatures of builtins the game never calls.
  - Following the user's "if it doesn't [have a callsite], it's dead code", an uncalled function
    either isn't emitted or carries its declared signature.

**R9 — Declared types.** *(Superseded by §13.2's rewrite. Annotations are not type sources.
Runtime coercions and checks at typed boundaries are explicit IR ops whose results are
producers. Compiler-verified judgments resolve representation only. The original text below
treated declarations as fixed producers; that is wrong.)*
- *Why:* AS3 declares field, parameter and return types.
- *Original rules (superseded):*
  - A declared parameter type is what the parameter holds inside the body. Arguments that
    violate it surface in the target checker (L4b).
  - Declared fields and returns likewise.
  - A declared class type produces that class's cone (R3).
  - Inference fills only what is undeclared: locals and registers. Whether `*` counts as
    undeclared is §10 O4.
- *Evidence:* the current solver overwrote 114 declared AS3 returns with `Value` (§2.5).
- *Prerequisite:* the Flash frontend must stop erasing class types (§2.3).

**R10 — Under monovariance the domain is finite, so the fixpoint terminates without widening.**
- *Why:* scalars are a finite set. Instance values are subsets of a finite class set. Function
  values are subsets of FuncIds and closure sites. Containers are subsets of allocation sites,
  with element types held in cells rather than nested structurally. **[analysis]** No recursive
  types and no occurs check are needed for *inferred* containers, because `Array(Array(…))`
  nesting goes through cells.
- *Declared structural types* need their own lattice elements. Examples: AS3
  `Vector.<Vector.<int>>`, or a runtime function returning `Array<number>`. A container produced
  by a declaration has no allocation site. **[analysis]** Treating each distinct declared type
  as an opaque element keeps the domain finite, because the program text contains finitely many
  declarations.
- *Also needed*, and not yet designed: `Option`, `Tuple`, `Coroutine`, and bound methods
  (GML `method(inst, fn)`, which is a function value carrying a receiver set).
- *Polyvariance.* CPA-style context sensitivity keyed on argument-type tuples is exponential.
  Context-qualified allocation sites are unbounded if contexts may recurse. §13.4 keeps both
  finite: contexts are acyclic call paths, and recursive cycles are analysed monovariantly. That
  is finite but potentially exponential, and its tractability is an open measurement (§13.7). A
  cap, if one is ever needed, must fail loudly (§5: pytype and Julia fail silently at theirs).

**R11 — One inference run, on final-shape IR.**
- *Why:* §2.2's ordering problem. Passes that establish types must either be producers' transfer
  functions, run before inference, or be removed.
- *Rules:*
  - **mem2reg reads types today**, so it cannot simply move before inference. It picks the
    "uninitialised" sentinel by type: `Float(0.0)` for Float/Value/InferVar, `Null` otherwise
    (`mem2reg.rs:492-502`). Run before inference, that sentinel becomes a real `Const` producer.
    It would join `Float` or `Null` into every variable that has an unassigned path, e.g. a
    `string` loop variable becomes `String ∪ Float`.
  - Required change: an explicit **uninitialised marker** that contributes nothing to the join,
    with its emission decided per backend. Then mem2reg is type-free, it can run before
    inference, and the second solve disappears.
  - Passes after inference may read types but may not invent them.
  - Overload selection, constant folding and inlining *read* the solution.

---

## 4. The architecture

### 4.1 Abstract domain

An abstract value is a set drawn from:
- **Scalar kinds:** `Bool`, `Int(w)`, `UInt(w)`, `Float(w)`, `String`, `Null`/`Void`.
- **Instance classes:** `Instance(TypeId)`, exact or cone (R3, §10 O8), and `ClassRef(TypeId)`
  for the static side.
- **Function values:** FuncIds, closure-creation sites, and bound methods (a function plus a
  receiver set).
- **Container and record allocation sites**, each owning element or field cells.
- **Declared types** with no allocation site, as opaque elements (R10).
- **Reference values** for assets and handles, as the frontend's representation decides (R4,
  §10 O7).
- **The distinguished top `Value`**, which absorbs everything.

`Option`, `Tuple` and `Coroutine` still need elements. They are not designed here.

The join is set union, with `Value` absorbing. Every SSA value, parameter, return, field
(per class), global and cell holds one abstract value. The empty set is "no producer yet".

This is the internal representation only. The IR `Type` that is written back and emitted is
extracted from it (§4.5).

### 4.2 Transfer functions (forward only)

| Op | Effect |
|---|---|
| `Const` | its literal's kind. Constants must carry one consistent type (§2.2's Int(32)/Int(64) self-mismatch). |
| Phi / block param | ⊇ each incoming argument |
| `Call f(args)` | each arg flows into `f`'s param cell; the result ⊇ `f`'s return cell. For generic builtins: per-call instantiation, with role-directed flows (R6). |
| `CallIndirect c(args)`, `MethodCall` | conditional on the callee set or the receiver's class set (R4) |
| `GetField r.f` | result ⊇ ⋃ over classes C in `r`: `C.f` (inherited lookup). An empty `r` contributes nothing yet. |
| `SetField r.f ← v` | for each class C in `r`: `C.f ⊇ v` |
| `GetIndex c[i]` | result ⊇ the cell of each allocation site in `c` |
| `SetIndex c[i] ← v` | each site's cell ⊇ `v` |
| `ArrayInit` / `StructInit` / constructor `new` | a fresh allocation site; initial element/field writes are producers. Struct literals are this (§8). |
| `MakeClosure` | `{closure site}` with captures |
| `GlobalRef` / by-name state (`State.get`, `Global.get`) | the global's cell, keyed by an IR-level global identity that the frontend declares, not by an arg index |
| `Cast` / `Coerce` | the conversion's declared result |
| `TypeCheck` | `Bool` |
| Declared-dynamic producers | `Value` |

Nothing is generated at uses. There is no `HasField` constraint that can type a receiver, and
no `Equal`.

### 4.3 Classes, inheritance and fields

- **Field cells are per class.** A read on class C consults C's cell and its ancestors'.
- **Declaration placement is extraction, not inference.** Inference never merges field cells
  across a hierarchy.
  - *Where* a field is declared is derived (§13.6 O9): on the maximal classes whose entire
    instantiable cone receives it.
  - *How* an override with a narrower type, or container variance, is expressed is per-backend
    idiom. TypeScript allows narrowing; invariant targets don't.
  - The IR carries the per-class cells (L1).
- **Multiple interfaces (AS3)** only affect presentation and assignability. Inference works on
  concrete class sets, so there is no LCA-of-interfaces problem inside the solver. The prior
  design's D6 `Intersection` requirement was a consequence of collapsing to a single ancestor
  during inference.

### 4.4 Interprocedural closure and entry points

- **Reachability.** Analysis starts from the frontend-declared entry points: events, room
  creation code, runtime-invoked callbacks with their declared argument types, and Flash
  document/class constructors. It reaches functions through the call graph discovered in the
  fixpoint.
- **Unreachable functions** are dead (§10 O5 for emission).
- **Recursion** needs nothing special. A recursive call is a flow edge, and monotone set growth
  terminates.

### 4.5 Extraction to IR types

*(Revised by §12.3. One extracted IR `Type` per location is enough for TypeScript and Lua, but
not for Rust, Kotlin or GDScript. The IR must also carry per-location site sets and per-class
cells, and extraction policy is per backend.)*

After the fixpoint, each location's abstract value maps to an IR `Type`:

| Abstract value | IR type |
|---|---|
| Singleton scalar | that scalar |
| Several scalars | `Union` |
| Contains `Value` | `Value` |
| Class set | per §10 O1 |
| Function set | the `Function` signature extracted from its members' param and return cells |
| Container sites | `Array(T)` or `Map(K, V)` from the sites' cells, per §10 O9 |
| Empty | stays `InferVar`, reported by the U diagnostic (R8) |

Extraction of the IR fact is a pure function of the producer sets. Only the backend's choice
among sound *presentations* (§13.3 option ii) consults uses, and it never changes the set. That makes
L4a structural: no use can reach it. **[analysis]** The prior design claimed this property but
violated it through invariant decomposition (§9). A draft of this document violated it the same
way through cell merging (R5).

### 4.6 What disappears

Every mechanism in §2.2's compensation list goes away:
- poisoning and force-rebind;
- the `Value`/`Union` absorb arms;
- wildcard skips;
- ParamEvidence, the completeness, address-taken and name-collision gates;
- the LCA join loop and the `MAX_JOIN_PASSES` assert;
- `param_lower_bounds` (an ownerless script's `self` is the join of its callers' `self` sets);
- HasField single-owner narrowing and Step 4.5;
- usage suppression;
- the `select` special case;
- BuiltinOverloadSelect's separate pass (it becomes a transfer function reading operand sets);
- IntToBool and InstanceTypeFlow (replaced by producer evidence and generic builtin signatures);
- the mem2reg type join and the coalescer's numeric join (inference supplies phi types; the
  backend lowers unions);
- the second solver run;
- the arena, levels and occurs check.

ConstructorStructInfer becomes the field transfer function and stops being a separate pass.

This list is **[analysis]**, not a measured outcome. The effect on counts is unmeasured. In
particular, removing use-driven typing will turn some currently-typed values into RC0006 or
`Value` (§10 O3).

### 4.7 Cost

- The current solver takes ~39 s of ~49 s on Dead Estate. That is one debug-build measurement
  taken from the prior design; this investigation did not re-measure it **[unverified]**.
- Inclusion-based flow analyses are cubic in the worst case. Palsberg–Schwartzbach is
  exponential in the worst case because of method expansion.
- Production systems (SpiderMonkey TI, RPython) report acceptable scale. Crystal's experience is
  the cautionary data point: whole-program field inference cost 10 s and 940 MB on 40k lines,
  and it is why Crystal moved to "obvious" field producers (§5).
- **No cost measurement exists for this design.** A prototype on Dead Estate is the way to get
  one (§6).

---

## 5. Prior art

The prior-art agent fetched sources for these; see its URLs in the investigation record.

**Every whole-program compiler from a dynamic language to a static target uses forward,
producer-driven set or lattice flow solved to a fixpoint.** None uses unification as its main
mechanism.
- Systems: Palsberg–Schwartzbach '91, Agesen's CPA, Plevyak–Chien IFA, Shed Skin, Starkiller,
  RPython's annotator, Crystal, Stalin, Julia, HHBBC, SpiderMonkey TI.
- The partial exception is RPython, which unifies mutable container cells. R5 deliberately
  does *not* adopt that, because it makes element types consumer-dependent (L4a). The variance
  question it answers is moved to extraction (§10 O9).

**Closest analogues:**
- **RPython**
  - forward abstract interpretation;
  - instances join to their most precise common base, else a loud `UnionError`;
  - per-class attributes, generalised upward with reflow;
  - list cells merged on flow;
  - monovariant by default with opt-in specialisation.
- **Palsberg–Schwartzbach:** types are sets of classes, and late binding is handled with
  conditional constraints.

**Joins in the surveyed systems:**
- Union: Crystal (non-hierarchy), TypeScript, TAJS.
- Common supertype: RPython, Crystal `Parent+`.
- Error: RPython, Shed Skin. Those targets needed a single representation. TypeScript does not,
  and Rust and Kotlin would need sealed or tagged unions (Stalin emitted C unions with casts).

**Known failure modes worth designing against:**
- **Polymorphic-code poisoning in monovariant analysis.** SpiderMonkey: "a small amount of
  polymorphic code" poisons precision.
- **Crystal's whole-program field inference cost.**
- **Silent top at a depth cap** (pytype, Julia). This conflicts with the loud policy, so the
  domain must stay finite (R10).

**Relationship to Simple-sub.** Inclusion-based subtyping inference is proven equivalent to
monovariant 0CFA (Palsberg–O'Keefe '95; Heintze '95), but only for the Amadio–Cardelli system.
For Simple-sub specifically, the link is stated informally (Chen–Parreaux 2024) **[no fetched
proof]**. **[analysis]** Restricted to lower bounds without generalisation, Simple-sub computes
this design's producer sets. Its additions are:
- upper bounds and the lower ≤ upper check;
- let-generalisation;
- negative-position parameter types (the intersection of upper bounds).

The second and third are use-driven. The first duplicates what L4b assigns to the target
checker.

---

## 6. The frontend/core contract, and sequencing

Most of the work is here (§2.1). The contract has seven parts.

1. **Spelling.**
   - Solvable means a fresh, distinct `InferVar`. `fresh_var()` must allocate distinct ids, or
     placeholders must be renumbered at module construction. The var-0 aliasing is a defect
     today, under any design.
   - Genuinely dynamic means `Value`, and only when the *source* says so: manual "Any", AS3
     `Object`, and AS3 `*` subject to §10 O4.
   - The with-closure `_self` parameter is spelled `Value` (`with_body.rs:340-344`), and that
     must stop too.
   - GML script `argumentN` and returns are solvable (`translate/mod.rs:304`). The builtin
     generator's `Value` must be split into its four meanings: Any, Instance, Struct, unparsed.
2. **Preserve declared and tagged information.**
   - Flash: class and interface types become `Instance`/`ClassRef` (two-phase interning).
   - GML: use bytecode type tags on loads, stores and returns as producer evidence; type `self`
     and `other` by context; type room creation code `self` by the room instance's object.
3. **Declare every producer's effect.**
   - Builtin signatures, including generic ones with roles (R6). This needs the IR extension:
     type parameters, roles, handle types and an operator overload table.
   - Typed reference values for constant script, object and asset references (R4).
   - Interface links for AS3 (R3).
   - By-name state access mapped to IR global identities, not argument indices. This fixes the
     SugarCube `args[1]` break.
   - Entry points, with the argument types their invoker supplies.
4. **Translate correctly before typing.** This covers the Law 3 defects in §2.1:
   - the untranslated continuations (F1);
   - `with(expr)`;
   - with-closure `self` → `_rt`;
   - GMS1 global arrays;
   - stack-instance arrays;
   - `argumentN` writes;
   - v14 opcodes.

   Type measurements taken before these are fixed describe the wrong program.
5. **Backend/runtime honesty.**
   - `GameGlobalState` emitted from the IR globals' types (`emit/mod.rs:746-747`).
   - `instances` typed per class.
   - Missing imports.
   - Constructor calling convention (Dead Estate D2: 266 TS7009).
   - Remove emit-time `as` casts that stand in for inference (`emit/mod.rs:140-167`, the
     `wrap_class_refs_as_any` path), which L4c forbids.
6. **Engine knowledge out of core** (L2):
   - `"select"`, `"not_bool"`, `"length"`, `"_rt"`, `"classref"`;
   - `SugarCube.Engine.new` and `Flash.Object` in `ir/linear/emit.rs`;
   - the numeric `Float(64)` joins;
   - the GML `0.0` uninitialised sentinel in mem2reg.
7. **The U diagnostic (today RC0006) checks only live values.** Severity is §13.6 O11. Today RC0006 exits 0
   as a "pipeline warning" on Twine.

**Sequencing is a real branch point, and it is the user's** (§10 O6).
- Contract items 4 and 5 are independent of the solver and dominate the error mass.
- Items 1–3 are prerequisites for any solver to see evidence. Without them, the new solver's
  *gains* mostly don't materialise.
- The new solver still changes output on its own, by removing use-driven typing. That *loses*
  types that consumers currently supply (§10 O3).

The user's stated tiebreaker is "minimise the amount of time the codebase spends poisoning
itself". **[analysis]** It argues against measuring a new solver on a program the frontend
mistranslates. It does not by itself order items 1–3 against the solver swap.

---

## 7. Flow sensitivity and narrowing

- **Locals** are flow-sensitive through SSA: each definition has its own producer set, and phis
  join.
- **Fields and globals** are flow-insensitive (one declared type), which matches the target
  languages' declarations.
- **Narrowing** at `TypeCheck`, `!= noone` and `instance_exists` is left to the target checker
  for locals. **[analysis]** TypeScript narrows locals itself, but backends without
  flow-narrowing (Rust, Kotlin smart casts aside) would need explicit refinement nodes in the IR.
  That is not designed here, and the gap belongs in TODO.md when this is adopted.
- **`noone`/sentinel modelling** is a frontend representation choice. Is `noone` `Null` or
  `Float(-4)`? The frontend currently uses both, plus `null` from some runtime functions.
  Whichever it is, it must be one producer kind, chosen with the runtime (§10 O7).

---

## 8. The pending struct-literal change

**What it does.** The uncommitted change to the GameMaker frontend `lib.rs` does two things for
`___struct___*` helpers:
1. It forces `class_name = None`, so the helper's `self` is no longer the enclosing object's
   class.
2. It tags the helper as a constructor with a synthesised `func.class = "{Owner}Struct{n}"`, so
   ConstructorStructInfer collects its fields.

**Measured effect on Dead Estate.** The cached check of the pre-change binary versus the current
one isolates the change:

| Code | Change |
|---|---|
| TS2339 | −582 (all of `.song`/`.area`/`.name` on `OAnyaLevelController`: 112/98/90 → 0) |
| TS2322 | −40 |
| TS2345 | −16 |
| TS2551 | −10 |
| TS2552 | +145 |
| TS2304 | +81 |

These rows sum to −422. The corpus TOTAL moved by −424 (19,724 → 19,300); the other two come
from small changes in other codes.

**The measurement can't distinguish a fix from masking.**
- Each helper now emits `self: OAnyaLevelControllerStruct31`, but no such type is emitted.
  - The `_init.ts` interface emitter only emits an inferred `TypeDecl` whose short name is in
    `constructor_names`, the set of constructor *function* names (`emit/mod.rs:1498-1523`,
    verified by the refuter).
  - `struct_name()` prefers `func.class` (`constructor_struct_infer.rs:66-69`), so the type name
    never matches `___struct___…`.
- TypeScript treats the unresolved name as an error type and stops checking every use. Zero
  other diagnostics remain inside the 233 helpers.
- Some of the −582 TS2339 would legitimately stay gone with the type emitted. They came from the
  wrong-`self` fact error, which this change correctly removes. With checking disabled, the
  measurement can't say how many.
- The inference half works: `self` becomes a solvable variable, and the fields
  (`area: f64`, `name: string`, `song: i32`) are collected into type3865.
- **But no struct type can reach a use.** None of the 233 helpers is referenced from any IR
  function, because the code after the first nested function in the parent event is never
  translated (F1). All 40 `addScreen({area, …})` calls are missing from the output.

**What is right regardless of architecture.** A struct literal's helper runs with `self` bound
to the *newly created struct*, not the enclosing instance **[GML runtime semantics: unverified
against the manual; consistent with the CODE-name structure and the measured field sets]**.
Typing it as the owner's class is a frontend fact error. Removing it is correct under the
current solver and under this design.

**How this design does it.**
- A struct literal is an **allocation site** (`StructInit` or `@@NewGMLObject@@` with the helper),
  and the helper is its initialiser. The helper's `self` holds that site. Its `SetField`s are
  producers for the site's field cells.
- The type's identity is the allocation site. Its name is an emission concern, derived by the
  backend, not a counter-named class stored in `func.class`. Uses get the type because the
  construction op's result flows to them.
- Nothing here needs a "constructor" tag on the helper or a constructor-exclusion guard.

**Recommendation.**
- **Do not commit the change as it stands.**
  - It references types the emitter never declares, which adds 226 TS2552/TS2304.
  - Its net −424 can't be separated from masking.
- If the self-typing half is wanted before the architecture lands, it can go in standalone
  *after*:
  1. F1 (untranslated continuations) is fixed, so construction sites exist; and
  2. the emitter emits a declaration for every inferred struct type it references.
- Even then its field types inherit F5 (var-0 placeholder fields become `unknown`) for any
  field whose writer isn't a literal.
- The counter naming (`{Owner}Struct{n}`) is a decision about emitted names. Is it order-stable
  and unique across builds? The CLAUDE.md workflow rule says that's a design decision to surface,
  not one for an implementation patch to invent.
- The "do not commit as-is" verdict rests on evidence (the +226 and the disabled checking), not
  a preference. Whether to land the self-typing half early, after F1 and the emitter fix, or
  fold it into the architecture work is part of §10 O6.

---

## 9. Relationship to `solver-biunification.md`

This document **supersedes** it rather than revising it. A refuter checked its claims against
HEAD, and the history agent checked their provenance.

**Its premise was not an owner decision.** The engine family ("Owner-decided and not
relitigated") came from the orchestrator's brief, which put the premise out of its red team's
reach (§2.4).

**Its central Law 4 claim is refuted.**
- It says Law 4 "becomes structural" (§1.6, D5). But its invariant rules for Array, Map, Tuple
  and fields decompose `x <: y` into both directions. That puts an upper-position type into a
  lower-bound set.
- Example 1: `a = []` passed to `f(Array<Int>)` extracts `a: Array<Int>` from the consumer.
- Example 2: `GetIndex` on a map joins the *read* index's type into the map's key type.
- This document's first draft repeated the same error with cell merging. R5 now keeps per-site
  cells, and leaves the variance question to extraction, where it is target-dependent (§10 O9).

**Its D5 contradicts the user's only recorded rule on supertypes.** D5 keeps `Entity` when a
field use fails. The user said a supertype is acceptable only if it passes all constraints,
including field types (§2.4).

**Its openness design is internally inconsistent.** Uncertified parameters get `Sub(Value, p)`,
so they extract as `Value`, yet §5 predicts RC0006 for them. They would quietly become
`unknown`, which is close to spelling a placeholder as `Value`.

**Several of its factual measurements are unconfirmed or stale.**
- The 79% wall-clock share is one debug run.
- The probe counts (12,970 poisonings and others) were measured with instrumentation that was
  reverted without an artifact.
- The baselines predate 13ba7f4a and 64b60f10.

**It does not address most of the error mass.** That mass is TS2571 on dol and flash/cc,
frontend dynamics it classifies as honest top; and TS2339, field inference it does not design.
It also misses the var-0 aliasing, the frontend-pass ordering, `argumentN` seeded as `Value`,
and Flash's class erasure.

**What carries over:**
- its code facts that the refuter confirmed (dead levels, no generalisation, `Subtype` never
  constructed, two solver runs, `ConstraintCollect` transform dead);
- its insistence on fewest decision points;
- the user's resolved F1 tiebreaker ("minimise poisoning time").

The engine family, the LCA rule, the certificate mechanism and the Phase plan do not carry over.

`solver-biunification.md` is left unedited in this commit. Marking it superseded in its header
is a one-line follow-up the user may want.

---

## 10. Decisions (superseded: resolved in §13)

*Historical.* This section first presented these items as equally valid options. Most have a
derivable correct answer, which §13 gives with its reasoning. The text below is kept so the
derivations can be checked against it.

**Options the laws already exclude.** These are recorded so they are not re-offered:
- *Always emit the common ancestor for a class set.* It reproduces TS2339s (~4k on Undertale)
  that the producer sets show are not source violations, which conflicts with the Goal's
  honesty bar.
- *Function cloning per context (Starkiller).* Its output is not "indistinguishable from a
  skilled human port".
- *"A defined exception" to the backward-propagation ban.* CLAUDE.md says "adjust the law —
  don't add a corollary", so O3 is phrased as whether to adjust the law.

**O1 — How a multi-class instance set is presented in emitted code.**

| Option | Cost |
|---|---|
| a. Union of the concrete classes, collapsing a complete subtree to its root | Honest; always reflects the fields actually written. Can be long: up to 79 classes for `scr_monstersetup`. Not how a human writes a script's `self`. |
| b. The common ancestor if every field and method used on the value exists on it, else (a) | The user's Apr 25 rule ("supertype is okay IF the supertype passes all constraints … field types"). A use chooses between two producer-derived *presentations* and never changes the producer set. It is still a use influencing an emitted type, which the literal text of Law 4 prohibits. Choosing (b) means ruling on that tension, and if so adjusting the law's wording. |
| c. A synthesised structural interface of the fields the producers' classes share | Closest to a human port for script `self`. Introduces emitted types with no source counterpart, which need naming (the same naming question as §8). |

**O2 — Polyvariance.**

| Option | Cost |
|---|---|
| Monovariant (one producer set per parameter, the join over all callers) | Simplest. RPython's default. Keeps R10 finiteness. Known to poison: one odd caller widens a helper for everyone, and unresolved dynamic calls amplify it (R7). |
| Context-sensitive analysis (CPA-style per argument-type tuple), collapsed at emit to generic signatures | Closer to a human port for genuinely polymorphic helpers. Exponential in the worst case, and needs a loud cap (R10). No surveyed system does the emit-time collapse to generics **[unverified]**. Needs IR generics, which overlaps with R6's extension. |

The magnitude is currently masked by frontend losses. Dead Estate's `hurt` (100+ callers) and
Undertale's script `self` are the visible cases. A measurement after §6 items 1–4 would size it.

**O3 — Does the backward-propagation ban stand as written?**
- From Feb to Apr the user asked for typedef-driven bidirectional inference, and for
  use → return flow specific to GML (§2.4). CLAUDE.md bans backward propagation, and this
  design follows the ban.
- Removing HasField narrowing and consumer typing will turn some currently-typed values into
  RC0006 or `Value`. Dead Estate has 8,573 consumer-typed values today. How many lack a producer
  is unmeasured.
- The options are to keep the law as written, or to adjust its text (per CLAUDE.md, a law is
  adjusted rather than given a corollary).

**O4 — AS3 `*`, a declared dynamic contract.**

| Option | Cost |
|---|---|
| Keep `*` as `Value` | Faithful to the declaration. Emits `unknown` where all producers are numeric (`cockArea(): *` returns products of numbers). Only ~0.9% of Flash CC errors trace to `*`/`Object`/`Function`. |
| Treat `*` as undeclared and infer it from producers | Better output where producers agree. Overrides an explicit author declaration. |

**O5 — Emitting producer-less locations.**
- **Functions with no call site.** Omit them, or emit them with whatever declared signature
  exists. The user's "if it doesn't [have a callsite], it's dead code" bears on this, but doesn't
  say whether dead code is emitted (Law 3 vs output size).
- **Container cells never written.** `never[]`, RC0006, or something else. No recorded
  statement covers this.

**O6 — Order of work.**

| Order | Cost |
|---|---|
| Frontend/backend correctness first (§6 items 4–5) | Every later measurement describes the right program. Longer period running the old solver. |
| Contract items 1–3, then the engine | Evidence exists before the engine lands. The old solver's use-driven typing keeps operating on better inputs in the meantime. |
| Engine first | Measures the engine on a mistranslated program, which the "minimise poisoning time" tiebreaker argues against. Removes use-driven typing soonest. |

The struct-literal self-typing (§8) slots into whichever order is chosen. It is gated on F1 and
the emitter fix either way.

**O7 — Frontend representation of GML scalars and references.**
- **Bool vs number.** `visible = false` and `visible = 0` produce `Bool | Float` under R2. That is
  honest, though a human port would likely write `boolean`. Whether GML `true` is a Bool producer
  or the number 1 is the Law 3/Law 4 question TODO.md already lists as open (Fix C vs L3033).
- **Int vs real.** Are the bytecode int and real tags *source* semantics or VM storage format
  (§2.3)? Law 4 forbids the latter.
- **`noone`.** `Null`, or a numeric sentinel? Today the frontend uses three representations.
- **References.** Instance, object, script and asset references that the code also uses in
  arithmetic: distinct reference kinds, or numbers (R4)?

**O8 — Cones: how "this class or any descendant" is represented.**

| Option | Cost |
|---|---|
| Expand to the finite set of descendants (closed world) | Uniform with R3. Sets get large for `GMLObject`-rooted cones such as `other`. |
| Keep a cone as a distinct lattice element | Compact. Every transfer function and field lookup must handle it. Extraction can print the root directly. |

Either way, AS3 interfaces need interface links in the IR.

**O9 — Variance and declaration placement at extraction.** These are target properties, so the
backend decides, but the IR must carry what it needs:
- Element types of locations that hold several container sites (R5).
- Where a field written on several classes is declared, and whether a subclass may narrow it
  (§4.3).
- The open question is whether the IR carries per-site and per-class cells for the backend to
  resolve, or core resolves them under a target-declared variance policy that the backend passes
  in. The second option puts a target parameter in core's interface. Whether that respects L2 is
  the user's ruling.

**O10 — Writes by computed name** (`variable_instance_set(inst, expr, v)`, AS3 `this[expr]`,
SugarCube computed keys).

| Option | Cost |
|---|---|
| Write `v` to every field of the receiver's classes | Sound. Destroys precision for every class such a write reaches. |
| Resolve the name to a set when it is a constant or constant-derived string, and otherwise treat the receiver's classes as having a dynamic field bag (an index signature in TS) | Precise where resolvable. The bag is an honest `Value` channel, but it is a new IR concept. |
| Ignore the write | Unsound: types claim fields hold what they don't. Excluded by Law 4 if chosen knowingly. |

**O11 — Producer-less reads and how loud RC0006 is.**
- A reachable read of a location nothing writes. That can be a genuine source bug (GML "variable
  not set before reading"; R8). Should it be RC0006, a distinct diagnostic, or emitted to fail
  at runtime as the source does (Law 3)?
- Does "loud" mean the run aborts? CLAUDE.md says "hard error". Today the code doesn't abort, and
  every corpus has hundreds or thousands of RC0006.

## 11. Unverified and not measured

- The cost of the proposed analysis on the real corpora. No prototype was built.
- **Designed only in outline:**
  - the signature language for R6 (type parameters, roles, handle types, operator overload
    tables);
  - lattice elements for `Option`, `Tuple` and `Coroutine`;
  - bound methods;
  - the cone representation (O8).
- Whether per-literal record types cover DoL's literal-initialised story state, or row types are
  needed.
- How many unresolved dynamic calls (R7) remain once constant references are typed, and so how
  much monovariant poisoning they cause.
- How many of Dead Estate's 8,573 consumer-typed values have a producer that would type them
  under R1. That is, how much RC0006 rises when backward propagation is removed.
- GML runtime semantics for struct-literal `self`, `other` in collision events, fall-through
  return values, and `object_index` exact-match semantics. All are from code structure and
  agent knowledge, not the manual.
- The Flash parent-link key mismatch, and whether Flash method names ever match `Class::method`
  functions.
- The exact mechanism that makes `i`/`yy` in Bounty `Stats::draw` `Value` after inlining.
- The formal equivalence of Simple-sub with 0CFA (informal only, Chen–Parreaux).
- Whether `--fixpoint`'s extra resolution comes from the frontend passes.

---

## 12. Coverage: every IR construct, every planned engine, every planned backend

Added in answer to the question "does this work for every type of IR ever". Three read-only
agents checked the design against:
- every `Op`, terminator and `Type` variant in core (`ir/inst.rs`, `ir/ty.rs`, `ir/module.rs`);
- every engine in `docs/targets/`;
- the planned backends (TypeScript, Love2D/Lua, Bevy/Rust, Godot/GDScript, Android/Kotlin).

**CHECKED** means read in code (file:line) or stated in a target doc. **REASONED** means the
agents' knowledge of the engine or language, with no source read: treat it as unverified. Only
the TypeScript backend exists; the others are names in `TODO.md:2822-2828, 4280-4283`.

### 12.1 IR constructs

| Construct | Verdict | Reason | Basis |
|---|---|---|---|
| `Const` | **Breaks as written** | `Constant::Null.ty()` is `Option(Value)` (`value.rs:44`), so deriving Null's producer from `ty()` makes `Value` absorb every nullable location. Rule: Null is the `Null` scalar; Int width fixed as in §2.2. | CHECKED |
| mem2reg sentinel `Const` | **Breaks R11** | Fixed in R11 above: needs a non-producing uninitialised marker. | CHECKED `mem2reg.rs:482-513` |
| `Alloc` / `Load` / `Store` | **Missing from §4.2** | Escaping allocs survive mem2reg: closure captures and taken addresses (`mem2reg.rs:82-106, 297-333`). Needs pointer values carrying sets of one-cell sites. `Store` adds to the cells, `Load` reads them. This also covers ByRef captures and by-ref parameters. | CHECKED |
| `GetField` / `SetField` | Holds for plain fields; **needs** more | Needs: dispatch to getter/setter cells when the class defines accessors (AS3 getters lower to `GetField`); per-class *static* cells for `ClassRef` receivers; mixed class/struct-site receivers. | CHECKED inst.rs:83; rest REASONED |
| `GetIndex` / `SetIndex` | Holds for containers; **breaks** for computed property names | Flash lowers a runtime multiname to `GetIndex` on an *instance* (flash `translate.rs:519-557`). O10 covers writes only; reads and calls by computed name are unspecified. | CHECKED |
| `Call` | Holds positionally; **needs** more | Rest params are `Array(Value)` (a solvable thing spelled `Value`; gamemaker `translate/mod.rs:188-194`). Missing-arg/default producers are unstated. Keyword, `**kwargs`, `ParamArray` and `Optional` binding (Python, VB6) are unstated. | CHECKED / REASONED |
| `MakeClosure` | **Needs** | Callee is named by String (`inst.rs:107-110`). Capture flow into `capture_params` is unstated. `CaptureMode::ByRef` needs the Alloc cells. Flash builds closures with `SystemCall newFunction`, not `MakeClosure`. | CHECKED |
| `CallIndirect` | Holds (R4) | Except with spread args. | REASONED |
| `MethodCall` | Holds in principle; **needs** more | Dispatch is by method-name String (`inst.rs:120-124`), so it needs name → FuncId per class, including interfaces (`ClassDef.interfaces: Vec<String>`). See also method tables as cells (§12.2). | CHECKED |
| `SystemCall` | **Missing from §4.2 entirely** | It is the main semantic channel: ~48 Flash sites, ~220 Twine sites. It hides `new`, object literals, closures, class creation, generic instantiation, iteration, by-name scope lookup, `throw`, arithmetic, passage navigation, `eval` and key deletion. Its only typing is the arg-index-keyed `SystemCallTypeRule` (`module.rs:414-441`), the `args[1]` bug class. Each `(system, method)` needs an R6 signature, plus a **by-name-key role** for constant strings selecting a global, slot, class or function. Or the frontend lowers it to a `Call`. | CHECKED |
| `Cast` | **Needs** | `NullableCoerce` (AS3 `as`) is typed `T` but yields `T ∪ Null` (`builder.rs:798-800`). | CHECKED |
| `TypeCheck` | Holds (§4.2 → Bool) | Narrowing for non-TS backends needs refinement nodes (§7). | CHECKED |
| `StructInit` / `ArrayInit` | Holds; **breaks** on spread | SugarCube encodes `{...x}` as a field named `"__spread__"` (sugarcube `translate.rs:477-480`), and array spread likewise (`:455-458`). | CHECKED |
| `Spread` | **Breaks** | It is a value whose type is the operand's type (`builder.rs:877-879`), but it only means something by position, and it destroys positional argument mapping. It should be an attribute of the containing init or call, with cell-to-cell flow rules. | CHECKED |
| `TupleInit` / `Tuple` | **Not designed** | Needs per-position cells. Unused today (0 uses). Also needed for multiple returns. | CHECKED |
| `Yield` / `CoroutineCreate` / `CoroutineResume` / `Coroutine` | **Not designed, and the IR is inconsistent** | `Yield` returns a resume value, but `CoroutineResume` has no operand to send one (`inst.rs:149`), so `Yield`'s result has no producer. Every VN/IF engine (NScripter, Suika2, Ren'Py, Ink waits) and Python generators need this. | CHECKED |
| `GlobalRef` | **Breaks: several meanings** | It is used as a value read (Flash `GetGlobalSlot`), an address for `Store` (Flash), an asset/class reference by name (GML), and a function reference (Twine). Split it into global-address and named-reference forms. | CHECKED flash `translate.rs:1197-1208`, gml `ops.rs:1321-1330`, sugarcube `translate.rs:1594` |
| Block params, `Br`, `BrIf`, `Switch` | Hold | No edge narrowing (§7). | CHECKED |
| `Return` | **Needs** | `Return(None)` under `Module.implicit_return_value` (GML returns 0) is not a producer. The frontend must emit an explicit one. | CHECKED module.rs:576 |
| Throw / try-catch | **Breaks** | There is no throw terminator; throw is a Void `SystemCall`, so control falls through. Flash handler blocks get a `fresh_var` param that no edge supplies (`translate.rs:63-81, 178-187`), so they are RC0006 by construction. The try range and catch type are never read. Needs exceptional edges carrying the thrown-value set with a catch-type filter, and a per-function "throws" cell. Affects AS3, Java, C#, GMS2.3, TJS2, Python, Ruby and VB6 `On Error`. | CHECKED |
| Entry points | **IR too weak** | `Module.entry_point` is a single `Option<EntryPoint>` (`module.rs:21-28, 465`). §4.4 needs a list, by FuncId, with invoker-supplied argument types: events, room code, passages, callbacks, `StaticInit`, async events. | CHECKED |
| `Instance` over `TypeDecl::Enum` | **Not designed** | Enum variants have payloads (`module.rs:298-302`), but no op constructs or matches them. Needed for sum types in statically typed sources. | CHECKED |
| `Option` | **Not designed** | Extraction of `{Null, X}` is a target choice: TS `T \| null`, Rust `Option<T>`, Kotlin `T?`. | CHECKED |
| Declared `Union` input | **Needs** | Must be read as the set of its members. | REASONED |
| async/await, computed goto, prototype mutation, multiple returns, integer overflow | Async needs coroutine or callback roles. Computed goto lowers to `Switch` when its target set is finite. Prototype mutation is §12.2 runtime class creation. Multiple returns need `Tuple`. Overflow is per-builtin semantics, and the lattice keeps `Int(w)`/`UInt(w)` distinct. | | REASONED |

### 12.2 Planned source engines

| Engine | Verdict | What it breaks or needs | Basis |
|---|---|---|---|
| GameMaker GMS1/2 (active) | **Holds**, with §6 plus exception flow (GMS2.3 `try`/`catch`) and async events as entry points | | CHECKED design §2; try/catch REASONED |
| GameMaker 5–8 | **Breaks** at unknown code and runtime class creation | `execute_string`/`execute_file`, `object_add`/`object_event_add`, `variable_local_set`. No type tags ("no typed stack"). The GM8 doc may describe the wrong artifact: GML may be stored as source text, and the Hotline Miami `.wad` may not be GM8 data. | Doc CHECKED; rest REASONED |
| Flash / AS3 (active) | **Needs** | Interface links. The discarded `is_sealed` flag (it distinguishes a legitimate dynamic-field write from a defect, O10). Declared `Array` with an undeclared element (a partial declaration). Declared-type nullability. Exception flow. String-keyed listener registries. Bound methods. Openness through `Loader` and `getDefinitionByName` (both exist in `runtime/flash/ts/flash/system.ts`). | CHECKED / REASONED |
| Java applets | **Needs a lot; R9 alone does not suffice** | Erased generics leave `Object` plus `checkcast`, so user-level type parameters must come from `Signature`. Declared-type nullability. Java's target-typed inference (diamond, generic methods): reconstructing it collides with L4a as written. Boolean/char/short locals are erased to `int` without `LocalVariableTable`. Exception edges. Reflective reachability (`Class.forName`) needs keep-rule declarations, or reflectively reached code looks dead (a Law 3 break). JRE classes belong in the class universe for interface cones. FuncId identity must include the descriptor (overloads). | Doc CHECKED; rest REASONED |
| Silverlight | **R9 covers the types but the IR can't express them** | User generics (reified: `typeof(T)`, `new T()` need witnesses on erased backends). Value types. `ref`/`out`. Interface lists. Char and Decimal. Implicit nullability. Exceptions. Data-binding by property name. Runtime-loaded assemblies (so O8 cone expansion is unsound there). R9's text must say "anything declared", since IL locals are declared. | Doc CHECKED; rest REASONED |
| VB6 | **Holds with additions** | ByRef is the default, so callee writes need a producer edge back to the caller's location. `Variant` is a declared dynamic (the O4 question). Late-bound `Object` gives honest `Value`. Currency, Date and `True = -1`. UDTs are value types. `Implements`. `Optional`/`ParamArray`. `CallByName`. `On Error`. | Doc CHECKED (it doesn't mention Variant, ByRef or UDTs); semantics REASONED |
| Director (Lingo) | **Breaks** | `do`/`value()` run code from strings. Delegation goes through a runtime `ancestor` property, so the parent chain is dynamic. Score and cast data are producers. The program spans several movies and casts with shared globals, and Xtras are native. Dispatch is by message symbol with fall-through. | Doc CHECKED (Xtras, linked casts, `go to movie`); rest REASONED |
| HyperCard / ToolBook | **Breaks** | `do`/`value` and self-modifying `set the script of`. The message path depends on runtime state (`start using`). Field contents are producers. Several stacks. Everything is a string, so whether the lattice does anything for scalars is a frontend representation question. | Doc CHECKED (send, hierarchy, XCMDs); rest REASONED |
| Inform (Z-machine/Glulx) | **Breaks without a memory model** | The world is closed, but values are untyped words over flat memory with address arithmetic. Needs abstract static regions with offsets (pointer analysis), plus recovery of reference kinds from words. The object and property tables are static producers. The Inform 7 heap allocator collapses every allocation under monovariance, so it needs allocator recognition or O2 polyvariance. | Doc CHECKED (VM, opcodes); rest REASONED |
| Ink | **Holds with additions** | `VAR` initialisers are producers. Divert targets are function values. `ref` params need references to global cells. LIST values are a new scalar kind. `EXTERNAL` functions and host writes need a declared host boundary. | Doc CHECKED; rest REASONED |
| KiriKiri (KAG/TJS2) | **Holds** for KAG with constant names; **breaks** at `eval`/`Scripts.execStorage` | The macro registry is keyed by name and filled by execution. Storages are loaded by computed name. `incontextof` rebinds closures. If a game modifies the KAG system scripts, lifting them is required for a closed world. | Doc CHECKED; rest REASONED |
| Construct 2/3 | **Holds**, with additions | Declared instance variables (R9). Families are cones (O8). Picking means receivers are class cones. Function-plugin calls by string (R4). JS addons need signatures. Layout instance values are producers. The doc may describe the project format rather than the shipped export. | Doc CHECKED; rest REASONED |
| Narrat | **Holds** | Config-declared state is a producer; plugin commands are R6 builtins. | Doc CHECKED; rest REASONED |
| Artemis | **Can't assess** | The script format is undocumented. If it is Lua (reasoned, uncertain), it needs metatable delegation, unknown code and computed globals. | Doc CHECKED |
| NScripter | **Holds** | The variable-bank sigil fixes each global's type. Waits are `Yield`, so it needs the coroutine element. Computed indices, if any, need §12.4 #6. | Banks CHECKED; rest REASONED |
| PuzzleScript | **Holds** (nearly vacuous) | The frontend constructs every type. | CHECKED |
| QSP | **Holds for scalars** (sigil-typed); **needs** more for the call graph | Code in strings (`setact`, and `DYNAMIC`). Location references from strings. `args[]` index cells. Unknown arity means R7 flows to every location. | `setact` CHECKED; rest REASONED |
| RAGS | **Holds** | Object references by name need a reference kind. The doc's "or directly to TypeScript" (`rags.md:40`) bypasses the IR (Law 1). | CHECKED / REASONED |
| Ren'Py | **Holds in principle; needs many additions** | Python: monkey-patchable classes, multiple inheritance and MRO, keyword/`*args`/`**kwargs`, generators, exceptions, bigint, dunder operator dispatch over class sets, dict-as-record per-key cells, `exec`/`eval`, stdlib signatures, and runtime classes subclassed by game code. | Doc CHECKED; rest REASONED |
| RPG Maker VX Ace (Ruby) | **Needs** | Reopened classes and `alias` chains, so method tables must be cells. Mixins and MRO. `send`/`method_missing`/`instance_variable_get` are computed-name reads and calls. Symbol and bigint. Exceptions. Script commands as Ruby strings. | Doc CHECKED; rest REASONED |
| RPG Maker MV/MZ | **Breaks the closed world as planned** | The doc's patch-in-place strategy and "plugin compatibility shim" (`rpgmaker.md:68-75, 90`) leave the JS engine and plugins unlifted, and they can write any variable. Needs either a JS lifter or the external-code boundary. Numbered variable banks with indirection need computed addressing. | Strategy CHECKED; rest REASONED |
| SRPG Studio | **Not reached** on the planned path ("No IR pass is needed … JS can run directly", `srpg-studio.md:43`). That path ships the original JS, which conflicts with CLAUDE.md's no-bundling goal. If lifted, it needs a JS frontend with prototype method tables. | | CHECKED / REASONED |
| SugarCube (active) | **Holds partially; needs** the external-code boundary | Which cells eval'd JS and `Macro.add` bodies may write. Widget `_args` cells. `setup.*` filled from JS. | CHECKED |
| Harlowe (active) | **Holds with additions** | Collections copy on assignment, so each copy is a new site (value semantics). Typed variables and macro parameters are declared producers. Colours, changers and hooks are opaque kinds. | Doc CHECKED; copy semantics REASONED |
| Suika2 | **Holds** | Coercion is a forward `Cast`. The doc contradicts itself about variable types (`suika2.md:50` vs `:79`). | CHECKED |
| TyranoBuilder | **Needs** | JS lifter for `exp=` (the doc lists it). Computed label targets. External-code boundary for `[iscript]` and plugins. | `exp=` CHECKED; rest REASONED |
| Wolf RPG | **Holds** for declared database cells; **needs** computed addressing | Variable references are integers that can be computed. | Typed cells CHECKED; indirection REASONED |

### 12.3 Planned backends

| Backend | Verdict | What extraction needs | Basis |
|---|---|---|---|
| TypeScript | **Holds** (the design was tuned on it) | — | REASONED |
| Love2D (Lua) | **Holds**; type extraction is irrelevant | Operation lowering reads operand producer sets: string `+` must become `..`; `0` is truthy, so numeric conditions need explicit compares; `nil` deletes table entries; arrays are 1-based. `Bool \| Float` operands need runtime helpers, which are legitimate backend primitives. | REASONED |
| Bevy (Rust) | **Needs a lot** | Each distinct union needs a *named* sum type (the §8/O1c naming question). Inheritance has to be lowered. `Value` becomes a runtime enum. Function-set signatures need adapters. Mutable aliasing needs `Rc<RefCell<…>>`, and choosing ownership needs site sets and escape information that a single extracted `Type` discards. Monovariant union parameters (O2) cost a wrap and a match at every call. | REASONED |
| Godot (GDScript) | **Breaks honest extraction** | No unions, no interfaces, `Callable` is unsigned, primitive `int` is non-nullable. Most multi-producer locations can only be `Variant`, which looks like L4c widening yet is what a human GDScript port writes. | REASONED (Godot 4.x versions unverified) |
| Android (Kotlin/Java) | **Needs** | Scalar unions need sealed wrappers (`Any` would be widening). Synthesised interfaces have to be added to each class. Declared-type nullability decides between `Foo?` everywhere and dishonesty. Smart casts need refinement nodes. | REASONED |

**Where the design assumed TypeScript (L2):**
- §4.5's single extracted `Type` per location.
- O1's options, phrased as one global choice.
- R5 and O10's garbage-collected aliasing.
- O10's "index signature".

The lattice core itself is neutral.

### 12.4 Design changes this requires

The R11, R7 and §4.5 fixes are made inline above. The remaining changes are listed here. They are
not designed yet, and each needs design work before implementation. The items marked *open*
have more than one workable answer and are listed in §12.5.

1. **§4.2 rows** for `Alloc`/`Load`/`Store`, with pointer values that carry sets of one-cell
   sites. These also serve ByRef captures and by-ref parameters (VB6 default, C# `ref`/`out`).
   Add a by-ref flag on `FunctionSig` and a reference `Type`.
2. **`Const` rule:** Null is the `Null` scalar, never `Constant::ty()`.
3. **`SystemCall` eliminated as an untyped channel.** Every `(system, method)` gets an R6
   signature, or the frontend lowers it to `Call`. Add a by-name-key role. Delete
   `SystemCallTypeRule`.
4. **Split `GlobalRef`** into global-address and named-reference forms.
5. **Exception flow:** a throw terminator, exceptional edges carrying thrown-value sets with
   catch-type filters, and a per-function throws cell.
6. **`Spread`** becomes an attribute of init and call operands, with cell-to-cell rules. Remove
   the `"__spread__"` encoding.
7. **Calls:**
   - rest-param sites (per call site or per callee: *open*);
   - default and missing-arg producers;
   - keyword, `**kwargs`, `ParamArray` and `Optional` binding declared per frontend.
8. **Accessor dispatch, static cells, computed-name reads and calls.** O10 is extended to reads
   and calls.
9. **Entry points as a list** by FuncId, with invoker argument types. Function and class
   references by ID, not String: `MakeClosure`, `CoroutineCreate`, `super_class`, `interfaces`,
   `MethodCall` resolution.
10. **Lattice elements:**
    - `Option` (extraction per backend);
    - `Tuple` (per-position cells, multiple returns);
    - `Coroutine`, after fixing `CoroutineResume` to carry the sent value;
    - enum variants, with construct, discriminant and payload ops;
    - bound methods;
    - declared `Union` inputs read as member sets.
11. **Method tables as cells.** A per-class method slot holds a set of function values. This
    covers monkey-patching (Ruby, JS prototypes, Python) and GML method variables.
12. **Several supertypes:**
    - interface lists (AS3, C#, VB6, Java);
    - a linearised MRO for mixins and multiple inheritance (Ruby, Python);
    - `TypeDecl.parent` becomes an ordered ancestor list plus interfaces;
    - runtime/library classes join the class universe.
13. **Value semantics:** a value-type flag on `TypeDecl`, where each copy is a new site
    (C# structs, VB6 UDTs, Harlowe collections).
14. **User-level generics in the IR,** with constraints and a reified-generic representation for
    erased backends. This also serves O2's collapse to generics.
15. **More scalar kinds:** bigint, Char, Decimal, Currency, Date, Symbol, ink LIST. Either
    frontend-declared opaque kinds or new IR variants (*open*).
16. **The external-code boundary.** This is the main *break*. The frontend declares:
    - (a) functions callable from unlifted or eval'd code, as entry points;
    - (b) globals and fields that such code may write, with a declared type or `Value`;
    - (c) whether such code may define classes or handlers.

    Under (c), cone expansion (O8) is unsound. Policy is *open*.
17. **Dynamic delegation:** a lookup through a runtime-valued parent (Lingo `ancestor`,
    HyperCard message path, TJS `incontextof`, Lua metatables). It is a conditional constraint
    on the parent field's producer set. §4.3's static parent chain does not cover it.
18. **Static data as producers:** room and layout instances, Score and casts, Inform object and
    property tables, HyperCard fields, ink `VAR` initialisers, config files. §4.4 lists only
    entry *code*.
19. **Multi-file program units:** movies and casts, stacks, SWFs, jars, assemblies, storages.
    Declared in the manifest; missing parts become declared boundaries.
20. **Computed addresses:** numbered variable banks with indirection, and argument arrays.
    Either frontend resolution of constant indices or a value-aware index abstraction (*open*).
21. **Flat-memory VMs** (Inform): abstract static regions with offsets, plus recovery of
    reference kinds from words. This is pointer analysis, a separate sub-design.
22. **Per-backend extraction.** The IR carries per-location site sets and per-class cells. O1,
    O9 and scalar-union lowering become per-backend. Operation lowering (Lua) reads operand
    sets.
23. **Rewrite R9** for statically typed sources: "anything declared" includes declared locals.
    The nullability of declared reference types and refinability are *open*.
24. *(Stale: resolved by `8abc328c`, which rewrote the target docs; see §13.6.)*
    **Doc-level conflicts with the closed-world premise** (not inference issues; for the
    user):
    - MV/MZ plugin shim (`rpgmaker.md:90`);
    - SRPG "no IR pass" (`srpg-studio.md:43`);
    - RAGS "directly to TypeScript" (`rags.md:40`);
    - possible wrong artifacts in `artemis.md`, `gamemaker8.md` and `construct.md`.

### 12.5 Further decisions (superseded: resolved in §13)

**O12 — Policy for unknown code** (eval, `do`, `execute_string`, plugins, runtime-loaded code).

| Option | Cost |
|---|---|
| Require the frontend to resolve the code (constant strings compiled statically), with a hard diagnostic otherwise | Precise. Blocks games that really compute code. |
| A havoc effect | Sound. Writes `Value` into every name-addressable global and field and makes every function an entry with `Value` arguments, which destroys precision for the whole program. |
| A manifest-declared bound on what the code touches | Precise and sound if the bound is right. Relies on a human or frontend declaration being correct. |

**O13 — A target that cannot represent an extracted type** (GDScript unions, Kotlin scalar
unions, Rust).
- Lowering to the target's top looks like L4c widening, but it is what a human port writes in
  GDScript.
- Synthesising wrappers or sum types is honest but un-idiomatic in some targets.
- This needs a ruling on what L4c means per target.

**O14 — Declared types in statically typed sources** (AS3, Java, C#, VB6).
- Is a declared reference type nullable?
- Is a declaration a fixed producer (R9 as written), or a bound that producer sets may refine?
- Kotlin and Rust output quality depends on this.

**O15 — Java-specific reconstruction.**
- Is recovering javac's target-typed inference (diamond, generic methods) a source-semantics
  fact the frontend may use, or banned backward propagation?
- Are boolean/char locals with no `LocalVariableTable` emitted as `Int(32)`?

**O16 — Small representation choices noted in §12.4:**
- rest-param site granularity (#7);
- scalar-kind extension mechanism (#15);
- computed-address resolution versus index abstraction (#20).

---

## 13. Resolutions

§10 and §12.5 presented most decisions as open tradeoffs. That was wrong. Most have a correct
answer that follows from semantic correctness, behavioural equivalence (Law 3) and the laws.
Each item below gives that answer with its derivation and evidence. An item is left open only
with a stated reason why it can't be derived (§13.7).

A refuter attacked the first draft of this section. Its findings are folded in, and the places
where they changed the answer are noted.

**User rulings** (2026-10-17, relayed by the coordinator; paraphrased closely):
- **O12** — out of scope for now. The ideal is to be as fully native and type-safe as possible.
- **O13** — emit whatever is idiomatic for the target.
- **O14** — nullability depends on the language and project setup (especially C# nullable
  contexts). A declared type is "obviously not" fixed, because a declaration is not
  authoritative truth.
- **O15** — recovering javac's inferred generics is allowed. The principle is semantic
  correctness, not taking the type we have as exact semantic truth.
- **O16b** — backends can't know an open set of scalar kinds. Apply the adjacent prior decision.
- **The rest** — derive the correct answer.

### 13.1 The governing principle, and the backward-propagation ban (O3)

*(Superseded by §14.1–14.2. Use evidence is legitimate when solved jointly with all other evidence. The ban below was conditional and is not a principle.)*

**Evidence.** The history agent traced the ban to one incident: the "memory coherence" block
(`75de59e6`, session `033086a7`, 2026-03-21).
- The block copied numeric types from arithmetic *uses* back onto stored `Unknown` values.
- It sat in core and compensated for a GML gap, and it was justified by an error-count drop
  (2085 → 1601).
- The user's complaints were about the monkeypatching and the GML code in core ("grep for GML"),
  and about "optimizing for the wrong metric for hundreds of commits". When the assistant
  described the block as "backward inference from use to definition", the user said "that *is*
  it".
- The ban's wording (`4ead53cd`) was written by the assistant and accepted without comment.

Older messages in the history (Mar–Apr, several design iterations ago) touched use-adjacent
information:
- builtin signatures as a type source (Mar 29);
- arithmetic-use propagation, "gml specific and therefore not in core" (Apr 10);
- a supertype that "passes all constraints" (Apr 25).

These are history, not current requirements. The design below rests on its own derivation. The
Apr 25 rule is adopted where it applies (§13.3).

**Derivation.** A type may be derived only from what the **source language's semantics
guarantee** about a value, at the program point where it is guaranteed. That gives three
consequences:

1. **A use in a dynamically typed source guarantees nothing at the value's definition.**
   - GML `string_length(x)` with a number `x` is a runtime error or a coercion. Typing `x` as a
     string at its definition asserts something the program doesn't guarantee. It would also
     erase the violation Law 4 requires to surface.
   - So the use is a check. The target checker performs it (L4b).
2. **A runtime coercion or check is behaviour, so it is an explicit IR op, never an annotation.**
   - The frontend lowers it at the boundary where the runtime performs it:
     - the coercing store to an AS3 typed parameter or slot;
     - the store to a GML builtin variable with an engine-defined type;
     - a `checkcast`.
   - The op's result is an ordinary producer, typed by the op.
   - A check's passing edge carries the refined value (§7).
   - Nothing types the value at its *definition*, because on the failing paths the error must be
     preserved (Law 3).
   - *(Revised twice. The first draft allowed enforced checks "at a use" without restriction. A
     later draft said "enforced declarations contribute transfer functions", which made the
     annotation the source. Per the user, these "are not type annotations".)*
   - *(Corrected: the first draft allowed enforced checks "at a use" without this restriction,
     which contradicted point 1.)*
3. **A statically typed source's compiler-verified judgments may resolve *erased representation*,
   never choose among producers.**
   - Examples: javac's diamond and generic-method inference, and a `Z` descriptor saying a
     JVM int is a boolean.
   - These are facts about the source program, modulo unchecked operations. They may decide how
     a value the producers already determine is *represented*: which generic argument to print,
     whether an int-category local is a boolean.
   - They may not narrow or widen the producer set:
     - A use is an upper bound (`Derived` passed as `Base`), not the value's type.
     - Under raw types and unchecked casts (heap pollution), cells hold what was actually
       written, and the `checkcast` at the read stays an explicit check op by point 2.
   - This is O15's ruling.
   - **AS3 is not in this category.** Non-strict ABC is not compile-checked, and the ABC doesn't
     record the mode. So AS3 typed contexts fall under point 2 (explicit coercion ops at the
     receiver), not point 3. *(Corrected from the first draft.)*

**Resolution.**
- The ban stands for its actual purpose.
- Removed for GML, since all of these are uses in a dynamic language:
  - HasField single-owner narrowing;
  - usage suppression;
  - consumer typing;
  - IntToBool demand tracing.
- The Apr 10 "trailing return 0" stands, because it is GML fall-through *semantics*, a producer.
- Builtin and operator information enters on the producer side: return types, container cells,
  explicit coercion ops, per-call-site summaries (§13.8). Nothing enters from uses.
- Law 4 text, now applied to CLAUDE.md (on the user's instruction "CLAUDE.md sounds wrong, fix it"):

  > Prohibited: deriving a value's type from downstream uses, or from type annotations. Runtime
  > coercions and checks are behaviour and appear in the IR as explicit ops whose results are
  > ordinary producers. A statically checked source's compiler-verified judgments may resolve
  > erased representation but never choose among or override the producer-derived type.

### 13.2 Declarations in statically typed sources (O14, O15; rewrites R9)

**Evidence** (nullability agent; fetched sources cited in its report):
- **AS3/ABC.** No nullability recorded. Class-typed slots, `String` and `Object` hold null.
  Storing null into `int`/`uint`/`Number`/`Boolean` *coerces* to 0/0/NaN/false (Adobe AS3
  data-types docs). `Object` also coerces `undefined` to null **[own knowledge]**.
- **Java.** Descriptors carry no nullability. Annotations exist only where the project used them.
  Reference fields default to null.
- **.NET.** C# 8+ emits `NullableAttribute`/`NullableContextAttribute` (0 oblivious, 1
  not-annotated, 2 annotated; Roslyn `nullable-metadata.md`). These are not runtime-enforced.
  Silverlight 5 (2011) predates C# 8 (2019), so its assemblies are oblivious **[own knowledge]**.
- **VB6.** Object references can be `Nothing`. `Variant` can be `Empty`/`Null`/`Nothing`.
  Nothing is recorded in the artifact.

All of this is readable by the frontend. The IR can express it once `Null` (and `Undefined`,
§13.6 O16b) are scalar producers and `Option`/`T | null` is an extraction form.

**Derivation.** A type annotation is never a type source. What a runtime *does* at a typed
boundary is behaviour, and behaviour is lowered into the IR as explicit ops. *(Revised per the
user's reply: enforced coercions "are not type annotations".)*

- **Runtime coercions are explicit IR ops, lowered by the frontend.**
  - Examples: AS3 `"5"` passed to `x:int` *becomes* 5; null stored into `Number` becomes NaN;
    `undefined` stored into `Object` becomes null.
  - The frontend emits a `Coerce` at each boundary where the runtime performs the conversion:
    - a coercing parameter is coerced in the callee's entry block, which covers every call path
      including dynamic dispatch, `apply` and runtime callbacks;
    - a coercing slot is coerced at each store;
    - a coercing return is coerced at each `Return`.
  - The `Coerce` op's result is an ordinary producer, with a type given by the op's own transfer
    function, exactly like any other `Cast`.
  - The annotation on the slot contributes nothing to inference. If the frontend fails to emit
    the coercion, that is a translation defect (Law 3), not something inference papers over.
- **Runtime checks are explicit IR ops too.** An AS3 class-typed slot or argument raises
  `TypeError` on a mismatching value, and the JVM/CLR raise on `checkcast`/`castclass`. These
  lower to a check whose failing edge raises. The value on the passing edge is refined (§7) by
  the check op, not by the annotation.
- **Load-time verification is not a runtime op and adds nothing.** The JVM/CLR verifiers reject
  ill-typed bytecode before it runs, so a verified closed program's producers already satisfy
  it. Interfaces and pre-SE 9 boolean/char/short are not checked at all; they are int-category.
  *(Corrected from the first draft, which overstated the JVM.)*
- **Compiler-verified static judgments** resolve representation only (§13.1 point 3, O15). They
  are facts about the source program's typing, used to pick a representation for what producers
  already determine.
- **Annotations without behaviour are inert.** That covers nullability annotations, AS3 `*`, JVM
  interface types and erased generic arguments beyond representation. Inside the closed world,
  producers decide.
  - An oblivious "nullable" field with no null producer is non-null for this program. That is
    exact, because in oblivious code "nullable" was missing information, not a claim.
- **Boundaries with no body.**
  - A runtime-library function with an IR body: the body is the producer.
  - A backend primitive: the signature is authored by the project from the API's documented
    behaviour, nullability included (Flash `getChildByName` returns null on no match).
  - An oblivious third-party declaration with neither: nullable, which is the sound reading.
  - An annotated (C# 8+, JSpecify) third-party declaration: its annotation is that library's
    contract and is used as the producer.
  - This is not an annotation acting as a type source on analysed code. Code outside the
    analysed program has no IR, so its documented contract *is* the description of what it
    produces.
- **Default-initialised fields.**
  - The default (null, 0, NaN, false, undefined) is a producer exactly where a read can happen
    before every write: lazy-init tests, virtual calls from base constructors, partially
    written fields.
  - Correct model: definite-initialisation analysis over constructor chains, with
    "always a producer" as the sound fallback.
  - That is design work, not a choice.
  - The IR currently drops implicit defaults (`default: None`, flash `class.rs:246-249`). That
    is a Law 3 defect.
- **The `undefined`/`null` merge** (flash `translate.rs:647-650`, `class.rs:519`;
  `sugarcube/translate.rs:253`) loses an observable value. It is a Law 3 defect, fixable now that
  O16b includes `Undefined`.

**R9, rewritten.** Type annotations are not type sources.
- Runtime behaviour at typed boundaries (coercions, checks) is lowered by the frontend into
  explicit IR ops. Their results are ordinary producers.
- Compiler-verified judgments of statically checked sources may resolve representation only.
- Signatures of code outside the analysed program (no IR body) describe producers.
- Extraction may be narrower or wider than an annotation. Inference never consults the
  annotation itself.

**O4 (AS3 `*`).** `*` has no annotation behaviour (no coercion), so the type is its producers.
`cockArea(): *` returning products of numbers is `number`.

### 13.3 Presenting class sets (O1)

**IR fact.** The minimal cone cover of the producer class set. A class R's cone is "complete" when
every *instantiable* class in cone(R) is in the set. A never-instantiated R counts as covered when
all its instantiable descendants are. O9 placement (§13.6) uses the same definition.

**Presentation, per the O13 ruling plus the user's Apr 25 rule.** The backend emits the most
idiomatic type among the *sound* candidates:

- **(i) The cover itself.** In TypeScript, the union of its roots.
- **(ii) A strict common ancestor A.** Allowed exactly when every member the source accesses on
  the value is declared on A under the O9 placement.
  - That is the user's rule: "supertype is okay IF the supertype passes all constraints … field
    types".
  - It admits classes that are never produced, but those never flow, so there is no behavioural
    difference.
  - Uses select among sound *presentations*. They never change the producer set, so §13.1 is
    not violated.
- **(iii) Synthesised forms, for targets without unions** (a Kotlin sealed interface). These are
  target idiom.

*(Corrected: the first draft rejected (ii) as "subsumed", which overrode the user's rule. It also
rejected (iii) while using it for Kotlin.)*

**Exactness caveat.** Producer sets are per location and don't track correlations. A use
guarded by an `object_index` test is valid at runtime but needs refinement nodes (§7) to typecheck
on a union.

Undertale's `scr_monstersetup` `self`: `myself` is placed on `Monsterparent` and `DoodlebugBody`.
`GMLObject` fails (ii), so it is `Monsterparent | DoodlebugBody`.

### 13.4 Polyvariance (O2)

**Derivation.** Monovariance is sound but makes call-site results inexact. A helper called with
numbers at one site and strings at another gets a `number | string` return everywhere. Callers
then get target errors that are not source violations, and Law 4 requires that only source
violations surface. So the result type at each call site must be exact.

**Resolution.** Summary-based context sensitivity, made fully exact:
- Each function gets a producer summary: return and effect cells as functions of its parameter
  sets.
- The summary is instantiated per call site.
- **Allocation sites inside the callee are qualified by calling context** (heap cloning).
  Without that, a `make()` returning `[]` that callers fill differently would still merge.
  *(Corrected: the first draft missed this.)*
- **Recursive call cycles are analysed monovariantly within the cycle.** That keeps the context
  set finite: acyclic call paths, which can be exponential but are finite.
- R10 is revised accordingly.

**Emission (per backend, O13).**
- A function is emitted **monomorphic** when every call site's instantiated signature equals the
  join. Example: `f(x) { return x.hp }` emits as `(x: A | B): number`, as a human would write it.
- Generic type parameters or overloads are used **only** where call sites' instantiated results
  differ.
- *(Corrected: the first draft's "generic if the summary depends on a parameter" over-generated.)*
- Whether every such case can be *emitted* idiomatically is unproven (e.g. TS rejects `T + 1` in
  a generic body). §13.7 lists it.

### 13.5 Rest parameters (O16a)

**Language facts.** In every language surveyed, each call creates a fresh rest collection **[own
knowledge, not fetched]**:
- JS `...rest` and `arguments`;
- AS3 `...rest`;
- Python `*args` (tuple) and `**kwargs` (dict);
- Ruby `*args` and `**opts`;
- C# `params` and Java varargs (unless the caller passes an array, which is then that array's own
  site);
- VB6 `ParamArray`;
- GML `argument[]`;
- Lua `...`, which is not an object: `{...}` and `table.pack` allocate in the callee.

**Resolution.**
- A rest collection is an allocation site **qualified by calling context**, exactly like any
  other callee-internal allocation under §13.4. That covers both the caller-built (C#/Java) and
  the callee-built (Lua) cases uniformly.
- Rest parameters are never spelled `Array(Value)`.
- The justification is §13.4's exactness, not R5. *(Corrected: R5 forbids merging sites, not
  sharing one site among the runtime objects it stands for.)*

### 13.6 Remaining decisions

**O6 — Order of work.** This is a dependency order:
1. Translation correctness and backend defects (§6 items 4–5), plus the var-0 aliasing. Every
   measurement taken before these describes the wrong program.
2. Contract items 1–3, so producers exist.
3. The engine.

The struct-literal self-typing (§8) lands in step 1, after F1 and the emitter fix.

**O7 — GML scalars and references.**
- **Rule:** the type is the *observable runtime kind* in that engine version (`typeof`/`is_*`),
  not the VM storage format. This is Law 4 together with the user's Mar 28 ruling: "it could be
  `, 16)` if it was semantically 16 bit".
- Where a version gives `true` its own kind, it is `Bool`, and a location holding `false` and `0`
  is `Bool | Float`.
- A store to a builtin variable whose engine converts the value is lowered by the frontend as an
  explicit coercion op (§13.1 point 2).
- Constant asset, script and object references carry referent sets in the abstract value, for
  dispatch (R4). Their extracted type is the runtime kind.
- `noone` is a value of whatever kind instance references have.
- **The facts are not resolved.** Which versions give bool, int and refs distinct kinds is
  **[unverified]**. It is a research task against the GML runtime, not a decision.
  - The authority is what the runtime does.
  - CLAUDE.md's Law 4 example "a GML boolean is `Bool`, not `Float`" is an unsupported assertion
    about GML semantics, not evidence. §13.9 proposes the correction.

**O8 — Cones.** In a closed world, a cone *means* its expansion. Representation is an
implementation detail, so there is no decision.

**O9 — Field placement and variance.**
- **Placement is derived.** A field is declared on the maximal classes whose entire instantiable
  cone receives it (the §13.3 definition). Declaring it elsewhere asserts a field on classes that
  never have it.
- A declaration's type is the join of the cells it covers. That join is over producers.
- How an override's narrower type and container variance are expressed is per-backend idiom
  (O13). The IR carries per-site and per-class cells (§12.4 #22).
- §4.3 is revised to match.

**O10 — Computed-name reads, writes and calls.**
- Resolve the name set where it is constant or constant-derived. Otherwise:
  - **A computed write** may hit any existing field of the receiver's classes, or add a key. For
    an AS3 typed slot it passes through that slot's explicit coercion op, which the frontend
    lowers into the dynamic store. Adding a key applies only to classes that allow it:
    AS3 *dynamic* classes, GML instances, JS objects. AS3 sealed classes throw `ReferenceError`.
  - **A computed read** reads every field cell plus the dynamic bag where one exists.
  - **A computed call** dispatches to every method *and* every closure-valued field or bag entry.
- This is the sound rule. Ignoring the write is excluded. *(Refined per the refuter: sealed
  classes, coercion, closure-valued fields.)*

**O11 — Producer-less reads and the U diagnostic.**
- An empty producer set at a reachable read is **always a U diagnostic (§1)**. Today that is
  RC0006. The code, its pass and its identity are mechanisms that may change; requirement U does
  not.
- *(Corrected: the first draft typed such reads `Never` as "source bugs". The analysis can't tell
  a source read-before-write from a frontend that dropped the write, which is R8's F1 case.
  Typing it `Never` would silently turn a frontend bug into "preserved behaviour".)*
- A genuine GML read-of-unset will therefore surface through the U diagnostic and be
  investigated, which is rare and correct.
- Project settings that define such reads are producers (GM8's "treat uninitialised variables as
  0" **[own knowledge; unverified for GMS1]**).
- **Severity derives from the user's own two statements, not from CLAUDE.md:**
  - error severity with a nonzero exit ("loud please :/ soft failures allow sloppiness", Jun 11);
  - output still written ("ideally the toolchain gives us a usable output for any arbitrary
    usable input", Mar).

  Both hold at once.

**O13 — Scope notes.**
- Idiom governs how a *type* is presented. It never licenses a behaviour change: Lua's truthy
  `0` still needs an explicit compare.
- GDScript `Variant` where it is the target's idiom is correct output, not L4c widening.

**O16b — Scalar kinds.** The scalar-kinds agent searched docs, TODO.md, CLAUDE.md history,
commits and 410 transcripts, and found no decision on "a kind the target lacks". The adjacent
user-certified decisions are:
- width follows source semantics, not encoding (Mar 28);
- numeric conversion is a typed IR `Cast` that each backend emits natively (May 24);
- core must not assume target equivalences (Mar 27);
- the IR "MUST NOT acquire specific language semantics" but must represent what sources need
  ("if we can't represent it in IR then what the fuck", about `Undefined`, May 25);
- backends can't know an open set (this ruling).

Together with the hard constraint that runtime library bodies are expressed in IR (the M×N rule):

**Resolution.**
- The core scalar set is **closed and language-neutral**: `Bool`, `Int(w)`, `UInt(w)`,
  `Float(w)`, `String`, plus the lattice elements `Null`, `Undefined`, `Void` and `Never`.
  *(Corrected: `Undefined` and `Void` were missing.)*
- Every other source kind is a **runtime-library nominal type**, defined once per frontend in IR
  via `attach_runtime_body`. That includes bigint, char, decimal, VB6 Currency and Date, Ruby
  Symbol and ink LIST.
- Every backend emits these types without knowing them. A backend may map one natively by name
  (TS `bigint`) as idiom, the same way it already dispatches builtins.
- Law 3 defects to track in TODO.md:
  - TS `Int(64)` → `number` (`ast_printer.rs:1170`);
  - `add_i32`/`add_f32` → plain `+` (`lower.rs:492`);
  - SugarCube BigInt → float (`sugarcube/translate.rs:354-358`).

**O16c — Computed addresses.**
- Constant indices get per-index cells. A computed index may hit any index, so it reads or writes
  the whole bank (the O10 rule).
- Index constant-propagation or range analysis is a soundness-preserving refinement.

**Doc-level conflicts (§12.4 #24).** Already resolved in `8abc328c`, which rewrote `rags.md`,
`srpg-studio.md` and `rpgmaker.md` to go frontend → IR → any backend with no shims. §12.4's
item is stale.

### 13.7 Still open, with why

1. **O12 — unknown code.** Out of scope by ruling.
2. **O5 — emitting functions unreachable from every entry point.**
   - Law 3 is indifferent: unreachable code is unobservable, *if* reachability is complete.
     Under O12-type code it isn't, and omission would then fail silently.
   - The preservation goal ("for preservation") favours keeping them. "Indistinguishable from a
     skilled human port" favours dropping them.
   - Types don't force it. Unreachable parameters have `Never` producer sets, or the result
     types of the coercion ops at their entry.
   - So this is a genuine value call between two project goals. *(Corrected: the first draft
     claimed it was forced.)*
3. **GML runtime-kind facts (O7).** Research, not a decision.
4. **Unproven, to be measured or prototyped, not decided:**
   - whether context-qualified summary polyvariance (§13.4) is tractable at Undertale scale;
   - whether every per-site-differing summary can be emitted idiomatically per backend
     (TS generic bodies with arithmetic, overload resolution on unions);
   - the definite-initialisation analysis for field defaults (§13.2).

### 13.8 Relationship to rulings and past requests

- **O14 ("a declared type is not authoritative") holds without exception.** The coercion example
  this section previously raised as a disagreement (AS3 `"5"` into `x:int` is 5, null into
  `Number` is NaN) is *behaviour*, not annotation. §13.1 point 2 and §13.2 now lower it as an
  explicit IR op whose result is an ordinary producer, and the annotation is never consulted. No
  case was found where the ruling gives a wrong answer under that model.
  - The only place an annotation-like text is used is the signature of code *outside* the
    analysed program, which has no IR (§13.2 boundaries). There it describes a producer rather
    than annotating analysed code.
- **The Apr 25 supertype rule is adopted** as §13.3 option (ii).
- **Producer-side design for GML builtins and arithmetic.**
  - A use in a dynamically typed language guarantees nothing about the value at its definition
    (§13.1 point 1).
  - So builtin and operator information enters on the producer side: builtin return types,
    container element cells, explicit coercion ops for engine-converted stores, and per-call-site
    summaries (§13.4) that give each call an exact result.
  - Older requests in the history (Mar–Apr, several design iterations ago) asked for
    use→definition flow. They are history, not current positions, and this design doesn't depend
    on them.

### 13.9 CLAUDE.md statements about source semantics that the evidence doesn't support

CLAUDE.md's claims about what source languages *do* are assertions, often written by an assistant
(the Law 4 ban wording was; §13.1). The authority on source semantics is the source runtime. These
statements conflict with the evidence, or are unsupported by it. All four corrections are now
applied to CLAUDE.md, per the user's "CLAUDE.md sounds wrong, fix it"; §13.10 has the full audit.

1. **Law 4: "A GML boolean is `Bool`, not `Float`."**
   - The principle is right: types reflect source semantics, not storage. The example is an
     unverified assertion.
   - Whether `true` is a distinct runtime kind depends on the GML version, and is unverified for
     GMS1 (§13.6 O7). In 10secninjax (GMS1-era), `visible = false` and `visible = 0` both occur
     (§2.3), and about 571 `=== 0/1` comparisons appear.
   - *Proposed:* "IR types reflect the source runtime's observable semantics, not VM storage
     format (e.g. a value the runtime distinguishes as boolean is `Bool`)."
2. **"`Type::Value` is the honest type of a genuinely-dynamic source value: an untyped GML
   variable, an AS3 `*`/`Object`/`Function`."**
   - An *untyped variable* is not a dynamic *value*. A GML variable or an AS3 `*` slot whose
     producers are all numbers holds numbers.
   - §13.2 O4 and the whole producer-driven design depend on this. The current code's
     `argumentN: Value` seeding (§2.1, the largest RC0006 cause on Dead Estate) follows the
     CLAUDE.md wording literally.
   - `Object`/`Function` in AS3 are likewise annotations (§13.2).
   - *Proposed:* "`Type::Value` is the honest type of a value whose producers are genuinely
     dynamic: e.g. the result of `json_parse`, `variable_instance_get` with a non-constant name, or
     code outside the analysed program declared as returning anything. An untyped variable or a
     `*`/`Object` annotation is not itself dynamic; its type is its producers."
3. **The same paragraph:** "a call site passing a `Value` … correctly blocks narrowing the callee
   param on incomplete evidence (this is what the `saw_value` evidence-completeness gate
   records)".
   - This describes the equality solver's mechanism, which §4.6 removes. Under producer sets,
     `Value` joins to `Value` without a gate.
   - The identifier `saw_value` no longer exists (it is `ParamEvidence.incomplete`; TODO
     synthesis).
   - *Proposed:* drop the mechanism description, keeping "`Value` is absorbing in the join".
4. **"`f64::INFINITY` in IR is correct because IEEE 754 is universal."**
   - This is an assistant-written claim, never user-certified (scalar-kinds agent: session
     `cda4e715`, commit `eb6e97d5`).
   - It is not universal across planned *sources*. VB6 Currency, Decimal and fixed-point
     Z-machine words have no infinity. Under §13.6 O16b, non-IEEE kinds are runtime-library
     types.
   - The constant is fine for sources whose floats are IEEE.
   - *Proposed:* "… correct for IR `Float(w)`, which is IEEE 754 by definition; source kinds that
     aren't IEEE are runtime-library types."

The rest of §13 was checked for other places that defer to CLAUDE.md as authority on source
semantics, and none were found. CLAUDE.md *policy* is not treated as authority either; §13.10
audits it.

### 13.10 CLAUDE.md policy: provenance audit

The user's position is that CLAUDE.md policy may be out of date, and that RC0006 is a mechanism,
not a principle. So every CLAUDE.md item §13 relies on, and every item in Goal, Quality,
Fundamental Laws, Hard Constraints and IR Type System that bears on inference or the IR, was
traced to its origin. The sources were `git log -p -- CLAUDE.md` and the session transcripts.

Classes:
- **US**: the user stated it.
- **UC**: an assistant proposed it and the user approved that specific content.
- **AA**: an assistant wrote it, and it was accepted without the user commenting on that content.

**Laws and policies §13 cites, and their provenance:**

| Cited | Provenance | Status |
|---|---|---|
| Law 3 (behavioural equivalence; preserve bugs) | UC (Mar 9, "yeah.") | Current |
| Law 4, "types reflect source semantics, not VM storage" | AA (Mar 9). Supported by the user's US Mar 28 "it could be `, 16)` if it was semantically 16 bit" | Reworded: "observable semantics" |
| Law 4, "violations surface as target type errors" (L4b) | AA (Mar 9) | Open for targets without a static checker (below) |
| Law 4, "no type escape / widening / cast" (L4c) | US intent (Apr 22, "`any` is unconditionally forbidden"; May 25, "word it extremely strongly"). AA wording | Out of date (below) |
| Law 4, backward-propagation ban | AA (`4ead53cd`) | Replaced per §13.1 |
| Law 2 (core knows neither engine nor target) | AA base. US: "our backend is not typescript, our frontend is not GML" (Mar 27) | Current |
| Goal: "for preservation"; "indistinguishable from a skilled human port" | UC (Apr 4) and US (Mar 16) | Current. They conflict for O5 |
| Hard constraint: runtime bodies in IR (M×N) | US (May 23, "M frontends x N backends") | Current; extended by O16b |
| `Value` concrete / `InferVar` solvable | US (Mar 20, Apr 22, Jun 5, Jun 11) | Current |
| Unresolved inference is loud | US (Jun 11, "loud please"). RC0006 identity: AA | Requirement kept; RC0006 restated as mechanism (U, §1) |

**Fixed in CLAUDE.md** (all AA, and wrong or stale):
- The `Value` examples ("untyped GML variable, AS3 `*`/`Object`/`Function`") were added by an
  agent in `03dcc4d7`. They contradict the user's own Jun 5 "isn't this wrong?".
- The `saw_value` gate sentence. The identifier no longer exists, and the design removes the gate.
- "and the evidence gate" in the historical-hazard paragraph.
- "`is_undefined_rt` is correct; IEEE 754 is universal": `is_undefined_rt` never existed, and IEEE
  754 is not universal across sources.
- Law 4's "a GML boolean is `Bool`", which was an unverified assistant answer (Mar 9).
- The backward-propagation wording, in both copies, replaced per §13.1.
- RC0006 restated as the current mechanism of the unresolved-inference requirement.
- The complexity-ratchet sentence "an increase means a monkeypatch was added". The new engine's
  transfer functions will legitimately add complexity, so it now reads "an increase must be
  explained in the commit message".
- The IR Type System lifecycle called `GmlConstructorParent` a core pass. It is a GameMaker
  frontend pass.
- The Law 2 engine list omitted GM5/GM8.
- Law 5 "must coexist" → "must be able to coexist". This applies the user's own Mar 9 correction,
  which was never written in.

**User-stated (US) items that look out of date.** Not rewritten; these are for the user to rule
on:
1. **Law 4 "type escape … no situation where a cast, suppression, widening … is correct"; "every
   field is statically known".** The intent is user-stated. Three things now make the wording
   ambiguous:
   - explicit coercion/cast *ops* in the IR (§13.1 point 2, §13.2), which are behaviour rather
     than type escape;
   - the O13 ruling that a target's idiomatic top (GDScript `Variant`) is not widening;
   - O10's dynamic bag for GML instances and AS3 dynamic classes, where fields are added by
     computed name and are not statically known.
2. **Law 4 "violations surface as target-language type errors"** (AA wording, but central to the
   design). Lua has no static checker and GDScript only an optional one. How source violations
   surface there is unaddressed.
3. **Law 5 "an optional dead parameter elimination pass removes `rt`"** (US, Apr 4). It is
   described as existing, but no such pass exists (`dce.rs` handles block parameters only) and
   there is no TODO entry.
4. **Hard constraint "name collisions are resolved at registration time"** (AA). The user's actual
   words (Apr 9) were "we can avoid collisions at identifier generation time". The assistant
   restated that as registration time without confirmation.
5. **Goal: "for preservation" vs "indistinguishable from a skilled human port"** (both US/UC).
   They pull opposite ways on emitting unreachable functions (§13.7 O5).

---

## 14. Revision: what inference solves for

**This section supersedes:**
- the core rule of §0 item 3, R1, R2 and §4.5 ("a location's type is the join of its producer
  types");
- §13.1 (the ban on use evidence);
- the "reads contribute nothing" clause of R5, as far as *types* are concerned.

**The user's challenge**, relayed by the coordinator: "where does meaning come from? from
inference. what do you think inference is supposed to do."

A join of raw producer types does not infer, it aggregates representation. That is why it yields
`Bool | Float` for `visible = false; visible = 0`, and `Float` for a flag only ever written 0/1,
where a skilled human port writes `boolean`. Recovering each value's intended type from the
*whole* program is the job of inference, and that means how a value is produced *and* how it is
used.

### 14.1 Why §13.1 was wrong

- The ban traces to one incident, `75de59e6`. A post-solve hack in core copied numeric types from
  arithmetic uses onto stored values so that an error count would drop.
- That incident shows four things are illegitimate:
  - **partial evidence:** one kind of use, taken as proof while ignoring every other producer and
    consumer;
  - **outside the solver:** a fixup after solving, compensating for missing evidence instead of
    supplying it;
  - **the wrong goal:** an error count;
  - **in the wrong place:** GML knowledge in core.
- It does not show that use information is illegitimate. §13.1's "a use in a dynamic language
  guarantees nothing" holds for a *single* use taken in isolation. It does not hold for the
  program's consumers taken together with its producers and contracts.
- **The user's stated position was conditional**, never a principled ban. On Apr 10 (session
  `9e8bf1e4`, 11:52), on inference flowing back from use sites: "on paper: yeah. in practice:
  yeah, BUT it MUST be gml specific and therefore not in core."
  - The condition was about *placement*, in the architecture of the time.
  - The unconditional CLAUDE.md ban (`4ead53cd`) was assistant wording written in reaction to a
    broken architecture.
  - It is treated here as superseded, not as a principle.

### 14.2 What inference solves for

**Definition.** For every value and location, inference finds the **intended type**: the most
specific type T such that a representation of the program at T has identical observable behaviour
(Law 3). Concretely:

- **(P) Producers.** Every value any producer can deliver is representable in T. Re-encoding a
  producer's constant is allowed when (C) holds, e.g. `0` ↦ `false`.
- **(C) Consumers.** Every operation the program performs on the value behaves on T's
  representation exactly as the source operation does on the source value. (C) defines when the
  evidence is *consistent*. Real game code is often inconsistent, and §14.6 says what happens
  then. Nothing here assumes a consistent solution exists.
- **(K) Contracts.** Engine and builtin contracts hold:
  - typed builtin variables, such as an engine-typed `visible`;
  - builtin parameter and return kinds, such as "sprite asset", "instance", "boolean";
  - runtime coercions and checks, as explicit IR ops (§13.2).

"Most specific" means it admits the fewest values beyond the evidence. A backend then *presents*
T idiomatically (O13).

**What each source of evidence contributes:**

| Evidence | Contributes | Can it remove a value a producer delivers? |
|---|---|---|
| Producers (constants with *value* precision, class sets, allocation sites, call results) | the value set: what T must be able to hold | n/a |
| Consumers (ops, field accesses, branch conditions, builtin parameters, comparisons) | which representations are behaviour-preserving, and which operations T must support | **No** |
| Contracts (builtin and engine signatures, typed engine variables) | both the above, as declared by the frontend in IR | No |
| Coercion and check ops | an op whose result is a producer | n/a |
| Type annotations | nothing directly. Only through the runtime behaviour or compiler-verified facts behind them (§13.2) | No |

**The legitimacy rule.** It replaces §13.1, and states what distinguishes evidence from the
`75de59e6` kind of hack:
1. **All evidence, jointly.** A type is a solution consistent with *every* producer, consumer and
   contract of the value at once, solved inside the inference, never fixed up afterwards.
2. **No evidence is dropped.** A consumer never removes a producer's value.
   - A conflict means the source can fail or coerce there. A consumer that needs a string, given a
     number, is a conflict.
   - A conflict is surfaced: an explicit check or coercion op preserving the source behaviour, and
     a diagnostic. It is never resolved silently by choosing a side.
3. **Operation meaning comes from contracts in IR.** Ops and builtins declare their semantics
   (frontend-declared, engine-neutral in core, Law 2). That is never a hardcoded heuristic.
4. **Error counts are not evidence.**

**Opaque producers** (`json_parse`, unlifted code, `Value`) carry no producer constraint. If the
consumers determine a type, the value gets that type through an explicit **checked conversion at
the dynamic boundary**: a runtime check whose failure reproduces the source's error. That is what a
human port writes. `Value` remains only where neither producers nor consumers determine a type.
This is the soft-typing approach: types from all program evidence, checks where evidence can't
prove safety **[prior art from memory, not fetched]**.

### 14.3 The motivating cases

| Case | Evidence | Intended type |
|---|---|---|
| `visible = false; visible = 0` (builtin variable) | K: the engine types `visible` as boolean. C: conditions | `Bool`. The producer `0` is re-encoded `false`. |
| A user flag written only 0/1, read only in conditions, `!`, `== 0`/`== 1` | P: {0, 1}. C: all boolean-compatible | `Bool`, with 0/1 re-encoded. |
| The same flag, but one consumer does `flag * 10` | Inconsistent: boolean consumers and an arithmetic consumer | §14.6. No contract applies, so the web takes GML's runtime kind (number). The boolean consumers' implicit truthiness becomes explicit (`flag !== 0`). |
| `x = noone` and `x = instance_create(...)` | P: classes ∪ {-4}. C: field access, `== noone`, `instance_exists`, `with` | `Instance \| null` (per backend idiom), -4 re-encoded as null. If a consumer does arithmetic on -4, the numeric sentinel stays. |
| Asset ids as numbers | P: constant indices with known referents. K: builtin parameters typed "sprite", "room", etc. | Typed asset references (runtime-library nominal types, O16b). An id that feeds arithmetic (`room - 35`) has a numeric consumer and stays a number at that web. |
| Script `argumentN` and returns | P: call-site arguments and return producers, per call-site summary (§13.4). C: body consumers. K: builtins the body passes them to | The solution per summary. Where call sites genuinely differ, generic or overloads (§13.4). |
| Multi-class `self` | P: callers' class sets. C: fields and methods accessed. K: none | Class set, presented per §13.3. Field placement per O9. |
| GMS1 (if `true` is the number 1) | Same as the user-flag row | `Bool` wherever the evidence says so. The runtime *kind* (§13.6 O7) bounds P; it doesn't decide T. |

### 14.4 Shape of the solver

**[analysis]**

- **Two lattices per location:**
  - the **value set** (from §4.1, extended with constant-value precision: finite literal sets,
    with a widening to their kind past a small bound);
  - the **requirement set**: operations and contracts the value reaches.
- Values flow forward through copies, phis, calls, fields and cells. Requirements flow backward
  along the same edges, because a location's consumers include its copies' consumers.
- **Types are chosen per flow web**: a maximal set of locations connected by copies, with
  per-call-site summaries breaking webs at polymorphic functions (§13.4). Representation is
  chosen per web, so producers re-encoded at one end match consumers at the other.
- **This is a lower/upper-bound structure.** Producers give lower bounds, and consumers and
  contracts give upper bounds. It is closer to the bounds family the prior design proposed than
  §9 allowed.
  - §9's objection "upper bounds leak into lower bounds" is **withdrawn** as a law violation.
    Using consumer evidence is now legitimate.
  - Its remaining requirement is rule 2: a consumer may narrow *representation* and supply a type
    to an opaque producer, but never remove a producer value.
  - The other §9 findings stand: the unverified owner premise, D5 keeping `Entity` against failing
    fields, the openness inconsistency, and the error mass it didn't address.
- **What §14 adds over plain bounds inference:**
  - value-level evidence: constants, class sets, allocation sites;
  - producer re-encoding, chosen per web;
  - checked conversions at dynamic boundaries;
  - summary polyvariance.

### 14.5 What survives and what is replaced

**Survives:**
- whole-program analysis with the call graph inside the fixpoint (R4);
- class sets, cones and per-class field cells (R3, §4.3, O8, O9);
- allocation-site cells (R5), now also carrying requirements;
- builtin contracts as generic signatures with roles (R6), now also a consumer-evidence source;
- openness rules (R7) and requirement U (§1);
- coercions and checks as explicit ops; annotations not a type source (§13.2);
- summary polyvariance (§13.4), class-set presentation (§13.3), rest parameters (§13.5);
- the closed scalar set and runtime-library nominal types (O16b), and O10/O16c soundness;
- the frontend contract (§6), coverage (§12) and the struct-literal verdict (§8).

**Replaced:**
- R1/R2/§4.5's "type = join of producer types". The join now gives the *value set*, and the type
  is the §14.2 solution.
- §13.1's ban, by the §14.2 legitimacy rule.
- §13.6 O7's "Bool | Float is honest" for the visible/flag cases, by §14.3.
- §4.6's deletion list stays valid only for the mechanisms that broke rules 1–4:
  - HasField single-owner narrowing (it resolved from partial evidence while producers were
    missing);
  - usage suppression;
  - IntToBool as a post-pass;
  - consumer typing by equality.

  Their *purposes* return, solved jointly: boolean recovery and receiver typing from field
  accesses where producers are opaque.

**Open, not decided here:**
- the exact "most specific" order between representations (for example, are typed asset
  references more specific than numbers?);
- the constant-precision bound;
- tractability of per-web representation choice under summaries.

These are design work, to be specified before implementation.

### 14.6 When the evidence conflicts

Game code is sloppy. A 0 is used as a boolean in one place and as an index in another. A field is
read as a number here and a string there. A builtin gets the wrong kind of argument. Genuine
source bugs exist. The inference does not assume a consistent solution. For each flow web it
applies these steps in order, deterministically, with no vote and no threshold:

1. **Producers bound the value set, always.** No representation may lose a value that a producer
   can deliver.
2. **A contract decides where one applies.** A contract states the engine's actual behaviour: a
   typed builtin variable, a builtin's parameter conversion, a runtime coercion op. That behaviour
   is what the source does, so it wins.
   - `visible` is `Bool` even if some code does `visible * 2`.
   - That consumer gets the explicit conversion the engine performs implicitly.
3. **If the remaining evidence is consistent (§14.2 (C)), the intended type is that solution.**
   The flag only ever used as a flag is `Bool`.
4. **If it is inconsistent, there is no single intended type, and the web takes the source
   runtime's kind.**
   - That is the representation in which every source operation is directly expressible: number
     for GML's numeric booleans, `number | string` for a field that genuinely holds both.
   - Every consumer that relied on an implicit conversion gets it made explicit, with identical
     behaviour (Law 3): truthiness `x !== 0`, string coercion, and so on.
   - This is not a widening to silence errors. It is what the source program actually is, and
     what a human port of inconsistent code writes.
5. **A consumer whose operation the source would *fail* on**, such as a builtin that raises on
   the wrong kind or a field missing on some class in the receiver set, gets an explicit check op
   that raises the same error (Law 3). It also gets a diagnostic, because it is a likely source
   bug (L4b's purpose). The value set is never narrowed to make the check disappear.

**Rule 4 is chosen over splitting a web** at copy edges into internally consistent sub-webs, with
conversions at the cuts. Splitting would recover more intent (a human might keep `isOn: boolean`
alongside `count = isOn ? 1 : 0`). But choosing the cut is an optimisation that must be specified
(a minimal-cut objective, not a guess) before it is used. It is recorded as design work. Rule 4 is
the deterministic baseline.

**The same assumption, checked across the rest of the design** **[analysis]**:
- **§13.3 class-set presentation.** A field accessed on a receiver set where some class lacks it
  is rule 5 (a check plus a diagnostic), or a guarded access (refinement, §7). Presentation is
  unaffected.
- **R6 builtin roles.** Arguments of the wrong kind are not assumed away. The builtin's contract
  (convert or raise) is applied as rule 2 or rule 5.
- **§13.4 summaries.** Call sites that disagree are exactly why summaries exist. A body whose
  consumers disagree is handled per web by rules 1–5.
- **R5 cells, O10 computed names, O16c banks.** These are sound over-approximations that assume
  no consistency. Unchanged.
- **§13.6 O7 (`noone`).** "If a consumer does arithmetic on -4, the numeric sentinel stays" is
  rule 4.
- **§13.2 / §14.2 opaque producers.** A checked conversion at the boundary is rule 5 applied to
  dynamic input.
- **Earlier text superseded:** §13.1's premise that dynamic-language uses guarantee nothing, and
  any sentence elsewhere that treats producer sets as already-intended types. The §14.3 table now
  routes inconsistent cases through this section.
