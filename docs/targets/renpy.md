# Ren'Py

**Status: Planned** — No implementation started.

## Format

Ren'Py is a Python-based visual novel engine. Games ship with:
- **`.rpy`** — source scripts (human-readable)
- **`.rpyc`** — compiled script: a zlib-compressed Python pickle of Ren'Py AST nodes (not CPython bytecode)
- **`game/`** — directory containing scripts, images, audio, video, fonts
- **`renpy/`** — bundled copy of the Ren'Py engine (Python source)

Compiled `.rpyc` files hold a pickled Ren'Py AST, not Python bytecode. Older (v1) files are just the zlib-compressed pickle; newer (v2) files start with a `RENPY RPC2` header followed by a slot table that locates the same blob (unrpyc `read_ast_from_file`). They can be decompiled with unrpyc (open source). Source `.rpy` files are often present alongside compiled files in distributed games.

The Ren'Py script language is a DSL layered on Python:
- `label name:` — passage/scene entry points
- `scene bg_name` / `show character_name` — display commands
- `play music "file"` / `play sound "file"` — audio commands
- `menu:` / `"Choice text":` — player choice menus
- `jump label` / `call label` / `return` — control flow
- `$ python_expression` — inline Python
- `[python_expression]` — interpolated expression in dialogue
- `with transition_name` — visual transitions
- `define` / `default` — variable declarations

## Lifting Strategy

Full recompilation (Tier 2).

1. Prefer `.rpy` source if available; fall back to decompiled `.rpyc`
2. Parse the Ren'Py DSL — it's a superset of Python indented block syntax
3. Emit IR per `label` (each label is a function with jump/call/return)
4. Identify `renpy.*` API boundaries (display, audio, store variables)
5. Model Ren'Py's execution model: statement-by-statement coroutine with rollback

The key complexity is Ren'Py's **rollback system** — the engine can roll back through script history for undo. It is not generator-based: Ren'Py takes checkpoints at the start of statements and rolls back by reverting store variables and revertable objects to a checkpoint (Ren'Py documentation, "Saving, Loading, and Rollback"). **Open:** how checkpoint/restore is represented in the IR is not designed. The IR coroutine model (`Yield`/`CoroutineCreate`/`CoroutineResume`) suspends and resumes but cannot rewind state, so it does not cover rollback on its own. Recorded in TODO.md.

## What Needs Building

### Format Parser (new crate: `reincarnate-frontend-renpy`)

- [ ] `.rpy` source parser — Ren'Py DSL (statement grammar, expression grammar)
  - Script statements: `label`, `scene`, `show`, `hide`, `play`, `stop`, `queue`, `menu`, `jump`, `call`, `return`, `if/elif/else`, `while`, `for`, `with`, `image`, `define`, `default`, `init`, `python`
  - ATL (Animation and Transformation Language) — `at` clauses, transform definitions
  - Inline Python (`$` and `python:` blocks) — need Python expression parser or delegate to Python AST
- [ ] `.rpyc` decoder — RPC2 container (or v1 raw blob) → zlib → pickle reader for the Ren'Py AST classes
- [ ] Asset catalog extraction (images, audio, video references from script)

### IR Mapping

- `label name:` → function
- `jump label` → tail transfer: `Op::Call` to the target label's function followed by `Terminator::Return` (a `Terminator::Br` only targets a block in the same function). **Open:** whether this matches Ren'Py's jump-vs-call return-stack semantics in every case is not checked
- `call label` → `Op::Call` with return point
- `$ expr` → inline IR from Python expression
- Engine operations → `Op::Call` to functions the frontend registers as engine-runtime functions (bodies via `attach_runtime_body`, or backend primitives where IR cannot express them). Function names below are illustrative:
  - `menu: "choice": ...` → `Op::Call` to e.g. `renpy_show_menu(choices)` + branch on result
  - `show char at pos with trans` → `Op::Call` to e.g. `renpy_show(...)`
  - `scene bg with trans` → `Op::Call` to e.g. `renpy_scene(...)`
  - `play music "file"` → `Op::Call` to e.g. `renpy_play_music(...)`
- Rollback → **open** (see Lifting Strategy: checkpoint/restore representation is not designed)

### Replacement Runtime (`runtime/renpy/ts/`)

- [ ] Display layer: character sprites (show/hide/at), scene backgrounds, z-ordering
- [ ] Dialogue box: name + text rendering with text tags (`{b}`, `{color=}`, `{i}`, etc.)
- [ ] Choice menu: list of options → player selects → callback
- [ ] Audio: background music (loop, fade), sound effects, voice
- [ ] Transitions: fade, dissolve, pixellate, slide, wipe, etc. (via the platform interface's 2D graphics and timing)
- [ ] ATL transforms: position, rotation, scale, alpha, animation timeline
- [ ] Rollback: checkpoint log, undo/redo navigation (representation open, see Lifting Strategy)
- [ ] Save/load: serialize current yield point + all `store.*` variables
- [ ] Text tags: `{b}`, `{i}`, `{u}`, `{s}`, `{color=}`, `{size=}`, `{alpha=}`, `{font=}`, `{image=}`, `{nw}` (no-wait)
- [ ] NVL mode: multi-line message overlay
- [ ] `renpy.input()` — text input box
- [ ] `renpy.pause()` — wait for click/time
- [ ] `renpy.notify()` — notification popup

### Python Integration

**Primary approach (reincarnate): transpile**
Unpack `.rpa`, decompile `.rpyc` with `unrpyc` to recover `.rpy` source, then lower the Ren'Py AST to IR. Each `label` becomes a function; `scene`/`show`/`play`/`menu` become `Op::Call`s to frontend-registered engine-runtime functions; how rollback checkpoints are represented is open (see above). The existing transform pipeline and the selected backend produce clean emitted code — analysable, optimisable, and targetable to every backend.

**Note: WASM/interpreter alternatives exist**
[renpyweb](https://github.com/renpy/renpyweb) (official since Ren'Py 7.3, initially as a beta) ships the full CPython engine as WASM. [Pyodide](https://pyodide.org/) is a heavier alternative. Both run the original interpreter loop — they produce no emitted code for any backend and are opaque to analysis. These are fine for quick one-off deployment but are not the reincarnate approach.

## Known Challenges

- **ATL (Animation and Transformation Language)** — complex timeline/transform DSL; requires its own parser and animation system
- **Python interop** — `init python:` blocks and `$` statements may contain arbitrary Python; full fidelity requires Python as a source language (a Python frontend lowering to IR). Embedding Pyodide or any Python interpreter is not an option. Whether a Python frontend is built, and its scope, is an open question recorded in TODO.md
- **Persistent variables** — `persistent.*` variables survive across game sessions and may differ from `store.*` save variables
- **Custom displayables** — games can define `renpy.Displayable` subclasses in Python; these require Python lowered to IR (same open question as Python interop)
- **Screens language** — the `screen` statement (UI screens) is a separate DSL for constructing UI from widgets; complex to model

## References

- [Ren'Py Documentation](https://www.renpy.org/doc/html/)
- [Ren'Py Source (MIT)](https://github.com/renpy/renpy)
- [unrpyc decompiler](https://github.com/CensoredUsername/unrpyc)
