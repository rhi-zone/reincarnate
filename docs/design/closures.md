# Closures

**Status: tradeoff survey only. Awaiting an owner decision. Nothing here is
implemented or chosen.**

This document lists the viable ways to represent and lower closures, and what
each one costs. It does not recommend one. Coroutines are covered where the
choice of closure representation affects them (§5).

Provenance markers:

- **[user]**: stated by the project owner (in CLAUDE.md, or quoted with a date).
- **[source]**: read from this repository, with a file:line citation. Line
  numbers are those of the committed tree on 2026-10-18 (HEAD `1cea263a`).
  Uncommitted edits by another agent to several cited files (among them
  `with_body.rs`, `mem2reg.rs`, `coroutine_lower.rs`, `ir/ty.rs` and
  `ir/builder.rs`) were in progress while this was written and may shift them.
- **[derived]**: follows from the above by the argument given.
- **[unverified]**: an external fact (source-language or target semantics) not
  checked against a primary source. No engine source for Harlowe, SugarCube or
  the AVM2 scope instructions is in the repository.
- **[speculation]**: a guess, marked as such.

Constraints that bind every option [user, CLAUDE.md]: full recompilation, no
interpreters; output no worse than handwritten code; never emit `any`; the IR
acquires no language-specific semantics; engine-specific logic stays out of
core; emitted code is semantically equivalent to the source, bugs included;
several game instances per page, so no global state.

## 1. Current state

### 1.1 IR

- `Op::MakeClosure { func: String, captures: Vec<ValueId> }`
  (`crates/reincarnate-core/src/ir/inst.rs:141-146`); the AST mirror is
  `Expr::MakeClosure` (`ir/ast.rs:95-97`). `captures` bind to the callee's
  capture params in order [source].
- `func` is a `String`, not a `FuncId`. `ir/name_table.rs:13-17` lists it as
  part of the incomplete name-table migration [source].
- `CaptureMode::{ByValue, ByRef}` and `CaptureParam { name, ty, mode }`
  (`ir/func.rs:37-51`); `Function::capture_params` (`ir/func.rs:101-105`);
  `MethodKind::Closure` (`ir/func.rs:68`) [source].
- `FunctionBuilder::add_capture_params` appends capture params to the entry
  block after the regular params (`ir/builder.rs:210-233`); `make_closure`
  takes a result type from the caller (`ir/builder.rs:805-817`) [source].
- `CallIndirect { callee, args }` (`ir/inst.rs:147`) calls a function value
  [source].
- `Type::Function(Box<FunctionSig>)` (`ir/ty.rs:41-42`). There is no reference,
  pointer or cell type. An `Alloc` result is typed with a fresh `InferVar`
  (`ir/builder.rs:731-736`), so a pointer to a local has no IR type [source].
- `FunctionSig` has no type parameters (`TODO.md:194`) [source].
- Core passes assume by-value capture: `stmt_may_clobber` says "Calls cannot
  [clobber locals] (closures capture by value via `MakeClosure::captures`)"
  (`ir/ast_passes/mod.rs:1074-1080`) [source].
