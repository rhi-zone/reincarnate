# Exceptions

**Status: design only. Not implemented.**

Provenance markers:

- **[user]**: stated by the project owner.
- **[source]**: a fact about a source engine or target, with its citation.
- **[derived]**: follows from the requirements by the argument given.
- **[unverified]**: an external fact not yet checked against a primary source.
- **[speculation]**: an inference that no source or stated argument
  establishes.

## 1. Requirements

Source errors are observable behaviour and must be preserved [user, CLAUDE.md
Law 3]. The sources differ in six respects [source]:

- **What raises.**
  - Explicit raise of any value: AVM2 `throw`, ES, GMS 2.3+ `throw <expr>`,
    TJS2, Lua `error`, Python `raise`.
  - Explicit raise restricted to a type: Java and CLI (`Throwable`/object).
  - Runtime faults, for example:
    - GML: a string operand to `-`, `/` or `mod`; `mod 0`; `div 0`; an array
      read out of bounds (secondary evidence: GameMaker-HTML5
      `Function_Maths.js`, `yyVariable.js`; the VM's behaviour is what
      bytecode input determines, see §4 item 1).
    - AVM2: TypeError #1009 and #1034, ReferenceError, Vector RangeError.
    - Java and CLI: NPE, integer divide by zero, a failed cast.
    - VB6: errors 6, 9, 11, 13 and 91.
  - Resource exhaustion: stack overflow (AVM2 #1023, Java), out of memory, and
    the AVM2 script timeout (#1502). The timeout is checked at backward branches
    (avmplus `Interpreter.cpp:204-216`).
- **What catches.**
  - Catch-all: GMS 2.3+, ES, TJS2, Lua `pcall`.
  - Typed clauses tried in table order: AVM2 `exception_info`, Java exception
    tables, Python `except`.
  - CLI filters, which run in a first pass before any `finally` or `fault`
    block (ECMA-335 I.12.4.2.5).
- **Cleanup.** `finally` blocks, where an abrupt exit from the block replaces
  the exit already pending (ES5 §12.14). Compiled bytecode already contains
  `finally` in lowered form: as duplicated code, as one shared block entered
  through a `lookupswitch` on a return-address local (Falcon `abcgen.java`), or
  as `jsr`/`ret` subroutines (Java class files before version 51).
- **Stack data.** CLI `rethrow` does not change the stack trace (ECMA-335
  III.4.24). That `throw` resets it is [unverified]. `throw null` raises a
  NullReferenceException (III.4.31). AVM2 and ES capture the stack when the
  error is constructed. Python builds its traceback while unwinding
  [unverified].
- **Resumption.**
  - VB6 `Resume`, `Resume Next` and `On Error Resume Next` [unverified: from
    the VB6/VBA documentation, not read for this document]. Handler mode is
    frame state set at runtime. An error raised inside an active handler
    propagates to the caller. A `Resume` with no active error raises error 20.
  - Ren'Py continues at the next node.
  - SugarCube shows an inline error and keeps rendering the passage
    (sugarcube-2 `develop` `ba17b123`, `src/markup/parserlib.js:249-254`).
- **Uncaught behaviour** is engine-defined:
  - GMS 2.3+: `exception_unhandled_handler`, then the game ends.
  - AVM2 (Flash Player 10.1+): the player dispatches an `UncaughtErrorEvent`
    on `loaderInfo.uncaughtErrorEvents`, which game code can handle. The
    debugger player shows a dialog unless the handler calls `preventDefault()`;
    the release player shows none. Execution does not continue in the call
    stack that raised (Adobe AS3 reference, `UncaughtErrorEvent`). That the
    player keeps running later frames and events is [unverified].
  - QSP: the code stack is aborted.
  - Ink: `ForceEnd`.
  - GM8 / GMS < 2.3: the error can be ignored and the game continues. What
    value the faulting expression has after Ignore is unverified.

Each target expresses raising differently [source]:

- **Implicit propagation:** TS (any value) and Kotlin/Java (only `Throwable`;
  no generic `Throwable` subclasses, JLS 8.1.2).
- **Lua:** `error` and `pcall`. A string message gets a position prefix unless
  the level is 0.
- **Explicit in every signature:** Rust `Result`, and GDScript, which has no
  exceptions at all.
- **Native targets:**
  - Wasm `try_table` with typed tags.
  - LLVM `invoke` / `landingpad`.
  - Cranelift `try_call` and Swift SIL `try_apply` both make a raising call a
    block terminator with a normal and an error successor.

No target can resume at the instruction that faulted.

## 2. The model

### 2.1 Only calls raise

Every non-call op is defined only on a stated domain and never raises:
`GetField`, `GetIndex`, `Cast`, `TypeCheck`, `Load`, the aggregates, and the
core arithmetic builtins. A program must not reach a non-call op with an
operand outside its domain. These ops may raise:

- calls (`Call`, `CallIndirect`, `MethodCall`, `SystemCall`) to a function
  whose signature has a `raises`;
- `CoroutineResume`;
- the `Raise` terminator.

A source operation that can fault is an engine op: a call with a set of typed
overloads ([type-inference.md §2.6](type-inference.md)). Inference chooses the
overload, and the faulting behaviour is the IR body of the chosen overload:

- If the operand types make the fault impossible, the chosen overload does not
  raise.
- Otherwise the chosen overload is a check that either raises or returns its
  operand.
  - For a fault that depends on the operand's kind, the returned operand is
    refined: `Option(T) → T`, or `Float|String → Float` for GML `-`.
  - For a fault that depends on the operand's value (`div 0`, `mod 0`, an
    out-of-bounds index), the returned operand keeps its type, because the type
    language has no non-zero or in-bounds types.

Two consequences follow:

- The op that follows uses the value the check returns. That data dependency
  keeps any pass from moving the op above its check.
- Check placement follows type-inference §4.3.

`Cast` is total under this model. The current `CastKind::Coerce` models AVM2
`coerce`, which raises #1034. That raising behaviour moves into an engine-op
check, and the `Cast` that follows the check is total.

Building the raised value is part of the check's body. Its type is declared by
the frontend's runtime: for example, the GMS 2.3 error struct, or an AVM2
`TypeError` instance. The reasons [derived]:

- **Law 2.** Which operations fault is engine knowledge, and here it stays
  outside core.
- **Purity.** DCE `has_side_effects` and the linear emitter's `is_deferrable`
  stay correct, because the ops they treat as pure really are pure.
- **Law 1.** Every fault is visible to the backend as a call. None is left to
  a target-native fault, such as JS `null.x` or a Rust out-of-bounds panic.

The GML read-before-write fault waits on type-inference §9 item 2: whether
reading an unset field gives an error, `undefined` or `0` depends on the
version, and that is unverified. The fault also needs an IR representation for
an unset slot, which does not exist (`mem2reg.rs:404-407`).

### 2.2 Control flow

Three terminators are added:

```
Raise(v)
Invoke { normal: (B, args), unwind: (H, args), exn: ValueId }
Unreachable
```

- **`Raise(v)`** leaves the function abnormally with the value `v`.
- **`Invoke`** ends a block whose last instruction is a may-raise op. The
  instruction stays in `block.insts`, so it has only one home.
  - The instruction's results are defined on the normal edge, and `exn` (the
    raised value) is defined on the unwind edge.
  - A use of either is valid wherever its edge dominates the use, as with
    LLVM `invoke`. That includes that edge's own `args`, and the target's body
    when the target's only predecessor is that edge.
  - The validator checks edge dominance.
  - Every edge passes explicit arguments, one per target parameter, so the
    passes that pair parameters with arguments by index stay valid. Those passes
    are `cfg_simplify::eliminate_trivial_params`, `merge_blocks` and
    `remove_branch_arg_at`.
  - Matches that end in `_ => {}` would silently skip the new variant. These
    are in `util.rs` (e.g. `append_branch_arg_for_target`) and in mem2reg, and
    they have to become exhaustive.
