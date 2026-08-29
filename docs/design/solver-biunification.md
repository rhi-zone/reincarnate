# Bounds-native type inference (algebraic subtyping / Simple-sub lineage)

Status: **design, not yet implemented.** Supersedes the equality-arena-plus-outside-joins
solver in `crates/reincarnate-core/src/transforms/constraint_solve_hm.rs`.

Owner-decided and not relitigated here: the engine is in the algebraic-subtyping /
biunification family; variables carry lower/upper bound sets; join and meet live inside the
solver; `Type::Value` is a true top reached only on a real bound conflict or a real openness;
unresolved inference stays LOUD (RC0006); instance-type join is LCA over the object-parent
hierarchy, designed so multi-parent / AS3-interface hierarchies generalise to
common-ancestor-*sets* without rework; unions remain representable for genuinely-disjoint
non-instance bounds; the completeness / address-taken analysis survives as the thing that
closes bound sets; `param_lower_bounds` becomes a real declared lower bound; Law 2 and Law 4
hold.

One further constraint governs every choice below: **the correct design is the one with the
fewest decision points.** An invariant that has to be policed by a checker is the ad-hoc
version of a representation in which the invalid state cannot be written down. Where this
document keeps a guard, it says why the by-construction version was rejected.

That constraint is not local to this document — the 2026-07-03 audit (`a437edb2`) applies the
same standard across the backend rewrite layer, the Flash arithmetic path and the tooling,
with fix directions of exactly this shape ("registrations carry their lowerings, no parallel
tables; typed markers over string conventions; structured output over stdout parsing"). The
solver is the largest remaining concentration of the pattern that audit is dismantling: §3
counts twelve mechanisms co-evolving around an invariant none of them states.

---

**Revision note.** This document was drafted, measured against the corpus, instrumented,
prototyped, and then subjected to a hostile review that produced four fatal and nine serious
findings. Where a claim was retracted, the retraction is left in the text rather than edited
out — §1.3 (the pairwise-fold claim, refuted by proof), §1.6 (openness as an extraction-time
gate, which is the exact defect that killed LCA attempt #3), §4 (the sequencing objection,
largely conceded), §1.2 ("unrepresentable", overclaimed), and §7 D1 (a migration ordering
that was not revertible). A reader should be able to see what the design got wrong and why,
because several of those errors are attractive enough to be made again.

A later pass applied a second discriminator, on owner pushback: **a fork is legitimate only if
the problem contains the branch and the call is genuinely the owner's — a value, scope or
posture tradeoff, not something the laws, the evidence, or standing precedent already
determine.** Nine listed forks collapsed to eight decisions and one genuine fork (§7). The
count had itself been a finding: it meant settled questions were being re-polled. The largest
consequence is §7 D5, which Law 4 determines and which in turn makes §1.6's Law 4 argument
unconditional and removes discharge violations from §2's inventory of top.

## 0. Corrections to the received framing

Recorded here because later sections depend on them, and because the brief that commissioned
this document repeated three claims that the sources do not support.

- **There is no enumerated list of 11 mechanisms.** `TODO.md:4475-4477` states "11
  interacting mechanisms, no statable single invariant" as a bare count inside the prognosis
  line of audit item 4. No enumeration exists anywhere in `TODO.md`. The teardown in §3 of
  this document is *derived from the code*, arrives at twelve, and the count matching is
  coincidence, not transcription.
- **There are no defects labelled S1 and S2.** The two empirically-verified solver defects
  are `TODO.md` adversarial-audit **items 2 and 3**. This document uses the item numbers.
- **The solver is not HM and not union-find.** `TypeVarArena` (`constraint_collect.rs:33-129`)
  is three parallel `Vec`s — `levels`, `bindings: Vec<Option<Type>>`, `current_level` — with
  path resolution done at read time by `resolve` (`:138-180`) which never writes back. The
  Hindley–Milner level machinery is dead: `enter_level`/`exit_level` are never called from
  either file, and nothing consumes `levels` to make a generalisation decision. **There is no
  let-polymorphism in the current engine at all.** This is load-bearing for the migration:
  there is no polymorphic behaviour to preserve, so the new engine does not need
  generalisation on day one to reach parity.

Three further facts that reframe the workload:

- **The "~4.9k RC0006" figure is a per-function count, not the population.**
  `ValidateNoEscapedTypeVars` breaks after the first hit per function (`TODO.md:168`), so
  4,935 undercounts roughly **67,810 genuinely unresolved cells** across ~4,878 functions
  (`TODO.md:154-168`). The per-op breakdown recorded there is the actual target workload:
  `Call` 35,541 · `GetField` 16,933 · `GlobalRef` 7,446 · `CallIndirect` 4,478 ·
  `GetIndex` 1,616 — note that these five sum to 66,014, 1,796 short of the 67,810 total, an
  inconsistency present in `TODO.md` itself and not reconciled there; whichever figure is
  right, the order of magnitude and the relative op ranking are what this document uses.
  Measured here (§9.4): the 4,935 diagnostics name 4,881 distinct
  functions — **76% of the module's 6,384 functions carry at least one escaped variable** —
  and across the five gated corpora the RC0006 total is 37,276 of 337,062 diagnostics.
- **Two audit findings are stale and were re-measured for this document (§9.4).**
  `TODO.md:4433-4434` warns that the Dead Estate baseline is contaminated by ~3,899 spurious
  `TS2304` (audit item 1). It no longer is: measured `TS2304` is **18**, and the total is
  **19,627**, matching `scripts/corpus-baselines.txt` exactly. Item 1 has been fixed since the
  audit. Likewise `TODO.md:4479-4482` records the Flash CC corpus as panicking and therefore
  "currently unmeasurable end-to-end"; it measures fine, at 79,986 diagnostics. Both audit
  entries should be struck. Neither is a precondition for this migration.

- **Inference is not a phase of the pipeline; it is the pipeline.**
  `constraint-solve-hm` accounts for **39.01 s of 49.12 s** total wall clock on Dead Estate
  (79%), and **it runs twice** — 23,205 ms then 15,804 ms. (That is the uninstrumented run's
  reported *pass* timings, §9.4. §1.9 and §9.3 quote 38.91 s for the same 79% share; that is
  the instrumented run's `apply` timings — a different run measuring a slightly narrower
  thing. The two are not interchangeable and neither is a correction of the other.) The next
  most expensive pass is
  constant-folding at 1,417 ms. Two consequences: the performance argument in §1.9 is not a
  side benefit, it is a primary one; and "solve, transform, solve again" is itself a design
  artifact of an engine that cannot accept new information incrementally, which a bounds
  engine can (§1.4).

---

## 1. Architecture

### 1.1 The one constraint form

The solver understands exactly one relation:

```
Sub(l, r)          -- l flows into r;  l <: r
```

`Equal`, `HasField`, `Callable`, `HasIndex` and the never-constructed `Subtype` all cease to
be solver concepts. They become *collector spellings* that expand into `Sub` at collection
time:

| IR site | expansion |
|---|---|
| `Op::Const`, literals | `Sub(lit_ty, result)` |
| phi node | `Sub(inp_i, result)` for each input — **a join, not a unification** |
| `Op::GetField(obj, f)` | `Sub(obj, {f: α})` and `Sub(α, result)` |
| `Op::SetField(obj, f, v)` | `Sub(obj, {f: α})` and `Sub(v, α)` |
| `Op::Call(fid, args)` | `Sub(arg_i, param_i)`, `Sub(ret_of_fid, result)` |
| `Op::CallIndirect(c, args)` | `Sub(c, Fn([α_i] -> β))`, `Sub(arg_i, α_i)`, `Sub(β, result)` |
| `Op::GetIndex(c, i)` | `Sub(c, Array(α))` or `Sub(c, Map(κ, α))`, `Sub(i, κ)`, `Sub(α, result)` |
| `Op::Store` / `Op::Load` | `Sub(v, cell)` / `Sub(cell, result)` — invariant cell, both directions |
| declared param lower bound | `Sub(declared, param)` |
| `Op::SetIndex(c, i, v)` | `Sub(c, Array(α))` or `Sub(c, Map(κ, α))`, `Sub(i, κ)`, **`Sub(v, α)`** — the *only* producer of array-element bounds |
| `Op::StructInit` / `ArrayInit` / `TupleInit` | `Sub(Instance(tid), result)` / `Sub(elem_i, α)` + `Sub(Array(α), result)` / `Sub(Tuple([..]), result)` |
| `Op::MakeClosure { func }` | `Sub(Fn(sig_of func), result)`; also marks `func` address-taken (§1.5) |
| `Op::GlobalRef(name)` | `Sub(global_var[name], result)`; the global's own var is bounded by every `Store` to it |
| `Op::MethodCall` | as `Op::Call`, plus `Sub(recv, Record{method: Fn(..)})` |
| `Op::Cast` / `TypeCheck` | `Sub(target_ty, result)` — a cast is a *declaration*, so it seeds a lower bound and does **not** constrain the operand |
| `Terminator::Return(v)` | `Sub(v, return_var_of_enclosing_fn)` |
| `Op::Alloc` | `Sub(declared_ty, result)` |
| open caller set (see §1.5) | `Sub(Value, param)` |

The table must be **exhaustive over `Op` and `Terminator`** (`ir/inst.rs:67-156`, `:190-215`)
before implementation; an earlier draft listed ten sites against an enum of roughly
twenty-five, and the omissions were not uniform. `SetIndex` was the consequential one: without
it, `GetIndex`'s `Sub(c, Array(α))` puts nothing concrete into `lower[α]`, so **every array
read whose container is not otherwise pinned extracts to `Unresolved`/RC0006.** `GlobalRef` is
the third-largest bucket in the target workload (7,446 cells, §0; 525 globals, §9.4) and had
no expansion at all.

Remaining unspecified and needing resolution in Phase 4: call **arity** — `FunctionSig` carries
`has_rest_param` and `defaults` (`ir/ty.rs:96-99`) and GML permits calls with fewer arguments
than parameters, so `Sub(arg_i, param_i)` is not 1:1; and `SystemCall`, `Yield`,
`CoroutineCreate`/`Resume`, and `Spread`.

Two consequences worth stating explicitly.

**Phi becomes a join.** Today a phi emits `Equal` (`constraint_collect.rs:1122`), so a phi
merging `Zombie` and `Skeleton` unifies them and, on mismatch, `force_rebind`s both to
`Type::Value` (`:432-440`). Under `Sub` it lower-bounds the result with both and extracts
their LCA, `Enemy`. This is a correctness improvement that falls out of the representation
rather than being added as a mechanism.

**Field access is invariant, and that is already what the collector does.** `GetField` and
`SetField` emit the *same* symmetric `HasField` today (`:735-743`, `:746-760`). Mutable
fields in every planned source engine are invariant, so the two-directional expansion above
preserves the existing meaning without adding a variance concept the IR would have to carry.

**Why one form and not two.** Keeping `Equal` alongside `Sub` would mean two propagation
rules, two failure modes, and a per-site decision about which to emit — three decision points
where zero are needed. Invariant positions spell themselves as two `Sub`s. The cost is
roughly a 1.3–1.5× constraint count at invariant sites; the benefit is that the solver has a
single rule to be correct about.

### 1.2 Two type universes — the central representational change

Today one `Type` enum (`ir/ty.rs:10-60`) serves three different jobs: the frontend's
"please infer this", the solver's working type, and the persisted IR type. The invariant that
distinguishes them — "`InferVar` never persists" — is therefore not expressible in the type
system and must be policed. It is currently policed in **three places that disagree**:

1. `ValidateNoEscapedTypeVars` (353 lines) raises `RC0006` — loud, correct.
2. `constraint_solve_hm.rs` Step 6.5 `resolve_field_ty` (`:1616-1670`) scrubs stale
   `InferVar`s out of struct field types before write-back — a second, silent cleaner.
3. `crates/backends/reincarnate-backend-typescript/src/types.rs:156`:
   `Type::InferVar(_) => "unknown".into()`, sitting on the line directly above
   `Type::Value => "unknown".into()`. **The backend silently launders an escaped inference
   variable into the same output as an honest dynamic value** — precisely the conflation
   `CLAUDE.md`'s historical-hazard paragraph says the `Value`/`InferVar` split removed. The
   split removed it from `Type`; it survives in the emitter.

Three artifacts co-evolving around one invariant, one of them quietly defeating the other
two. The by-construction fix:

```rust
// IR, persisted. No variable variant exists.
pub enum Type { Void, Bool, Int(u8), UInt(u8), Float(u8), String,
                Array(..), Map(..), Option(..), Tuple(..),
                Instance(TypeId), ClassRef(TypeId), Function(..), Coroutine{..},
                Union(Vec<Type>), Value }

// Solver-internal. Never serialized, never stored on Module.
enum SType { Var(TypeVarId), Con(Type-shaped constructors over SType), Record(..) }
```

"Not yet inferred" stops being a *value* of `Type` and becomes the *absence* of one:
`func.value_types` maps to `Option<Type>`, and `FunctionSig.params` becomes
`Vec<Param>` with `Param { ty: Option<Type>, default: Option<Constant>, lower_bound:
Option<Type> }`.

**One honest limit on "unrepresentable", found in review.** `Type::Function(Box<FunctionSig>)`
is a variant *of* `Type`, and §1.2 changes `FunctionSig.params` to carry `Option<Type>`. So a
`Type` value can still encode "not yet inferred" — one level down, as
`Type::Function(sig)` with `sig.params[0].ty == None`. The same applies to
`TypeDecl::Object.fields`, which holds types and is exactly what Step 6.5 `resolve_field_ty`
(`:1616-1670`) exists to scrub; removing `InferVar` means field types need an
"uninferred" spelling too, which this document does not otherwise specify.

The consequence is that the validator **shrinks rather than disappears**: it no longer walks
`value_types` or top-level params (those become structurally impossible), but it must still
walk into function types and object field tables. "353 lines deleted" is wrong; "reduced to a
walk over two nested positions" is right. The full set of locations that must move to
`Option<Type>` is enumerable from the solver's write-back sites — `value_types`, `sig.params`,
`sig.return_ty`, `TypeDecl::Object.fields`, `module.globals`, and entry-block param types
(`constraint_solve_hm.rs:1554, 1570, 1575, 1583, 1600, 1664`) — and Phase 2's estimate must
cover all six, not the two the earlier draft named. Note also that `FunctionSig` derives
`Hash`/`Eq` and is interned through `Type`, so this changes `Type`'s equality and hashing
surface.

Restructuring so signatures are not reachable from `Type` would restore full
unrepresentability, and is not proposed here — it is a larger change than the one being
argued for, and the reduced validator is a proportionate answer.

What this deletes or reduces:

- `Type::InferVar` — gone, so `ValidateNoEscapedTypeVars` loses its two main cases and shrinks
  to a walk over nested function-signature and object-field positions (see the limit above).
  Not deleted outright.
- `Type::fresh_var()` and its fixed `TypeVarId::new(0)` — gone, and with it audit item 2's
  entire aliasing hazard — audit item 2, whose defective path fires a measured **18,506
  times** on Dead Estate (§9.3, confirming `TODO.md`'s figure exactly). The bug is not fixed;
  it becomes *unwriteable*.
- `types.rs:156` — the laundering arm no longer compiles.
- The three parallel vectors in `FunctionSig` (`params`, `defaults`, `param_lower_bounds`,
  `ir/ty.rs:92-107`) that can drift out of length sync — replaced by one vector of records.
  This is also what makes `param_lower_bounds` "a real declared lower bound": it stops being
  a side vector that the solver has to remember to consult (M10) and becomes a field of the
  parameter that the collector cannot fail to read.
- `RC0006` acquires **exactly one emission site**: extraction. Nowhere else in the pipeline
  can produce or observe an unresolved variable, because nowhere else can name one.

`TypeVarId` becomes constructible only inside the solver module (private constructor). This
retires an entire panic class: today `levels[id.index()]` / `bindings[id.index()]`
(`constraint_collect.rs:81, 86, 96, 119`) panic on any `TypeVarId` minted elsewhere, and the
only reason they don't is that the forged id happens to be `0` and slot 0 always exists.

Cost: **322 `fresh_var()` call sites** — Twine 174, GameMaker 94, Flash 49, core 5, counting
invocations only, with comment mentions and the `fresh_var` definitions themselves excluded
(§9.2) — plus every `FunctionSig` construction, including `builtins_generated.rs`
(2,285 `param_lower_bounds` occurrences — regenerated, not hand-edited). This is the single
largest mechanical change in the plan and it is priced in §6 as its own phase. See §7 D1:
the mandate says "the validator stays", which is satisfied by a weaker variant, and the
owner should choose.

### 1.3 Bound representation: pragmatic bound sets, not Dolan polar types

**Settled: Simple-sub-style mutable bound sets held solver-side.** Each variable is

```rust
struct VarState {
    lower: Vec<SType>,   // dedup-on-insert, insertion-ordered
    upper: Vec<SType>,
    open:  bool,         // §1.5
}
```

Three reasons, in decreasing order of force.

**(a) Polarity must not reach the IR.** Dolan's MLsub formulation splits the type grammar
itself into positive and negative types, and its type *representation* carries explicit joins
and meets under a polarity discipline. Adopting it means either a polarity-indexed IR type —
which is an inference concept in the IR, against Law 1's spirit and squarely against Law 2's
"the IR must not carry knowledge that belongs to one stage" — or a second grammar anyway. If
a second grammar is needed regardless, Simple-sub's is smaller: the IR grammar plus `Var` and
`Record`. Simple-sub's contribution over MLsub is exactly that the polarity discipline is
needed only at extraction, not in the representation.

**(b) The lattice here is not free, and bound sets do not require it to be.** Dolan's
automaton-based simplification assumes a distributive lattice. This lattice has a nominal
component — `Instance` types ordered by `TypeDecl::Object.parent` — whose join is LCA, and
which becomes a *common-ancestor set* the moment `parent` generalises to multi-parent for
AS3 interfaces (`TODO.md:4528-4531` records this as a known requirement). That structure is
not distributive in general. Bound sets sidestep the question: a bound set **is an unevaluated
join**, and the lattice operation is applied once, at extraction, to the whole set.

**(c) The accumulator must carry a full antichain.** This is the concrete payoff, and an
earlier draft of this document stated it wrongly. The claim was: "join must be a function
over the whole set, never a pairwise fold, because pairwise folding is order-sensitive for
ancestor-sets over a DAG." **That is false, and the prototype (§9.3.1) refuted it both
empirically and by proof** — 34,956,984 pairwise folds over 20,000 random DAGs produced 0
disagreements with the batch set-join. The reason is that common-ancestorhood is upward-closed
in a DAG: if `acc` is the antichain of minimal common ancestors of `S`, its upward closure is
exactly `CommonAnc(S)`, so `⋃_{a ∈ acc} mca(a, n)` generates exactly `CommonAnc(S ∪ {n})`, and
minimising a generating set of an upward-closed set yields that set's minimal elements. The
fold is associative.

The property that is actually load-bearing:

> **The join accumulator carries the full antichain of minimal common ancestors. It is never
> collapsed to a single type.**

Collapsing *is* order-sensitive, and the prototype constructed the counterexamples: with
`T2←{T1,T0}`, `T3←{T1,T0}`, `T4←{T3,T0}`, `T5←{T3}`, the set-join of `{T4,T2,T5}` is
`{T0,T1}` while a collapsing fold gives `{T0}`; and `{T2,T3,T1}` yields `{}` or `{T1}`
depending on order.

Batch-over-a-set is the simpler way to guarantee the antichain invariant and is what this
design specifies, but it should be specified for that reason and not for a false one — the
"must not be a fold" version is a claim any reader can falsify in an afternoon. Single-parent
tree LCA is the degenerate case where every antichain is a singleton, which is why the
current pairwise `join`/`join_all` is correct today and why the defect only appears on the
multi-parent generalisation.

**The multi-element ancestor set is an intersection, and this is unrepresentable in the IR
today.** The prototype found the concrete correctness hole: given `Zombie`/`Skeleton ←
{Enemy, IDamageable}` and `Turret ← {Entity, IDamageable}`, the join is `{Entity,
IDamageable}`. Encoded as `Entity | IDamageable` and discharged against `.takeDamage` — which
all three input types genuinely have — it produces a **false-positive violation** and degrades
to top. Encoded as `Entity & IDamageable` it discharges clean, and still correctly rejects
`.hp`, which `Turret` lacks. A set of minimal common ancestors is a *conjunction* of
obligations, not a disjunction of alternatives.

`Type` has `Union` and no `Intersection`. So the AS3 generalisation is **not** free after all:
it needs an `Intersection` variant in the IR (and a TS backend lowering, which is direct —
`A & B`). This document's earlier "one-function swap" claim was too strong. What the set-based
extraction buys is that the *algorithm* does not change; the *type grammar* still has to grow
one variant. That is honest scoping for the AS3 work, and it is recorded as §7 D6 rather than
being smuggled in as free.

The current `join`/`join_all` (`constraint_solve_hm.rs:180-204`) is a pairwise fold, and its
`join_all` is a fold over a slice; converting it is part of the change, not a port.

The LCA-vs-union question recorded at `TODO.md:1789` ("the correct param type is NOT the
nearest common ancestor — it's the union of call-site arg types, BUT only valid if all union
members pass all field-access constraints the function body imposes") is **settled by the
owner in favour of LCA** and is not reopened. Two observations that make that decision cheap
to hold and cheap to revisit: the caveat in that note *is* upper-bound discharge (§1.6), which
this design performs either way; and because the lower-bound set is preserved as a set, the
LCA-vs-union choice is a one-function swap rather than a re-architecture.

### 1.4 The resolution algorithm

Standard Simple-sub constraining, with a memo cache for termination:

```
constrain(l, r):                        # asserts l <: r
  if (l, r) in cache: return
  cache.insert((l, r))
  match (l, r):
    (Var(a), Var(b))   -> upper[a] += Var(b); lower[b] += Var(a)
                          for lb in lower[a]: constrain(lb, Var(b))
                          for ub in upper[b]: constrain(Var(a), ub)
    (Var(a), rhs)      -> upper[a] += rhs
                          for lb in lower[a]: constrain(lb, rhs)
    (lhs, Var(b))      -> lower[b] += lhs
                          for ub in upper[b]: constrain(lhs, ub)
    (Con, Con)         -> decompose structurally:
                            Array(x)  <: Array(y)        -> x <: y and y <: x   (invariant: mutable)
                            Fn(p,q)   <: Fn(p',q')       -> p' <: p (CONTRA), q <: q'
                            Map(k,v)  <: Map(k',v')      -> invariant both
                            Inst(i)   <: Inst(j)         -> ok iff j on i's parent chain, else CONFLICT
                            Inst(i)   <: Record{f: t}    -> look up all_fields[i][f] = ft;
                                                            ft <: t and t <: ft; absent field -> CONFLICT
                            ClassRef(i) <: Record{f: t}  -> resolve against the STATIC side
                                                            ("classref::Name" entry), not the instance side
                            Union[..]  <: X              -> every member <: X (distributes)
                            X         <: Union[..]       -> ok if X <: some member
                            Option(a) <: Option(b)       -> a <: b;  a <: Option(a) holds
                            Tuple(as) <: Tuple(bs)       -> equal arity, invariant elementwise
                            Coroutine <: Coroutine       -> yield and return covariant
                            Value     <: _               -> NO-OP, never a conflict (see below)
                            _         <: Value           -> ok (Value is top)
                            otherwise mismatched heads   -> CONFLICT
  CONFLICT -> record diagnostic at the constraint's origin site; do NOT abort, do NOT poison
              the participating variables. Solving continues.
```

**`Value <: X` must be a no-op, not a conflict, and an earlier draft got this wrong in a way
that would have buried the corpus in diagnostics.** Strictly, top is not a subtype of anything,
so `Value <: Record{x: α}` is false and "CONFLICT" looks right. But `Value` is the honest type
of an untyped GML local (§2, source 1), and `v.x` on such a local emits
`Sub(v_var, Record{x: α})` with `Value` already in `lower[v_var]` — so the propagation rule
`(Var(a), rhs) -> for lb in lower[a]: constrain(lb, rhs)` fires `constrain(Value, Record{x})`
**at bound-insertion time**. Every field access on every dynamic value becomes a diagnostic.

This is the same event §1.6 handles with "skip discharge when the extracted type is top", but
that fix lives in the discharge loop and does not touch propagation — two sections specifying
contradictory behaviour for one event, with the fix applied to only one. Resolving it in
propagation is the correct place, because it is where the event actually occurs.

The rule: **a dynamic value flowing into a demanding position is not an error, it is the
absence of information.** `Value <: X` succeeds and contributes nothing; the receiver's
extraction yields top by the ordinary join, and the access emits against `unknown` exactly as
it does today (`solve.rs:262` skips this case silently now). What is lost relative to a strict
reading is the ability to report "you accessed `.x` on something dynamic" — which is not a
type error, it is the state of the corpus, and reporting it 17,000 times would be noise.

The volume this avoids is the reason it is fatal rather than cosmetic: `GetField` accounts for
16,933 cells of the target workload (§0), GML locals are untyped by default, and AS3 `*` is
idiomatic. §5's predicted diagnostic movement did not include this class at all.

There is **no fixpoint pass loop and no pass counter**. Propagation is monotone and each
`(l, r)` pair is processed at most once; adding a bound immediately re-propagates against the
opposite side. The `MAX_JOIN_PASSES = 3` release `assert!`
(`constraint_solve_hm.rs:1288, 1347-1352`) — an input-dependent panic on deep caller chains —
is not fixed but *eliminated*: there is no pass count for it to be about.

Termination is guaranteed while every cycle in the constraint graph passes through a nominal
`Instance` boundary, because `Instance(TypeId)` is a name and decomposing it consults a table
rather than building a larger type. Cycles that stay inside structural constructors
(`Array`, `Map`, `Fn`, `Tuple`) can in principle generate unboundedly deep types, because the
IR has no recursive/μ type to fold them into. This design carries a **depth budget** on
structural decomposition that emits a diagnostic and degrades to top on exhaustion. This is a
guard, and per the fewest-decision-points constraint it is justified explicitly: it does not
keep two artifacts in sync, it marks a genuine expressiveness limit of the IR's type grammar.
The by-construction alternative — adding recursive types to the IR — is out of scope and
recorded as §7 D8. **See §9.3.1: the prototype confirmed the budget terminates cleanly with
an honest diagnostic, and §9.3 measured the occurs-check arm firing 0 times on Dead Estate,
which is the only evidence available on whether this case occurs in practice.**

### 1.5 Openness: what the completeness gate becomes

The completeness / address-taken machinery survives, and it stops being a gate.

A lower-bound set is **closed** when the solver has enumerated every value that can flow into
the variable, and **open** otherwise. Openness has honest sources, all of which the current
`AddressTakenAnalysis` (`constraint_solve_hm.rs:598-670`) and
`ParamEvidence.incomplete` (`:479`, set at `:526, :535, :563, :1163`) already compute:
an address-taken function reached by opaque indirect dispatch; a name collision; a caller
that itself passes a genuinely-dynamic `Type::Value`; an unmodelled constructor reference
(`TODO.md` item 7); a closure whose `FuncId` the IR does not carry (item 8).

**Closedness must be positively certified, and core cannot certify it.** This is the
correction that a hostile review forced, and it changes the engine's default and its
sequencing. The earlier draft asserted that "an un-enumerable caller contributes
`Sub(Value, param)`" without saying what code decides a caller is un-enumerable. The answer is
`compute_address_taken` (`constraint_solve_hm.rs:625-670`), which recognises exactly three op
forms — `MakeClosure{func}`, `CoroutineCreate{func}`, `GlobalRef(name)` — each resolved
through `name_to_fid`, plus `opaque_indirect` when a `CallIndirect` callee cannot be traced to
a `GlobalRef` in the same function (`:610-618`). **It sees function references that the IR
carries by name.**

Items 7 and 8 describe references the IR does not carry at all: a constructor `FuncId` that
"is never modelled in IR" and a `CallV`→`call_indirect` lowering whose connection to a
concrete `FuncId` "is not carried through the IR". An erased reference produces no
`MakeClosure`, no `GlobalRef`, and no traceable indirect callee. It therefore marks nothing
address-taken and contributes no bound. A function with some visible direct callers *and*
erased ones gets a non-empty lower-bound set from the visible subset, extracts their LCA, and
is never marked open — **a confidently wrong narrow type, which is exactly the failure this
design claimed was unavailable to it.** The record already said so and the earlier draft
quoted it without noticing: attempt #2's post-mortem (§9.5) reads "`Op::CallIndirect` … **is
not seeded at all**, and any lookup miss also seeds nothing." Seeding nothing is silence, not
top.

So the polarity has to invert:

> **A parameter's caller set is OPEN by default. It is closed only when something positively
> certifies that every caller has been enumerated. Core cannot issue that certificate.**

Core cannot, because erasure happens in the frontend and Law 2 forbids core from knowing which
lowerings lose references. The frontend can, because it knows what it erased. So closedness
becomes an IR-carried fact the frontend asserts, and core's address-taken analysis may only
refine it *downward* — open→closed is never an inference core is allowed to make. Core's
analysis stops being the source of truth and becomes a soundness backstop that can add
openness but never remove it.

The honest cost, stated plainly: **until frontends carry that certificate, almost every
parameter is open and precision is low.** That is worse than today's numbers and better than
today's soundness. It also concedes most of the sequencing objection below — items 7 and 8
move from "co-requisite" to "the thing that buys back precision", and the design's value
before they land is soundness and simplicity, not resolved-type count.

With that settled, an un-enumerable caller does not set a flag consulted by other mechanisms —
it contributes a bound:

```
Sub(Value, param)          # a genuinely-dynamic caller honestly passes top
```

Extraction then yields top for that parameter *by the ordinary rule*, with no special case,
because `Value` is top and the join of any set containing top is top. `ParamEvidence.incomplete`
(M4) and the `join_param_vars` precedence gate (M7) both disappear into this. Audit item 3 —
the gate testing `join_param_vars` membership, which `incomplete` params are excluded from *by
construction*, so they pass the guard they were meant to fail — is not fixed; the predicate it
tested wrongly no longer exists.

The `open` flag on `VarState` is retained only as a *provenance* marker so diagnostics can say
"top because the caller set is open" rather than "top because of a conflict". It never
participates in extraction, so it cannot drift from the bound set: the bound is the truth.

`TODO.md:4534-4537` records that this whole machinery assumes closed-world enumerable callers,
and that for Twine by-name passages, Ren'Py labels and HyperCard message sends this holds only
if those frontends emit such dispatch as opaque indirect calls — with **nothing in core
enforcing that discipline**. That remains true and is a co-requisite, not something this
engine fixes (§4).

### 1.6 Extraction — and how Law 4 becomes structural

> **A variable's extracted type is the join of its lower bounds, and nothing else. Upper
> bounds are checked and reported; they never alter the answer.**

That is the form the design settled on, and it took two corrections to reach. An earlier draft
claimed "extraction never reads the upper-bound set", which is falsified by the discharge loop
below — it plainly reads `upper[v]`. A second draft weakened the claim to "upper bounds can
invalidate the answer but never produce it", which was honest but left the emitted type
dependent on downstream demands whenever a violation fired.

§7 D5 closes that: a discharge violation reports and does **not** degrade the type. So the
strong form is restored, on a different footing than the first draft assumed — not because
extraction cannot see upper bounds, but because what it sees cannot change what it returns.

```
extract(v, in_progress):
  if v in in_progress:          return Value + RC-CYCLE # extraction needs its OWN occurs check
  if lower[v] is empty:         return Unresolved       # -> RC0006, LOUD. Never silently Value.
  t = join(concrete lower bounds of v, expanding vars nested in constructors)
  if t is Value:                return Value            # open/top: discharge is vacuous, SKIP it
  for u in upper[v]:                                    # discharge: report, never rewrite t
      if not (t <: u): diagnose_once(v, t, u)
  return t                                              # t is a function of lower[v] ALONE
```

Four details in that sketch are there because the prototype (§9.3.1) found the design
underspecified without them:

- **Extraction needs its own cycle stack.** The memo cache on `constrain` does *not* make
  extraction terminate — extraction recurses independently through constructors. Without it,
  `v := Array(v)` loops. With it, the result is `Array<Value>` plus an honest `RC-CYCLE`
  diagnostic.

  **Function-level recursion is the unhandled case and it is not rare.** A recursive
  function's parameter variable depends on its return variable, which depends on the parameter
  variable. Extraction hits `in_progress` and returns top plus `RC-CYCLE` — so every recursive
  and mutually-recursive function would systematically top out, which on a game corpus (state
  machines, tree walks, `with` recursion) is a large and unmeasured population. Simple-sub
  handles this with a recursive-binding rule that closes the cycle at a fixed point rather
  than aborting it; this document does not specify one, and it must before Phase 4. Naming
  the gap rather than leaving the cycle stack to silently absorb it: the structural-recursion
  case (`v := Array(v)`) is genuinely rare and topping out is fine; the function case is
  common and topping out is not.
- **Discharge must be skipped when the extracted type is top.** `Value` is not a subtype of
  any record, so an open variable with any non-trivial upper bound fails discharge
  *unconditionally* — the prototype's scenario 2 produced exactly this violation noise on a
  correctly-open, address-taken parameter. Openness is not an error and must not read as one.
- **Var-valued lower bounds are filtered, not joined.** A lower-bound set contains other
  variables; their concrete content has already propagated transitively, so joining them again
  is redundant. Variables *nested inside* constructors (`Array(v)`, `Fn(..)`) must still be
  expanded.
- **Diagnostics are emitted at discharge only, once per variable.** The prototype's eager
  cross-checking of every lower bound against every new upper bound made diagnostic count
  `O(|lower| × |upper|)` rather than `O(constraints)` — a 20,000-constraint run produced
  **631,631 diagnostics**, and the same violation was reported twice (once during propagation,
  once at discharge). Propagation detects conflicts; only discharge reports them.

**Note what is *not* in that function: any consultation of `open`.** Openness reaches
extraction only as the bound `Sub(Value, v)` placed at collection (§1.5), whose presence in
`lower[v]` makes the join top by the ordinary rule.

This is not a stylistic preference. It is the correction the project's own history demands,
and getting it wrong is how the previous four attempts failed. LCA narrowing was implemented
and reverted **four times** (§9.5). Attempt #3's post-mortem:

> "the completeness gate gates only the DRAIN decision, but LCA-narrowed concrete types
> propagate through the `Equal`-link constraint graph into incomplete params, **bypassing the
> gate**."

An extraction-time `if open[v] { return Value }` check has exactly this defect: the variable
itself is protected, but any concrete type already propagated *out of* it into a neighbour is
not, because propagation ran before extraction and did not know about the flag. **A gate at
extraction is always downstream of the leak.** Representing openness as a bound puts it in
the graph, where propagation sees it, which is the only placement that composes.

An earlier draft of this document had the extraction-time check, contradicting its own §1.5.
It is recorded here rather than silently removed, because the mistake is attractive enough to
have been made five times now.

**A frontend obligation follows, and getting it wrong fails silently.** Because extraction
reads lower bounds only, **every source-declared type must be seeded as a lower bound**, never
as an upper bound. The prototype demonstrated the failure: a parameter declared `Enemy` in
source, with one call site passing `Zombie`, extracts as `Zombie` — sound, compiling, and
narrower than the API the source actually declares. It breaks the moment a `Skeleton` caller
appears, and nothing reports it in the meantime. Declared types are floors, and the `Param`
struct of §1.2 is where they live. AS3, which has real declared parameter types, is far more
exposed to this than GML; it must be checked on the Flash corpus specifically, not just on
Dead Estate.

Upper bounds are *obligations*, verified after the fact. Access-site demand constraints remain
sanctioned — they are exactly the upper bounds, and they are exactly what gets checked and
reported.

**The Law 4 argument, stated correctly and with its two conditions.** The earlier draft
claimed Law 4 holds "by construction, because extraction cannot see upper bounds". It can see
them, and a second path exists besides: `constrain`'s decomposition rules routinely write
information derived from an upper-bound-position constraint into a *lower* set —
`Inst(i) <: Record{f: t}` yields `ft <: t`, putting the declared field type into `lower[t]`;
`Fn(p,q) <: Fn(p',q')` yields `p' <: p`. Both are correct and necessary. So "extraction can't
see upper bounds" was never the guarantee.

The real guarantee is a per-rule property of `constrain`, and it must be checked rule by rule
rather than asserted globally:

> **No decomposition rule may place into a lower-bound set any type whose only justification
> is a consumer's demand.**

The two rules above satisfy it for the same reason: what they propagate is a *declaration*,
not a demand. `ft` is the field's declared type from the nominal table — it flows forward from
the declaration to the read result, which is ordinary forward inference. The contravariant
function rule propagates a declared parameter type into the position that supplies it. Neither
derives a type from how a value is later used. A rule that did — say, "the receiver of `.hp`
must be whichever type declares `hp`" — is M8, and §3 deletes it precisely because it
violates this property. **The rule table in §1.4 is small and closed, so this is checkable by
inspection; that is the honest strength of the claim, not by-construction impossibility.**

The second half of the argument — that extraction itself introduces no dependence on
downstream use — **was conditional in an earlier draft and is now settled by §7 D5.** Had a
discharge violation degraded the type to top, the emitted type would have been a function of
downstream demands: same value, same producers, different consumers, different output. Law 4
cannot be held as an invariant while the thing that violates it is left to preference, so D5
resolves it in the only direction the law permits — the violation is reported and the type is
untouched. Extraction is therefore a pure function of `lower[v]`.

One condition remains, and it is a review obligation rather than a construction:

- **The rule table must stay closed.** Every future decomposition rule needs the check above
   applied before it is added. That is a review obligation, not a construction — which is
   exactly the kind of thing this document's own preamble is suspicious of, and it is recorded
   as such rather than dressed up.

`join` over a set:

- all members are `Instance` → LCA over the parent chain (later: minimal-common-ancestor set).
  A **singleton** set joins to its one member, always — no further rule applies.
  For **two or more distinct** members whose LCA is a root type (no parent), the result is top:
  a root ancestor of genuinely different types carries no information that the discharge check
  could use, and claiming it invites the `this`-not-assignable class that killed LCA attempt
  #4 (§9.5). The discriminator is structural — *the LCA has no parent* — never a name; an
  earlier attempt in this codebase hardcoded `== Some("GMLObject")` and was reverted as a
  Law 2 violation.

  Two caveats this rule needs and an earlier draft lacked. **It is calibrated to hierarchies
  with a universal base**, which GameMaker has (`GMLObject`) and Twine and Ren'Py do not — on a
  frontend where every class is a root, it makes every multi-member instance join top. That is
  arguably correct (unrelated roots genuinely share nothing) but it is a very different
  precision profile, and it must be measured on the Twine corpus rather than assumed from
  Dead Estate. **And it interacts with M10**: `param_lower_bounds`' sole purpose
  (`ir/ty.rs:100-105`) is defaulting an ownerless GML script's `self` to `GMLObject` — the
  root. As a declared floor that participates in every join, a `GMLObject` lower bound plus any
  concrete caller yields a root LCA and, under this rule, top: the mechanism's one job,
  cancelled. §7 D9 revises this: the frontend seeds the bound as an ordinary caller-side lower bound, so M10 disappears rather than being absorbed.

  An earlier draft also asserted here that "narrowing must only ever produce leaf types". That
  is a rule for *backward* inference — M8/M9's "which type owns field `f`", where binding a
  non-leaf base erases specificity — and it is incoherent as a rule for a join, since the LCA
  of two distinct leaves is necessarily a non-leaf. It is deleted, along with the claim that
  `non_leaf_type_names` "survives into the join": its only four uses
  (`solve.rs:290, 298, 1398, 1408`) are inside M8 and M9, which §3 deletes, and it is a
  name-keyed `HashSet<String>`, which the Law 2 sentence two lines above forbids.
- members are genuinely-disjoint non-instance types → `Union` of the deduplicated,
  canonically-ordered members. This is where unions become representable, and it requires
  deleting the `(Union, _) | (_, Union) => Value` arm (`constraint_collect.rs:358-361`) that
  destroys every union today. Note that `unify` currently *constructs* unions at `:387` and
  `:397` (arity-mismatched tuples and function signatures) that this same arm guarantees will
  degrade to `Value` on next contact — the union support is already half-built and
  self-defeating. **Measured (§9.3): the arm fires 394 times on Dead Estate, destroying 40
  distinct union types; in zero of those cases were both sides unions — it is always a real
  union meeting a non-union.** Small in absolute terms, and worth calibrating expectations
  accordingly: fixing unions is a correctness fix, not a numbers lever on this corpus.

**Why deleting that arm does not re-run the regression that created it.** The arm is not an
oversight — it was added *as a fix*. The record (§9.5, failure F1) shows an earlier attempt to
have `unify` produce `Type::Union(a, b)` on mismatch, which regressed the Schism corpus 47→52
by "producing `number | boolean` union types", and was replaced by the collapse-to-`Value`
fallback in `438822b`. Deleting the arm without saying why is how that regression returns.

The distinction is the *provenance of the union*, and the new engine changes it:

- **F1's unions came from unification mismatch** — two things asserted equal that were not,
  with `number | boolean` as the residue. That is not a type; it is a recorded failure wearing
  a type's clothes, and propagating it was correctly judged worse than topping out.
- **This design's unions come from the join of a lower-bound set** — several values that
  genuinely flow into one place, each with its own honest type. `Int` and `String` both
  reaching a variable is a fact about the program, not a solver failure.

The new engine never constructs a union from a conflict: a head mismatch during `constrain`
is a CONFLICT → diagnostic (§1.4), and mismatched-arity tuples and signatures likewise, which
is exactly where `unify` builds its self-defeating unions today (`:387`, `:397`). Unions only
ever arise in `join`. So the arm's deletion is safe precisely because the code path that
motivated it no longer produces unions at all.
- an irreconcilable mix (e.g. `Instance` with `String`) → `Value` plus a diagnostic. This is
  the *only* conflict route to top, which is what "top reached only on real bound conflict"
  means operationally.
- all members are `Fn` → join the returns, **meet the parameters** (contravariance).

That last case forces something the mandate does not mention and an earlier draft omitted:
**the engine needs a meet, not only a join.** Joining two function types requires meeting
their parameter types, and the prototype hit it immediately — joining `Fn(Zombie)->Int` with
`Fn(Enemy)->String` correctly gives `(Zombie) -> Int | String`, but joining `Fn(Zombie)->Int`
with `Fn(Player)->Int` gives `(Bot) -> Int`, because `Zombie` and `Player` have no common
subtype. `Bot` in parameter position means "uncallable", which is the correct meet in a
nominal poset with no greatest lower bound and also useless emit. The design decision — and
this document takes it — is that a meet landing on `Bot` is a **conflict**: diagnose and
degrade the whole function type to top, rather than emitting a function nothing can call.
This is the one place where the lattice's incompleteness is visible, and it should be loud.

Discharge violations deserve a word, because the earlier draft treated them as the design's
harshest edge and §7 D5 blunted that edge deliberately. Scenario: three callers pass `Zombie`,
`Skeleton`, `Player`; the LCA is `Entity`; the body reads `.hp`, which `Enemy` declares and
`Entity` does not. The result is **`Entity` plus a diagnostic** — the honest joined type, kept,
alongside a loud report that the body demands something it does not provide. That points at a
real modelling gap (`Player` should be an `Enemy`, or `hp` should be on `Entity`, or a caller
is mis-typed) without manufacturing an `unknown` where a determinate type was available.

The `.hp` access will then fail against `Entity` in the emitted TypeScript — a second,
downstream error at a site that is not the root cause. That is the accepted cost of D5, and it
is the right trade on this project's terms: the emitted code is the artifact, `Entity` is
closer to what a human porter would write than `unknown`, and the RC diagnostic already
carries the loudness. Today the whole situation silently becomes `unknown`; the new behaviour
is louder and keeps more type information. §5's gate must expect the per-code histogram to
move in both directions, and §9.3.1 records what the prototype measured for this exact case.

### 1.7 Determinism

**This is a live defect, not a hygiene concern, and the historical measurement is worse than
this document originally assumed.** Recorded 2026-04-24: three consecutive runs on Dead
Estate with identical inputs and an identical binary produced **21,149 / 21,156 / 20,958**
errors — ~1% variance.

> "This means the HM solver is reaching different fixpoints based on iteration order …
> Error-count-level non-determinism makes all regression tracking unreliable."

That measurement predates several changes and was not re-run for this document; the single
Dead Estate run in §9.4 matched the committed baseline exactly, which is one sample and does
not establish that the variance is gone. **If it is not gone, the cross-corpus gate that §5
makes the sole arbiter of this migration is measuring noise of the same order as some of the
effects it must adjudicate.** Confirming or refuting it — five repeated runs on one corpus,
no code change — is the cheapest high-value action in the entire plan and belongs in Phase 0.

Two independent mechanisms address it, with different jobs, and the first is the real one:

- **Extraction is order-insensitive by construction.** `join` takes a set; LCA over a set does
  not depend on presentation order; `Union` members are canonically ordered before
  construction. (An earlier draft justified this as "§1.3 refuses the pairwise fold"; §1.3
  retracts that claim — the fold *is* associative. What actually delivers order-insensitivity
  is the antichain invariant on the accumulator.)
- **Two order-dependencies the new engine itself introduces**, neither covered by the above.
  The `constrain` memo cache keys on `(l, r)`, so when the same pair arises from two distinct
  origins the second is dropped and *which site* receives the diagnostic depends on processing
  order — origins must be threaded through `constrain` and accumulated per pair rather than
  first-wins. And §1.4's depth budget degrades to top on exhaustion, so which branch exhausts
  it first would make the *extracted type* order-dependent; the budget must be per-path and
  deterministic, never a shared global counter.
- **Diagnostic order is pinned by sorting, not by container choice.** The current engine is
  mostly deterministic by `BTreeMap` discipline, but Step 8 (`constraint_solve_hm.rs:1690`)
  pushes diagnostics while iterating `value_vars: HashMap<ValueId, TypeVarId>`, so
  `module.diagnostics` ordering varies run to run — a live flake source for any snapshot or
  truncated comparison, and directly relevant to §5's gate. The new engine collects
  diagnostics and sorts by `(FuncId, ValueId, code)` before emission.

`name_to_type_id: HashMap<String, TypeId>` is *iterated* at `:288-297` and `:1396-1405` today.
That is safe only while the guard is `candidates.len() == 1`; it becomes order-dependent the
instant anyone relaxes it. Those iterations belong to M8/M9, which §3 deletes.

### 1.8 Failure behaviour

No panic is reachable in release. Concretely, per failure class:

| failure | today | new engine |
|---|---|---|
| out-of-arena `TypeVarId` | `Vec` index panic (`collect.rs:81,86,96,119`) | unrepresentable — private constructor (§1.2) |
| double bind | `assert!` (`collect.rs:95-99`) | no `bind` operation exists; bounds accumulate |
| join non-convergence | `assert!` (`solve.rs:1348`), release panic | no pass loop exists (§1.4) |
| `join_all` on empty | `.expect` (`solve.rs:202`) | empty lower set is the `Unresolved` case, RC0006 |
| concrete mismatch | silent `force_rebind(Value)`, no diagnostic (`collect.rs:432-440`) | diagnostic at the conflict site; the irreconcilable join then yields top (§1.6). Distinct from a discharge violation, which does NOT top (§7 D5). |
| occurs-check failure | silently binds `Value` (`collect.rs:313-316`) — `TODO.md:4468` flags this as a loud-posture violation | no occurs check; cycles handled by memo cache + depth budget, both diagnosed |
| unknown field on `Instance` | silently skipped (`solve.rs:262`) | discharge violation → diagnostic |
| `Callable` on non-function | dropped (`solve.rs:339`) | `Con <: Fn` head mismatch → CONFLICT diagnostic |
| `HasIndex` on a `Map` | **dropped entirely** (`solve.rs:363-366`); `index_ty` discarded outright at `:353` | `Sub(c, Map(κ,α))` constrains key and value |

The `UnifyError` enum is worth a line: its sole variant `OccursCheck`
(`constraint_collect.rs:284`) is **never constructed**, every `bind_var` path returns `Ok`, and
every call site discards the result (`let _ = unify(...)` at `:240, :244, :303, :1414`). The
error channel is decorative. The new engine has no `Result` in the propagation path at all —
conflicts are diagnostics, which is the only thing the current signature could have meant.

### 1.9 Field constraints at scale

`HasField` becomes a structural upper bound `Sub(recv, Record{f: α})`, discharged against the
nominal field tables (`build_own_fields` `:51-73`, `build_all_fields` `:81-137`).

**`SType::Record` is negative-only — as a property of what is currently collected, not as a
construction guarantee.** It appears only in upper-bound position, and since extraction reads
only lower bounds (§1.6), a `Record` is then never reached by extraction and never needs a
`Type` representation. No row variables, no structural record type in the IR — the gap
recorded at `TODO.md:896-904` ("row-variable inference for anonymous structs is impossible
without introducing `Type::Row(RowVarId)`") is not filled; it is routed around.

Two things this property depends on, both discipline rather than construction. First, no
frontend ever produces a positive anonymous record — i.e. every struct literal is interned as
a nominal `TypeId`. That is current behaviour (`ConstructorStructInfer`, the `___struct___`
types), and giving the collector's object-literal entry point a `TypeId` parameter and no
field-list parameter makes *that* entry point unable to spell one. Second — and this is the
part no entry-point signature closes — `constrain`'s own decomposition can move a `Record`
across polarity: `Fn(p,q) <: Fn(p',q')` yields `p' <: p`, so a `Record` occupying any `Fn`
parameter position in an upper bound lands in a *lower* set. Nothing in the collector's
current inputs puts a `Record` inside an `Fn`, but declared function types — `runtime.json`
signatures, AS3 method signatures — are a plausible future source. The negative-only property
must therefore be *maintained*, and is a review obligation of the same kind §1.6 records for
the rule table, not something the representation forbids.

**The scale story is that the expensive index disappears.** The cost today is not the
discharge direction; it is the *reverse* direction. M8 (`:288-309`) rebuilds, from scratch,
on every fixpoint iteration for every unresolved `HasField`, a full scan of
`name_to_type_id` filtered by `own_fields` membership plus a second full scan of
`non_leaf_type_names` — with no memoisation by field name, and an unresolved `HasField` is
re-deferred (`:312-316`) so it pays the scan again next pass. M9 (`:1396-1411`) repeats the
same shape per variable per field. That is `|unresolved HasField| × |types|` per pass, times
the number of passes, times one re-run of the whole fixpoint per join round (`:1346`).

On Dead Estate that inner scan is over **≥1,222 object types** with 2,387 distinct field
names (§9.4) — not the 745 × 817 the brief assumed, which could not be reproduced and is
~1.5–3× smaller than reality.

That machinery exists to answer "which types have field *f*?" in order to infer a receiver's
type *from its fields* — which is backward inference. The new engine never asks the question,
so the reverse index is not optimised, it is **deleted**. What remains is the forward
direction: given `Instance(i)` and field `f`, look up `all_fields[i][f]` — one hash lookup,
built once.

The performance case is real but **smaller than the structural argument suggests, and the
measurement (§9.3) corrects an earlier draft of this section.** `constraint-solve-hm` is 79%
of pipeline wall clock (38.91 s of 49.12 s across two invocations — the instrumented run's
`apply` timings; §0 and §9.4 quote 39.01 s for the same share from the uninstrumented run's
pass timings), but the M8/M9 candidate scans are **10.24 s of that 38.91 s — 26% of solver
time, ~21% of the pipeline.** The other 74% of solver time is unattributed and this document
does not claim it. Deleting the reverse index is worth roughly a fifth of the pipeline, not
four fifths; whether the new engine is faster overall depends on the 28.7 s nobody has
profiled.

**That ratio is a debug-build ratio and should not be assumed to transfer to release.**
§9.3's caveat applies directly here rather than in the abstract: the timings come from an
unoptimized build, and the M8/M9 candidate scans *are* the allocation-heavy loops that caveat
names as disproportionately penalized by debug codegen. 26% / ~21% is therefore an upper
estimate of the share a release build would attribute to them.

The scan is also almost pure waste in the narrow sense: 12,853 evaluations produce **241
binds (1.9%)** for M8 and **zero** for M9 (§9.3, Dead Estate only). Most of the 10.24 s is
re-scanning stalled constraints that will decline again next iteration.

§3 (M8/M9) records what inferential capability is lost by not having the reverse index. For
M9 the measured answer is *nothing*; for M8 it is at most 241 receivers.

**The new engine has its own scale risk, in a different place, and the prototype located it
precisely (§9.3.1): transitive lower-bound closure across var→var edges is the entire
superlinear cost.** With var→var edges removed, 20,000 constraints solve in 0.096 s. With a
sparse, acyclic var→var graph the same workload is ~7.9 s and scales at roughly `n^1.2`. With
a *dense* random var→var graph it degrades to `n^2.6` — 4,000 constraints took 35.8 s. Nothing
else in the algorithm is superlinear.

Two mitigations follow directly and both belong in the initial implementation rather than
being retrofitted:

- **Minimise lower-bound sets on insert.** The prototype saw a single variable accumulate
  538–1,474 lower bounds. Dropping any bound that is a subtype of another already present
  keeps the set an antichain, which is the same invariant §1.3 requires of the join
  accumulator, and avoids re-walking identical ancestor chains at extraction.
- **Measure the density at the end of Phase 2 — after items 7/8, before the engine is built.**
  GML dataflow is mostly local, so the sparse regime is the plausible one, but "plausible" is
  not measured and this is the single number that decides whether the engine is faster or
  slower than the one it replaces. It must not be deferred to the engine's own dark run, which
  would spend 5–8 days of greenfield work before learning whether the approach is viable; and
  it must not be taken before items 7/8, because those exist precisely to turn erased
  references into resolved call edges, and every newly-resolved call adds `Sub(arg_i, param_i)`
  — which *is* a var→var edge. A pre-Phase-2 measurement would systematically understate the
  density the engine actually faces.

  It is cheap either way, by the same kind of probe §9.3 already ran: the current collector
  emits the var→var population (M3's `lower_bound_vars`, `solve.rs:484, 552-556, 1317-1322`,
  and phi's `Equal(var, var)` at `collect.rs:1122`), so counting distinct edges and their
  degree distribution is an afternoon. Taking it **twice** — once in Phase 0 and once at the
  end of Phase 2 — costs almost nothing extra and yields the delta, which is itself the
  clearest available measure of how much items 7/8 densified the graph.

Read together with the 74% of current solver time that remains unattributed (§9.6), the
honest position is: **this document does not claim the new engine will be faster.** It claims
~21% of the pipeline is spent on scans that get deleted, and that the replacement's cost is
concentrated in one identified place with a known mitigation.

---

### 1.10 The two invocations, and the inter-run protocol

The solver runs **twice**, by design: `transforms/mod.rs:157-171` schedules one run before
`mem2reg` and one after, `mem2reg.rs:670` declares the invalidation that inserts the second,
and `builtin_overload_select.rs:114` requires placement after the first. The two runs see
structurally different modules. This is not negotiable by the new engine and any plan that
assumes a single solve is wrong.

What *is* the new engine's problem is the protocol between them, which review identified as
unaddressed and which reproduces a hazard the record already flags as unreconciled (§9.5:
"the pass is **monotone hardening** … the actual behavior is **worse than a reset**").

Run 1 writes extracted types into `func.value_types`, `sig.params`, `sig.return_ty`,
`module.globals` and `module.types` (`solve.rs:1554, 1570, 1575, 1583, 1600, 1664`). Run 2
reads them back. Three failures follow if nothing is done:

- ~~A run-1 discharge violation degrades to `Value` and writes it, indistinguishable in run 2
  from an honest dynamic value.~~ **Removed by §7 D5**: a violation no longer alters the type,
  so run 1 writes the joined type and the failure lives only in the diagnostic. This is a
  second, independent reason D5 is the right call — it also removes a corruption channel
  between the two solver invocations.
- A run-1 LCA becomes a hard floor in run 2, so run 2 can never produce a narrower answer than
  run 1 — monotone hardening, exactly as the record describes.
- `Option<Type>` makes this worse rather than better: after run 1 nothing is `None`, so run 2
  has no way to tell an inferred type from a declared one.

**The design's answer: solver state, not `Type`, is what crosses the boundary.** The bound
sets and their provenance (declared / inferred / open / conflicted) are the engine's own
`SType`-level state, and where the pipeline permits it that state should be carried from run 1
to run 2 rather than round-tripped through `Type`. Run 2 then re-derives rather than inheriting
conclusions, and a run-1 conflict does not masquerade as a run-1 declaration.

Where carrying state is not possible — `mem2reg` rewrites the values the state is keyed on —
the fallback is that write-back must record provenance alongside the type, so run 2 can seed
declared types as floors and re-infer everything else. **This is unresolved and it is the
largest specification gap remaining in this document.** It is not a fork, because there is no
menu of defensible options yet; it is work that must happen early in Phase 4.

## 2. Where `Type::Value` comes from, exhaustively

The mandate's "`Value` = true top reached only on real bound conflict" needs one honest
qualification: today `Value` is also *manufactured* at the IR's edges, and those sources
contaminate bound sets before the solver sees them.

`ir/ty.rs:140-159`, `parse_type_notation`, maps `"Function"`, `"Object"`, `"Class"`,
`"classref"` **and every named struct/class type** to `Type::Value`, with the comment
"named struct/class types return `Type::Value` because `TypeId`s are not available at parse
time". Every runtime signature that mentions a class by name therefore injects a top lower
bound at every call site of that builtin. Under the current engine this is invisible (top is
everywhere); under an engine where top is supposed to mean something, it is a false conflict
source that will produce spurious "open" parameters at volume.

This is a prerequisite, not a co-requisite: `parse_type_notation` must be given access to
`intern_type` so named types resolve to `Instance(TypeId)`, before the new engine's top can
be trusted to mean what it says. It is cheap and it is Phase 0 in §6.

The complete legitimate inventory of top after that fix:

1. A frontend-declared genuinely-dynamic source value (AS3 `*`/`Object`, untyped GML
   variable, `runtime.json` `"any"`/`"dynamic"`). Honest.
2. An open caller set (§1.5). Honest.
3. An irreconcilable join (§1.6) — lower bounds that genuinely cannot be reconciled, e.g.
   `Instance` with `String`. Honest, with a diagnostic.
4. A join whose members are two or more distinct instances with a root LCA (§1.6), or a
   function meet landing on bottom (§1.6). Honest; the lattice has no informative answer.
5. Extraction hitting a cycle, or the structural depth budget (§1.4). Honest, with a
   diagnostic, and a known expressiveness limit rather than an inference failure.

Nothing else. In particular, *not* occurs-check failure, *not* union contact, *not* concrete
mismatch during unification — the three silent routes the current engine uses
(`collect.rs:313-316`, `:358-361`, `:432-440`). And, since §7 D5, **not a discharge
violation**: an earlier draft listed that as a fourth source of top, and it no longer produces
one. A violated upper bound is reported and the joined type is kept.

---

## 3. Mechanism mapping

The enumeration is derived from the code, not transcribed from `TODO.md` (§0). Each row is
also evaluated against the fewest-decision-points constraint: a mechanism that *survives with
a guard* is called out.

| # | mechanism (location) | disposition | absorbed by |
|---|---|---|---|
| M1 | LCA join / `join`, `join_all`, `ancestor_chain` (`solve.rs:145-204`) | **survives, rewritten** | Becomes `join(&[Type]) -> Type`, the extraction-time lattice op (§1.3). Rewritten from pairwise fold to set-at-a-time — the change that makes multi-parent generalisation free. Its comment at `:178-179` ("never returns `Union` — a union immediately collapses to `Value` in the unifier") documents that it is currently deformed by the union-collapse arm (M12's sibling, `collect.rs:358-361`); that deformation goes away. |
| M2 | `ParamEvidence` lower-bound accumulation (`:475-566`, call sites `:953, :1017, :1042, :1109`) | **absorbed** | *Is* `lower[v]`. Direct port into the variable's own state; the `BTreeMap<TypeVarId, ParamEvidence>` side table disappears. |
| M3 | `lower_bound_vars` deferred var→var edges (`:484, :552-556, :1317-1322`) | **absorbed** | *Is* `Sub(Var(a), Var(b))`. Exists today only because `unify` makes the edge symmetric and leaks the callee's type back into the caller; a directional relation has no such problem. |
| M4 | completeness / `incomplete` gate (`:479, :526, :535, :563, :1149-1177`) | **absorbed** | Becomes `Sub(Value, param)` (§1.5). Not a flag consulted by other mechanisms — a bound like any other. |
| M5 | address-taken / opaque-indirect analysis (`:598-670`) | **survives unchanged** | Call-graph construction, not typing — it is the *producer* of M4's top bounds, and no guard is involved. But it currently *lives inside* `constraint_solve_hm.rs`, the file Phase 6 deletes, so "outside the solver" is a statement about its role, not its location. **Where it moves to, and whether it re-runs on both solver invocations (§1.10) or is computed once and shared, is unstated in this document and must be settled in Phase 4.** |
| M6 | post-fixpoint join drain, Step 4.4 (`:1287-1354`) | **deleted** | Solving is incremental; there is no phase in which a variable holds one candidate and needs draining. Takes `MAX_JOIN_PASSES` and its release `assert!` with it. |
| M7 | join-precedence gate `join_param_vars` (`:1222-1226`, checked `:274-281, :1389-1391`) | **deleted** | Exists only to arbitrate between two mechanisms racing to bind one variable. Bounds compose; there is nothing to arbitrate. **This is the audit item 3 defect: the gate encodes "the join will handle this", not "we have sound evidence", so `incomplete` params — excluded from `join_param_vars` by construction — pass a guard designed to stop them.** A textbook guard-that-drifted-from-its-invariant; the fix is the deletion. |
| M8 | HasField single-owner narrowing (`:288-309`) | **deleted** — small, measured capability loss | Backward inference: infers a receiver from its fields. The demand survives as an upper bound `Sub(recv, Record{f: α})` which is *checked*; it no longer *decides*. **Loses:** receivers whose only evidence is a uniquely-owned field name. **Measured (§9.3): ≤241 receivers on Dead Estate, from 12,853 scan evaluations — a 1.9% success rate.** The loss is real but bounded and small against a 4,935-diagnostic RC0006 baseline. |
| M9 | multi-field intersection narrowing, Step 4.5 (`:1365-1440`) | **deleted** — measured zero capability loss | Same backward step as M8, at higher precision. **Measured (§9.3): 1,202 variables considered, zero binds, in both invocations, at ~1 s cost.** On this corpus M9 is pure overhead. Deleting it is not a trade. |
| M10 | param lower-bound fallback, Step 4.6 (`:1458-1477`, `:1329`) | **absorbed** | `Sub(declared, param)` seeded at collection. Combined with §1.2's `Param` struct, the "remember to consult the side vector" decision point disappears: it is a field of the parameter. |
| M11 | body-usage suppression `usage_suppressed` (`:374-450`, call sites `:938-952, :1012-1016, :1036-1041, :1103-1108`) | **deleted** | Inspects the callee body to decide whether to *record a caller's argument type at all*. The callee body's own `HasIndex`/`HasField` constraints are already upper bounds on the parameter; a lower bound that conflicts with them is a real type error to be diagnosed, not evidence to be discarded. The most clearly ad-hoc of the twelve. |
| M12 | poisoning: `force_rebind(Value)` on mismatch (`collect.rs:433-438`), occurs-check `Value` bind (`:313-316`) | **deleted** | The arena's substitute for a conflict lattice. Replaced by: conflict → diagnostic, extraction → top, provenance recorded. Removes two of the three silent routes to top (§2). **Measured (§9.3): the mismatch arm fires 12,970 times and poisons at least one variable every single time — the largest silent-top source in the engine by an order of magnitude, and today none of it is reported.** The occurs-check arm fires 0 times on Dead Estate. |

Beyond the twelve, three artifacts are deleted by the §1.2 representation change rather than
by any solver feature: `ValidateNoEscapedTypeVars` (353 lines), Step 6.5 `resolve_field_ty`
(`:1616-1670`), and the backend laundering arm `types.rs:156`.

And one deletion that is pure hygiene, unrelated to the new engine: the `ConstraintCollect`
`Transform` (`collect.rs:1140-1197`) is dead — not re-exported from `transforms/mod.rs`, not
in the pass registry, its `RefCell` written at `:1187` and never read outside its own tests —
and its collection path has *diverged* from the live one (it skips runtime-registry functions
and passes an empty globals map with a per-function fresh arena, `:1174-1184`). Two
co-evolving collection paths, one of them dead and already wrong. Delete in Phase 1,
independently of everything else.

---

## 4. Co-requisites: call-graph incompleteness

The engine's honesty depends on the call graph, and the call graph is incomplete in ways this
engine does not fix. The interaction is precisely: **every hole in the call graph is a
`Sub(Value, param)` — an honest top rather than a wrong answer, but still a top.** The engine
converts a soundness problem into a precision problem. That is the right trade and it is not
a solution.

Scope on Dead Estate, from `TODO.md`:

- **Item 7, constructor erasure.** The TS backend rewrites `@@NewGMLObject@@` to
  `new GMLObject()` unconditionally, discarding the constructor reference; the frontend
  registers it with empty params so the constructor `FuncId` is never modelled in IR at all.
  57 constructor functions affected (7 named + 50 `___struct___`). Every one of their
  parameters is open under the new engine.
- **Item 8, indirect-call evidence loss.** `CallV` lowers to `call_indirect` with an opaque
  callee; the connection to a concrete `FuncId`/signature is not carried through the IR. 258
  GMS2.3 anonymous closures + 5 `method()`-stored functions, plus 23 `live_*` functions under
  genuine runtime string dispatch (a different case — genuinely open, correctly top forever).
- **The population this explains.** 393 of 645 `_init.ts` script functions (60.9%) have zero
  direct call sites; only ~50 are genuinely dead, so ~343 (~87%) are called *only* through
  the channels items 7 and 8 erase (`TODO.md:4318, 1860`). `TODO.md:4402-4404` names the same
  levers as the requirement for the `Call` (35,541) and `CallIndirect` (4,478) RC0006 cells.
- **Where it shows up is not where it is caused.** 89.1% of today's RC0006 diagnostics are
  body-local `value_types` escapes, and 3,094 of 4,935 are in object event handlers, which
  take no parameters at all (§9.4). That is not evidence against items 7/8 — an unmodelled
  callee makes the call's *result* unresolved in the caller's body, so a signature-level
  cause surfaces as a body-local symptom one frame up. Anyone reading the RC0006 histogram
  as "this is a body-typing problem, not a call-graph problem" is reading the symptom.

**Prerequisite vs co-requisite, stated:**

- **Prerequisite (must land before the new engine's numbers mean anything):**
  `parse_type_notation` named-type resolution (§2) — otherwise manufactured tops swamp real
  ones. Cheap.
- **Prerequisite, by owner resolution (§7 F1): items 7 and 8 land first, as Phase 2.** They
  are not bundled *into* the engine migration — they are a distinct phase, measured against
  the old solver, completing before the engine is built. Two earlier drafts got this wrong in
  opposite directions: the first called them a co-requisite to be done afterwards ("land the
  engine at parity, then land 7/8 and measure the precision gain separately"), which the
  owner's tiebreaker overrode; the correction is not that the engine is incorrect without
  them, but that shipping an engine whose degraded output cannot be attributed contaminates
  every session that touches it during the window.

  **The record independently argues for this ordering.** The strongest recorded
  caution about a bounds-native solver is a sequencing one:

  > "even a biunification solver with native lower/upper bounds would still produce unsound
  > narrowing until the call-graph completeness gap is closed. This is the strongest argument
  > in the record for **sequencing** — call-graph completeness before or alongside any solver
  > rewrite — rather than an argument against biunification itself."

  **That caution is largely correct and an earlier draft of this document was wrong to
  dismiss it.** The dismissal argued that an un-enumerable caller contributes `Sub(Value,
  param)`, so unsound narrowing is unavailable. §1.5 now explains why that fails: erased
  references are invisible to the analysis that would contribute the bound, so incompleteness
  produces *silence*, not top. The dismissal also proposed a falsification test — "if the new
  engine narrows any parameter whose caller set is incomplete, the claim is wrong" — which is
  vacuous, because incompleteness the pipeline can detect is exactly the case that already
  emits `Value`. The undetectable cases cannot be found by a check for detected cases.

  The revised position, which concedes most of the objection:

  - With the **open-by-default** polarity of §1.5, the engine is sound in the presence of
    erasure — it fails toward top rather than toward a narrow answer. Soundness does not wait
    on items 7/8.
  - But **precision does**, and severely. Open-by-default means a parameter narrows only when
    a frontend certifies its caller set, and no frontend does that today. Items 7 and 8 are
    what let the GameMaker frontend issue certificates for the ~343 script functions
    (~87% of the un-called ones) reached only through erased channels.
  - So items 7/8 are **not** load-bearing for correctness, and **are** load-bearing for the
    engine landing at a precision anyone can interpret. Under the resolved ordering (§7 F1)
    this is no longer a state the project passes through: 7/8 complete in Phase 2, and the
    engine is built against a call graph that can certify.

  **What the engine is worth independently of call-graph completeness** — still worth stating,
  because it is the part of the case that does not depend on Phase 2 succeeding, and because
  the trade is one the project has already decided in the abstract ("this project treats
  honest narrowing-less as strictly better than unsound narrowing-more; do NOT gate on the
  total improving", §9.5): 12,970 silent variable poisonings
  become reported conflicts; unions survive instead of collapsing on contact; phi merges join
  instead of poisoning; the release `assert!` and the out-of-arena panic class stop existing;
  extraction becomes order-insensitive; twelve mechanisms and ~1,900 lines collapse to one
  relation and one extraction rule. Those are the case for the migration. Precision is the
  case for items 7/8, and conflating the two is how this document would oversell itself.

  The exit criterion for Phase 4 is correspondingly restated as something actually checkable:
  **no parameter may extract to a concrete type unless a frontend certificate closed its
  caller set.** That is a property of the code path, verifiable by construction and by test,
  rather than a property of a population the pipeline cannot enumerate.
- **Not addressed, and honestly so:** `TODO.md:4534-4537` — nothing in core enforces that
  narrative-engine frontends (Twine by-name passages, Ren'Py labels, HyperCard message sends)
  emit their dispatch as opaque indirect calls. If a frontend emits such dispatch as a direct
  call it will silently claim a closed caller set that is not closed, and the engine will
  produce a confidently wrong narrow type. This is the one place where the design's soundness
  rests on frontend discipline rather than on construction, and it should be recorded as such
  in `TODO.md`. Making it structural would mean the IR distinguishing "call I have enumerated"
  from "call I believe is total", which §7 D3 settles: the certificate is structural, and §1.5 already requires it.

---

## 5. Migration

**Recommendation: parallel solver behind a flag, big-bang cutover at the end.** Not a
progressive replacement of one mechanism at a time.

Reasoning: the mechanisms in §3 are mutually load-bearing — M7 exists to arbitrate M1 against
M8/M9; M4 gates M6; M3 exists because `unify` is symmetric. Removing any one of them
individually breaks the others' preconditions and produces a corpus delta that measures the
breakage, not the design. Twelve interacting mechanisms with, in the audit's words, "no
statable single invariant" cannot be unwound in place. The parallel path lets the new engine
be measured whole against the old engine whole, on the same IR, with everything downstream
identical.

The comparator is `scripts/check-corpora.sh` with `scripts/corpus-baselines.txt`, per-code
per-corpus. It is well suited to this job: it compares per code per corpus (any code that
rises anywhere is a regression, so cancelling movements cannot hide), it fails loud rather
than silently PASSing if the CLI's output format drifts, and it preserves the workdir on a
crash. Three notes on using it here:

1. **The two contamination worries from the audit are stale** (§0) — `TS2304` is 18, not
   3,899, and Flash CC runs. The baselines are usable as-is.
2. **Coverage is 5 corpora of ~35 runnable** (14 GameMaker + 20 Twine + 1 Flash have working
   manifests and sources). The five chosen span the two distinct error profiles — Dead
   Estate and Undertale are `TS2339`/`TS2345`-dominated (missing property, wrong argument),
   while DoL and Flash CC are `TS2571`-dominated (`Object is of type 'unknown'`: 80,929 and
   62,544 respectively). That second profile is the one most exposed to a change in what
   `Value` means, so it is the right cross-check, and widening coverage matters less than
   keeping both profiles.
3. **The recorded nondeterminism was in error *counts*, not merely in ordering** (§1.7:
   21,149 / 21,156 / 20,958). An earlier draft of this note reframed it as an ordering-only
   defect and concluded the count-based gate was therefore safe — which inverts the evidence.
   If that variance still reproduces, the gate is comparing counts that themselves vary by
   ~1%, which is the same order as several effects it must adjudicate. Phase 0 re-measures
   before anything else proceeds.
4. **The gate parses `check` stdout with awk**, and its loud-on-drift property rests on a
   sum-consistency assertion guarding that parse — which `TODO.md` item 12 (audit
   2026-07-03, `a437edb2`) correctly identifies as a stopgap guarding a parse that should
   not exist, with the fix being a `--json` output mode on `reincarnate-cli check`. This
   migration leans on the gate harder than anything before it, so that fix is worth taking
   in Phase 0 rather than carrying an awk parser through six phases of adjudication.

Expected direction of movement, so the gate is read correctly rather than as regression. The
§9.3 measurements make these predictions quantitative rather than directional — with one
caveat that governs the whole list: **every number below (12,970, 394, 241) was measured on
Dead Estate only**, while the gate spans five corpora including the two non-GameMaker
frontends. §9.6 records that these counts should not be assumed to transfer, so the
quantities are calibration for the GameMaker corpora and the *directions* only elsewhere:

- **RC0006: up, and the earlier "~5%" figure was wrong because it counted only one source.**
  Deleting M8 costs at most ~241 receivers (M9 binds zero), which *is* ~5%. But §1.6
  introduces a source with no analogue today — **an empty lower-bound set** — and §1.5's
  open-by-default polarity makes it common. Four distinct sources must be predicted, not one:
  (i) M8's deleted guesses, ≤241; (ii) parameters with no *certified* callers, which under
  open-by-default is most of them until items 7/8 land, and which §4 sizes at ~343 script
  functions on Dead Estate alone against a current total of just 361 `sig.params` escapes;
  (iii) values with no producer rule, e.g. every array element if `SetIndex` is missing (§1.1);
  (iv) `RC-CYCLE` and depth exhaustion. **Aggregate RC0006 is expected to rise substantially
  and is not bounded by any number in this document** until Phase 4's dark run measures it.
  Stating that in advance is the point — a large RC0006 rise is the designed consequence of
  refusing to guess, and it must not be renegotiated into a regression after the fact.
- **Up, by an unknown and potentially large amount:** diagnostics from the 12,970 `unify`
  mismatches that today poison a variable in silence. Under the new engine each is a real
  conflict at a real site. **This is the dominant behavioural change and the main risk to the
  gate reading as a regression.** Not all 12,970 will survive as conflicts — many are
  artifacts of `unify`'s symmetry and of the manufactured tops in §2, both of which the new
  engine removes — but the residue is unknown until Phase 3 runs dark. Phase 3's dark run
  exists primarily to size this number before cutover.
- **Down:** `TS2345` and `TS18046`, because unions survive and phi joins instead of poisoning.
- **Roughly flat:** anything attributable to the union arm — 394 collapses over 40 distinct
  union types is real but too small to move a 19,627 total.
- **Unpredictable:** anything downstream of a receiver M8 used to guess correctly.

A migration that *reduces* total error count while increasing RC0006 is a success under this
project's posture and the gate must be interpreted with that stated in advance, not
renegotiated after the numbers land.

### Phases

Each is independently committable and independently reverts.

**Call-graph completeness comes first** (§7 F1, resolved). The ordering below reflects that,
and it is a change from an earlier draft that put items 7/8 last.

| # | phase | lands |
|---|---|---|
| 0 | **Prerequisites.** **Re-run one corpus 5× to confirm or refute the ~1% run-to-run variance (§1.7) — do this first; if it reproduces, nothing downstream can be measured until it is fixed.** `parse_type_notation` named-type resolution (§2). Sort diagnostics before emission. `--json` output on `check`, replacing the gate's awk parse and its sum-consistency stopgap (`TODO.md` item 12). (The gate itself landed in `f67991f2`/`d7275d55`.) | Gate trustworthy, machine-readable, and demonstrably repeatable. No solver change. |
| 1 | **Hygiene, no behaviour change.** Delete the dead `ConstraintCollect` `Transform`. Downgrade `MAX_JOIN_PASSES`'s `assert!` to a diagnostic + fallback. (Measured max pass count is **1** of 3 — §9.3 — so this is a latent input-dependent risk, not an active one.) | Baseline unchanged. |
| 2 | **Call-graph completeness.** Items 7 and 8: constructor references and closure `FuncId`s carried in IR. Measured against the **old** solver. Ends with the var→var density measurement (see below). | The call graph is real, so §1.5's frontend certificates become issuable and the new engine can land at full precision. Expect a regression here — see the warning below. |
| 3 | **Minimal representation fix only** (§7 D1, first half): `Type::InferVar(TypeVarId)` → payload-less `Type::Infer`. Kills the fake-id-0 aliasing by construction; leaves the arena's read path, `unify`, and the serialized shape intact. | Cheap, genuinely behaviour-neutral, genuinely revertible. Validator and Step 6.5 stay. |
| 4 | **New engine, dark.** `SType`, bound sets, `constrain`, set-at-a-time `join`, extraction, discharge. Behind `--solver=bounds`, default off. Old engine still the default and untouched. | Nothing changes for users. Corpus runs under both, diffed per value (§8). |
| 5 | **Union support.** Delete the `(Union, _) => Value` arm; canonical union ordering; `GetField` on a union resolves per member and joins (`TODO.md:3352-3357`). | Only meaningful under the new engine; measure it separately from the engine itself. |
| 6 | **Cutover.** Flip the default; delete `constraint_solve_hm.rs`'s M1–M12 and the old `unify`. | Old engine gone. |
| 7 | **Full two-universe representation** (§7 D1, second half), *after* cutover: `Type` loses `Infer` entirely; `value_types`, `sig.params`, `sig.return_ty`, `TypeDecl::Object.fields`, `module.globals` and entry-block params move to `Option<Type>`. | Only safe once the old engine — which is built around `InferVar` as a `Type` value — no longer exists. The reduced validator (§1.2) remains for nested positions. |

The flag exists for phases 4–5 only and is deleted in 6. It is not a permanent configuration
surface — a permanent flag would be two engines co-evolving, which is the thing this document
is against.

**Two things the reordering forces, both consequences of moving items 7/8 to Phase 2:**

**The var→var density measurement moves with them, to the end of Phase 2.** It cannot
usefully be taken in Phase 0 any more. Items 7/8 exist precisely to turn erased references
into resolved call edges, and every newly-resolved call contributes `Sub(arg_i, param_i)`
edges — which *are* var→var edges. A density measured before Phase 2 would systematically
understate the density the new engine actually faces, on the one number that decides whether
the engine is viable (§1.9: sparse `n^1.2`, dense `n^2.6`). It still precedes the engine
build, so it still gates viability; it just has to be taken against the completed call graph.
Taking it in Phase 0 as well is cheap and gives the delta, which is itself informative about
how much items 7/8 densified the graph.

**Phase 2 should be expected to regress the corpus, and that must be attributed before it is
measured, not after.** Items 7/8 hand the *old* equality solver more interprocedural edges,
and the record is unambiguous about what that does: "every attempt to link more values through
`Equal` constraints causes transitive poisoning" (§9.5), with F4/F5 measuring Bounty 0→3,965
and 10SecNinjaX 3→3,370 from exactly this. A regression in Phase 2 is therefore the *expected*
signature of the old solver mishandling new edges, not evidence that items 7/8 are wrong — and
it is the strongest possible motivation for the engine that follows. Two consequences: the
per-code buckets must be inspected for the poisoning signature (`TS2571`/`TS18046` rising as
`Value` propagates) rather than the aggregate being read as a verdict; and Phase 2 must not be
gated on the corpus total improving, which is standing posture anyway ("TS error counts are not
a goal"; do not gate on the total improving).

---

## 6. Effort

Honest, and dominated by phase 2, which is mechanical but wide. Ranges reflect that the
prototype (§9.3.1) validated the algorithm but not the integration.

| phase | scope | estimate |
|---|---|---|
| 0 | prerequisites — `parse_type_notation` interning is the only non-trivial one | 1–2 days |
| 1 | hygiene | 1 day |
| 2 | **items 7/8: constructor references and closure `FuncId`s in IR** | **not estimated here** |
| 3 | minimal representation fix (`Type::Infer`) | 1–2 days |
| 4 | new engine proper: ~800–1200 lines, greenfield, prototype-validated | 5–8 days |
| — | test suite (§8): lattice property tests, scenario tests, differential harness | 2–3 days, overlapping phase 4 |
| 5 | union support | 2–3 days |
| 6 | cutover + deletion of ~1900 lines | 1–2 days |
| 7 | full two-universe representation across 3 frontends, 2 backends, core | 4–8 days |

**Phases 3–7 including the test suite: 15–26 working days, plus Phase 2, which this document
does not estimate.** That omission is now load-bearing in a way it was not when items 7/8 sat
at the end: Phase 2 is on the critical path, and the total for this work is unknown until it
is scoped. Items 7 and 8 are IR and frontend changes (carrying a constructor `FuncId` that is
currently not modelled at all; carrying the `CallV`→`call_indirect` callee connection through
lowering) and their cost should be estimated separately before anyone commits to a date for
the engine.

The dominant risk is no longer Phase 4 — the prototype de-risked that — nor Phase 7's breadth.
It is **Phase 2 being measured against a solver that is known to mishandle exactly the edges
Phase 2 adds** (§5), which makes its corpus signal hard to read even though the work itself is
correct.

This estimate does not cover the `Type::Intersection` work (§7 D6), which is blocked on Flash
preserving interfaces. It assumes the §1.7 determinism variance does not reproduce; if it does,
Phase 0 grows by however long that takes to fix, and nothing downstream can be measured until
it does.

---

## 7. Decisions, and the resolved fork

An earlier draft of this section listed nine forks. That count was itself a finding: it meant
decisions had been deferred that the laws, the evidence, or standing owner posture already
settle. Re-derived against a single discriminator —

> **A fork is legitimate only if the problem itself contains the branch AND the call is
> genuinely the owner's: a value, scope, or posture tradeoff that is not derivable from the
> laws, the precedents, or the evidence already in hand.**

— eight collapsed into decisions, recorded below with what settled them. What resists
collapsing because *evidence* is missing is not a fork either; it is a Phase 0 measurement,
and §5 carries it.

The one surviving fork was not among the original nine. It emerged from the §4 concession, and
it is a roadmap tradeoff with a real cost either way.

### Decisions

**D1 — representation during migration: weak variant first, full variant after cutover.**
*(Designer's call, owned here.)* `Type::InferVar(TypeVarId)` becomes payload-less
`Type::Infer` in Phase 3; the full `Option<Type>` two-universe change lands as Phase 7. This
is migration mechanics, not a value question: the old solver is built around `InferVar` as a
`Type` value, so removing the variant while it is still in charge means rewriting the engine
being replaced, and the serialized-format change makes Phase 2 un-revertible with three phases
stacked on it. The end state is identical either way; only the ordering differs, and the
ordering is what keeps each step revertible.

**D2 — M8's field-based narrowing is deleted outright, with no advisory diagnostic.**
*(Settled by standing posture.)* The earlier draft preferred keeping it as a diagnostic-only
suggestion ("exactly one type declares field `f`"). That is precisely the soft, filtered,
informational inference-gap diagnostic `CLAUDE.md` rejects — "soft, filtered inference-gap
diagnostics permit sloppiness; here inference completeness is enforced." RC0006 already
reports the unresolved variable loudly; a second advisory channel adds a decision point and
weakens the posture. Delete it. Cost is bounded at ≤241 receivers on Dead Estate (§9.3).

**D3 — closedness is certified in the IR by frontends; core may only refine it downward.**
*(Overtaken by the §1.5 revision.)* This was framed as a choice between documenting the
frontend discipline and making it structural. The F1 correction already took the structural
option: open-by-default with a frontend-issued certificate is now load-bearing for soundness,
not an optional hardening. What remains — the certificate's exact IR representation — is
design work for Phase 4, not a decision awaiting sign-off. The `TODO.md` entry recording the
unenforced assumption should be updated to say it is now enforced by construction.

**D4 — stay monomorphic; record the ceiling.** *(Answered by scope precedent.)*
Per-call-site instantiation and `Type::Template` both remain unbuilt. There is no
generalisation in the current engine, so monomorphism is not a regression, and expanding
scope beyond parity during a replacement is against standing practice. The ceiling is real —
under `Sub`, a widely-called helper's parameter joins to a union or top at the definition
site, and the most-used functions are the most exposed — so it goes into `TODO.md` as a named
precision ceiling rather than being rediscovered later.

**D5 — a discharge violation emits the extracted type plus the diagnostic. It does NOT
degrade to top.** *(Determined by Law 4, and independently by the emit-quality rule.)* This is
the most consequential collapse, and the earlier draft was wrong to leave it open. Two
independent derivations force the same answer:

- **Law 4.** Under the degrade-to-top option, the emitted type is a function of downstream
  demands: the same value, with the same producers, emits differently depending on its
  consumers. §1.6 already identified that this makes the Law 4 argument conditional. A design
  cannot hold Law 4 as an invariant and leave the thing that violates it to a preference.
- **Emit quality.** `CLAUDE.md`: "emitting `Value`/`unknown` where the source value has a
  determinate type that better inference would recover is a defect." In the motivating
  scenario the join yields `Entity` — a determinate, honest type — and degrading it to
  `unknown` manufactures exactly that defect at the moment a diagnostic is already being
  raised.

The LOUD-over-soft precedent does not discriminate here, because both options emit the
diagnostic; loudness lives in the diagnostic, not in the degradation. **Consequence: §1.6's
Law 4 argument is now unconditional, and the extraction function no longer alters `t` on a
violation.**

**D6 — `Type::Intersection` is required, and blocked on Flash preserving interfaces.**
*(Determined by Law 2.)* Law 2 requires every IR decision to hold for all planned engines;
AS3 is planned and has multiple interface inheritance; a set of minimal common ancestors is a
conjunction (§1.3). So the capability is not optional and "defer it as dead weight" was the
wrong framing. The sequencing is not a real call either: it cannot be built usefully until a
frontend preserves interfaces, and the Flash frontend currently discards them — which
`TODO.md` already records as "Law 2 satisfied by dropping source information, not by modelling
it". Correct entry: intersection support is a required capability, blocked on Flash interface
preservation, tracked with that dependency stated.

**D7 — arrays are invariant.** *(Determined by Laws 3 and 4.)* A mutable array is invariant;
covariant mutable arrays are a known unsoundness. Law 4 prohibits type escape of any kind and
Law 3 requires behavioural equivalence. That TypeScript is covariant here is target-language
knowledge and cannot enter core (Law 2). No owner input is needed; if it produces false
conflicts at volume, that is evidence to re-examine the *rule*, not a preference to re-poll.

**D8 — structural recursion gets a depth budget; function-level recursion needs a
recursive-binding rule.** *(The fork rested on incomplete analysis.)* Splitting the two cases
dissolves it. Structural recursion (`v := Array(v)`) is genuinely rare — the occurs-check arm
it replaces fires 0 times on Dead Estate (§9.3) and the prototype confirms the budget
terminates with an honest diagnostic — so a depth budget is proportionate and adding μ-types
is not warranted. Function-level recursion is common and topping out is *not* acceptable
(§1.6), so it requires a Simple-sub recursive-binding rule. That is specified work for
Phase 4, not a choice.

**D9 — `param_lower_bounds` is seeded by the frontend as an ordinary caller-side bound; the
draft is revised.** *(Self-answering.)* The earlier fork's own statement was that promoting it
to a hard floor "is a regression as drafted" — which is a defect report, not a branch. The
resolution is to fix the draft: the GameMaker frontend seeds `GMLObject` on ownerless scripts
as a normal lower bound, so there is no special mechanism, no interaction with §1.6's root-LCA
rule, and M10 disappears entirely rather than being absorbed. If the frontend cannot express
that, the fallback is to keep today's semantics (consulted only when the lower-bound set is
otherwise empty) — also not an owner question. The mechanism has exactly one producer, so
either path is cheap.

### The one fork, and its resolution

**F1 — whether to land the engine before items 7/8, accepting a visibly degraded corpus in the
interim, or to sequence call-graph completeness first.**

*Provenance — why the problem contains this branch, and why the call was the owner's:* the §4
concession established that open-by-default keeps the engine **sound** without items 7/8 but
costs substantial **precision** until frontends can certify caller sets. Both orderings are
technically honest and neither is derivable. Engine-first keeps the gate interpretable — one
variable changes at a time — but parks the corpus in a degraded state for however long items
7/8 take. Completeness-first removes that window but adjudicates a solver rewrite against a
call graph that changed underneath it. Standing posture settles that the degraded state is
*acceptable* ("honest narrowing-less is strictly better than unsound narrowing-more"; "TS
error counts are not a goal") but not whether it is *preferred*, because that turns on
appetite for its duration — a roadmap question, not a technical one.

**Resolved by the owner: call-graph-first.** The tiebreaker, stated as the owner's and not
derived from anything in this document:

> **Minimize the time the codebase spends poisoning itself.** Engine-first creates an interim
> window in which the new solver runs on a known-incomplete call graph — sound, but every
> session touching it during that window reasons from degraded-but-truthful numbers without
> knowing which parts are call-graph artifacts and which are solver behaviour. That is
> contaminated context waiting to happen. Call-graph-first has no such window: items 7/8 are
> measured against the old solver, which is already understood and already correctly
> mistrusted, and the new engine lands once at real precision with nothing to caveat.

This document's own recommendation had been engine-first, on gate interpretability, and was
flagged as weak. The tiebreaker is about a cost the design analysis did not price at all —
contamination of *future sessions'* reasoning, as distinct from contamination of the
measurement — and it dominates. §5's phase order is rewritten accordingly.

One thing the resolution makes more coherent than the alternative, noted without claiming it
as a derivation: §7 D3 makes closedness a frontend-issued certificate, and items 7/8 are what
make certificates issuable at all. Under engine-first the certificate mechanism would have
shipped with almost nothing able to use it. Under call-graph-first it ships into a call graph
that can exercise it.

---

## 8. Testing

The design is not implementable from this document alone without saying how it will be known
to be correct, and the project's own history says why: the record's most-repeated lesson is
"**never delete working code before its replacement is proven equivalent**" (the Phase-1-7
rewrite post-mortem), and the four failed LCA attempts (§9.5) were each reverted on corpus
evidence that arrived *after* the change landed.

Three layers, in the order they catch things:

**Unit — the lattice.** `join`, `meet`, `<:`, and ancestor-set computation are pure functions
over a synthetic hierarchy and must be property-tested, not example-tested. The properties
worth asserting are the ones the prototype used to find real defects: join is commutative and
associative; the accumulator is always an antichain; `join(S)` is order-insensitive under
permutation of `S` (the prototype's 500-shuffle test, promoted into the suite); `a <: join(a,b)`;
`meet(a,b) <: a`. The pairwise-fold error in §1.3 would have been caught by the associativity
property in minutes rather than by a proof after the fact.

**Integration — the solver.** Each scenario in §9.3.1 becomes a test with a fixed expected
extraction *and* a fixed expected diagnostic multiset (not sequence — §1.7). Specifically
including the ones that found holes: discharge must be silent on an open variable; extraction
must terminate on `v := Array(v)`; a declared lower bound with zero call sites must extract to
the declared type; a union must survive discharge against a wider union.

**Differential — old versus new.** This is the one that actually adjudicates the migration,
and it is why Phase 4 runs dark rather than cutting over. For every value in every function on
all five gated corpora, record `(old_type, new_type)` and bucket the disagreements:
old-concrete → new-top (precision loss — must be explained by an openness bound, and each
explanation is checkable); old-top → new-concrete (precision gain); old-concrete →
new-different-concrete (**the dangerous bucket — every one of these is either a fixed bug or a
new one, and none may be waved through**). The four LCA attempts failed because aggregate
counts moved favourably while a specific bucket (`this` → `Enemy`, 0→271) moved unsoundly;
bucketing per target type is the direct countermeasure and §5 already requires it of the gate.

**Behavioural — does the emitted code still run.** The gate cannot see Law 3 violations: code
that type-checks cleanly and computes the wrong thing scores as an improvement. Every one of
the four LCA reverts (§9.5) was caught by diagnostic counts, and attempt #4's actual soundness
violation was caught only because someone bucketed by target type manually. At minimum, a
smoke corpus of games that can be launched and driven through a scripted input sequence, with
output compared against the pre-migration build. This does not exist today and building it is
out of scope for this migration — but its absence is why the differential harness above is
load-bearing rather than nice-to-have, and it should be recorded in `TODO.md` as the gap that
makes every corpus number a proxy.

**Exit criterion for Phase 4**, stated so it cannot be renegotiated later: **no parameter may
extract to a concrete type unless a frontend certificate closed its caller set** (§1.5). An
earlier draft phrased this as "no variable whose caller set is incomplete may narrow", which
is vacuous — incompleteness the pipeline can detect is exactly the case that already emits
top, and the undetectable cases cannot be found by a check for detected ones. The restated
criterion is a property of the code path rather than of a population, so it is checkable by
test and by inspection.

---

## 9. Evidence appendix

*(Populated from the prototype run, corpus measurement, instrumentation probe, and transcript
mining. Each claim in the body that rests on a measurement cites here.)*

### 9.1 What was read

- `crates/reincarnate-core/src/ir/ty.rs` (187 lines) — read directly.
- `crates/reincarnate-core/src/transforms/constraint_solve_hm.rs` (1,918 lines) and
  `constraint_collect.rs` (1,301 lines) — read in full by a delegated agent producing the
  mechanism inventory in §3; all line references verified against working-tree HEAD
  `e004435e`.
- `TODO.md` (4,551 lines) — the adversarial-audit section (4,420–4,551), items 7–11
  (4,329–4,418), the `Type::Value` J0–J4 teardown (103–168), the subtyping post-mortems
  (1,694–1,801), and the HasField history (596–608, 691–698).
- `crates/backends/reincarnate-backend-typescript/src/types.rs:140-159` — read directly to
  confirm the `InferVar => "unknown"` laundering arm.

### 9.2 Constraint-environment facts, measured by grep at HEAD

- `fresh_var()` **call sites** (invocations only), by crate: Twine 174, GameMaker 94, Flash
  49, core 5 — **322 total**. This is the denominator for §7 D1's Phase 7 cost. A bare
  `grep -c "fresh_var()"` returns **329** (Twine 175, GameMaker 96, Flash 49, core 9); the
  difference is 6 comment mentions and the `Type::fresh_var()` declaration at `ir/ty.rs:73`.
  The three `&mut self` wrappers (`ir/builder.rs:894`, `:1067`, `ir/module.rs:1358`) do not
  match that pattern at all, so they are not in either figure — their *bodies*
  (`builder.rs:895`, `:1068`, `module.rs:1359`) are counted as call sites.
- `param_lower_bounds` occurrences: 2,285 in
  `frontends/reincarnate-frontend-gamemaker/src/builtins_generated.rs` (generated), plus 30
  hand-written sites across core, collector, solver and both backends.
- `TypeConstraint::Subtype` is constructed **nowhere** in the repo; its single occurrence
  outside the declaration is the solver arm at `constraint_solve_hm.rs:242-245`, which
  comments "Phase 1: treat as equality" and calls `unify`. Confirms `TODO.md:1720`.
- `saw_value`, the name used in `CLAUDE.md` for the evidence-completeness gate, **does not
  exist in the code**. The mechanism is `ParamEvidence.incomplete`
  (`constraint_solve_hm.rs:479`). `TODO.md` calls it `saw_unknown` in places. Three names for
  one thing; the new engine should carry one, and §1.5 calls it openness.

### 9.3 Instrumentation probe

Temporary counters added to `constraint_solve_hm.rs` and `constraint_collect.rs`, one run of
`emit --no-emit` on Dead Estate, then reverted (tree confirmed clean at `d7275d55`). Debug
build; wall clock 49.29 s versus the 49.12 s uninstrumented baseline, so perturbation is not
material. The solver pass runs twice and counters were cumulative, so per-invocation figures
below are differenced.

| quantity | inv 1 | inv 2 | total |
|---|---|---|---|
| M8 candidate scans reached | 11,234 | 1,619 | 12,853 |
| **M8 binds** | 240 | 1 | **241** |
| M8 declined / re-deferred | 10,994 | 1,618 | 12,612 |
| M8 short-circuited by the `join_param_vars` gate | 3,040 | 0 | 3,040 |
| M9 variables considered | 831 | 371 | 1,202 |
| **M9 binds** | 0 | 0 | **0** |
| `unify` mismatch → `force_rebind(Value)` | 6,211 | 6,759 | **12,970** |
| …of which poisoned ≥1 type variable | 6,211 | 6,759 | 12,970 (all) |
| occurs-check → silent `Value` bind | 0 | 0 | **0** |
| `(Union, _) => Value` collapses | 313 | 81 | **394** |
| …distinct union types destroyed | — | — | **40** |
| …cases where both sides were unions | — | — | 0 |
| `Equal(arg_var, InferVar(0))` from `Op::Call` | 15,403 | 3,103 | **18,506** |
| …same path from `Op::MethodCall` | 0 | 0 | 0 |
| max join-pass count reached (assert fires at 3) | 1 | 1 | **1** |
| solver `apply` total (instrumented run) | 23.24 s | 15.67 s | 38.91 s |
| M8 candidate scan | 8.12 s | 1.16 s | 9.28 s |
| M9 candidate scan | 0.67 s | 0.29 s | 0.96 s |
| **M8+M9 scans as share of solver** | 38% | 9% | **26%** |

What this settles, and what it changes in this document:

- **`TODO.md`'s 18,506 figure for the defective `Equal(_, InferVar(0))` path is confirmed
  exactly**, and refined: all of it comes from `Op::Call`; the `Op::MethodCall` twin
  (`collect.rs:944-961`) never fires on this corpus.
- **M9 is not a trade-off, it is dead weight** — 1,202 variables considered, zero binds, ~1 s.
  This reduced §7 D2 to M8 alone.
- **M8's rescue is small and now bounded**: ≤241 distinct receivers (the counter is an
  evaluation count, so 241 is an upper bound), at a 1.9% success rate on the scan path. That
  is ~5% of the RC0006 baseline, which makes the deletion far less risky than the earlier
  draft of §3 assumed.
- **The dominant silent degradation is the mismatch arm, not the union arm** — 12,970 versus
  394, and every one of the 12,970 poisons a variable with no diagnostic emitted. This is the
  single largest behavioural change the new engine makes, and §5's expectations were rewritten
  around it.
- **The `MAX_JOIN_PASSES` assert is nowhere near firing** (max 1 of 3). An earlier draft
  called it an urgent release-panic risk; it is a latent one. Corrected in Phase 1.
- **An earlier draft of §1.9 implied the M8/M9 scans were where the solver's 39 s goes.** They
  are 26% of it. 74% (~28.7 s) remains unattributed and this document no longer claims it.

Caveats, stated because they bound the conclusions: counters are evaluation events, not
distinct variables, so M8's 241 bounds the distinct-receiver count from above rather than
equalling it; "40 distinct unions" is distinct by type value, not by call site; timings are
from an unoptimized build, so the *ratios* are more trustworthy than the absolute seconds,
and the allocation-heavy scan loops may be disproportionately penalized by debug codegen.

### 9.3.1 Prototype

A standalone Python implementation of the design in §1.3–§1.7 (bound sets, `constrain` with
memo, set-at-a-time join with pluggable nominal hierarchy, lower-bounds-only extraction,
upper-bound discharge), built specifically to attack the design rather than confirm it. Code
in the session scratchpad; no repo files touched.

**Confirmed as specified:** the LCA join over three call sites (`Entity`, correctly);
declared lower bounds with zero call sites (scenario 3 — and the declared bound correctly
dominates a narrower single call site with no special-casing); union survival, including
union flattening and `{Array<Int>, Array<String>} → Array<Int | String>` pushing the union
*inside* the constructor rather than collapsing; contravariance in both the sound and unsound
directions; recursion terminating with an honest diagnostic; and the DAG-hierarchy swap
working with **zero changes outside the hierarchy module**, confirming the pluggable-join
interface.

**Determinism, stated precisely.** 18 constraints, 8 variables, 500 randomised insertion
orders: **extracted types identical in all 500 runs, 0 mismatches.** Diagnostics were
deterministic as a *multiset* (always exactly 4, one distinct set) but had **2 distinct
emission orders**, so comparing the raw sequence mismatched on 124 of 500 runs. This is
direct support for §1.7's split: extraction is order-insensitive by construction, and
diagnostics must be sorted rather than assumed ordered.

**Refuted, with proof — the pairwise-fold claim.** See §1.3. The design's stated reason for
requiring set-at-a-time join was wrong; the corrected invariant is that the accumulator must
carry a full antichain. 34,956,984 folds over 20,000 random DAGs, 0 disagreements. The
prototype also constructed the cases where a *collapsing* accumulator genuinely is
order-sensitive, which is the real hazard.

**Spec holes found — eight, all now closed in §1.3–§1.7 except where noted:** the missing meet
operation; the union-vs-intersection encoding of a multi-element ancestor set (the most
concrete correctness hole — §7 D6); discharge on open variables producing unconditional
violation noise; extraction lacking its own occurs check; var-valued lower bounds at
extraction; `open` propagation across var→var edges being order-dependent *when modelled as a
contagious flag* (the prototype implemented it that way and hit the hazard — §1.5's
bound-based formulation `Sub(Value, v)` avoids it entirely, because a bound propagates through
the ordinary machinery regardless of the order in which openness is discovered; this is
independent support for the §1.6 correction); discharge of a record bound against composite
types; and array variance (§7 D7).

**Capability loss, measured and narrower than feared.** The reverse-index claim in §1.9 is
**confirmed for soundness and refuted for completeness**: the algorithm is well-defined and
terminating with no field-name→types index, but any variable whose only evidence is in upper
position becomes `UNRESOLVED`/RC0006. The concrete classes: a field read on a variable with no
producer where the field is uniquely owned (`v.lootTable`, `Chest` the sole owner) — the
direct M8 loss; a consumed-only variable (`v` passed to `f(Int)`, never assigned); and a
callback known only by its upper bound. Notably the *ambiguous* field case (`v.hp`, three
owners) is not a loss, because the reverse index could not resolve it either — so the loss is
specifically uniquely-owned fields, matching the ≤241 measured in §9.3.

**Scale.** Sparse acyclic var→var graph: 20,000 constraints / 2,000 vars in 7.9 s, ~`n^1.2`.
Dense random var→var graph: `~n^2.6`, 4,000 constraints in 35.8 s. **Var→var edges removed
entirely: 20,000 constraints in 0.096 s.** Transitive lower-bound closure is the whole cost.
Max single-variable lower-bound set reached 538–1,474. Diagnostics under eager cross-checking
were `O(|lower| × |upper|)` — 631,631 on the 20k run. All three findings are folded into §1.9.

Caveat on all scale numbers: this is single-core Python on synthetic graphs, so absolute times
mean nothing and only the *shapes* transfer. The one number that matters — var→var edge
density on real IR — the toy cannot supply.

### 9.4 Corpus measurement

All measured at working-tree HEAD, read-only, no source modified.

**Dead Estate per-code**, `check --manifest … --examples=0` — total **19,627** errors, 0
warnings, matching `scripts/corpus-baselines.txt` exactly. Top codes: `TS2339` 7,356 ·
`RC0006` 4,935 · `TS2345` 2,415 · `TS2571` 1,878 · `TS2769` 1,085 · `TS2322` 709 ·
`TS18046` 701 · `TS2551` 236 · **`TS2304` 18**. The single most common message is
"Object is of type 'unknown'" (1,878) and the second is "Argument of type 'unknown' is not
assignable to parameter of type 'number'" (1,398) — i.e. a large share of the TypeScript
errors are the *downstream shadow* of the same inference gap `RC0006` reports directly. This
is the strongest available argument that inference precision, not emit polish, is the lever
on the corpus totals.

**RC0006 population, all 4,935 enumerated** (`--filter-code RC0006 --examples=-1`; note the
`=` is required, clap rejects `--examples -1`). Three message shapes only:

| category | count | share |
|---|---|---|
| `value_types:` — a body-local value | 4,395 | 89.1% |
| `sig.params:` — a parameter | 361 | 7.3% |
| `sig.return_ty:` — a return type | 179 | 3.6% |

Granularity is one diagnostic per (function, category), not per escaped variable, because
the validator breaks after the first hit per function. 4,881 distinct functions are named —
**76% of the module's 6,384 functions carry at least one escaped variable.** No function has
both a `value_types` and a `sig.*` escape; the two modes are disjoint in this corpus.

By construct: **3,094 are object event handlers** (`create` 1,139, `step` 800, `draw` 292,
`roomstart` 238, …), all of them `value_types` — event handlers take no parameters and
return nothing, so they cannot produce signature escapes. The remaining 1,841 are bare-name
functions (GML scripts, room-creation scripts, anonymous closures), and *all* 540
signature-level diagnostics live there.

**This reframes §4 and is worth stating carefully, because the naive reading is wrong.** At
first glance the dominance of body-local escapes in parameterless event handlers suggests the
call-graph levers (items 7/8) are not the main lever after all. They reconcile: the pre-arc
per-*cell* breakdown (`TODO.md:154-168`) attributes 35,541 of 67,810 unresolved cells to
`Call` and 4,478 to `CallIndirect`, and a call whose callee signature is unmodelled produces
an unresolved *result value* in the caller's body — which is a `value_types` escape in
whichever function contains the call, typically an event handler. The two denominators
(per-function-per-category vs per-cell) measure the same phenomenon from opposite ends. Items
7/8 remain the main lever; the event-handler concentration is where their absence *shows up*,
not a separate cause.

Corroborating: `emit --no-emit --dump-inference-failures` reports 2,276 soft inference
failures, **100% in one category, RC1005 "Inherited Unknown"** — zero RC1001–RC1004. Every
recorded soft failure is propagation of an already-unknown value, not a site that
independently ran out of constraints. The unknown *sources* are few; the propagation is
everything. A bounds engine that resolves a source resolves its whole downstream cone.

**Scale**, from the post-pipeline IR dump: 6,384 functions in the game module (8,802
including the runtime library), 1,869 classes, ≥1,222 printed object types (1,203 distinct
names), 5,906 field declarations over **2,387 distinct field names**, 525 globals. Field
counts are heavily skewed — `Player` 137, `LevelController` 116, `GMLObject` (universal base)
46.

The brief's "745 field names × 817 types" figure **could not be reproduced and is not used in
this document.** Measured values are ~3× and ~1.5× larger. One caveat prevents calling it a
flat contradiction: `Module`'s `Display` impl (`ir/printer.rs:509-529`) skips unnamed and
zero-field `TypeDecl::Object` entries, so the true type count is *≥* 1,222 — further from 817,
not closer. The correct read is that M8/M9's per-pass scan is over ≥1,222 types, not 817,
making the §1.9 cost argument stronger than the brief assumed.

**Wall clock** (cold, `/usr/bin/env time -v`, single-threaded, peak RSS 287 MB): total
**49.12 s**, of which reported pass timings sum to 46.23 s, of which **`constraint-solve-hm`
is 39.01 s across two invocations (23,205 ms + 15,804 ms) — 84% of pass time, 79% of wall
clock.** This is the *uninstrumented* run's pass timings; §9.3's 38.91 s is a different run's
`apply` timings, and the two should be cited as such rather than used interchangeably — the
0.10 s gap is not a correction of either. Every other pass: const-fold 1,417 + 1,430 ms, gml-bool-arith-coerce 1,279 ms,
inline 1,105 ms, mem2reg 688 ms, everything else under 400 ms.
`validate-no-escaped-type-vars` costs 3 ms, which is the honest price of the guard §1.2
proposes deleting — the argument for deleting it is decision-point count, not performance.

**Cross-corpus baselines** (`scripts/corpus-baselines.txt`, 5 corpora):

| corpus | RC0006 | total | RC0006 share | dominant code |
|---|---|---|---|---|
| deadestate (GM) | 4,935 | 19,627 | 25% | TS2339 |
| bounty (GM) | 779 | 3,311 | 24% | TS2339 |
| undertale (GM) | 9,667 | 94,218 | 10% | TS2339 |
| dol (Twine) | 12,961 | 139,920 | 9% | TS2571 (80,929) |
| flashcc (Flash) | 8,934 | 79,986 | 11% | TS2571 (62,544) |

37,276 RC0006 across 337,062 diagnostics. The profile split matters for §5: the two
`TS2571`-dominated corpora are the ones most sensitive to a change in what `Value` means, and
they are also the two non-GameMaker frontends, so they are the real test of Law 2 neutrality.

~35 corpora are runnable in total (14 GameMaker, 20 Twine, 1 Flash with working manifests and
installed sources); the gate uses 5.

### 9.5 Transcript archaeology

380 sessions (~163 MB) mined via `normalize sessions messages --days 400`. Two methodology
notes that matter for anyone repeating this: `--days 120` captures only 8 of 410 reincarnate
sessions because most session mtimes are collapsed at ~2026-04-10, so the entire Feb–Apr
history is outside it; and block headers carry *session start* dates, which for long-running
sessions disagree with content dates. Six of nine mining batches returned; the missing three
overlap heavily with returned ones, and the session-27 material was verified directly against
`TODO.md:1690-1801` rather than resting on a single miner.

**Provenance correction on `TypeConstraint::Subtype`.** The brief describes it as "designed
session 27, never rejected, deferred by partial substitutes". Two refinements: the *variant*
is much older — dead scaffolding from the original constraint-solver design (~2026-02), wired
as `Subtype → unify` from day one, and Phase 7 (`485325d5`) explicitly designed it *out*
("`C_SUB` … deferred. If subtype constraints are needed, add then"). Session 27 produced the
design for *using* it, not the variant. And it *was* once explicitly rejected —
"**Reject** as redundant complexity", 2026-06-05 — a rejection overtaken about five hours
later the same day when the Equal-link leak forced the directional-constraint question back
open. The four open questions from the session-27 design were never answered; §1.4 and §1.6
answer all four.

**Union-vs-LCA provenance.** The "union not LCA" note was the *user's own correction*, not a
model proposal: "supertype is okay IF the supertype passes all constraints. but that has to
include all e.g. field types". The owner has since overruled it in favour of LCA, on the
record, and this document honours that. Recorded here without relitigating: the original
concern — that one outlier caller collapses the LCA to the root — is measured, not
hypothetical. `knockBack` has 87 callers and lands in the "no usable LCA" bucket *only*
because one caller (`BossIntroEffect`, parented straight to `GMLObject`) sits outside the
`WorldObject` subtree the other 86 share. Strict-LCA coverage on a 21-script sample was 29%
clean / 14% partial / 57% none. The mitigation already in the design is that bounds are kept
as sets, so the extraction function is swappable (§1.3) — the owner's call is cheap to hold
and cheap to revisit.

**LCA narrowing was implemented and reverted four times.** Each revert found a strictly
deeper problem than the last. This is the most important history in the record:

| attempt | gating | outcome | post-mortem |
|---|---|---|---|
| #1 | `saw_value` | +127 total, TS2345 +145 | "`saw_value == false` certifies only 'no call site passed a dynamic `Value`', not 'every caller appears in `call_site`'" |
| #2 | real completeness gate (`b369cecc`) | this-not-assignable +68 | "`Op::CallIndirect` … **is not seeded at all**, and any lookup miss also seeds nothing" |
| #3 | address-taken (`864cddf7`) | this-not-assignable +100 | "**the completeness gate gates only the DRAIN decision, but LCA-narrowed concrete types propagate through the `Equal`-link constraint graph into incomplete params, bypassing the gate**" |
| #4 | join-in-the-drain | aggregate −154, but `this`→`Enemy` **0→271** | "The aggregate fell, but that **masks a real soundness violation** … The old `Union`→`Value` collapse accidentally masked this latent bug. **The join doesn't introduce the unsoundness; it surfaces it.**" |

Three design rules in this document come directly from that table: openness must be a bound
and not an extraction-time gate (§1.6, from #3); aggregates hide unsoundness so the gate must
bucket per target type (§5, from #4); and a correct join over incomplete evidence is still
unsound, which is why openness is modelled as top rather than as absence of evidence (§1.5).

**Failed approaches, so they are not re-proposed.** The equality-linking family — every one
failed the same way, transitive poisoning:

| # | attempt | result |
|---|---|---|
| F1 | `unify` mismatch → `Union(a,b)` | Schism 47→52; replaced by the collapse-to-`Value` arm (§1.6) |
| F2 | arithmetic numeric grounding via `Equal(operand, Float(64))` | DE 0→6 |
| F3 | `Op::Call` arg/return constraints as equality | DoL 6,647→6,667; five patches all landed on 6,667. Diagnosis (Feb 2026): "**Call arg constraints are equality constraints but should be subtype hints**" — the earliest statement of this document's thesis, four months before the audit reached it |
| F4/F5 | removing the Unknown-arg / concrete-param guards | Bounty 0→3,965; 10SecNinjaX 3→3,370 |
| F6 | return-type linking via shared `return_var` | transitive equivalence between unrelated callers |
| F8 | propagate source type through `Coerce` | 2,045→2,226. "**The constraint approach is fundamentally wrong.**" |

The `self`-typing family (F14–F18) and the Unknown-semantics family (F9–F13) failed
similarly; F17's lesson generalises past `self`: "union narrowing without complete call-site
information will inevitably miss cases and cause regressions."

Rejected before implementation, and still rejected: dominant-supertype thresholds
("not forward-sound — it ignores minority callers"); Int/Float mutual compatibility in core
(Law 2 — target-language knowledge); emit-time suppression of `declare override`
(self-classified monkeypatch).

**Two alternatives that were never tried and never argued against.** Per-call-site
instantiation (Crescent-style: "Option 1 is the proven approach", March 2026) and directional
constraints were both floated and neither was built; the project did option 2 — "bypass the
union-find entirely" — repeatedly, which is the bolt-on accretion §3 catalogues. This design
is the directional-constraint option. Per-call-site instantiation solves the same aliasing
problem by freshening variables per call. An earlier draft called it "subsumed here because a
directional `Sub` never creates the bidirectional alias that instantiation exists to avoid" —
that answers *aliasing*, not *polymorphism*, and is withdrawn. What is true is that the
aliasing motivation for it disappears; the polymorphism motivation does not, and it is the
precision ceiling recorded as §7 D4.

**Biunification specifically: nothing in the record argues against it.** "it was never tried
… the record's two cautions are both sequencing, not substance". No performance concern about
a bound-set solver is recorded anywhere. The pointer originates in the 2026-06-12 audit as
"track, do not build yet".

**One thing not to claim as a win.** The `Equal(_, InferVar(0))` slot-0 aliasing looks
catastrophic at 18,506 constraints, but it was measured: enabling versus disabling the path
changes the affected variable count by ~3 and produces **zero diagnostic difference**; live
damage is **2 parameters**. Its real cost is an ordering defect (M2 pre-empting M8), not
corruption. §1.2 removes it as a by-product of the representation change — that is the honest
framing, and "fixes slot-0 aliasing" is not a measured benefit.

**An unreconciled contradiction the new engine must settle.** Session 29 diagnosed the
`param_lower_bounds` failure as intermediate transforms resetting `func.value_types` between
the two HM passes; the 2026-07 audit found "no `value_types` reset between the two HM runs …
The pass is **monotone hardening** … the actual behavior is **worse than a reset**." The
record never reconciles these. Two solver invocations with unclear inter-pass semantics is a
live hazard for any engine that runs more than once, and it is the same question §9.6 raises
about why the solver runs twice.

**Engine-neutrality is currently thinner than the laws imply**, which bears on Law 2 claims
in this document: runtime bodies in IR cover 40 of 1,139 GML functions (~3.5%), and the Flash
and Twine runtimes use `attach_runtime_body` zero times; `param_lower_bounds` has exactly one
producer (GML `self`) and is "general-in-name-only"; `TypeDecl::Object.parent`'s single-parent
assumption is *already* false for the existing AS3 frontend, currently masked because the
Flash frontend discards interfaces — "**Law 2 is being satisfied by dropping source
information, not by modeling it**". The multi-parent generalisation in §1.3 is therefore
repairing an existing defect, not future-proofing.

### 9.6 Not measured, and why

The gate landed mid-drafting (`f67991f2`), so the instrumentation probe in §9.3 *was* run and
the earlier "nothing measured" caveat no longer applies. What remains genuinely unmeasured:

- **74% of solver time (~28.7 s) is unattributed.** §9.3 measures the M8/M9 scans at 26%; the
  rest is somewhere in `run_fixpoint` constraint churn, `resolve`, and Steps 1–8. **This
  document therefore cannot claim the new engine will be faster overall** — only that ~21% of
  the pipeline is spent on scans it deletes. If the remaining 28.7 s is inherent constraint
  volume, a bounds engine pays it too.
- ~~Why the solver runs twice~~ — **answered during review, and the earlier speculation here
  was wrong.** `transforms/mod.rs:157-171` schedules exactly two runs with named assertions,
  one before `mem2reg` and one after; `mem2reg.rs:670` declares the invalidation that inserts
  the second, and `builtin_overload_select.rs:114` requires placement after the first. The two
  runs operate on structurally different modules (pre/post SSA promotion, pre/post overload
  resolution). It is a designed ordering, not an artifact, and the speculative "single solve
  would be faster" is withdrawn. The real open question it was hiding is the inter-run
  protocol, now recorded in §1.10.
- **Whether M8's 241 binds are 241 distinct receivers or fewer.** The counter is an
  evaluation event; re-binding across invocations is possible. Only affects the precision of
  an already-small number.
- **Whether the occurs-check arm firing 0 times generalizes.** Dead Estate has no recursive
  structure that reaches it; a corpus with recursive data might. This is the evidence base for
  §7 D8's depth budget and it is one corpus wide.
- **Everything above is GameMaker-only.** No probe was run on the Twine or Flash corpora,
  which are the `TS2571`-dominated profiles (§9.4) and the real test of Law 2 neutrality. The
  mechanism counts in §9.3 should not be assumed to transfer.
