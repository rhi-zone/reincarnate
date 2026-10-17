# Type inference

**Status: design only. This system is unprototyped and not implemented.**

This document is the design for type inference in reincarnate. Where it cites
external engines or literature, those citations are unverified (see the markers
below).

Provenance markers:

- **[user]**: stated by the project owner (in CLAUDE.md, or quoted with a date).
- **[derived]**: follows from the above by the argument given.
- **[unverified]**: a fact that has not been checked, including every external
  engine or literature citation.
- **[design rule]**: a rule chosen in this document, with its justification
  stated next to it.

## 1. What inference is for

The output must be what a skilled human port would write [user, CLAUDE.md
Goal]. Each location gets the type the program *means*, not the type of its
runtime representation.

Recovering that meaning is the job of inference [user]. The evidence it can use:

- **Producers:** the values that flow in.
- **Consumers:** how values are used.
- **Engine contracts:** what the engine's built-in operations accept and return.
- **The source runtime's own coercions and checks.**
- **Declarations:** evidence of intent only (**ANSWERED, D1**, see §10: not
  authoritative, not a tie-breaker; still evidence).

There is one fixed constraint: the emitted program has the same observable
behaviour as the source, bugs included [user, CLAUDE.md Law 3]. Inference
therefore has two outputs, and both are written into the IR:

1. A type for every location. A location is an SSA value, a local cell, a
   parameter, a return, a field, a global, or a container element slot.
2. Explicit conversion, check and dispatch operations wherever the chosen types
   differ from what the source runtime does implicitly.