- **A may-raise call that is not an `Invoke`** propagates to the caller. When a
  `throw` is caught in the same function, the frontend emits it as a `Br` to
  the handler, unless the CLI two-pass rule (§2.3) applies.
- **`Unreachable`** follows every call to a function whose return type is
  `Never` (§2.4). A validator enforces this, so the CFG never claims
  reachability that does not exist.

The unwind edge has to be part of a terminator rather than a per-block
annotation [derived]. Before mem2reg runs, a store in the middle of a block
followed by a raising call would give a handler fixed at block entry the stale
value. Each `Invoke` edge instead carries the values reaching that raise point.

With the edge in place, existing passes handle it like other branches:

- `branch_targets`, the dominator computations, mem2reg (reaching defs at
  block exit) and DCE reachability all see it as an ordinary edge.
- Post-dominators treat `Raise` and `Unreachable` blocks as exits.

### 2.3 What the frontend lowers

The IR has no typed catch, `finally`, filter, or resume primitive. Each
frontend lowers these constructs into `Invoke`, `Br`, `Switch`, `TypeCheck`
and `Raise`:

- **Typed clauses.** A handler tests each clause in table order with
  `TypeCheck`. If no clause matches, it falls through to `Raise(v)`, or to a
  `Br` to the enclosing handler.