- `mem2reg` treats an alloc pointer used as any operand other than
  `Load`/`Store.ptr` as escaped (`transforms/mem2reg.rs:80-98`), and
  `MakeClosure` captures are operands (`transforms/util.rs:60`). So passing a
  pointer as a capture keeps the alloc, but linear lowering names an alloc by
  its variable (`ir/linear/emit.rs:1230`, `:1332-1335`), and nothing renders a
  pointer as a value [source; the consequence that a pointer capture would be
  emitted as the variable's current value is derived from reading, not run].

### 1.2 TypeScript backend

- `lower.rs:335-340` refuses every `Expr::MakeClosure` [source].
- `emit/mod.rs:139-158` (`refuse_closure_functions`, called at `:198`, `:1282`)
  refuses any module containing a `MethodKind::Closure` function [source].
- `JsExpr::ArrowFunction` (`js_ast.rs:179-191`) is printed
  (`ast_printer.rs:1099-1116`) and rewritten (`rewrites/flash.rs:297`,
  `rewrites/gamemaker.rs:546`, `rewrites/twine/mod.rs:182`), but nothing
  constructs one [source, by grep for constructors].
- History: until `8e4056ac` the backend lowered `MakeClosure` to a
  `SugarCube.Engine.closure` system call, then a rewrite inlined the lifted
  body as an arrow function. With captures it emitted
  `((cap0, ...) => (_self) => body)(val0, ...)` (an IIFE, by value). An
  all-`ByRef` branch dropped the capture params and relied on the body's
  names matching outer `let` names [source: `git show 8e4056ac`]. That
  coupling is by name.

### 1.3 Coroutines

- `transforms/coroutine_lower.rs:30-48` refuses every function with
  `coroutine` set [source].
- The previous lowering (removed in `d5bb07ff`) split blocks at yields and
  built a state struct and a resume function. It never emitted a yield
  [source: commit message].
- No frontend sets `coroutine` or emits `Yield`/`CoroutineCreate` [source:
  grep; also `docs/architecture.md:66`].

### 1.4 Frontend sites

**GameMaker** (`crates/frontends/reincarnate-frontend-gamemaker/src/`)

- `with`: `PushEnv` is handled in four ways, chosen by the target
  (`translate/mod.rs:805-1135`) [source]:
  - `-9` (self): inlined, with no closure.
  - `-3` (all): an inlined loop over `getInstances()`.
  - object `pushref`: an inlined loop over `getInstancesOf`.
  - Any other target becomes a closure, and the call is
    `GameMaker.Instance.withInstances(rt, target, closure)`
    (`translate/mod.rs:1104-1115`).
- The closure's only declared param is `_self` (`with_body.rs:283-290`).
  - Captures are `_rt`, `_other` (when the body reads `other`), outer
    `argument[N]`, and every outer local the body reads
    (`translate/mod.rs:1013-1056`).
  - All are `CaptureMode::ByValue` (`with_body.rs:325-331`), and each is
    stored into a fresh local slot on entry (`with_body.rs:380-394`).
  - The comment at `with_body.rs:292-295` reads: "ByRef would be more faithful
    to GML semantics (with-bodies are inline code) but requires outer-scope
    `let` declarations that Mem2Reg may have eliminated."
  - So a write to an outer `var` inside the body is lost to the enclosing
    function [derived].
- `break`, `exit` and `return` inside a closure body are refused
  (`translate/ops.rs:1411-1416`, `:705-727`) [source].
- Constructors: `new C(...)` becomes `@@NewGMLObject@@(make_closure(C, []),
  args...)` (`translate/ops.rs:1079-1185`), with no captures. The backend
  refuses `@@NewGMLObject@@` (`rewrites/gamemaker.rs:326-337`). Anonymous
  struct literals are refused (`translate/ops.rs:1181-1184`) [source].
- Function literals: `anon@N@...` bodies are lifted as free functions with no
  capture params (`lib.rs:724-851`). At the use site the function reference is
  a plain `Push`, translated as a float constant
  (`translate/variable_access.rs:52-54`). The bits are
  linked-list data, per `translate/ops.rs:1089-1092`. `method(...)` is a
  generic runtime call (`stateful_funs.rs:157`, `translate/ops.rs:1228-1230`),
  and the runtime types it with `any` (`runtime/gamemaker/ts/gamemaker/runtime.ts:482-488`)
  [source].
- `CallV` (`translate/ops.rs:1244-1257`) pops and discards the receiver, then
  emits `call_indirect` [source].

**Flash / AVM2** (`crates/frontends/reincarnate-frontend-flash/src/`)

- `newfunction` is refused (`translate.rs:1042-1043`). The reason at
  `:1649-1650`: "a closure captures the scope stack and is called with its own
  `this`, which the IR cannot express" [source].
- `newactivation` (`:1039-1040`, reason `:1647-1648`), `getslot`/`setslot`
  (`:921-925`), `getouterscope` (`:904-906`), `pushwith` (`:874-879`),
  `findproperty`/`findpropstrict`/`getlex` (`:945-962`) and all property access
  (`:911-917`) are refused [source].
- Bodies that only `newfunction` refers to are never translated. Only class
  traits are (`class.rs:399-411`, `:448`), and scripts are refused
  (`class.rs:718-727`) [source].

**Twine** (`crates/frontends/reincarnate-frontend-twine/src/`)

- Harlowe temps are locals of the passage function (`harlowe/translate.rs:1344-1359`).
  Story variables go through `Harlowe.State.get/set` system calls (`:917-919`)
  [source].
- Hooks that run immediately are inlined. Deferred hooks are refused by
  `refuse_closure` (`:1033-1040`): `(for:)`/`(loop:)` `:1029-1031`, `(link:)`
  `:1089`, `(live:)` `:1235`, `(replace:)`/`(append:)`/`(prepend:)` `:1284`,
  `(click-*:)` `:1297`. `(click:)`, `(event:)`, `(after:)`, `(show:)` and
  similar fall to the generic "not a macro this translator implements"
  (`:785`) [source].
- Lambdas (`each`, `via`, `making`) are refused (`:1444-1449`), and so are
  `(find:)` and the other lambda-taking macros (`:1645-1651`). `(macro:)` is
  refused (`:773`, `:869`, `:1703`) [source].
- SugarCube JS is parsed with `oxc_parser`. Arrow functions are refused
  (`sugarcube/translate.rs:532-534`); function expressions fall to the generic
  refusal (`:548-569`). Temp variables are refused everywhere (`:266-275`).
  `<<capture>>` is refused (`:1557-1559`). Link setters are refused (`:1484-1490`)
  [source].
- `<<link>>`, `<<timed>>` and `<<repeat>>` bodies are lowered inline between
  start/end system calls, gated by `require_inert_body` (`:1434-1467`, `:1866-1914`,
  `:2000-2018`) [source].

## 2. Source semantics to match

| Source construct | Capture | Mutation after capture | Loop variable | Receiver |
|---|---|---|---|---|
| GML `with` body | Inline code in the source, so outer locals are the same variables (`with_body.rs:292-295`, a repo comment, not an engine citation) [source/unverified] | Visible both ways [derived from "inline code"] | n/a | `self` becomes each target in turn; `other` is the outer self [source: `with_body.rs:396-428`] |
| GML 2.3 function literal | Whether it captures enclosing `var` locals is not stated anywhere in the repo [unverified]. Recollection is that it does not, and binds only `self` via `method` [unverified] | n/a if no capture | n/a | Bound by `method(self, f)` [source: runtime comment `runtime.ts:482-484`] |
| GML constructor (`new`) | No captures in current translation (`ops.rs:1167-1176`) | — | — | Fresh struct as `self` [unverified] |
| AS3 `newfunction` | Captures the scope stack (`translate.rs:1650`) [source]. Locals that inner functions use live in the activation object and are shared by reference [unverified] | Visible both ways [unverified] | `var` is function-scoped, so all closures made in a loop share one slot [unverified] | Called with its own `this` (`translate.rs:1650`) [source]. A method closure stays bound to its instance [unverified] |
| Harlowe hook / lambda | "Temp variables are shared by reference with hooks and lambdas" (`harlowe/translate.rs:1730-1731`, a test comment with no engine citation) [source/unverified] | Visible [unverified] | `(for:)` binds per iteration [unverified] | `it` is expression-scoped (`runtime/twine/ts/harlowe/state.ts:47`) [source] |
| SugarCube JS arrow/function | ES2015+ lexical closures capture bindings by reference. `let`/`const` in a `for` head get a fresh binding per iteration; `var` does not. Arrows take `this` lexically [unverified: ECMA-262 not read for this document] | Visible both ways [unverified] | as left | as left |
| SugarCube temp `_x` | Stored in `State.tempVars`, "shared by the passage, every widget and include it runs, closures and any JavaScript" (`sugarcube/translate.rs:266-275`) [source] | Shared store [source] | — | — |
| SugarCube link setter / `<<capture>>` | 2.36 `createShadowSetterCallback` "captures the temporary variables when the link is created" (`sugarcube/translate.rs:1484-1486`) [source]. By value or by reference is not stated [unverified] | — | — | — |

Consequence [derived]: the sources need **both** capture modes. They need
shared mutable capture (AS3 activation, GML `with`, Harlowe temps, JS `var`)
and snapshot capture (SugarCube link setters, per the comment above). Loop
variables also differ by source: one shared slot for AS3 and JS `var`, a fresh
binding per iteration for JS `let`. A per-iteration binding is not a capture
mode. It comes from where the variable is allocated, so the IR has to
represent allocation scope, not only a mode flag [derived].

## 3. Approaches

The approaches are not all mutually exclusive. Approaches 1-4 choose how a
closure value is represented. Approach 5 chooses how mutable captures are
stored. Approaches 6-8 remove or avoid closures at particular sites. A design
combines one choice from each axis.

### 3.1 Native closures: nested functions in the IR, closures in the target

The IR keeps the inner function nested in its lexical parent. Captured
variables are references to the parent's locals, not params. The TS backend
emits arrow functions or function expressions.

- **Capture semantics.** By-reference capture is native in TS. By-value capture
  needs an explicit copy into a fresh local at creation time, which the
  frontend lowers. Per-iteration bindings need the variable declared inside the
  loop body scope [derived].
- **Frontend fit.**
  - JS arrows map one to one.
  - AS3 activation slots become ordinary outer locals, but only if the frontend
    proves no dynamic access to the activation (`with`, `getslot` by computed
    index) [speculation].
  - GML `with` becomes a nested function that shares the outer locals, which
    removes the `ByValue` gap.
  - Harlowe hooks and lambdas map directly.
- **Typing.** A closure value is `Function(sig)`. Captured locals stay ordinary
  locations of the parent, so type inference (§4.1 of
  `type-inference.md`) sees one location per variable. Two closures with
  different environments and one `sig` share one type, which matches TS
  function types [derived].
- **Native backend.** LLVM and WebAssembly have no closures. The native backend
  would do closure conversion itself (approach 3.2), and every native backend
  repeats that work (M x N) [derived]. Rust, Kotlin and C++ have closures. For
  Rust, a shared mutable capture that escapes needs `Rc<RefCell<T>>` and a
  `Box<dyn Fn>`/`Rc<dyn Fn>` value; for Kotlin it is native [unverified].
- **TS quality.** Closest to handwritten code [derived].
- **Coroutines.** A nested coroutine body is a TS `function*`. A native
  backend has to frame-convert anyway (§5).
- **IR changes.** The IR gains lexical nesting (a parent link per function, or
  nested bodies). Every core pass that assumes one flat function would have to
  respect enclosing scopes: mem2reg, inlining, DCE, and `stmt_may_clobber`
  (§1.1), since a call can then clobber a captured local. This is
  language-neutral [derived]. It is the largest change to core passes.

### 3.2 Closure conversion with explicit environment records

`MakeClosure` packages a lifted function with an environment value. The current
IR already has this shape: a flat lifted function plus captures (§1.1).

- **Sub-variants.**
  - *Flat closures*: one environment per closure, holding exactly its free
    variables.
  - *Shared or linked environments*: one record per scope, chained to the
    parent record. The AVM2 activation plus scope chain is this shape
    [unverified].
- **Capture semantics.** Values in the record are by-value copies, unless a
  field holds a box (3.5) or the record itself is the shared storage for the
  variable. The second case puts the parent's local in the record and has the
  parent read the record too [derived].
- **Frontend fit.**
  - AS3: the activation is literally a shared record; `getslot`/`setslot` on it
    become field access [speculation].
  - GML `with`: the record holds the outer locals that the body writes. It
    replaces the per-capture slot copy at `with_body.rs:380-394`.
  - Harlowe and JS: a mechanical fit.
- **Typing.** Each record is a nominal `TypeDecl::Object`, and its fields are
  locations (`type-inference.md` §4.7: a field is one location). Copying a
  reference to a record is an edge on which no conversion can sit (§4.1, §4.7).
  The closure value is either a pair (code, env), whose type exposes the
  record, or `Function(sig)` with the record hidden. Hiding it needs an
  existential or erased environment, which `FunctionSig` cannot express today
  (no type parameters) [derived].
- **Native backend.** The natural representation: a struct plus a code
  pointer. Memory management of records is undecided (`TODO.md:11`). Cycles
  (a closure stored in a field of its own record) need a GC or cycle handling
  [speculation].
- **TS quality.**
  - Emitted literally, it becomes `{ fn, env }`, `fn.bind(null, env)` or
    `(…args) => f(env, …args)`. That reads like compiler output, worse than
    handwritten code [derived].
  - The TS backend could *re-sugar*: put the record back as outer locals and
    emit an arrow. That needs the IR to record, for each record field, which
    parent variable it is.
  - The pre-`8e4056ac` lowering re-sugared by name match, which is the
    fragile form (§1.2).
- **Coroutines.** The same record mechanism is the coroutine frame (§5). One
  mechanism would serve both [derived].
- **IR changes.** `MakeClosure.func` becomes a `FuncId`. The record needs a
  type and an allocation op (`StructInit` exists). If closure values are typed
  `Function(sig)`, the IR needs a way to hide the environment type. All of
  this is language-neutral [derived].

### 3.3 Lambda lifting (Johnsson-style)

Free variables become extra parameters, passed at every call site. No closure
value exists.

- **Capture semantics.** Values are passed at call time, not creation time, so
  a value captured at creation differs from one passed at the call wherever the
  variable changes in between. Shared mutation needs boxes (3.5) or
  values threaded back out [derived].
- **Frontend fit.**
  - Works only where every call site is known and can supply the free
    variables.
  - GML `with`: the callee is the runtime's `withInstances`. Lifting works only
    if the runtime forwards extra arguments or `with` is inlined (3.6).
  - AS3 `addEventListener` callbacks, Harlowe `(live:)`/`(click:)` and SugarCube
    deferred macros escape into the runtime, so they cannot be lifted
    [derived].
- **Typing.** No new types; captures are ordinary params.
- **Native backend.** Trivial: plain functions.
- **TS quality.** Good where it applies; a helper with explicit params is a
  handwritten idiom [derived].
- **Coroutines.** No help: a suspended frame must still be stored.
- **IR changes.** None, beyond a pass and an escape analysis. Not a complete
  approach on its own: it covers only the non-escaping subset [derived].

### 3.4 Defunctionalization

Every closure creation site becomes a variant of a sum type whose fields are its
captures. Every indirect call becomes a dispatch over the variants that can
reach it.

- **Capture semantics.** By value in the variant's fields. Shared mutation needs
  boxes (3.5) [derived].
- **Frontend fit.**
  - Needs the whole-program callee sets. `type-inference.md` §4.2 already plans
    "callee sets for function values".
  - Callbacks into the runtime (`withInstances`, Flash event dispatch, Harlowe
    and SugarCube deferred bodies) need the runtime to call the program's
    dispatch function, or to be generic over it.
  - That puts a program-specific apply function in the runtime's contract, per
    game instance. It is compatible with "no global state" if the apply
    function is passed in [derived].
- **Typing.** Closure types become nominal unions, so `Function(sig)` is no
  longer the type of a closure value. TS can emit a tagged union, and native
  targets get an enum. No `any` [derived].
- **Native backend.** No code pointers needed: the easiest fit for a strictly
  validated backend, and for WebAssembly without `call_ref` [unverified: Wasm
  typed function references status].
- **TS quality.** A `switch (k.tag)` apply function is far from handwritten
  callback code [derived].
- **Coroutines.** Pairs with state machines: each resume point is a variant
  [derived].
- **IR changes.** A sum-type declaration (`TypeDecl::Enum` exists; whether it
  carries payloads was not checked) and a whole-program pass. Language-neutral
  [derived].

### 3.5 Storage axis: copy vs per-capture box (assignment conversion)

This choice is orthogonal to 3.1-3.4. A captured variable that is never written
after capture can be copied. One that is written (by the parent after capture,
or inside the closure) is placed in a cell, and both sides go through the cell.

- **Capture semantics.**
  - Copying gives snapshot semantics.
  - A box gives shared semantics.
  - The IR's `CaptureMode` flag (§1.1) is the per-capture decision, but a
    `ByRef` capture has no type and no representation today: there is no cell
    type, and an `Alloc` pointer is an `InferVar` (`builder.rs:731-736`).
- **Loop variables.** Per-iteration semantics allocate one box per iteration.
  Shared semantics hoist one box out of the loop [derived].
- **Typing.**
  - A box is a location of the `Cell(T)` kind. Every edge that copies the box
    reference carries no conversion (`type-inference.md` §4.7).
  - A copy is an ordinary copy edge, and it can carry a conversion: each
    closure's copy can get its own type [derived].
  - The core decides which variables need a box with a mutated-and-captured
    analysis, which is language-neutral [derived].
- **Native backend.** Box = heap cell (`Rc<RefCell<T>>`, a GC'd struct, or an
  arena slot) [unverified for specific targets].
- **TS quality.** `const x = { value: 0 }` is not what a human writes in TS. A
  re-sugaring backend can drop boxes and rely on native lexical capture, but
  only with approach 3.1-style nesting information [derived].
- **Coroutines.** Variables that live across a yield behave like captures of
  the resume function and need the same decision [derived].
- **IR changes.** A reference or cell type, or a convention that a
  single-field record is a cell. `stmt_may_clobber` and mem2reg must treat cell
  writes through calls as possible clobbers [derived].

### 3.6 Inline or specialize at known higher-order call sites

The closure disappears when the callee is known and has an IR body.

- The GameMaker frontend already does this for three of the four `with` target
  kinds (`translate/mod.rs:805-1002`) [source].
- Extending it would give `withInstances` an IR body (a loop), so the inliner
  substitutes it and the body becomes inline code with no capture.
- **Capture semantics.** Exact: the body *is* inline code [derived].
- **Fit.** Fits GML `with` and synchronous engine callbacks: Harlowe
  `(for:)`, lambdas passed to `(find:)`/`(sorted-by:)`, GML `array_foreach`.
  It does not fit callbacks that escape or run later (`(live:)`, event
  listeners, `<<timed>>`) [derived].
- **TS quality.** A loop, as a human would write it [derived].
- **IR changes.** None beyond runtime IR bodies, and keeping
  engine-specific bodies in the frontend, not in core (CLAUDE.md
  architecture rule).
- **Native backend.** Nothing extra.
- **Coroutines.** No effect.
- Partial by construction: it removes some closures and leaves the rest to
  another approach [derived].

### 3.7 Objects implementing a call interface

Each closure becomes a nominal class with the captures as fields and an
`invoke` method (Java before version 8).

- A nominal variant of 3.2. Typing is `Instance(TypeId)` plus an interface per
  signature. The IR has no interface concept in `ClassDef`
  (`ClassDef.interfaces` deleted in `ea89a140`, `TODO.md:179`) [source].
- **TS quality.** Worse than arrows. Fits Kotlin and Java-like native targets
  [derived].

### 3.8 Captured state in a runtime-owned scope object

Captured variables live in a runtime store keyed by name, as SugarCube's
`State.tempVars` and the Harlowe runtime temp store do
(`runtime/twine/ts/harlowe/state.ts:8-9`) [source].

- **Capture semantics.** Exactly the engine's, when the engine itself works
  this way [derived].
- **Typing.** Name-keyed storage is `Map(String, V)` under `type-inference.md`
  §4.8 (an open key set), or a record if the key set is known. A known key set
  reduces this to 3.2 [derived].
- **Concerns.**
  - Dynamic name lookup at run time is close to the interpreter pattern that
    CLAUDE.md rules out [derived].
  - The store must be per game instance [user, CLAUDE.md].
- **Fit.** It is the *source* semantics for SugarCube temps, so where the key
  set is closed it collapses into 3.2 with the store as the record [derived].

## 4. Cross-cutting issues

- **Receiver binding.**
  - GML `with` changes `self`/`other`.
  - AS3 function closures take `this` from the call; method closures are bound
    [unverified].
  - JS arrows take `this` lexically [unverified].
  - Each is a capture or a parameter. `self` already appears as param 0 or 1 of
    lifted functions, and §6 records a param-index inconsistency. A neutral IR
    treats the receiver as an ordinary captured value or ordinary parameter, with
    no receiver semantics of its own [derived].
- **Identity and equality.** Whether two closure values compare equal, or can be
  used as map keys or listener identities (AS3 `removeEventListener`), depends on
  the representation. Native closures and records have reference identity.
  Defunctionalized values compare structurally unless they are boxed
  [derived]. Which sources observe closure identity was not checked
  [unverified].
- **Function references without captures.** GML function literals and
  constructor references (`make_closure(C, [])`) are function values with an
  empty environment. Under every approach they could be a `FuncId` constant of
  type `Function(sig)`, with no closure at all. Today the GML reference is a
  float constant (§1.4) [source/derived].
- **`any`.** None of the approaches needs `any` in emitted code. The runtime
  signatures that receive callbacks currently use it: `method` in
  `runtime/gamemaker/ts/gamemaker/runtime.ts:484` and `withInstances` at
  `:274` (`any[]`). They need typed signatures under any approach [source].
- **Inference interaction.** By-value copies are flow edges that can carry
  conversions. Shared storage (boxes, records, nested locals) is one location
  whose reference edges cannot (`type-inference.md` §4.1, §4.7). An approach
  that boxes more variables than needed constrains inference more [derived].
- **Core-pass invariants.** `stmt_may_clobber` (`ast_passes/mod.rs:1077-1078`)
  and the mem2reg dominance comment (`mem2reg.rs:114-119`) are written for
  by-value capture. Any shared-capture approach changes both [source/derived].

## 5. Coroutines

- No frontend produces coroutines today (§1.3).
- Planned sources that may need them are not established here. Candidates are
  Harlowe `(live:)`/`(after:)`, SugarCube `<<timed>>`/`<<repeat>>`, and GML
  `call_later`/`time_source` callbacks; for each it is [speculation] whether it
  needs a coroutine or only a deferred closure.
- **Coupling to the closure choice.** A suspended coroutine is a closure over
  its live locals plus a resume point [derived].
  - Under 3.1, a TS backend can emit `function*`/`async`, and a native backend
    must build the frame itself.
  - Under 3.2 or 3.4, the frame is an environment record or a variant, and the
    state machine is a lowering in core. The removed pass (`d5bb07ff`) took
    this route.
  - 3.5 decides how variables live across a yield are stored.
- **TS quality.** A core-lowered state machine emitted to TS is far from
  handwritten `function*` code unless the backend re-sugars it. So one
  representation serves both closures and coroutines only if the backend can
  re-sugar both [derived].

## 6. Problems found during this survey

These are recorded in `TODO.md`.

1. GameMaker `with` closures capture outer locals `ByValue`
   (`with_body.rs:325-331`). Per the comment at `:292-295`, writes to outer
   locals inside the body are lost [source].
2. Inside a `with` closure, param 0 is `_self` and param 1 is the `_rt`
   capture. Self reads with no `__with_self__` slot use `fb.param(1)`,
   assuming param 0 is `_rt` (`translate/variable_access.rs:450-457`). The
   nested-`with` `_other` capture also uses `fb.param(1)`
   (`translate/mod.rs:1016-1021`). Not run [unverified].
3. GMS 2.3 function references pushed by a plain `Push` become float constants
   (`translate/variable_access.rs:52-54`). `func_ref_map` is consulted only for
   `@@NewGMLObject@@` and `pushref` [source; the resulting output was not
   observed].
4. `CallV` discards the receiver it pops (`translate/ops.rs:1244-1257`)
   [source].
5. The runtime `method` and `withInstances` signatures use `any`
   (`runtime/gamemaker/ts/gamemaker/runtime.ts:274`, `:484`) [source].
6. `array_foreach` is declared with params `(element: Value, index: Float)`
   (`builtins_generated.rs:555-565`), which looks like the callback's signature
   [source; the intended signature is unverified].
7. `JsExpr::ArrowFunction` is printed and rewritten, but has no constructor
   (§1.2) [source, by grep].
8. `MakeClosure::func` is a `String` (`ir/inst.rs:143`), part of the incomplete
   name-table migration (`ir/name_table.rs:13-17`) [source].
9. The IR has no type for an `Alloc` pointer or a cell, so
   `CaptureMode::ByRef` has no representation (§1.1) [source/derived].
10. AVM2 `check_method_flags` does not reject `NEED_ACTIVATION`
    (`flash/translate.rs:29-41`). Methods reached only through `newfunction`
    are never translated [source].
11. Stale text:
    - `CONTEXT.md:61-64` and `docs/architecture.md:44` describe the removed
      coroutine state-machine lowering as present.
    - `harlowe/translate.rs:89` is an orphaned doc comment ("Nesting depth of
      closure bodies being lowered.").
    - `docs/targets/sugarcube.md` does not say that `require_inert_body`
      refuses any executable `<<timed>>`/`<<repeat>>` body.

    [source]

## 7. Open questions for the owner

- **Lexical nesting.** May the IR represent lexical nesting (3.1)? Or must
  closures stay flat lifted functions with explicit environments (3.2-3.4)?
  This decides how much re-sugaring the TS backend does, and how much
  closure conversion each native backend repeats.
- **Closure value type.** Is a closure value `Function(sig)` with a hidden
  environment, or a type that exposes it (a pair, a nominal record, a sum)?
  This interacts with the open question of type parameters on `FunctionSig`
  (`TODO.md:194-197`).
- **Shared mutable captures.** Are they represented by a new cell or
  reference type, by records, or by lexical nesting?
- **Inlining known callbacks.** Is 3.6 (inlining known higher-order callees
  such as `withInstances`) wanted as a general mechanism, given that it covers
  only non-escaping callbacks?
- **Source semantics.** The facts marked [unverified] in §2 need primary
  sources before a frontend relies on them: GML function-literal capture, AS3
  activation and loop capture, Harlowe temp scoping, SugarCube `<<capture>>`,
  and ES binding semantics.
- **Coroutines.** Do they share the closure representation, or get a
  separate one?
