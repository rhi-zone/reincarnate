# QSP (Quest Soft Player)

**Status: Planned** — No implementation started. Open-source reference engine available.

## Background

QSP is a Russian interactive fiction engine widely used for text adventures and eroge in Russian-speaking communities. Games are written in QSP-lang, a BASIC-like scripting language. The engine is open source under GPLv2.

## Format

- **`.qsp`** — compiled binary format. Essentially the source text obfuscated by per-character subtraction of the constant `QSP_CODREMOV` (libqsp `qsp/coding.c`; a character equal to `QSP_CODREMOV` is stored as its negation, NUL is left as-is), stored in a simple binary envelope with per-location headers. Not true bytecode — the runtime parses text at load time.
- **`.qsps`** — plain text format (UTF-8). Functionally identical to `.qsp` but unobfuscated. Development files are typically `.qsps`; distributed games are usually `.qsp`.

Both formats contain **locations** — named blocks analogous to rooms/passages in other IF engines. Each location has a name, a base description, on-visit code, and a list of base actions (each with an image, a description and code) (libqsp `qsp/locations.h`, `QSPLocation`/`QSPLocAct`).

The `@qsp/converters` npm package provides documented read/write functions for both formats. The text format is fully documented in the QSP documentation.

Games may embed images, sounds, and HTML in the location text. How embedded HTML is represented in IR and rendered by backends without an HTML surface is open (TODO.md).

## QSP-lang

BASIC-like scripting language with:
- Variables (strings and numbers — no type declarations; `$varname` for string, `varname` for numeric)
- `IF cond: ... ELSEIF cond: ... ELSE ... END` (condition terminated by `:`, not `THEN`) / `act 'text': ...`
- `goto 'location'` / `gosub 'location'` / `xgoto 'location'` (inter-location navigation)
- `msg 'text'` — message display
- `*p 'text'` / `*pl 'text'` / `*nl` — write to the main description window; `p` / `pl` / `nl` — write to the additional description window
- `*clr` / `*clear` — clear the main window; `clr` / `clear` — clear the additional window; `cls` — clear all
- `addobj 'name'` / `delobj 'name'` / `killobj` — inventory management
- `act` / `delact` / `cla` — add an action / delete an action / clear all actions (there is no `setact`)
- `menu` — display a menu; takes a variable reference plus up to two numbers (libqsp `qsp/statements.c`), not a title
- `play 'file'` — audio playback
- `view 'file'` — display image
- `copyarr` / `sortarr` — array operations
- `input 'prompt'` — text input

## Lifting Strategy

Full recompilation (Tier 2). The goal is emitted code per location, in whichever backend is selected — not bundling the libqsp interpreter.

1. Decode the `.qsp` binary (fixed `QSP_CODREMOV` offset; `@qsp/converters` handles this) or read `.qsps` directly
2. Parse QSP-lang source text per location
3. Emit IR — each location is a function, `goto` becomes a call/jump, `act` becomes a choice registration
4. Run the standard transform pipeline
5. Emit via the selected backend against the QSP engine runtime

**Note: WASM alternative exists**
`libqsp` (GPLv2 C engine) can be compiled to WASM via Emscripten. This works for quick deployment but ships an interpreter loop — not emitted code, not backend-agnostic, opaque to analysis.

## What Needs Building

### Format Parser (new crate: `reincarnate-frontend-qsp`)

- [ ] `.qsp` decoder — `QSP_CODREMOV` de-obfuscation + binary envelope parser (reference: `@qsp/converters`)
- [ ] QSP-lang text parser:
  - Location declarations
  - Statement list: `IF`, `act`, `goto`/`gosub`/`xgoto`, output (`msg`, `p`, `pl`, `nl`, `*p`, `*pl`, `*nl`), clear (`clr`/`clear`, `*clr`/`*clear`, `cls`), `addobj`/`delobj`, `act`/`delact`/`cla`, `play`, `view`, `input`, `menu`
  - Expressions: arithmetic, string concatenation (`&`), comparison, `and`/`or`/`no`
  - Built-in functions: `len($str)`, `mid($str, pos, len)`, `ucase($str)`, `lcase($str)`, `str(num)`, `val($str)`, `rand(min, max)`, `max(a, b)`, `min(a, b)`, `arrsize(arr)`, `loc($name)`, etc.

### IR Mapping

Engine operations lower to `Op::Call` to FuncIds the frontend registers as QSP engine-runtime functions (bodies in IR via `attach_runtime_body`, or backend primitives where IR cannot express the operation) — not `Op::SystemCall`, which is being eliminated (TODO.md "`Op::SystemCall` full elimination"). Function names below are illustrative.

- Location → function
- `goto 'loc'` → transfer to the location function. `Terminator::Br` cannot express this (a branch only targets a block in the same function); the representation of goto's no-return semantics (e.g. `Op::Call` followed by `Terminator::Return`) is open.
- `gosub 'loc'` → `Op::Call`
- `act 'text': code end` → `Op::Call` to a register-action runtime function, passing the text and the action body
- `msg 'text'` → `Op::Call` to a message runtime function + implicit yield
- `addobj / delobj` → `Op::Call` to inventory runtime functions
- `view 'file'` → `Op::Call` to an image-display runtime function
- `input 'prompt'` → `Op::Call` to a text-input runtime function + `Yield`

### Replacement Runtime (`runtime/qsp/ts/`)

- [ ] Text output buffer (source text may contain HTML; representation open — see Format)
- [ ] Action list (buttons/links)
- [ ] Inventory panel
- [ ] Image display
- [ ] Menu dialog
- [ ] Text input dialog
- [ ] Audio playback
- [ ] Save/load (variable state + current location)
- [ ] `gosub` call stack

## References

- [QSPFoundation/qsp — reference C engine (GPLv2)](https://github.com/QSPFoundation/qsp)
- [QSP documentation](https://qsp.org/docs/)
- [@qsp/converters (npm) — format documentation](https://www.npmjs.com/package/@qsp/converters)
- [QSP — IFWiki](https://www.ifwiki.org/QSP)