- **`finally`.** Each compiled form maps directly to IR:
  - the cleanup code duplicated on every exit;
  - a shared block entered through a `Switch` on a continuation local (the
    Falcon `lookupswitch` form);
  - `jsr`/`ret` subroutines, lowered the same way as the shared block.
  An abrupt exit from the cleanup is an ordinary `Br`, `Return` or `Raise`
  that replaces the pending exit.
- **Stack data.** `Raise` never changes the value it raises. Anything the
  source does to a raised value at the raise point is a runtime call emitted
  by the frontend before `Raise`. Two cases:
  - recording stack data, for each source raise that records it (CLI `throw`
    if it resets the trace, but not `rethrow`);
  - CLI's `throw null` check.
- **AVM2 handler entry** clears the scope stack. The frontend rebuilds the
  scope stack at the handler; the IR needs no support for this.
- **VB6.**
  - The handler mode (`GoTo L`, `Resume Next`, off) and the "handler active"
    flag are frame locals, set when `On Error` statements execute.
  - Every may-raise call is an `Invoke`, and a statement can contain several.
    Its unwind target sets `Err` (on `rt`, Law 5) and then dispatches on the
    frame locals:
    - `Resume Next` mode: go to the next statement;
    - `GoTo L` mode: go to `L`, passing the statement index;
    - off, or a handler already active: `Raise`.
  - `Resume` and `Resume Next` inside a handler are a `Switch` on the
    statement index.
    - The `Switch` default, reached when no error is active, raises error 20.
    - `Resume`, `Resume Next` and `Exit Sub` clear `Err`.
    - A handler in a caller that resumes re-runs that caller's call statement,
      which follows from the same lowering.
- **CLI filters.**
  - Whenever filters exist, the frontend keeps every protected region on a
    handler stack on `rt`: typed catches, filters and `finally`/`fault`.
  - Every raise from CLI-sourced code goes through the runtime's raise
    function. That includes a local `throw` (no `Br` shortcut) and the
    runtime's own fault checks.
  - The raise function runs the first pass: it walks the stack, runs the
    filters, and selects a frame. Only then does it `Raise`.
  - Filters run against the frame's own locals, which they capture by
    reference.
  - A filter that raises means "continue the search" (ECMA-335 III.3.34). The
    raise function therefore runs each filter behind a barrier: an `Invoke`
    whose unwind target treats the filter as rejecting.
  - Handlers that were not selected re-raise without running the first pass
    again.
  - A bodyless primitive that raises natively skips the first pass. For a CLI
    source, each such primitive must be wrapped so that its raise also goes
    through the raise function.
  - This uses ops the IR already has. Whether Silverlight-era C# can contain
    filters at all is unverified (VB.NET `When` can).
- **`pcall`-style catching** is an `Invoke` whose two targets build the
  `(true, …)` and `(false, v)` results.
- **Recovery points inside translated code.** The frontend puts an `Invoke` to
  the runtime's recovery function at each point where the source runtime
  catches. For SugarCube that is each macro; for Ren'Py, each node.
- **Errors that do not raise**: Inform 7 run-time problems, Ink warnings, and
  the GM8 Ignore path. Each is a call to a runtime reporting function that
  returns normally. Its result for GM8 is unverified.

### 2.4 Types

A raised value is an ordinary value with an ordinary type. There is no
universal exception type.

