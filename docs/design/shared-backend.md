# What every backend builds on

**Status: [step 1](#_7-build-steps) is implemented. The rest is design only.**

Two things that every backend needs and none should decide for itself: a meaning for each IR operation
the type checker refuses today, and a typed syntax tree between the checked IR and the backends. GameMaker
instances, `with` and `new` are designed separately; [§4](#_4-needed-from-the-gamemaker-instance-design)
says what this design needs from them.

Words such as "engine array class" or "raise terminator" describe a thing; they are not proposed names.

Provenance markers:

- **[source]**: read from a primary source, cited.
- **[measured]**: observed by running it.
- **[derived]**: follows from the requirements by the argument given.
- **[unverified]**: not checked against a primary source or by running it.

Sources: avmplus is `adobe/avmplus` at `858d034a`; Harlowe is 3.3.8 (`js/internaltypes/varref.js` is
identical in 3.3.5); ECMA-262 is the living draft at tc39.es read on 2026-12-25; GameMaker is the
real runners ([gamemaker-runner-probes.md](../gamemaker-runner-probes.md)). Paths under `crates/` are those of
`45980fbd`.

## 1. Calls

- **There are no system calls.** Every target is a declared function with an id and a typed signature,
  called by the ordinary call operation. The engine's runtime object is an ordinary first parameter.
- **Each function states how it is implemented**, one of:
  - an IR body;
  - a core primitive, from a closed list that every backend matches exhaustively;
  - an abstract method. It comes with the class hierarchy in step 5: until then nothing dispatches, so there is
    neither such a function nor a call that dispatches from one;
  - an external function, of the runtime library or the target. A backend that lacks it refuses the program and
    names it.
- **An external function whose signature is not fully known is declared with an unresolved type** at that place. The
  checker refuses a call of it and names it. Such a type says that nobody knows the type, so type inference must not
  settle it from the calls.
- **A runtime configuration says where each external function is**: a method of its first argument, or a function of
  the target's global scope. So the IR name of a function says nothing about the target.
- **A method call names a function, not a string.** It either calls exactly that function
  (`super.hit()`) or dispatches from that declaration by the receiver's class.
- **Methods of strings, numbers and arrays** are runtime functions that take the receiver as an argument.
- **A function held in a value** is called without a `this`. SugarCube called such methods by name; a method whose
  receiver has no known type is refused now, because no call passes a `this`.

| Engine | Change |
|---|---|
| SugarCube, Harlowe | `Output.text` and the like become declared runtime functions. `Engine.typeof`, `not` and `math(name, ..)` become typed operations or one function each. |
| Flash | A call on a typed receiver dispatches, a super call is exact, an unresolved receiver is refused. |
| GameMaker | Builtins already are function ids. A call of a function held in a variable stays indirect. |

## 2. Operations that can fail

Array and map reads, checked casts, uses of a value that may be null, and integer division state what
happens when they fail:

- **give this value**, or
- **raise the error that this function builds from these arguments**.

No operation has an undefined case, and the IR has no default, because every engine differs.

An index is an `Int(32)`. Turning a fractional, 1-based or from-the-end index into one is the frontend's job.

A write states two outcomes:

- **a negative index** raises;
- **an index past the end** raises, or appends when it equals the length and raises beyond it, or grows the
  array and gives the skipped elements a stated value.

A write that does anything else is not this operation; see [§2.2](#_2-2-arrays-that-hold-more-than-elements).

### 2.1 What the engines do

| Array | Read outside | Write outside |
|---|---|---|
| GameMaker | An error [measured: all eight runners] | A negative index: an error. Past the end: grows, and the skipped elements are the number 0. In bytecode 15 and 16 an index of 32000 or more is another row (`a[32000]` is `a[1, 0]`). [measured: all eight runners] |
| AS3 `Vector` | RangeError #1125, "The index %1 is out of range %2." [source: `VectorClass-inlines.h:264-315`, `ErrorConstants.cpp`] | At the length of a vector that is not fixed: appends. Otherwise #1125. [source: `checkWriteIndex_*`, same file] |
| AS3 `Array` | `undefined` [source: `ArrayObject-inlines.h:31-48`] | Grows. The skipped elements are absent, not `undefined`. A negative or fractional index becomes a named property and the length stays. [source: `ArrayObject.cpp:444-540`, `:634-655`] |
| JavaScript (SugarCube) | `undefined` [source: OrdinaryGet, 10.1.8.1] | As AS3 `Array`. [source: array `[[DefineOwnProperty]]`, 10.4.2.1; only an array index changes the length] |
| Harlowe | An error, also for an element that a write skipped [source: `varref.js:611-653`] | Grows, and the skipped elements are absent. Position 0 and a fractional position are errors. A position further from the end than the array is long silently sets a named property, which the array's next copy drops. [source: `varref.js:80-86`, `:253-267`, `:476`, `:502-520`; `clone` is `[...value]`, `operationutils.js:140`] |

Details that a frontend has to carry:

- **GameMaker error texts** name the access and the variable: `Push :: Execution Error - Variable Index [3] out of range [3] -
  -5.a(100000,3)` in bytecode 17, `[0,3] out of range [1,3]` in 15 and 16, and other texts for `array_get`, `array_set` and nested arrays
  [measured]. So the function that builds the error receives more than the index and the length.
- **GameMaker, a variable that holds no array.** Reading an element is an error; writing one replaces the value with a new array
  [measured]. The write therefore changes the variable, not only an array.
- **GameMaker, bytecode 15 and 16.** Every array has rows of up to 32000 elements. A plain array is right only where the row is proven to be 0;
  elsewhere the engine's array class is used (§2.2).
- **AS3 `Vector`, fractional or negative `Number` index.** #1125 in a SWF of version 11 or later. Before that, a
  ReferenceError (#1069 on a read, #1056 on a write) unless the number is a whole one in range of an unsigned
  32-bit integer [source: `VectorClass.cpp:114-150`]. The write path passes the length plus one (or the length, if
  fixed) as `%2`, where an `int` index gives the length [source: `checkWriteIndex_d`].
- **AS3 `Vector`, setting the length of a fixed one:** RangeError #1126 [source: `ErrorConstants.cpp`].
- **AS3 `Array` of a sealed subclass:** a write that would add an element raises #1056 [source: `ArrayObject.cpp:474-609`].
- **AS3 `Array` and JavaScript reads** search the prototype chain, so `undefined` holds only while nothing sets an
  indexed property on `Array.prototype` or `Object.prototype`. The whole program is known, so the frontend refuses or
  handles a program that does.
- **Harlowe errors are values.** An operation evaluates all its operands, then returns the first error among them; the
  macro or expression then prints the error where it stood and the passage goes on [source: `operations.js:43-49`,
  `section.js:405-415`]. A raise caught at that boundary gives the same result only if the operands skipped by
  the raise have no effect (`(random:)` advances the generator). The frontend must evaluate those operands first,
  then test for the error.

### 2.2 Arrays that hold more than elements

An array with an absent element differs from one holding `undefined`. In JavaScript `forEach`, `in` and `for..in` skip it
[source: `HasProperty` in `Array.prototype.forEach`, 23.1.3.15]. In AS3 `in` and `for..in` skip it, but `forEach` visits it
as `undefined` [source: `ArrayClass.cpp:1432-1457`, `ArrayObject.cpp:746-783`, `:816-832`]. An array with a property named `-1` has state no plain
array of another target can hold.

**Decided:** a plain array is used where every index that reaches it is provably valid, and an array class of the engine's
own runtime elsewhere. For a write in AS3, JavaScript and Harlowe, "valid" means from 0 up to and including the length; in GameMaker a
plain array also takes a write further out, since the skipped elements are ordinary zeros, but in bytecode 15 and 16 only below 32000. The
alternative, plain arrays everywhere and a stop when it happens, breaks equivalence with the source.

- The choice is part of the array's type, not of one access: an array that can reach an access that is not proven has
  the engine's class wherever it flows [derived].
- The engine's class is ordinary IR, in the engine's runtime. Its element accesses are calls, so the core has no notion of an absent
  element.
- It can store far-apart indexes sparsely, so `a[1e9] = 1` need not allocate the range.
- How to prove an index valid is not designed. Until something proves it, the engine's class is the correct
  choice.

## 3. The rest of what the checker refuses

### 3.1 Raising and catching

- A terminator raises a value.
- A block may name a handler block, which receives the raised value. The edge to the handler leaves from the
  block's **start**, so the handler cannot use a value defined in the protected block.
- A local written in protected code and read in the handler stays a cell ([§3.3](#_3-3-cells-and-closures)).
- Inlining into a protected block gives the inlined blocks the same handler.

[exceptions.md](exceptions.md) §2 instead ends a block at every call that can raise, and lets only calls raise. This design
replaces both points. Ending the block splits each protected region apart, and three of the four targets (all but
Rust) then have to rebuild it. Letting other operations raise is what a stated outcome needs.

### 3.2 Values and conversions

- **Two empty types**, null and undefined. `Option(T)` is `T` or null. AS3 and JavaScript tell the two apart; GameMaker
  has undefined. An unset GameMaker variable can be an empty record type that the frontend declares.
- **A checked cast states its outcome.** AS3 `as` gives null; an AS3 coercion raises #1034.
- **Conversions are a closed list**, each with one mathematical definition ("truncate, then wrap to 32 bits"), which both
  constant folding and the backends follow. Targets disagree on their own: `1e10` to a 32-bit integer is 2147483647 in C# and
  1410065408 in JavaScript [measured].
- **Number to string is always a runtime function with an IR body.** C# and Rust print `-0` where JavaScript prints `0`,
  and C# prints `1E+21` where JavaScript prints `1e+21` [measured].
- **An array literal states its element type**, and its parts are "one element" or "all elements of".
- **A rest parameter is one parameter of type `Array(T)`**, and a call passes one array. So `array_concat` takes
  `Array(Array(T))`, and there is no spread operation.
- **Equality on any values:** the same alternative of the union, and equal scalars or the same object. Ordering is for scalars
  only.
- **The module states its string unit**: UTF-16 units (Flash, Twine) or UTF-8 bytes (GameMaker). It decides length, indexing
  and ordering.
- **Maps keep insertion order.** A C# `Dictionary` does not once a key has been removed [measured].

### 3.3 Cells and closures

- `Alloc` gives a cell. A cell can only be loaded, stored and captured, and each run of `Alloc` makes a new one, which is what a
  variable per loop iteration needs.
- Capturing a cell is capture by reference and capturing a value is capture by value, so there is no capture mode.
- Two closures made by one site are different objects. In C# two made from the same variables were the same object and equal
  [measured], so a program that compares functions needs a wrapper there.

### 3.4 Types

- **A type switch** gives each branch the narrowed value, and the checker verifies that every member is covered. All members of a
  union count as distinguishable; a backend whose own types cannot tell two apart adds a tag.
- **Named unions may contain themselves**, for data such as `(a: 1, (a: 2))`.
- **Type parameters** go by position, have no bounds, and calls give the arguments explicitly. Type arguments of classes
  follow.
- **Coroutines** state the types they are resumed with, yield and return. Resuming is a branch with an edge each for yielded,
  returned and not resumable.

### 3.5 State

Globals and static fields are fields of the runtime object, so several games can share a page.

## 4. Needed from the GameMaker instance design

1. The type of an instance value, and how "no longer exists" shows.
2. `with` as ordinary loops, or closures over cells.
3. `new` as "allocate with defaults, then call the constructor".

## 5. The typed tree

Built only from a checked module.

- **Types.** Node constructors compute the type from their operands, so an ill-typed node cannot be built. No node is an
  unchecked cast.
- **Representation changes are nodes**, such as `T` into a union or a class into its parent. Rust and C# have to print something
  for them.
- **References are ids** that carry the source name. One allocator hands out the printed names and takes each target's reserved words.
- **Evaluation is left to right, and no effect moves past another.** A value is inline where its place in the statement
  provably keeps the order, and named otherwise. Lua leaves operand order open, so it needs a mode that relies on none
  [unverified].
- **A match is on a local and is marked complete.** C# rejects an exhaustive switch on a field (CS8655) [measured].

What the present lowering (`crates/reincarnate-core/src/ir/effects.rs`, `ir/linear/emit.rs`) had to count to keep that
order:

- Raising and leaving the function are effects. Two operations that may raise do not swap.
- Naming a value is a write to that name. Values that share one name must not be live at the same time.
- An operand that may not run (`&&`, `||`, a ternary's arms) can only hold what may be skipped or was computed there. A
  rewrite that changes how many times something is evaluated needs it to be repeatable.
- A spread reads its array at its place in the argument list.
- The block arguments of one edge are one parallel copy.
- A captured cell can be read and written by any call after the capture.
- The parts of an assignment's target are evaluated before its value.
- The IR has to say which fields have accessors. It does not today, so a getter with effects can be reordered.
- A declaration has to say what an external function can do. It does not today, so each call of one counts as able to do
  anything, which costs names.

Facts computed once, for all backends:

| Fact | How | Needed because |
|---|---|---|
| Which functions raise | Fixpoint over calls. Overridable methods are decided as a group, and so are function types; external functions declare it. | Rust's return type changes |
| The raised type | One union for the program, in one wrapper | Rust propagates without converting |
| Captures | By value or a shared cell, and whether the cell outlives its scope | Rust needs a heap cell, the others a plain local |
| Class hierarchy | Parents, interfaces, overrides, all subclasses | Closed enums in Rust, `override` elsewhere |
| Constructor form | Whether the parent's constructor can come first | Otherwise allocate, then call an initializer |
| Coroutine state machine | Optional transform | Rust; and C#, whose iterators neither receive nor return a value |
| Dead stores, unused runtime parameters | Removed | Warnings are errors |
| Copies of generic functions per type | Optional transform | In C#, `T?` of an unconstrained `T` is not nullable: an empty `List<double>` gave 0 [measured] |

**Host services** are abstract classes declared in the IR and held as fields of the runtime object, so emitted code reads
`rt.text.appendText(s)`. Only scalars, strings, byte arrays and opaque host handles cross. A callback stays in the runtime and the
host gets an event number, because a host outside Rust's collected heap cannot safely hold a closure.

**TypeScript:** `a[i] ?? raise(..)` is a read with a stated outcome only if the element type has neither null nor undefined. Otherwise
the index is tested.

## 6. Evidence

`tests/lowering/` holds one program lowered by hand to TypeScript, C# and Rust: reads and writes with stated outcomes, catching with a
changed local, overriding, unions, a captured variable, two games side by side and a generator. All three compile under strict settings with
warnings as errors and print `expected.txt` [measured]. They show that the shapes above can be written well in each target. They are written for
that purpose, so their error texts and array rules are not claims about the engines; the table in §2.1 is.

```sh
cd tests/lowering
(cd typescript && tsc -p . && bun main.ts) | diff - expected.txt   # TypeScript 5.9.3
(cd csharp && dotnet run) | diff - expected.txt                    # .NET SDK 11.0.100, C# preview for unions
(cd rust && cargo run --locked) | diff - expected.txt              # Rust 1.99; 1.91 is too old for gc-arena 0.7
```

## 7. Build steps

1. **Calls by id.** Done. System calls and method calls are removed. TypeScript binds the declared functions to the present runtime files. Literal Twine text
   passes the checker.
2. **Values:** null and undefined, array literals, rest parameters, conversions, string unit.
3. **Raising, handlers and stated outcomes.** What GameMaker refuses only because the IR cannot raise can then be translated.
4. **Cells and closures.**
5. **The remaining types:** type switch, equality, named unions, type parameters, class hierarchy, map operations, coroutine
   operations.
6. **The tree and its analyses, with TypeScript moved onto it and the old path deleted in the same change.** With it comes a set of IR programs
   and their expected output that every backend must reproduce.
7. **C#, Kotlin and Rust, and the runtime of each engine rewritten as IR bodies, all in parallel.** The engines' runtimes do not depend on
   each other, so there is no order among them.

Until an engine's runtime is IR, a new target refuses that engine's games: about 4,600 lines of runtime exist only in TypeScript. Type
inference is separate and still required, since a value whose type is not known is refused.

Step 6 deletes the TypeScript backend's `lower.rs`, `rewrites/` and `emit/rewrites.rs`, and core's `ir/ast.rs`, `lower_output_nodes`, the
`Math.max` rewrite and `is_js_ident`. The syntax tree passes are rewritten over ids. Step 7 deletes the handwritten runtimes.

## 8. Not checked

- **Kotlin and Lua.** That they fit is inferred; nothing in `tests/lowering/` is written in either.
- **`sin`, `pow` and similar** may differ in the last digit between the targets and from the engines.
- **AS3 class values** held in variables should work as runtime objects with a factory function. Not tried.
- **Coroutines.** No frontend emits them, so §3.4 rests on the one generator in `tests/lowering/`.
- **Proving an index valid** ([§2.2](#_2-2-arrays-that-hold-more-than-elements)) has no design, so how often a plain array remains is unknown.
- **AS3 behavior is read from avmplus**, not measured in a Flash Player.
