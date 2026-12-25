# GameMaker instances in the IR

**Status: design only, written by an agent on 2026-12-25. Not implemented, not reviewed by the user.** What the runners do is measured where it says so; the rest is the agent's reasoning.

**Result:** use real object references, not numbers, with two distinct reference types. An id is a weak reference to an instance; `self` and `other` are the instance itself. Every runner I probed treats the two as different values, and at least one game relies on it. Hand translations of six pieces of game code pass `tsc --strict` and small behavior tests.

The probe scripts are in `gamemaker-instances/probes/` and their output in `gamemaker-instances/results/`. The scripts still hold the paths of the machine they ran on. The hand translations contain game code and are not in the repository.

## Fix or record first

1. **The recorded "instance_create returns a number" is wrong for bytecode 17.**
   - The harness converts each result to its own type (`conv.v.v`) before printing, and that strips the reference. I removed the instruction on 2023.8, 2024.4 and 2024.13, and `100001 number` became `ref instance 100001`.
   - The bytecode 17 rows of `docs/gamemaker-runner-probes.md`, and the TODO entries based on them, need rerunning. That includes the `handle.*` and `instance.field.*` rows.
   - On bytecode 15 and 16 an id really is a number.
2. **`scope_of_code` in `translate/variable_access.rs` is wrong.**
   - It treats the object's own index, or a parent's, as `self`.
   - With two instances, `obj_e.x` inside `obj_e`'s own event reads the *first* instance, and a write sets *all* of them. This held on bc15, 2022.9 and 2024.13.
   - A text search of 8 decompiled games finds 533 such accesses, 280 of them in nubbys. The result differs only when more than one instance exists.
3. **The runtime's `withInstances` misreads -1 and -2.** On the runners they mean self and other.
4. **`GMLObject.id` returns `this`.** That merges the two kinds of reference.

## What the runners do

Not every suite ran on every runner. Suite A (references) ran on all 8. The others ran on the runners named here or in the log names.

| Question | Behavior |
|---|---|
| Id, bytecode 15/16 | Plain number |
| Id, bytecode 17 | Reference. `+ - * / mod div`, negation and `"n"+id` raise errors. Ordering, equality with its number, truth tests, `real()`, `string()` and map keys work. |
| `self == id` | **False everywhere.** On 15/16 `self` is the number -1 (`other` is -2), resolved when used. On 17 it is the instance itself. |
| Object index | Number up to 2022.9, a reference from 2023.8 |
| `instance_destroy` | Runs Destroy (and CleanUp on 17) immediately, once only. Access through the id then fails at once, but code running as that instance keeps reading and writing its fields. On 17 a stored `self` also still reads. |
| `with` | List fixed at the start, newest first. New instances are not visited. **Ones destroyed or deactivated meanwhile still are.** No match runs the body zero times. |
| Event dispatch | Skips instances destroyed during the event, unlike `with` |
| `obj.x` | Reads the first instance; a write sets all. `obj.x *= 2` reads the first and writes that result to all. No instances is an error. |
| Deactivated instance | Not found by `instance_exists` or `with`, but still readable by id. `obj.x` skips it on bc16 and 2022.9, and includes it from 2023.8. |
| `noone.x` | Error. `with(noone)` runs nothing. |
| `t = all` | `t.x` reads one instance. `t.x = 5` sets all on 17 and fails on 15/16. |
| Unset field | Error naming the variable |
| `other` in Create/Destroy | The instance itself, not its creator |
| `instance_change` | Keeps id and fields |
| Room end | CleanUp (on 17) without Destroy; ids go dead |
| Structs (2024.13) | A struct never equals an id. Statics act like prototype fields: reads fall through, writes shadow. The base constructor runs first. Reading a missing field is an error. |

Schism shows why the two kinds matter. It sets `mom = self` in 23 places and `mom = id` in 37, and `obj_enemyClam` tests `mom == other`. That test only works for the first kind.

## How often games treat ids as numbers

- **Arithmetic on a value that can only be an id:** one case in 12 games. Undertale's `obj_dogboat_thing` has `depth = rman + 1`.
- **Variables:** of 3,141 assigned only instances, `noone` or constants at some site, 26 are also used as numbers somewhere. I read some of these in source; the rest look like reused names (`i`, `j`, `siner`) from variable names or false merges.
- **Common number-like uses:** comparison with -4, -1 or 0; `> 0` and `<= 0` on collision results; truth tests.

## Design