- **`FunctionSig.raises: Option<Type>`**, carried by `Type::Function`, gives
  the type of the values that can leave the function abnormally.
  - It is a solver location like a return type: its candidates and choice
    follow type-inference §4.4.
  - Its producers are the function's `Raise` values and the `raises` of its
    may-raise calls that are not `Invoke`s.
  - Bodyless functions (backend primitives, external code) declare `raises` in
    the runtime contract (`runtime.json` gains the field).
  - A `CallIndirect` through a `Value` callee raises `Value`.
  - A higher-order function's `raises` may be a type parameter
    (type-inference §4.6).
- **Subsumption** extends type-inference §3:
  - `None ≤ Some(E)`;
  - `Some(E1) ≤ Some(E2)` when `E1 ≤ E2` (covariant, like a return type);
  - `Never ≤ τ` for every `τ`;
  - an override's `raises` must be ≤ the `raises` of the method it overrides.
- **Propagation edges admit subsumption only.** A raise that propagates through
  a plain call has no place to put a conversion, so the callee's `raises` must
  be ≤ the caller's.
- **Fixed contracts.** Where an engine contract fixes `raises` (a runtime
  method a game class overrides, or a callback parameter such as the listener
  of `addEventListener`), the game function is checked against the contract
  like any other override or argument.
  - A game function that raises more than the contract allows is a source
    behaviour the contract must declare. It is fixed by correcting the
    contract, never by dropping the raise.
- **The handler parameter** is the parameter of `H` that receives `exn`. It is
  an ordinary location whose producers are:
  - the `raises` of each `Invoke` that unwinds to `H`;
  - the value passed by each `Br` that targets `H`.
  
  A typed clause on a `Value` payload is `TypeCheck` (a bool) followed, on the
  true edge, by the checked `Value → T` projection of type-inference §4.3. A
  parameter that stays unresolved is reported as RC0006.
- **`Type::Never`** is added to the type language of type-inference §3, with
  one new candidate rule in §4.4: a function's return location gets candidate
  `Never` exactly when no `Return` is reachable in its CFG.
  - Examples are a runtime raise helper and the CLI first-pass raise function.
  - A call to such a function is followed by `Unreachable`.
  - Without the rule, that location has no producers and no consumers, so §4.4
    gives it no candidate, and §6 would report it as an error. The new rule is
    what takes it out of that error.

### 2.5 Constraints on core passes

- **Ordering.** A may-raise call must not move past a store, an observable op,
  or another may-raise call. The linear emitter's current permission to move a
  call past a later call or store (`linear/mod.rs`, module doc) becomes
  invalid.
- **Inlining.** Inlining at a plain call site keeps every `Raise` as a
  `Raise`. Inlining at an `Invoke` site has to rewrite the callee:
  - each `Raise(v)` becomes a `Br` to `H` with `v`;
  - each may-raise call that propagates becomes an `Invoke` to `H`, which
    splits the block;
  - the site's normal edge becomes the callee's `Return`.
  The current single-block splice (`inline.rs:196`) does none of this, so it
  has to skip `Invoke` sites until it does.
- **Coroutines.** `CoroutineResume` raises the coroutine function's `raises`.
  `Type::Coroutine` carries that type for dynamic resumes.

## 3. Targets

| Target | `Raise` | `Invoke` | Plain may-raise call |
|---|---|---|---|
| TS | `throw` | `try`/`catch` (region recovered) | implicit |
| Kotlin/Java | `throw` (wrapped if not a `Throwable`) | `try`/`catch` | implicit; Java gets `throws` clauses derived from `raises` for checked source classes |
| Lua | `error(v, 0)` | `pcall` over a closure of the region | implicit |
| Rust | `return Err(v)` | `match` on the call's `Result` | `?` |
| GDScript | return an error result | branch on the call's result | explicit check and return |
| Wasm | `throw $tag` | `try_table` | implicit |
| LLVM | runtime throw | `invoke` / `landingpad` | `call` |

- **Region recovery.** Region-based targets (TS, Kotlin/Java, Lua) need the
  structurizer to recover each `try` region: a single-entry region whose
  may-raise exits all unwind to the same `H`. A region it cannot recover is
  refused, as an irreducible one is.
- **Finally recognition.** Recognising `finally` in either compiled shape is
  emit quality, not semantics.
- **Direct lowering.** The `Invoke`-based targets lower the edge directly.
- **GDScript results.** GDScript has no generics, so the result form follows
  the GDScript presentation rule of type-inference §9 (a base class or
  `Variant`).