The conversions are what let inference choose meaningful types without changing
behaviour. A source bug becomes a visible conversion or check at the place where
it happens. It does not become the type of everything it touches [derived from
the owner's statements "the game may be buggy" (2026-10-16) and "'from uses'
might be inconsistent between uses, its completely idiotic that everything is
written to assume platonic ideal code" (2026-10-16); the conclusion is not the
owner's wording and has not been confirmed by the owner].

The emitted program must type-check in its target. If the source would fail at
runtime (for example, calling a method on a number), the failure is kept as an
explicit check op that fails at the same point in the same way, together with a
diagnostic. It is never turned into a target compile error. A program that does
not compile has no behaviour at all, and source code can catch such failures
[derived].

## 2. The frontend boundary

Core can only be as good as what frontends hand it. A frontend MUST provide the
following.

1. **Complete code.** No truncation, and no fallback that substitutes different
   meaning. Untranslatable input becomes an error diagnostic plus an explicit op
   that fails at runtime. It is never silently approximated.
2. **Producer facts as the source runtime defines them.** Each constant and each
   primitive result carries its runtime kind for that engine version.
   - In GM8, `true` *is* a real [unverified: OpenGMK `gml/value.rs`].
   - From GMS 2.3.7, the bytecode records booleans in instruction type tags
     [unverified: UndertaleModTool
     `UndertaleModLib/Decompiler/GlobalDecompileContext.cs`,
     `UsingTypedBooleans => Data?.IsVersionAtLeast(2, 3, 7)`]. When the runtime
     gained a distinct boolean kind is [unverified].
3. **No invented types.**
   - A location the source does not type is left untyped (`InferVar` with a
     unique id).
   - `Value` is written only for a genuinely dynamic producer: `json_parse`, a
     reflective read whose receiver is itself dynamic (§4.8; an unbounded-name
     read on a known or open key set is not `Value`), or a value returned from
     code outside the analysed program.
4. **Runtime coercions and checks as explicit, distinct ops.** A coercion is
   behaviour, not a type annotation (CLAUDE.md Law 4: runtime coercions and
   checks are "explicit IR ops whose results are ordinary producers"). Two
   examples:
   - AS3 `coerce_s` and `convert_s` differ on null and undefined, so they are
     two different ops [unverified: Ruffle `activation.rs`].
   - The coercion the AVM2 performs when storing into a typed slot is an op on
     that store [unverified: Ruffle `core/src/avm2/property.rs`,
     `PropertyClass::coerce`].
5. **Declarations as evidence attached to locations, never as their type.**
   - Sources include AS3 annotations, Java `Signature`/`LocalVariableTypeTable`
     and nullness annotations, Harlowe `-type`, and C# nullable metadata.
   - The runtime-enforced part of a declaration is already an op, by (4).
   - What remains is intent (§4.5, rule 2) [design rule; not stated by the
     owner. The owner said a declared type is not fixed ("is a declared type
     fixed / obviously fucking not", 2026-10-16); that statement does not say
     declarations break ties]. **ANSWERED (D1)**, see §10.
6. **Engine contracts in IR.** Every engine operation is a function with a
   finite set of typed overloads, plus a dynamic overload over `Value` where one
   applies. Each overload is an IR runtime body, or a backend primitive when IR
   cannot express it.
   - A contract states what its operation **observes** about its operands: kind
     (`typeof`, `is_bool`, strict equality across kinds), value, or truthiness
     only.
   - **Reflective and serialising operations are declared as such.** This covers
     unbounded-name reads, field enumeration (`struct_get_names`, AS3 `for-in`,
     `describeType`), and whole-object serialisers (`json_stringify`, AMF
     `writeObject`, `SharedObject`, save files). Any of these observes the kind
     of every field it can reach.
7. **Conversions.** These are unary engine functions between kinds, such as GML
   truthiness `number → bool` and `bool → number`. The truthiness threshold
   depends on the version [unverified]: GM8 uses `>= 0.5` (OpenGMK
   `gm8emulator/src/gml/value.rs`, `is_truthy`), as does a 2018 GMS2 manual; the
   current manual says `> 0.5` (manual.gamemaker.io, Data Types). Which version
   changed it is [unverified].
   - Each conversion declares its left inverse, if it has one, and whether that
     inverse is exact on the whole domain.
   - Conversions that core must evaluate on constants need IR bodies. A
     backend-primitive conversion cannot be folded, so core never treats it as
     free (§4.3).
8. **Encodings.** These are the engine's own definitional equalities between a
   value of one kind and a value of another. GM8 defines `true` as `1`, `false`
   as `0`, and `noone` as `-4`; these are the constants' definitions, not
   conversions [unverified: OpenGMK `gm8emulator/src/gml/mappings.rs`]. Whether
   GMS versions keep these as encodings is [unverified]. Where an engine version
   represents instances or assets by numeric id, the id is an encoding of the
   instance or asset. Which versions do this is engine-declared and
   [unverified].
   - Encodings are the only way a producer can be read as a kind other than its
     own (§4.4).
   - JavaScript has no encoding between `5` and `"5"`, so a number is never
     re-read as a string.

Everything engine-specific lives in items 2 and 4–8. Core never matches on names
or argument positions.

## 3. Types

The IR type language is:

- **Scalars, a closed set:** `Bool`, `Int(w)`, `UInt(w)`, `Float(w)`, `String`.
  - Backends cannot know an open set of scalar kinds [user, 2026-10-16].
  - Any other source scalar is a nominal runtime-library type with IR bodies.
    Examples are VB6 Currency, decimals, and fixed-point numbers.
- **Unit kinds:** `Null` and `Undefined`. `Option(T)` abbreviates `T ∪ Null`.
  - Several planned sources have both and can tell them apart: JS-family Twine
    formats (`===`, `typeof`) and AS3 (the `coerce_s`/`convert_s` split, §2.4).
  - Whether a distinct GML null is reachable is [unverified].
  - Backends present both idiomatically. TypeScript has both natively. Other
    targets use an enum, or merge them only where no consumer distinguishes
    them [derived].
- **Nominal:**
  - `Instance(TypeId, [args])` and `ClassRef(TypeId)`.
  - Class type arguments carry Java and Silverlight generics and inferred
    class-level type parameters (§4.6).
- **Structural:** `Array(T)`, `Map(K,V)`, `Tuple`, `Function(sig)`,
  `Coroutine`.
- **Sums:** `Union([..])`.
- **Type parameters:** for inferred generic functions and classes (§4.6).
  - These are persisted, because a human port writes generic functions
    [derived].
- **`Value`:** the type of genuinely dynamic data. It is concrete, not a
  variable.
- **`InferVar`:** only means "not yet typed" on input. It cannot appear in the
  output (§6).

**Subsumption.** `τ ≤ σ` is free and needs no IR op. Backends insert whatever
wrapping their representation needs, determined by the two types alone. It is
limited to the following:

- `Instance(C) ≤ Instance(D)`, where `C` inherits from or implements `D`.
- `τ ≤ Option(τ)`.
- `τ ≤ τ ∪ σ`.
- `τ ≤ Value`.
- `Array` and `Map` are invariant.
- `Function` is contravariant in its parameters and covariant in its return.

**Specificity.**

- `τ` is more specific than `σ` iff `τ ≤ σ` and `τ ≠ σ`.
- A concrete type is more specific than a type parameter it instantiates.
- Anything else is incomparable. For example, `Bool` and `Float` are
  incomparable.

## 4. The model

### 4.1 Graph

Inference works over one whole-program graph:

- **Locations:** as listed in §1.
- **Flow edges** `ℓ₁ → ℓ₂`:
  - copy;
  - argument to parameter;
  - return to call result;
  - store and load through cells and fields;
  - phi input.
- **Producers:** constants, primitive results, engine calls. Each carries a
  fixed fact.
- **Consumers:** calls to engine operations and program functions, field and
  index access, and branches.

Every location gets its own type. Locations a value flows between are never
forced to share one type [user, by rejection: on 2026-10-16 the owner answered
the definition "a group is the set of storage locations that values flow
between, which therefore have to share one type" with "what. the fuck."]. Two
narrow exceptions follow from semantics:

- A field, a global, or a single container's element slot is *one* location,
  however many paths reach it.
- A conversion can never sit on an edge that copies a reference to a mutable
  aggregate (§4.7).

### 4.2 Value-set analysis (forward)

A forward whole-program fixpoint computes an abstract value set per location:

- **Runtime kinds** that reach it.
- **Finite constant sets** per kind, up to a bound `k`, with ⊤ beyond that.
  Strings used as names are included.
- **Class sets** for instances.
- **Callee sets** for function values.
- **Allocation sites** for containers.

The call graph comes out of the same fixpoint, so indirect calls and method
dispatch are resolved inside it.

This analysis decides no types. It supplies three things:

- the call graph;
- the baseline (§4.4);
- the facts that admissibility needs (§4.3).

`k` affects quality only, never correctness. A larger bound can only prove more
re-encodings exact.

### 4.3 Conversions and admissibility

An edge `ℓ₁ → ℓ₂` with `τ(ℓ₁) ≰ τ(ℓ₂)` must carry a declared conversion
`c : τ(ℓ₁) → τ(ℓ₂)`. The edge is **admissible** only if behaviour is unchanged.
That means: for every producer value `v` and every consumer `op` it can reach,
along any path through any number of edges and conversions, the program at the
new types computes the same result as the source `op(v)`. A chain of conversions
is checked as its composition. It is never checked one edge at a time.

Core establishes admissibility only through these sufficient conditions:

- **Image-only consumers.** If `op` observes only what `c` preserves, `op` is
  admissible as it stands. A value used only as a branch condition can be
  converted by truthiness, even though truthiness is lossy.
- **Other consumers.** Every other `op` must get one of the following:
  - the left inverse `c⁻¹` before it, which is itself an inserted conversion;
  - an overload that the contract declares equal to `op ∘ c⁻¹`.

  `c⁻¹` must be exact on the edge's value set. For a finite constant set, core
  folds `c⁻¹(c(v))` with the IR bodies and compares the result to `v`. For a ⊤
  set, the inverse must be declared exact on the whole domain.
- **Kind observers.** A consumer that observes kind (`typeof`, strict
  cross-kind equality, a reflective or serialising read, see §2.6; or an escape
  to code outside the analysed program) makes any kind-changing conversion
  upstream of it inadmissible, unless that consumer gets `c⁻¹` too.

Check ops (`Value → T` projections, and source-failure checks) obey the same
rule.

- **Default placement.** A check sits at the consumer where the source would
  fail.
- **Moving a check earlier.** A check may sit on an earlier edge only if all of
  the following hold:
  - every path from that edge terminates at a consumer that fails identically
    on the same value;
  - nothing in between is observable: no output, no store visible elsewhere, no
    call that may have effects, and no other op that may fail;
  - the check stays within the same exception-handler scope.

  Otherwise the check stays at the consumer [derived: failing earlier, failing
  differently, or failing on a path where the source never fails all change
  behaviour].

### 4.4 Candidates and the baseline

**Candidates.** The candidate types of a location are built from its producers:

- the runtime kinds of its producers;
- the kinds those producers' constants **encode** (§2.8);
- for instances, the named supertypes of the producer classes and their unions;
- `Value`, only if a dynamic producer reaches the location;
- type parameters (§4.6);
- `Option(...)` and unions of the above.

**Consumers add candidates only where producers do not determine the kind**
[design rule]:

- **Locations reached by a dynamic producer.** The types that their consumers'
  contracts require are candidates. They are reachable from `Value` only through
  a check op, placed by §4.3. This is how `json_parse(..).hp` used as a number
  becomes a number.
- **Locations with no producer at all.** Examples are an empty container's
  element slot, and a parameter of a function with no static call site whose
  caller is the engine. Their candidates are the types their consumers require.
  - These are not inference failures, because no value exists that a type could
    misrepresent.
  - Where an engine contract is the caller, the contract is the producer.

Where every producer has a known kind, consumers only price the candidates. They
never propose new ones.

Justification: a value of a known kind *is* that kind, and only the engine's own
definitions (encodings, §2.8) let it be read as another. Reading it as any other
kind is a conversion, and a conversion is a cost; it is never a reinterpretation.
This is what stops a number that is only ever concatenated from being typed
`String`.

**The baseline.** Each location's baseline type is the union of its producers'
own runtime kinds, or `Value` if a dynamic producer reaches it. Every consumer
uses the overload the source runtime would dispatch to, and there are no
conversions. The baseline is always admissible, because it is exactly what the
source runtime does.

The baseline is the faithful raw representation, which the owner rejects as a
final answer [user, 2026-10-16: "that's faithful to the source iow wrong"]. It
is where inference starts and what it falls back to. It is not the result.

### 4.5 Objective

Among admissible typings drawn from the candidates, inference chooses by this
lexicographic order.

1. **Minimum inserted runtime work.** This is the count of op sites, after
   constant folding, that are a non-identity conversion, a dynamic-overload
   dispatch, or a check. Each one is a place where the emitted code does
   something that a program whose types matched its meaning would not need.

   Coercions present in the source are counted the same way, so the typing that
   turns the program's own coercions into identities wins. Each site counts as
   one unit.

   **ANSWERED (D4)**, see §10. The owner's reply questions the question; this
   rule's text has not been revised.
2. **Agreement with declarations.**
   - Declarations state the author's intent. They are not authoritative, and
     they cannot outweigh the behaviour evidence in (1).
   - They decide among typings that the behaviour evidence leaves equal
     [design rule; not stated by the owner, see §2.5].
   - For example, an AS3 parameter declared `Entity` that only ever receives
     `Zombie` stays `Entity` [derived from this rule].
   - **ANSWERED (D1)**, see §10: the owner said "no" to declarations as
     tie-breakers, so the "decide among typings" bullet above is superseded;
     the rule's text has not been revised.
3. **Named types over synthesized ones.**
   - A union of classes becomes their unique least common named supertype,
     provided every consumed member exists on that supertype with compatible
     types. Field types count as consumed members [user, 2026-04-25: "supertype
     is okay IF the supertype passes all constraints. but that has to include
     all e.g. field types"].
   - If there is no such unique supertype, the location stays a union [design
     rule; not stated by the owner. In the same 2026-04-25 conversation the
     owner answered "So the union accumulation the solver already does is
     correct in principle" with "also wrong"].
   - **ANSWERED (D2)**, see §10: unions are emittable, so this is not an open
     question. On 2026-04-25 the owner rejected both the nearest common
     ancestor ("lmao wrong") and union accumulation as correct in principle
     ("also wrong").
4. **Most specific,** compared pointwise using the order defined in §3. Typing
   A beats typing B iff A is at least as specific as B at every location, and
   strictly more specific at one or more. Incomparable typings go to rule (5).
5. **Fewest re-encoded producers,** then IR order. A tie that reaches this rule
   is a type the evidence did not decide. It is reported as a **warning** at the
   location.

   **ANSWERED (D3)**, see §10. The owner's reply questions the question; this
   rule's text has not been revised.

Rule (1) is a count. For a single location whose evidence is split, it compares
how much of the program would need conversions under each typing. Adding uses
can therefore flip the result.

That is the intended consequence of keeping a buggy use from deciding the type
everywhere [derived from the owner's "the game may be buggy" (2026-10-16) and
"i do think majority wins is correct fwiw, since occasionally there will be
bugs" (2026-03-18)]. The alternatives considered are both rejected [derived]:

- A rule that ignores one side of conflicting evidence drops evidence.
- A rule that keeps the baseline whenever evidence conflicts is the raw
  representation, which the owner rejects.

Two guarantees bound the count:

- It never consults target-language diagnostics.
- It never overrides admissibility. Behaviour is fixed, and the count only
  chooses where the conversions go.

Worked example: a flag written `0`/`1`, tested in fifty conditions, and used
once as `flag * 10`.

- Typed `Bool`, it costs one `bool → number` at the multiplication.
- Typed `Float`, it costs fifty truthiness conversions.

So it is `Bool`, and the odd use is a visible conversion where it happens.

Unions need no ban. A union costs one dispatch at every consumer that does not
treat all of its members uniformly, while encoded producers re-encode for free.
A union therefore survives only where the program really does discriminate
between kinds, which is where a human port would also write one.

### 4.6 Polymorphism

A program function's parameter is **parametric** if its values reach only:

- copies;
- returns;
- stores into other parametric locations;
- parametric positions of other functions or overloads (for example,
  `array_push(Array<T>, T)`).

A parametric parameter is a candidate for a type parameter, instantiated afresh
at every call site. The objective chooses:

- A generic `id(x)` called with both numbers and strings costs nothing. A union
  parameter would cost narrowing at every caller.
- When every caller agrees, rule (4) prefers the concrete type.

Functions inside one call-graph SCC are typed monomorphically with respect to
each other. Inferring polymorphic recursion is undecidable in general
[unverified: Henglein 1993; Kfoury, Tiuryn, Urzyczyn 1993].

Classes follow the same rule. A field whose values are parametric across
allocation sites becomes a class type parameter, instantiated at construction.

A parameter whose body inspects the value is a single location. Callers that
disagree pay conversions, or the parameter becomes a union. Inference never
duplicates functions (see §9, item 5).

### 4.7 Physical locations and aliasing

**Fields and globals.** A field declared on a class is one location for that
class and all its subclasses. A global is one location.

**Field placement.** A field is placed on the least class covering every
receiver class that can reach an access to it, taken from the §4.2 class sets.
It is never guessed from field names.

**Containers.**

- Each allocation site's element slot is one location.
- Edges that copy a container reference cannot carry conversions. Converting
  would mean copying the container, which breaks aliasing.
- Different containers reaching one variable do **not** have to agree. The
  variable can be `Array(A) ∪ Array(B)`, with dispatch on accesses, and the
  objective prices that union like any other [derived].

### 4.8 Names

- **Constant names.** An access by a constant name is a field access. Example:
  `variable_instance_get(i, "hp")`. Frontends lower these (§2.1).
- **Finite name sets.** If the name's value set is a finite set of constants,
  the access is a dispatch over those fields. Its result is the union of their
  types, plus the engine's missing-key result where a name may be absent.
- **Unbounded names.**
  - **Known key set.** An object's key set is known when all of these hold:
    - every write to it is by a known name;
    - the engine's built-in fields are included in the set;
    - it never escapes to outside code or to a reflective writer.

    Deletions (`variable_struct_remove`, AS3 `delete`) make the deleted key
    possibly absent. An unbounded read on such an object yields one of its
    fields or the missing-key result. That is determinate, not `Value`.
  - **Open key set.** An object written by unbounded names has an open key set.
    - If it has no fixed fields, it is a `Map(String, V)`.
    - An instance of a class keeps its nominal type. Its open keys become one
      additional map-typed component of that class, which every unbounded
      access goes through.
    - The objective chooses `V` like any other type.
  - `Value` remains only where the receiver itself is dynamic.

## 5. Engine contracts and the M + N rule

Engine semantics are frontend data in the IR: overloads, conversions, encodings,
what each operation observes, and runtime bodies.

Backends emit IR functions. They recognise only the core types and the backend
primitives. Every conversion, check and dispatch that inference inserts is a call
to one of these functions. No backend knows any frontend, and no frontend knows
any backend, which keeps the work M + N [user].

Runtime-library signatures are fixed types. The runtime library is the target
API that translated code calls. Its bodies have to reproduce the engine's
behaviour, and that is checked against the engine, not inferred. A store to a
runtime field typed `Bool` is an edge into a fixed-type location.

## 6. Diagnostics

Each case below has a fixed severity.

**Errors**

- **A producer with no type fact.** This means a producer exists but carries no
  fact. It is different from a location that has no producer at all, which is
  covered in §4.4. Causes include an undeclared builtin or a missing callee
  body. The diagnostic names the location and the missing fact.
- **A referenced location with no producer and no consumer requirement.**
  Nothing determines its type. The diagnostic names the location.
- **An `InferVar` that survives inference.** This is a solver bug. The current
  `ValidateNoEscapedTypeVars` pass (RC0006) flags any `InferVar` left in value
  types, signatures, globals or field types. It is a mechanism, not the
  requirement.
- **A conflict component that exceeds the solver budget.** See §7.

**Warnings**

- A source operation that would fail at runtime and is preserved as a check, at
  the check site.
- A rule-(5) tie (**ANSWERED, D3**, see §10; severity not revised here).

**Info**

- The list of inserted conversions. This is where the source's inconsistencies
  are visible to a reviewer.

## 7. Solving

1. **Value-set analysis and the call graph** (§4.2).
2. **Candidates** (§4.4) and parametricity (§4.6).
3. **Singleton locations.** Locations with exactly one candidate are fixed
   immediately.
4. **Conflict components.** These are the remaining locations, connected by edges
   whose cost depends on the types chosen at both ends. Each component is solved
   exactly under the §4.5 order.
5. **Rewrite.** Types are written, and conversion, check and dispatch ops are
   inserted. Overload selection happens here, inside the solver, not afterwards.

Step 4 is a multi-label assignment with pairwise costs. In general it is NP-hard,
because it contains multiway cut [unverified: Dahlhaus et al. 1994]. It belongs
to the same family as Henglein and Rehof's minimal coercion completion for
translating Scheme to ML [unverified].

Exactness is required. A heuristic optimum would make "the intended type" a
property of the algorithm instead of the program.

**Budget.** Each component gets a budget. A component that exceeds it falls back
to its baseline and is reported as an error. It is then a fixed input, and the
rest of the problem is re-solved around it. This is always feasible, because the
all-baseline typing is admissible.

## 8. Worked cases

| Source | Result |
|---|---|
| GML `visible = false; visible = 0`, stored into a runtime `visible: Bool` | Where `0` encodes `false` (GM8; GMS [unverified], §2.8), it folds and nothing is inserted. Whether `Bool` is the right runtime signature depends on §9, item 1. |
| A user var written `0`/`1`, tested only as a condition | `Bool` |
| …plus one `flag * 10` | `Bool`, with `bool → number` at that one site |
| …plus `json_stringify` of the struct holding it | The serialiser observes the field's kind. Either the field stays a number, or the serialiser gets `bool → number`; rule (1) decides. |
| `n = 5`, only ever concatenated | A number, with the concatenation's to-string at each site. `String` is not a candidate (§4.4). |
| `x = noone; x = instance_create(..)`, compared to `noone` | `Option(Instance(C))`, **if** `noone` is represented as null, which **ANSWERED (D6)**, see §10, leaves to the semantics of `noone` (decided like `0`/`false`), not a standalone choice. Under that reading `-4` encodes null, and the instance id encodes the instance; the id encoding is engine-declared and version-dependent [unverified]. Arithmetic on `x` costs an inverse (`→ number`) at each arithmetic site, and rule (1) decides. |
| `race = 0.0` as a sentinel, later `race = "elf"` | SSA separates the stores. At a phi whose consumers distinguish the two, it is `Float \| String`, because the program really holds both. |
| AS3 `f(e:Entity)`, called only with `Zombie` | `Entity` (rule 2) |
| A helper whose body only returns its argument, called with strings at one site and numbers at another | Generic `T` |
| …where the body does arithmetic on it | One parameter type, with conversions at the minority callers, or a union |
| `json_parse(s).hp` used as a number | A check at the arithmetic, or earlier only where §4.3 allows moving it |
| `a = []` passed to `f(Array<Int>)` | The element location of `a`'s allocation site is `Int`. The consumer prices it, and no producer is dropped. |

## 9. Open items

Each of these remains open because it cannot be derived from what is known now.

1. **GameMaker runtime facts [unverified].**
   - Does built-in `visible` (and the like) normalise stored values?
   - What do `string(true)` and `0 == false` give in GMS ≥ 2.3.7?

   These decide what GML consumers observe (§4.3) and what the runtime
   signatures are (§5).
2. **Read-before-write on fields.**
   - The behaviour depends on the GameMaker version: error, `undefined`, or `0`
     [unverified].
   - GM8 has the per-game setting "treat uninitialised variables as 0"
     [unverified].

   Whether such a field becomes `Option` or needs a check follows from those
   facts.
3. **Integer recovery for engines whose numbers are doubles.**
   - Typing a GML loop counter as `Int` needs two things this design does not
     specify:
     - a candidate source, such as an engine-declared integral-`Float` ↔ `Int`
       encoding that is admissible only where integrality is proven, because
       §4.4 gives `Float` producers no `Int` candidate;
     - a range and integrality analysis to prove it, because ⊤ value sets
       cannot.
   - Until then, such locations stay `Float`. That is correct, but less specific
     than a human port.
4. **Exact solving within budget at corpus scale.** This is performance, not
   semantics.
5. **Function duplication.** Whether splitting one source function into
   per-type copies is ever more idiomatic than a single function with a union or
   converted parameter. This is a question about the shape of the output, which
   semantics does not decide. In plain terms: should the emitted program
   contain one copy of a function per argument type, or one function that
   handles several types? **OPEN (D5, owner decision; the owner asked what
   this meant and has not answered):** the owner has
   stated a leaning toward monomorphization for builtin overloads (2026-03-28:
   "at least on paper i think, monomorphization would be the 'right' call for
   handwritten-looking code?"; "but even TS benefits from monomorphization...").
   Does that preference extend to program functions? Until it is decided,
   inference does not duplicate [design rule].
6. **Code outside the analysed program** (eval, plugins, runtime-loaded code).
   This is out of scope [user, 2026-10-16: "out of scope but ideally we should
   be purely 'native'/type-safe as much as possible"]. **ANSWERED (D7)**, see
   §10: the owner said "no" to `Value` as the interim rule. This document's
   `Value` assumption for such producers is superseded.

Decided by this document, but not ratified by the owner [design rule]:

- the cost unit (rule 1);
- declarations as a tie-break (rule 2);
- the union fallback when no named supertype passes (rule 3);
- `null` versus `undefined` (§3).

Grounded in owner statements:

- the supertype condition of rule 3 [user, 2026-04-25, quoted in §4.5];
- generics (§4.6, Java recovered from `Signature`, `LocalVariableTypeTable` and
  `checkcast` evidence as ordinary inference; pre-Java-5 class files carry no
  generic information [unverified]) [user, 2026-10-16, on recovering javac's
  inferred generics: "can, remember we want semantic correctness not 'hey let's
  take the type we have as exact authoritative semantic truth'"];
- presentation of types a target cannot express follows target idiom [user,
  2026-10-16: "whatever's idiomatic please"]. The per-target forms below are
  this document's reading of "idiomatic", not the owner's [derived]:
  - TS uses unions and `unknown`;
  - Rust uses enums with names derived from their members, and a runtime value
    enum;
  - Kotlin uses sealed interfaces;
  - GDScript uses a base class or `Variant`.

**Nullability** is `Option` exactly where null can reach (flow plus null
producers). Annotations count only as rule-(2) evidence (**ANSWERED, D1**,
see §10: rule 2 is not a tie-break).
Silverlight predates C# 8 nullable metadata, so none is available there,
although `Nullable<T>` exists for value types [unverified].

## 10. Owner answers, 2026-10-17

The owner's replies to open decisions D1 to D7, in their words. The design text
above has not been revised to match; where a rule contradicts an answer, the
answer governs.

- **D1 (declarations as tie-breakers?).** Owner: "no" to tie-breaking. To "does
  inference ignore them entirely": "why". Reading: not authoritative is not the
  same as not evidence; a declaration is evidence of intent. This supersedes
  §4.5 rule 2 as a tie-break and the "declarations as a tie-break" entry under
  §9.
- **D2 (what is emitted when no named supertype fits).** Owner: "how does a
  union get emitted". Reading: unions are emittable (TypeScript `A | B`;
  targets without unions use tagged variants), so this is not an open question.
- **D3 (rule-5 tie: warning or error) and D4 (is fewest-conversions what
  "majority wins" meant).** Owner: "think about semantics" and "some of these
  questions are very concerning, why are they even questions".
- **D5 (duplicate functions per type).** The owner asked what it meant. Not
  answered; remains open in §9 item 5, with a plain explanation there.
- **D6 (`noone`: `Null` or numeric sentinel).** Owner: "think about semantics".
  Reading: decided by what `noone` means, like `0`/`false`, not a standalone
  choice.
- **D7 (type out-of-program producers as `Value` meanwhile).** Owner: "no".
  Reading: builtins and the runtime library have known behaviour; their types
  get written.

**UNVERIFIED (assistant inference, not certified by the owner).** D3 and D4
exist only because types are picked by ranking candidates on a cost (§4.5). The
owner's reaction suggests the ranking mechanism itself may be wrong, and that
the core rule should be re-derived from semantics. Nothing in this document has
been rewritten on that basis.