**Core gets these language-neutral additions:**
- A weak reference type, `Weak(T)`, with one operation that yields `T` or nothing.
- A terminator that fails with a source-level error.
- Allocation by `TypeId`.
- Type-case that narrows, and a test against a class value.
- Literal and unit types.
- Method tables with inheritance.
- Closures by `FuncId`.
- A field attribute meaning "may be unset; reading then fails."
- Class-level fields with instance fallback, for statics.
- Field access by a run-time string, for `variable_instance_get`.

**The GameMaker side builds on them:**
- **Objects.** Each object is a class whose parent is its GameMaker parent, and each event is a method. `event_inherited` is a direct call to the parent's method.
- **Ids.** `id` holds the instance's single weak-reference object, which also carries the number. Destroying the instance clears it.
- **Access through an id.** A generic GameMaker function with an IR body upgrades the reference or raises the engine's error, for example `target.live.x`. One upgrade serves until something could destroy the instance. A rough text count over 8 games puts that at about a third of accesses (11,520 of 33,701).
- **`self` and `other`.** The instance itself, with no check. On 15/16 a *stored* `self` stays the number -1.
- **Numeric use of an id.** An explicit conversion to its number on 15/16. On 17, the engine's error for the operators that refuse.
- **Number used as an instance.** Each literal in the union resolves statically: -1 is self, -2 is other, -4 is the error, and an object index is its first instance. An unknown number uses a lookup in that game's own registry.
- **`noone`.** It stays the literal -4 in a union such as `Ref<Target> | -4`, because bytecode cannot tell it from -4.
- **`with`.** An ordinary loop over the fixed list with its body inline. Outer locals, `break` and `exit` then work, which today's closures lose.
- **`obj.x`.** Read the first instance; write in a loop that fails when empty.
- **`instance_change`.** 48 calls, in deadestate, 12betterthan6 and undertale. Classes linked by a change share one class with a replaceable behavior object, so running code keeps its identity. Other classes pay nothing.
- **Structs.** Constructors become classes. A struct literal becomes a class per literal shape.
- **Per-game state.** The registry and instance lists belong to the game instance, so several games can share a page.

## Hand translations

- Undertale: battlebomb alarm
- 12betterthan6: targeting cursor (its first half)
- 10secninjax: shuriken trail
- Schism: clam and trap fairy (part of each)
- Mindwave: three-level constructor chain

Schism clam, as IR and as emitted code:

```
for b in snapshot(ClamBubble):          // b: Instance(ClamBubble)
  m = b.mom                             // Instance(Clam) | Weak(Clam) | -1
  typecase m { Instance(Clam) c if c is self -> …; else -> skip }
```
```ts
for (const bubble of this.world.all(ClamBubble)) {
  if (bubble.mom === this) { bubble.change++; … }
}
```

The fairy shows why upgrades cannot be merged across `instance_destroy()`: the code uses `host` again after its Destroy event has run.

## What inference must supply

1. Separate `Instance(C)` and `Weak(C)` through variables, arguments, returns, arrays and ds contents.
2. Keep number literals (-4, -1, 0, object indexes) as literals, not `Int`.
3. Key fields by the topmost class that writes them. Name-only merging caused nearly all my false mixes.
4. Split variables by live range, because games reuse `var` names.
5. Prove which fields are set before they are read.
6. Track which calls can destroy an instance, to share upgrades.
7. Narrow after `instance_exists`, comparison with a literal, and `> 0`.
8. Refuse any use that some member of the union does not handle.

## Build order

1. Correct the harness and rerun its bytecode 17 rows.
2. Fix the own-index rule.
3. Add the core types and operations with checker rules.
4. Generate object classes, method tables and `event_inherited`.
5. Add `id` as a weak reference, creation and destruction.
6. Turn `with` into inline loops; remove the closures and by-name calls together.
7. Add object-index access.
8. Add structs and constructors.
9. Add inference, then upgrade sharing and unset-field removal.
10. Add `instance_change`.

## Decisions for the user

None. The settled rules and the probe results determine each choice above.

## Not checked, or inferred

- Bounty's runner (1.0.0.466) was not probed. Neither was schism's 2023.11, though 2023.8 and 2024.4 agree with each other on suite A.
- No runner was available for GameMaker 2.3 up to 2022.8, and no game here uses one.
- My probes were compiled with UndertaleModTool, not GameMaker's own compiler.
- The struct suite has results only on 2024.13, plus an early incomplete version on 2024.14.
- In 2024.14, `instance_change` raised a "deprecated" error in my test file. I assume a project option controls it.
- Newly created instances sometimes ran their Step in the same frame and sometimes not. I did not find the rule.
- Many objects probably have only one instance, which would allow plain `manager.x = v`. I did not measure it.
- The class-sharing scheme for `instance_change` and the C# and Rust forms were not written out.