## 4. Open questions

Items 2 to 4 cannot be derived from the requirements. Item 1 records what the
input determines. For items 2 to 4, the findings ask whether a most-general
answer exists: one that subsumes every alternative, so that choosing it loses
nothing any alternative keeps. Sources read:

- avmplus `858d034a` (paths below are relative to its root);
- the AVM2 overview, via the Wayback copy (the adobe.com link returns 404);
- the Adobe AS3 reference, read through a summarising fetch, so its quoted
  wording is close but not exact;
- the GameMaker manual and the GM8 manual PDF;
- GameMaker-HTML5 `60e51be5` (`scripts/…`), as secondary evidence only (item
  1);
- sugarcube-2 `develop` `ba17b123` (`src/…`) and Harlowe `v3.3.8` (`js/…`).

avmplus is not Flash Player. The handlers for stack overflow, timeouts,
uncaught errors and out-of-memory are host code, and the Player's host code is
not public.

1. **Which runtime's behaviour the input determines.** Law 3 says "the
   source runtime". What the input determines:

   - **GameMaker bytecode input: the VM runner.**
     - The manual: "The VM (Virtual Machine) target uses a generic runner for
       each platform and then interprets the code for your game", while YYC
       "generates C++ code from your GML code, before using the target's C++
       compiler to compile it into native code" (manual, *Compiling*). YYC
       packages "use machine code instead of interpreted code and a runner
       (which is what the GameMaker VM compile uses)" (manual, *YoYo
       Compiler*).
     - YYC builds have an empty CODE chunk. A corpus scan found this for
       riskofrain and momodora, and the datawin crate reads a zero-size CODE
       chunk as YYC (`crates/formats/datawin/src/chunks/code.rs:95`).
     - So a `data.win` whose CODE chunk holds bytecode is VM input, and
       neither YYC nor HTML5 is a candidate [derived]. No primary source
       states in one sentence that the data file carries the VM's bytecode;
       that wording comes from TCRF, a secondary source [unverified].
     - The HTML5 runner source stays as secondary evidence only. Where this
       document cites it for GML behaviour, the VM's behaviour is the fact
       that matters, and it may differ.
     - Exact VM error strings have no primary source. The manual lists the
       struct fields (`message`, `longMessage`, `script`, `stacktrace`, and
       `line` in current versions), not their formats. The examples in a
       third-party README (KeeVeeGames/Exception.gml) are [unverified].
   - **GM8:** "Abort on all error messages" is a game setting (GM8 manual,
     *Error options*), so it can be derived from the input.
   - **Flash: both the release and the debugger player are supported** [user,
     2026-10-18]. The SWF does not record which player ran it. Whatever
     differs between the two has to be reproducible for each. What differs
     [source]:
     - **Message text.** A release build gives `message` as `"Error #NNNN"`.
       A debugger build with a debugger present appends `": "` and localized
       text in the player's language (`AvmCore::getErrorMessage`,
       `core/AvmCore.cpp:1815-1843`; `formatErrorMessageV`, `:1998-2032`).
       Whether the shipping debugger player always has a debugger present is
       [unverified].
     - **`getStackTrace()`.**
       - The flag `bugzilla619148`, set for SWF ≥ 18
         (`core/AvmCore.cpp:5995-5998`), makes it return a trace. Without the
         flag it returns null unless the build is a debugger build with a
         debugger attached (`core/ErrorClass.cpp:49-72`).
       - Adobe's reference states the gate by player version instead (11.4
         and earlier return null in release players). Which gate the
         shipping Player uses is [unverified].
       - Frames carry `[file:line]` only with a debugger attached
         (`core/Interpreter.cpp:1087-1110`).
     - **The uncaught-error dialog**, shown only by the debugger player (§1).
     - Frame names also depend on the avmplus host setting
       `config.methodNames` (`core/MethodInfo.cpp:975-1053`). Its value in
       either shipping player is [unverified].

     How the player variant is selected for a given translation is open
     (item 9).
   - **Twine: the browser's JS engine is the environment.**
     - SugarCube expressions are JS, and a native JS error's text reaches the
       player. SugarCube puts `ex.message` verbatim into inline errors
       (`macro/macros/script.js:31-36`, `markup/parserlib.js:249-254`).
       Harlowe puts `String(e)` into the explanation of a `<script>` error
       (`section.js:1543-1561`). In both, the alerts for uncaught errors
       include `error.stack` (SugarCube `lib/alert.js:82-99`; Harlowe
       `harlowe.js:20-66`).
     - That text is a function of the JS engine running the story, and stack
       formats differ by engine (SugarCube `lib/alert.js:1-17` lists five).
       The source's behaviour is therefore the behaviour under whichever
       engine runs it [derived].
     - On a TS target in a browser, the same engine exists at run time. The
       emitted program gets that engine's text only where it performs the
       same native operation, on values and names the message includes, as
       the source did [derived]. §2.1 instead routes every fault through an
       engine-op check and leaves none to a target-native fault. A check
       that raises keeps the engine's text only if it obtains that text from
       the engine.
     - On a native target there is no JS engine. The text has to be
       reproduced, and each JS engine has its own [derived].

