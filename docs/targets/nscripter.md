# NScripter / NScripter2

**Status: Planned** — No implementation started.

## Variants

- **NScripter** — original engine by Naoki Takahashi; used commercially from the late 1990s through mid-2000s
- **NScripter2** — successor with extended command set; script compatibility with NScripter is unverified
- **ONScripter** — open-source reimplementation (ONScripter, ONScripter-EN, ONScripter-RU); used to run NScripter games on non-Windows platforms. The ONScripter source is the most accessible reference for command semantics.

Notable games: Higurashi no Naku Koro ni, Umineko no Naku Koro ni (original releases), and a large body of commercial Japanese VNs and doujin titles from that era.

## Format

### Archives: `.nsa` / `.sar`

Scripts and assets are packed into `.nsa` (NScripter Archive) or `.sar` (Simple ARchive) files. Both are custom binary formats. `.sar` is simpler (no compression); `.nsa` stores a compression type per entry: none, SPB, LZSS or NBZ (GARbro `ArcFormats/NScripter/ArcNSA.cs`). Many games ship `arc.nsa` (or `arc1.nsa`, `arc2.nsa`, etc.) alongside a small executable.

Several extractors exist (e.g. `nsaio`, parts of GARbro).

### Script: `0.txt` / `00.txt` / `nscript.dat` / `nscr_sec.dat` / `nscript.___`

ONScripter (`ScriptHandler.cpp`, `readScript` / `readScriptSub`) looks for the script in this order:

- `0.txt` or `00.txt` — plain text; ONScripter also appends `1.txt`–`99.txt` (or `01.txt`–`99.txt`) when present
- `nscr_sec.dat` — each byte XORed with a 5-byte key, cycling
- `nscript.___` — each byte mapped through a key table, then XORed with `0x84`
- `nscript.dat` — each byte XORed with `0x84`
- `pscript.dat` — as `nscript.dat`, UTF-8 encoded

There is no compiled `.nsc` format in ONScripter, and `nscr_sec.dat` is not specific to NScripter2.

The script language is line-based. Each line is one command or one line of dialogue:

```
*start
bg "bg_room.bmp",#ffffff,1
ld l,"chara_happy.bmp",1
こんにちは。@
cl all,1
play "bgm01.mp3"
mov %0,10
gosub *sub1
goto *start

*sub1
if %0 > 5 goto *label2
return
```

Key syntax elements:

- `*label` — entry point / jump target
- `bg "file",color,effect` — set background image
- `ld {l|c|r|a} "file",effect` — load character sprite (left/center/right/all)
- `cl {l|c|r|a},effect` — clear sprite layer
- `play "file"` / `stop` — BGM playback
- `playstop` — stop BGM
- `wave "file"` / `waveloop "file"` — SE/voice playback
- `mov %var,expr` — assign integer variable
- `mov $var,"string"` — assign string variable
- `add %var,expr` / `sub`, `mul`, `div`, `mod` — integer arithmetic
- `add $var,"str"` — string concatenation
- `if cond <command>` — runs the rest of the line (any command, not only `goto`/`gosub`) when `cond` holds; `notif` negates; conditions may also be `fchk "file"` / `lchk *label` (ONScripter `ifCommand`)
- `goto *label` — unconditional jump
- `gosub *label` / `return` — subroutine call/return
- `@` — click-wait (player clicks to continue, text remains)
- `\` — page break (player clicks, screen clears to next page)
- `!` inline commands in dialogue text (ONScripter `ONScripter_text.cpp`): `!sN` sets text speed to N, `!sd` restores the default speed, `!wN` waits N ms, `!dN` waits N ms or until a click
- `#rrggbb` — inline color change in dialogue

### Variables

Per ONScripter (`ScriptHandler.cpp` `readConfiguration`, `ScriptParser.cpp`):

- `%N` — integer variables; `$N` — string variables. The default range is 4096 variables, configurable with `V<n>` in the script's first-line `;` configuration.
- Variables numbered at or above the global border (default 200, configurable with `G<n>` or `value<n>` in the same configuration line) are global variables, saved to `gloval.sav` when the script enables `globalon`.
- `?name[i][j]...` — integer arrays, a separate syntax declared with `dim`; not a numeric range of `%`.
- `numalias` / `stralias` — named aliases, declared in the define section

