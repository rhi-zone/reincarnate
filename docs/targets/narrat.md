# Narrat

**Status: Planned** — No implementation started.

## Format

Narrat games are web apps. Scripts are written in **Narrat Script** (`.narrat` files), a YAML-like indented DSL:

```narrat
main:
  talk player idle "Hello, world."
  choice:
    "Option A":
      talk player idle "You chose A."
    "Option B":
      talk player idle "You chose B."
  jump other_scene

other_scene:
  add data.score 10
  if (> $data.score 5):
    talk player idle "Score: %{$data.score}"
```

Syntax per the [Narrat docs](https://docs.narrat.dev):

- Labels (`main:`, `other_scene:`) — scene/function entry points
- `talk <character> <animation> "text"` — dialogue
- `choice:` — branching choice block
- `jump <label>` — unconditional jump
- `set <variable> <value>` — variable assignment, written without `$` (`set data.day 3`); there is no `+=`/`-=`
- `add <variable> <number>` — increment a numeric variable
- `$data.x` — read a variable's value
- Expressions are Lisp-style: `(> $data.day 2)`
- `if <condition>:` / `else:` — conditionals
- `run <label>` — subroutine call (returns; `return <value>` can return a value)
- Interpolation: `%{$data.varName}` in strings

Variables live in a typed store (`data.*`, `skills.*`, `quests.*`). The engine is Vue 3 + TypeScript under the hood.

## Runtime

Narrat games ship as Vite/Vue web apps. The runtime is open source (MIT). The script interpreter is a simple statement-by-statement executor with a call stack for `run`/`return`.

## Lifting Strategy

Full recompilation (Tier 2).

1. Parse `.narrat` files (indentation-based parser)
2. Labels → IR functions; `jump` → tail transfer to the target label's function (`Op::Call` followed by `Terminator::Return`; how jump differs from call on the source engine's call stack is open); `run` → `Op::Call`
3. `talk` → `Op::Call` to an engine-runtime function the frontend registers (e.g. `Narrat.Say`) + `Yield`
4. `choice` → `Op::Call` to e.g. `Narrat.Choice` + `Yield` + branch on result
5. `set` / `add` → `Op::Store` on typed global slots
6. String interpolation → IR string concat ops

The format is simple and well-documented — this is one of the more tractable frontends.

## What Needs Building

- [ ] `.narrat` indentation parser
- [ ] IR emitter: labels → functions, statements → ops
- [ ] String interpolation → IR string concat
- [ ] Engine-runtime functions registered by the frontend and called with `Op::Call` (names illustrative): `Narrat.Say`, `Narrat.Choice`, `Narrat.Notify`. Bodies via `attach_runtime_body`; backend primitives only for operations IR cannot express (e.g. platform APIs).
- [ ] Skill check / quest system stubs
- [ ] Replacement runtime (`runtime/narrat/ts/`)

## References

- [Narrat source (MIT)](https://github.com/liana-p/narrat-engine)
- [Narrat documentation](https://docs.narrat.dev)