2. **How stack data is produced.** Several sources put source script names and
   lines into observable values:
   - GMS `longMessage` and `stacktrace`, and AVM2 `getStackTrace()`;
   - any print of a caught error, `string(e)` included.

   Law 3 requires real stack data wherever a raised value that carries it can
   reach a consumer that observes it. The call graph together with those
   consumers determines which functions need tracking; that much is derivable.
   The target's native stack names emitted functions, not source ones. Two
   mechanisms work; neither is preferred:
   - **(a) Explicit tracking on `rt`.** The frontend emits a frame push, a pop
     on every exit (including an unwind cleanup `Invoke` in every function a
     raise can cross), and an update of the current line for each statement.
     It is portable and expressible in IR today. It costs a call per
     statement, and it changes the shape of every function.
   - **(b) Per-backend mapping from native frames to source frames**, using the
     spans in the IR (source maps, or debug info on LLVM). It adds no code to
     translated functions. It depends on each target's stack format, which is
     non-standard in JS, and inlining has to keep the frame mapping intact.

   **Findings: (a) is most general in fidelity, not in cost.** Every stack
   value (b) can produce, (a) can produce too [derived]. (a) can also produce
   values (b) cannot:
   - **Frames with no native counterpart:**
     - GML event frames such as
       `gml_Object_obj_X_Step_0 (line 8) - <source line>`. This format comes
       only from a third-party README [unverified].
     - AVM2 initializer frames, printed as `Type$init` and `Typecinit`
       (`core/MethodInfo.cpp:506-511`).
   - **Source limits and timing:**
     - AVM2 shows at most 64 frames (`core/StackTrace.h:285`).
     - AVM2 captures the trace at construction (`core/ErrorClass.cpp:36-46`).
   - **Every target**, including those without a usable native stack.

   Where (b) fails:
   - **JS stack formats differ by engine.** SugarCube's own comment lists five
     prolog formats (`lib/alert.js:1-17`).
   - **JS truncates traces.** V8 keeps 10 frames by default [unverified].
     Raising `Error.stackTraceLimit` changes a setting shared by the whole JS
     realm, which conflicts with the no-global-state rule [derived].
   - **Frames have to be repaired.** Inlining, frontend-introduced helpers and
     runtime dispatch frames each need hiding or remapping.
   - Where stack data is observed, each of these failures changes behaviour,
     so it is an equivalence failure rather than a quality issue [derived].

   What (a) costs:
   - a call per statement, and a changed shape for every tracked function;
   - possibly most of the program. If the source's own uncaught-error display
     counts as an observer, nearly every function that can raise needs
     tracking. Examples are GMS `longMessage` in its crash dialog, and
     SugarCube's `window.onerror` alert, which shows `error.stack`
     (`lib/alert.js:82-99`). Whether such displays count is a scope decision.

   What has to be reproduced follows from item 1:
   - GameMaker bytecode input (the VM): `stacktrace` and `longMessage` carry
     script names and lines; their exact format has no primary source.
   - Flash, for each player variant:
     - Release: for SWF < 18, `getStackTrace()` is null, so nothing needs
       tracking. For SWF ≥ 18 its frames carry method names and no
       `[file:line]`.
     - Debugger with a debugger attached: frames also carry `[file:line]`.

   The trade-off is fidelity everywhere with (a), against no added code with
   (b) on targets where (b) is exact. Whether any target is exact for (b) is
   [unverified].