There is no local scope.

### Expression Language

Expressions are evaluated inline in command arguments. Integer arithmetic supports `+`, `-`, `*`, `/` and `mod` (ONScripter `readNextOp`); there are no bitwise operators. Comparisons belong to `if`: `>=`, `<=`, `==`, `!=`, `<>`, `<`, `>`, `=`, on integers or strings. Conditions combine with `&` or `|`, but not both in one `if`. String concatenation is via `add`. No closures, no first-class functions.

ONScripter also has `luasub` / `luacall` commands (compiled in with `USE_LUA`) that route commands and callbacks to Lua. **OPEN:** whether NScripter-family games in scope use Lua, and how Lua would be lifted, is not decided.

## Runtime

Line-by-line interpreter. Execution state is:

- A program counter (line number in the current script file)
- A call stack for `gosub`/`return`
- The variable banks (`%`, `$`)
- Sprite layer state (which images are loaded at which positions)
- BGM/SE playback state

Click-wait (`@`) and page break (`\`) suspend execution until player input. Effect numbers are engine-defined transitions (fade, wipe, etc.) executed synchronously from the script's perspective. There is no async model — the script thread drives everything.

## Lifting Strategy

Full recompilation (Tier 2).

1. Extract assets and scripts from `.nsa`/`.sar` archives
2. Decode the script file by its name (`nscript.dat`, `nscr_sec.dat`, `nscript.___`; see Format)
3. Parse the line-based script into a sequence of commands per label
4. Labels → IR function entry points
5. `goto` → tail transfer to the target label's function (`Op::Call` followed by `Terminator::Return`; how jump differs from call on the source engine's call stack is open); `gosub`/`return` → `Op::Call` / `Terminator::Return`
6. `if cond <command>` → condition eval + `Terminator::BrIf` around the rest of the line
7. Dialogue text → `Op::Call` to an engine-runtime function the frontend registers (e.g. `NScripter.Output`) + `Yield` at `@` / `\`
8. Variable reads/writes → `Op::GlobalRef` / `Op::Store` on the integer/string banks
9. Media and display commands → `Op::Call` to frontend-registered engine-runtime functions
10. Integer expressions → `Op::Call` to arithmetic builtins; comparisons → `Op::Call` to the `cmp_*` builtins + `Terminator::BrIf`

The variable model is flat global arrays — these map straightforwardly to IR global slots named `%0`, `%1`, etc. (or their aliases). No inference is needed to determine scope.

## What Needs Building

- [ ] `.nsa` / `.sar` extractor
- [ ] Script decoders for `nscript.dat`, `nscr_sec.dat`, `nscript.___` (see Format)
- [ ] Script parser (`0.txt` line-based command grammar)
  - Command dispatch table for all NScripter built-ins
  - Dialogue line detection vs. command line detection
  - Inline `!` effect syntax within dialogue
- [ ] IR emitter:
  - Labels → functions
  - `goto` / `gosub` / `return` / `if ... goto` → tail transfer / `Op::Call` / `Terminator::Return` / `Terminator::BrIf`
  - `mov` / `add` / `sub` / `mul` / `div` / `mod` → IR arithmetic on typed integer/string ops
  - `@` / `\` → `Yield`
  - `numalias` / `stralias` → variable rename map applied before IR emit
- [ ] Engine-runtime functions registered by the frontend and called with `Op::Call` (names illustrative): `NScripter.Output`, `NScripter.Show`, `NScripter.Hide`, `NScripter.Bg`, `NScripter.Play`, `NScripter.PlaySE`, `NScripter.Effect`. Bodies via `attach_runtime_body`; backend primitives only for operations IR cannot express (e.g. platform APIs).
- [ ] Replacement runtime (`runtime/nscripter/ts/`)
  - Dialogue display with click-wait / page-break
  - Sprite layer management (left/center/right slots)
  - Background image display
  - BGM and SE playback
  - Effect/transition system
  - Save/load (serialize variable banks + program counter)

## References

- [ONScripter source (GPLv2)](https://github.com/ogapee/onscripter)
- [ONScripter-EN (English-locale fork)](https://github.com/Galladite27/ONScripter-EN)
- [GARbro (archive extractor, includes NSA/SAR support)](https://github.com/morkt/GARbro)
