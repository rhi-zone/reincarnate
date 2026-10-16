# Suika2

**Status: Planned** — No implementation started.

## Overview

Suika2 is a visual novel engine by Keiichi Tabata (MIT license per the README of the source mirror below).

**Source era.** Everything under Format and Runtime describes the source mirror [denisoa/suika2](https://github.com/denisoa/suika2), whose files are dated 2016–2017 (last push April 2017; README "Copyright (C) 2001-2017"). The newer upstream (github.com/suika2engine/suika2, suika2.com reference pages) was unreachable when this page was checked, so the format of later Suika2 versions is not covered and may differ. An earlier version of this page described Suika2 as KAG-compatible `.ks` with `.s2arc` archives and `%NAME` string variables; none of that matches the mirror's source.

Notable properties (mirror README): runs on Windows, Mac, Linux and Android; draws with the CPU (SIMD-optimised) rather than GPU acceleration.

## Format

### Archive: `data01.arc`

The packaging tool (`tool/package.c`) writes `data01.arc` from the directories `bg`, `bgm`, `ch`, `cg`, `cv`, `conf`, `font`, `se` and `txt`. Without an archive the engine reads those directories directly.

### Script: `.txt` files under `txt/`

Scripts are plain-text files in the `txt` directory (`SCRIPT_DIR`); the first one loaded is `init.txt` (`INIT_FILE`). The format is not KAG. `src/script.c` classifies each line by its first character:

| First character | Line kind |
|---|---|
| `#` (or empty line) | comment, skipped |
| `@` | command: name then space-separated positional parameters |
| `*` | dialogue: `*name*message` or `*name*voice*message` |
| `:` | label: `:NAME` |
| anything else | message text |

Excerpt from the mirror's sample `suika2/txt/init.txt`:

```
@ch c suika.png 1.0
@se suika.ogg
@wait 2.0
@ch c none 1.0

:MENU
@menu menu.png menu_selected.png START 27 485 317 193 LOAD 357 493 318 213 QUIT 678 492 315 191

:START
@se click.ogg
@goto SCENE1

:LOOP1
@select L1_ADVANTAGE L1_ENV L1_NEXT 何が強みなの？ 動作環境は？ 次へ
```

Labels are written `:NAME` and referenced by the bare name (`@goto SCENE1`); `move_to_label` searches the current file's label list.

### Commands (`src/script.c` instruction table)

| Command | Parameters (`src/script.h`) |
|---|---|
| `@bg` | file, [span], [method] |
| `@bgm` | file |
| `@ch` | position (`b`, `l`, `r`, `c`), file (`none` clears), [span] |
| `@click` | [optional parameter] |
| `@wait` | span |
| `@goto` | label |
| `@load` | file (switch to another script file) |
| `@vol` | stream, volume, [span] |
| `@set` | lhs, op, rhs |
| `@if` | lhs, op, rhs, label |
| `@select` | label1, label2, label3, text1, text2, text3 |
| `@se` | file |
| `@menu` | background image, selected-state image, then up to four (label, x, y, w, h) |
| `@retrospect` | image-menu variant (11–55 parameters) |

There is no `@gosub` / `@return` and no call stack in this version.

### Variables

`@set` and `@if` operate on integer variables written `$N`, where N indexes `var_tbl[VAR_SIZE]` (`int32_t`, `VAR_SIZE` 1024; `src/vars.c`, `src/vars.h`). The right-hand side is an integer literal or another `$N`; `@set` also accepts `$RAND`. `@set` operators: `=`, `+=`, `-=`, `*=`, `/=`, `%=` (`src/cmd_set.c`). `@if` operators: `>`, `>=`, `==`, `<=`, `<`, `!=`, and a true comparison jumps to the label (`src/cmd_if.c`). The sample also uses `@goto $LOAD`.

## Runtime

Sequential command interpreter over the parsed command array. Execution state:

- Current script file and command index
- Integer variable table (`$N`)
- Visual layer state (background; character positions back/left/right/center)
- Audio state (BGM, SE, voice via dialogue lines)

## Lifting Strategy

Full recompilation (Tier 2). No KiriKiri frontend exists and the format is not KAG, so there is no tokenizer to share; the line grammar above is simple enough for its own parser.

1. Read scripts from `txt/` or extract them from `data01.arc`
2. Parse each line by its first character
3. Labels → IR function entry points
4. `@goto` → tail transfer to the target label's function (`Op::Call` followed by `Terminator::Return`; how jump differs from call on the source engine's call stack is open)
5. `@if` → three-operand integer comparison (`Op::Call` to the `cmp_*` builtins) + `Terminator::BrIf`
6. `@set` → `Op::Store` on the `$N` variable slot
7. Dialogue and message lines → `Op::Call` to an engine-runtime function the frontend registers (e.g. `Suika2.Output`) + `Yield` at waits
8. `@select` / `@menu` → `Op::Call` to e.g. `Suika2.ShowChoices` + `Yield` + branch on result
9. Display/audio commands → `Op::Call` to frontend-registered engine-runtime functions

Because `@if` is a three-operand integer comparison, no expression-language parser is needed.

## What Needs Building

- [ ] `data01.arc` extractor
- [ ] Line parser (`#`, `@`, `*`, `:`, message)
- [ ] IR emitter:
  - `@bg` / `@ch` → `Op::Call` to `Suika2.Bg` / `Suika2.Ch`
  - `@bgm` / `@se` / `@vol` → `Op::Call` to `Suika2.Bgm` / etc.
  - `@click` / `@wait` → `Yield`
  - `@select` / `@menu` → `Op::Call` to `Suika2.ShowChoices` + `Yield`
  - `@goto` / `@if` / `@set` / `@load` → IR control flow and variable ops
- [ ] Engine-runtime functions registered by the frontend and called with `Op::Call` (names illustrative): `Suika2.Output`, `Suika2.ShowChoices`, `Suika2.Bg`, `Suika2.Ch`, `Suika2.Bgm`, `Suika2.Se`, `Suika2.Vol`. Bodies via `attach_runtime_body`; backend primitives only for operations IR cannot express (e.g. platform APIs).
- [ ] Replacement runtime (`runtime/suika2/ts/`)
  - Dialogue display with click-wait
  - Background and character sprite layers
  - Choice menu
  - BGM/SE/voice audio channels
  - Save/load (variable store + script position)

## References

- [Suika2 source mirror, 2016–2017 era (denisoa/suika2)](https://github.com/denisoa/suika2)
- Newer upstream: github.com/suika2engine/suika2 and suika2.com/en/reference.html returned 404 when checked (2026-10-17); no replacement found.