3. **Resource exhaustion.** Stack depth, memory limits and the AVM2 script
   timeout are observable faults, but they are determined by the original
   runtime's frame sizes, heap, and wall clock. They are not determined by the
   program's input. Whether Law 3 covers them is a scope decision:
   - if it does, the IR needs explicit depth, allocation and timeout
     accounting;
   - if it does not, a target-native exhaustion fault reaching a source
     handler is a stated divergence.

   **Findings: no most-general answer, because the source is not
   deterministic here.** What the sources do [source unless marked]:
   - **AVM2 stack overflow (#1023).**
     - The check compares a native stack address with `minstack`, a limit the
       host sets (`core/AvmCore-inlines.h:84-100`). It runs at method entry in
       the interpreter (`core/Interpreter.cpp:737`) and in the JIT
       (`core/CodegenLIR.cpp:1751-1756`).
     - Native frame sizes differ between interpreter and JIT, so the depth
       reached varies by execution mode and platform [speculation].
     - avmshell throws it as an ordinary catchable error
       (`shell/ShellCore.cpp:79-103`), and Adobe's reference catches
       `StackOverflowError`.
     - Whether the Player also enforces the SWF `ScriptLimits` recursion depth
       is [unverified].
   - **AVM2 script timeout (#1502).**
     - The interpreter checks it only at backward branches (`branchCheck`,
       `core/Interpreter.cpp:204-216`). The JIT checks only when the host
       enables interrupts (`core/CodegenLIR.cpp:2624-2640`).
     - The handler is chosen by the loop-header offset, not by the branch
       instruction (`SAVE_EXPC_TARGET`).
     - The first timeout is catchable. avmshell then throws #1503 as an
       `EXIT_EXCEPTION`, which no AS3 handler matches, `finally` included
       (`core/AvmCore.cpp:2826-2832`, `shell/ShellCore.cpp:111-131`).
       Adobe's reference describes the same two-stage pattern.
     - The Player's grace period, and whether its second error is #1502 or
       #1503, are [unverified].
   - **AVM2 out of memory.**
     - General heap exhaustion aborts the process, and is not an AS3
       exception (`MMgc/GCHeap.cpp:2662-2700`).
     - A few native sites throw a catchable MemoryError #1000: ByteArray,
       AMF serialization, and hashtable growth past `MAX_CAPACITY`
       (`core/ByteArrayGlue.cpp`, `core/AvmSerializer.cpp:1054`,
       `core/avmplusHashtable.cpp:246-251`).
     - The hashtable case is deterministic [derived].
   - **GameMaker.**
     - The manual lists stack overflow as an engine error that results in a
       program crash (Runner Errors page). Whether the VM lets a GML `catch`
       receive it is [unverified].

   Because the source's own behaviour is a set (depth by mode, timing by
   machine), equivalence needs a definition for this case. This document has
   none. One candidate is "the emitted program's behaviours are a subset of the
   source's" [speculation; not an owner rule].

   If exhaustion is in scope:
   - Every call can overflow. Every function's `raises` then includes the
     overflow type, every call is may-raise, and the §2.5 ordering constraints
     apply to all calls [derived].
   - The timeout raises at loop back-edges, which §2.1 cannot express without
     an engine-op call at every back-edge (item 5).
   - The second, uncatchable timeout needs unwinding that skips handlers
     (item 6).
   - Any limit chosen is still only one member of the source's set.

   If exhaustion is out of scope:
   - A target-native fault, such as a TS `RangeError`, can reach a translated
     catch-all whose parameter is typed from `raises` (§2.4).
   - That parameter then holds a value outside its type. This breaks §2.4
     typing and the no-casts rule at that point, unless every catch-all
     filters foreign values [derived].
   - "A stated divergence" understates this.

   Scope can be decided per kind (overflow, timeout, out-of-memory) and per
   engine. Each kind has its own cost, and the deterministic kinds are the
   cheapest to cover [derived].

4. **Presenting the payload at an untyped target catch.** A TS `catch`
   variable is always `unknown`. Kotlin/Java can only catch `Throwable` and
   cannot test a generic type. Casts are forbidden (Law 4). The legal options
   are:
   - **(a) A narrowing guard that rethrows when it does not match**
     (`if (!(e instanceof T)) throw e`). It is free for class types. For
     unions, structs, arrays and functions it needs a structural check that a
     human port would not write, and it cannot test a type parameter.
   - **(b) One non-generic wrapper class per raise type**, whose `instanceof`
     check narrows soundly. It is idiomatic in Kotlin. In TS it changes the
     thrown value, so every runtime primitive that throws or catches has to
     agree on the wrapper. It also cannot handle a `raises` that is a type
     parameter.
   - **(c) Monomorphising** functions whose `raises` is a type parameter, so
     that (a) or (b) applies. It duplicates code, and it waits on decision D5
     (type-inference §9 item 5). Until D5 is decided, inference does not
     duplicate functions.

   Two CLAUDE.md requirements meet at this target limitation: no casts, and
   output that reads like a skilled human port. The owner's "whatever's
   idiomatic" (type-inference §9) does not decide between (a) and (b), because
   both are idiomatic for class payloads and neither is for structural ones.
   The trade-off is the owner's to make.

   **Findings: no most-general answer.** (a) and (b) each lose something the
   other keeps, and neither handles a type parameter [derived].
   - **(a) loses:**
     - It cannot separate union members that share a runtime representation.
       For example, `Int | Float` is `number` in TS for both.
     - A structural check can mistake a foreign value for a payload. A JS
       `RangeError` has a `message` field, so it matches a struct with one
       (Q3).
   - **(b) loses:**
     - The thrown value's identity, wherever a runtime primitive or browser
       hook reads the thrown value directly. For example, SugarCube's
       `getErrorMessage` reads `.message` (`util/geterrormessage.js`), and
       `window.onerror` receives the thrown value.
     - Output quality for class payloads, which (a) handles at no cost.
   - **(b) keeps:**
     - sound narrowing for every non-parametric type;
     - a clean split between source payloads and foreign values: anything
       that is not a wrapper is foreign.

   Kotlin already needs (b) for payloads that are not `Throwable` (§3 table),
   so the open choice is mainly TS [derived].

   The option list may not be exhaustive [speculation]. A runtime type test
   passed as an extra parameter would cover a type-parameter `raises` without
   duplicating functions, at the cost of that parameter. This document has not
   examined it.

5. **Raises at points that are not calls.**
   - The AVM2 script timeout is raised at backward branches, and the handler
     is chosen by the loop-header offset (Q3).
   - §2.1 allows only calls to raise. This can be expressed only by having the
     frontend insert an engine-op call at every back-edge, which §2.3 does not
     describe [derived].
   - Whether that is done follows Q3.

6. **Unwinding that skips handlers.**
   - AVM2's second timeout is an `EXIT_EXCEPTION` that no AS3 handler
     matches, including the catch-any handler a `finally` compiles to (Q3).
   - Every `Invoke` unwind edge receives everything raised, so neither form
     below is described yet [derived]:
     - a check at the start of every handler that re-raises an uncatchable
       value, which also changes every handler parameter's type; or
     - a `Never` abort that does not unwind. TS cannot stop a call stack
       without throwing through the emitted `catch` and `finally` blocks.
   - Related cases may or may not need the same mechanism; that is undecided:
     - GMS ends the game after `exception_unhandled_handler` returns (manual,
       `exception_unhandled_handler`);
     - MMgc aborts the process on heap exhaustion (Q3).

7. **Target-native faults as source behaviour.**
   - §2.4 assumes the raised values are exactly those from `Raise` and from
     declared `raises`.
   - In SugarCube, expressions are JS, so a native JS error (a `TypeError`
     from a property read on `undefined`, for example) is source behaviour.
     SugarCube's macro handler catches it and shows its text inline (item 1),
     and story JS can catch it with `try`/`catch`.
   - The set of such faults, and their text, is the JS engine's, not the
     program's (item 1) [derived].

8. **Raising into a coroutine.**
   - Only `CoroutineResume` raising outward is modelled (§2.5). A raise
     injected into a suspended coroutine, as with a generator's `throw`, is
     not.
   - Whether any planned source needs it is [speculation].

9. **Selecting the Flash player variant.** Item 1 supports both the release
   and the debugger player, and the SWF does not record which one ran it. How
   the variant is selected for a translation is not decided.
