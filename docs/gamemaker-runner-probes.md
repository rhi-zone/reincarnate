# GameMaker runner probes

Behavior of the real GameMaker VM runner, measured by running data files built from scratch
(`crates/formats/datawin/tests/common/gm_probe.rs`, `tests/gm_runner_probes.rs`). A probe is a
`Form` of typed chunks (a game with one room, no assets, and no objects except in the `instance` cases) whose room creation code
runs the instructions under test and prints what they leave on the stack with
`show_debug_message`. No game file is modified; runner executables are copied out of the game
directories into a work directory.

Everything below was observed on 2026-10-18 (the `nonascii` section on 2026-10-23/24, the `mixed`, `div`,
`handle`, `instance` and `array` cases and the functions on 2026-12-25). Statements marked *inferred* are readings of the
observations, not observations. Full per-case output: `docs/gamemaker-runner-probes/results/`
(tab separated: runner, case id, description, output; `| ` separates the printed value from the
printed kind).

## Runners

| id | game | executable | bytecode | data version of the probe | runner banner |
|---|---|---|---|---|---|
| `bc15-1.0.0.1255` | 10 Second Ninja X | `10SNX.exe` (Windows, x86) | 15 | 1.0.0.1255 | `v1.0(999)[r32908]` |
| `bc15-linux-1.0.0.1757` | VA-11 Hall-A (Linux) | `runner` (Linux, 32-bit ELF) | 15 | 1.0.0.1757 | `v1.0(999)[r32908]` |
| `bc15-linux-1.0.0.1763` | 12 is Better Than 6 (Linux) | `runner` (Linux, 32-bit ELF) | 15 | 1.0.0.1763 | not read |
| `bc16-1.0.0.1539` | Undertale (Linux) | `runner` (Linux, 32-bit ELF) | 16 | 1.0.0.1539 | `Linux Runner V1.3`, `v1.0(999)[r32908]` |
| `bc17-2023.8` | Schism | `Schism Experimental.exe` | 17 | 2023.8 | `v2023.11(1)[r160]` |
| `bc17-2024.4` | Just Hit The Button | `Just Hit The Button.exe` | 17 | 2024.4 | `v2024.4(1)[r201]` |
| `bc17-2024.11` | Max Manos | `Max Manos.exe` | 17 | 2024.11 | not printed |
| `bc17-2024.13` | Max Manos 2 | `Max Manos 2.exe` | 17 | 2024.13 | `v2024.13(1)[r242]` |

Five more ran only the functions (below):

| id | game | executable | bytecode |
|---|---|---|---|
| `bc15-1.0.0.466` | Bounty | `Bounty.exe` (Windows, x86) | 15 |
| `bc17-2022.1` | Underworld Idle | `imp_inf.exe` | 17 |
| `bc17-2022.11` | Will You Snail | `Will You Snail.exe` | 17 |
| `bc17-2024.4.0` | Finn Dorsets Institute For Livestock Replication | `finndorsets.exe` | 17 |
| `bc17-2024.14` | Pachinko Farm | `Pachinko Farm.exe` | 17 |

All of them run VM bytecode (none is YYC). The `data.win` of 10 Second Ninja X and Undertale has no
extension; those of Schism, Just Hit The Button, Max Manos and Max Manos 2 list the Steamworks
extension (every local bytecode 17 game does). The probe has an empty EXTN, so no extension is
loaded in any run.
Bytecode 16 has one local game, Undertale, a Linux build; there is no Windows bytecode 16 runner
locally. The two Linux bytecode 15 runners (rows 2 and 3) are what separates the platform from the
bytecode version (below). Two Linux bytecode 17 runners exist locally (Chronicon, 64-bit, data 2023.1;
SPACE_MECH_PILOT, 64-bit, data 2.3.2); they start under a patched loader and read the probe, but
the room creation code did not run on either (no output and no `game_end`), so no result was
obtained from them. A survey of the Steam libraries found 32 GameMaker data files: Windows bytecode 17 games (four of them are the runners
above), the Windows bytecode 15 game (10 Second Ninja X), the Linux games already named, and two YYC bytecode 15 games
(Risk of Rain, Momodora).

### The runtime of a bytecode 17 game

GEN8 holds the build of the runtime on bytecode 15 and 16. On bytecode 17 it holds 2.0.0.0 for every
release, and the chunk layouts give only a lower bound. The Windows executable tells the exact one: a game's executable is
the runtime's with another icon and version resource, so the link time in its PE header is the runtime's. Two observations establish it:
every link time found is 9 minutes to 16 hours before the publication date of one release in GameMaker's feed
(`https://gms.yoyogames.com/Zeus-Runtime.rss`), and games with the same link time have the same bytes in their
`.text`, `.rdata`, `.data` and `.pdata` sections. The banner of the three runners that print one names the same release.

| link time (UTC) | published (UTC) | runtime | games | runner id |
|---|---|---|---|---|
| 2022-02-04 17:56:57 | 2022-02-04 19:20 | 2022.1.1.483 | Underworld Idle, RogueClick | `bc17-2022.1` |
| 2022-12-13 12:01:34 | 2022-12-13 12:28 | 2022.11.1.75 | Will You Snail | `bc17-2022.11` |
| 2023-12-13 08:38:47 | 2023-12-13 08:49 | 2023.11.1.160 | Schism, God Fishing | `bc17-2023.8` |
| 2024-05-01 15:38:35 | 2024-05-01 15:48 | 2024.4.0.168 | Finn Dorsets Institute For Livestock Replication | `bc17-2024.4.0` |
| 2024-05-20 17:45:51 | 2024-05-20 17:57 | 2024.4.1.201 | Just Hit The Button | `bc17-2024.4` |
| 2024-12-12 15:34:51 | 2024-12-12 15:46 | 2024.11.0.226 | Max Manos, Dead Estate, MINDWAVE | `bc17-2024.11` |
| 2025-04-16 16:57:18 | 2025-04-16 17:09 | 2024.13.1.242 | Max Manos 2, Nubby's Number Factory | `bc17-2024.13` |
| 2025-12-15 17:19:02 | 2025-12-16 08:41 | 2024.14.2.256 | Pachinko Farm, Abyss Manager | `bc17-2024.14` |

The runtimes in that feed can be downloaded, but the archives are encrypted with a password, so no runner was taken from them;
the GameMaker Studio 1 files answer 403.

## Stage 1: how a probe runs

- **Starting a runner with another data file.** A Windows runner takes `-game <path>`
  (UndertaleModTool starts runners as `runner -game <data file>`,
  `UndertaleModTool/MainWindow.xaml.cs:484`, `:511`, commit f43e12c4); the data file need not be
  beside the executable. The Linux runner appends `-game game.unx` to its own command line and
  reads `game.unx` from the working directory, so the probe is written there. Nothing else from the
  install directory is needed (10SNX also needs `D3DX9_43.dll`).
- **Output channel.** `show_debug_message` writes to the process's standard output on all six
  runners. `-debugoutput <file>` receives the runner's own log (chunk loading, `game_end`), not
  `show_debug_message`. The Linux runner's standard output is block-buffered when redirected
  and is lost when the process is killed; a pty (`script -qfec`) makes it line-buffered.
- **Ending.** `game_end()` after the last print ends every runner by itself. A runtime error shows
  a dialog and the runner waits for it (it does not exit): the harness kills a runner whose
  output has not grown for 4 s after its first marker.
- **Reading an error.** The dialog text is drawn, not printed. For a Windows runner the harness
  repeats the case alone under `WINEDEBUG=+relay` and reads the argument of
  `user32.SetDlgItemTextW` (`IDD_ERROR_CODE`); for the Linux runner it repeats the case under
  `strace -e trace=writev -s 4000` and reads the text out of the X requests that draw it. A few
  texts could not be read ("dialog text not read" in the results).
- **Wine.** wine-tkg 11.17 (`wine` on PATH), a fresh prefix in the work directory, an Xvfb
  display (Mesa llvmpipe; without a display wine has no window driver and the runner stops after
  "Get Resolution"). `mscoree`/`mshtml` are disabled so wine does not try to install them. The
  prefix needs `C:\users\<user>\AppData\Local\Temp`, which wine does not create, and must be complete: `wineboot -u` returns while
  processes that write the COM classes still run, and a prefix whose scope was killed at that point lacks `MMDeviceEnumerator`; a
  bytecode 17 runner then spins forever after `Audio_Init()` (found 2026-10-23: the harness now runs `wineserver -w` and asserts
  the class). Without the temp directory the 2023.11 runner
  stops with "Unable to create temporary directory". A 2023.11 runner takes a null
  pointer fault after "Checking if INIFile exists" when there is no `options.ini` beside the data
  file; the harness writes `[Windows]\nSleepMargin=10`.
- **Linux runner.** It is a 32-bit ELF that needs OpenAL, OpenSSL 1.0.0, GLU, Xrandr and Xrender
  that NixOS lacks: `scripts/prepare-gm-linux-runner.sh` copies it, points its interpreter and RPATH
  at steam-run's 32-bit libraries and takes the rest from the Steam runtime under
  `~/.local/share/Steam/ubuntu12_32/steam-runtime` (read, not modified). It needs an X display
  too (`-headless` still opens one).
- **Older Linux runners.** The 1.0.0.1757 and 1.0.0.1763 runners take a null pointer fault when the X
  server has no `XFree86-VidModeExtension` (Xvfb has none): `scripts/prepare-gm-linux-runner.sh ...
  vidmode-stub` puts a stand-in for libXxf86vm (`scripts/gm-vidmode-stub.c`: one 1024x768 mode)
  first in the search path. The 1757 runner prints `unknown Chunk LANG` and `Failed to load the
  game` when the file has a LANG chunk (VA-11 Hall-A's own data has none), so the builder leaves LANG out for
  that build.
- **Limits.** Every runner process runs in its own `systemd-run --user --scope` unit with
  `MemoryMax=3G`, `MemorySwapMax=0`, `TasksMax=2000` and `timeout -s KILL 300`; killing the unit
  kills wine's server and any wrapper's child. Xvfb runs in a unit too.
- **Hello world.** `push.d 42.0; conv.d.v; call show_debug_message(1); popz` prints `42` on all six
  runners; the kind (`is_real` for bytecode 15 and 16, `typeof` for 17) prints `1` and `number`.

### Minimal file

Chunks present in every probe: GEN8, OPTN, LANG, EXTN, SOND, AGRP, SPRT, BGND, PATH, SCPT, SHDR,
FONT, TMLN, OBJT, ROOM, DAFL, TPAG, CODE, VARI, FUNC, STRG, TXTR, AUDO, and for bytecode 17 also
FEDS, ACRV, SEQN, TAGS, EMBI, PSEM, PSYS, TGIN, FEAT. This is the set of
`UndertaleData.CreateNew` (`UndertaleModLib/UndertaleData.cs:675-710`, commit f43e12c4) plus the
GameMaker 2 chunks. Leaving each out in turn (`runner_needed_chunks`, run on four of the six
runners): the hello probe still runs without any of OPTN, LANG, EXTN, SOND, AGRP, SPRT, BGND,
PATH, SCPT, SHDR, FONT, TMLN, OBJT, DAFL, TXTR, AUDO and, for bytecode 17, FEDS, ACRV, SEQN, TAGS,
EMBI, PSEM, PSYS, TGIN, FEAT. It fails without **GEN8, STRG, CODE, FUNC, ROOM, TPAG**, and, on the
bytecode 17 runners, without **VARI** (bytecode 15 and 16 run without it). Fields: room order `[0]`
and one room whose `creation_code_id` is 0; one CODE entry (root, `locals_count` 0, `args_count` 0);
FUNC with the called built-ins (`show_debug_message`, `typeof` or `is_real`, `game_end`) and, below
2024.8, a code-locals record for the entry; GEN8 window 320x240, `info` empty, no function
classification, `steam_app_id` 0. OPTN flags `WRITE_ERRORS | ABORT_ERRORS` do not stop the error
dialog from appearing (observed on bytecode 15).

## Stage 2: results

Encoding: for `a OP b` the probe pushes `a`, then `b`, then `OP.<t(b)>.<t(a)>`
(`type1` is the right operand), as Underanalyzer's compiler does
(`Compiler/Nodes/BinaryChainNode.cs:419-474`, commit 4ff50a86); `Conv` is `conv.<from>.<to>`.
Literals: `d` Double (`push.d`), `i` Int32 (`pushi.e` if it fits 16 bits, else `push.i`),
`l` Int64 (`push.l`), `s` String (`push.s`), `b` Boolean (`pushi.e 0|1`, `conv.i.b`),
`v` Variable (each operand first `conv.<t>.v`, then the operation is `op.v.v`). The value left
by the operation is read back with `conv.<result>.v` then `show_debug_message`; for operations
whose result type the compiler model (`BinaryResultWith`) does not settle, the probe was run
with several result types (`@d`, `@v`, `@s`, `@i`), and only the type that prints sensibly is
cited below.

"All" below means all six runners (the functions section names its own). A runtime error is written `error "<message>"`.

### `Rem` (GML `div`) and `Mod`

| expression | instruction | result |
|---|---|---|
| `7 div 0.5` | `rem.d.d`, `rem.v.v` | all: error "DoRem :: Divide by zero" |
| `2^40 div 3` (1099511627776 div 3) | `rem.i.d`, `rem.d.d`, `rem.v.v` | all: `366503875925` (not truncated to 32 bits) |
| `-7 div 2` | `rem.i.i`, `rem.d.d`, `rem.l.l`, `rem.v.v` | all: `-3` (towards zero); `rem.l.l` kind int64 |
| `7 div 2`, `7.0 div 2` | `rem.i.i`, `rem.i.d` | all: `3` |
| `5 div 0` | `rem.i.i`, `rem.d.d`, `rem.v.v` | all: error "DoRem :: Divide by zero" |
| `true div 1` | `rem.i.b` | all: error "DoRem :: Execution Error"; through Variable: `1` |
| `-7 mod 2`, `7.5 mod 2` | `mod.d.d`, `mod.i.i`, `mod.v.v` | all: `-1`, `1.50` (sign of the dividend, fractional) |
| `5 mod 0` | `mod.d.d`, `mod.v.v` | all: error "DoMod :: Divide by zero" |

### Integer arithmetic

| expression | instruction | result |
|---|---|---|
| `2147483647 + 1` | `add.i.i` | all: `-2147483648` (32-bit wraparound) |
| same | `add.v.v` | all: `2147483648` |
| `-2147483648 - 1`, `65536 * 65536` | `sub.i.i`, `mul.i.i` | all: `2147483647`, `0` (wrap); `v.v`: `-2147483649`, `4294967296` |
| `32767 + 1` | `add.i.i` | all: `32768` |
| `9223372036854775807 + 1` | `add.l.l`, `add.v.v` | all: `-9223372036854775808` (wrap), `4294967296 * 4294967296` = `0` |
| `1 + 2L` | `add.l.i` | all: `3`, kind int64 on 17 |
| `true + 1`, `true + true` | `add.i.b`, `add.b.b` | all: error "DoAdd :: Execution Error"; through Variable: `2` |

### Arithmetic with a String operand

| expression | instruction | bytecode 15, 16 | bytecode 17 (all four) |
|---|---|---|---|
| `"5" - 2`, `2 - "5"`, `"5" - "2"` | `sub.i.s`, `sub.s.i`, `sub.s.s`, `sub.v.v` | error "DoSub :: Execution Engine - Cannot operate on string type" | `3`, `-3`, `3` (the string parsed as a number) |
| `"abc" - 2` | `sub.i.s`, `sub.v.v` | same error | error `unable to convert string "abc" to float` |
| `"7" div 2`, `7 div "2"` | `rem.i.s`, `rem.s.i`, `rem.v.v` | error "DoRem :: ... string type" | `3` |
| `"5" + 2` | `add.i.s`, `add.v.v` | error "DoAdd :: Execution Error" | same error |
| `2 + "5"`, `2.0 + "5"` | `add.s.i`, `add.s.d`, `add.v.v` | error "DoAdd :: Execution Error" | `7` |
| `"a" + "b"`, `"5" + "2"` | `add.s.s`, `add.v.v` | all: `ab`, `52` (concatenation) | same |
| `3 * "ab"`, `3 * "4"` | `mul.v.v` | `ababab`, `444` (repetition; on 15 the value is a string, read with `@s`) | `ababab`, `444` |
| `3 * "ab"` | `mul.s.i` (typed) | all: the runner stops with no readable text (segfault, exit code 139, on the Linux runner) | same |
| `"ab" * 3`, `"4" * 3.0` | `mul.i.s`, `mul.d.s`, `mul.v.v` | all: error "DoMul :: Execution Error" | same |

### `Cmp`

| expression | instruction | bytecode 15, 16 | bytecode 17 |
|---|---|---|---|
| `5 < "abc"`, `"abc" < 5` | `cmp.s.i`, `cmp.i.s`, `cmp.v.v` | `0` (no error) | error `unable to convert string "abc" to int64` (typed) / `to float` (Variable) |
| `"5" == 5`, `"5" == 5.0` | `cmp.i.s`, `cmp.s.i`, `cmp.d.s`, `cmp.v.v` | `0` | `1` |
| `"abc" == 0` | `cmp.i.s` | `0` | `0` |
| `"5" < 10`, `10 < "5"` | `cmp.i.s` | `0`, `0` | `1`, `0` (numeric) |
| `"abc" == "abc"`, `"abc" < "abd"`, `"B" < "a"` | `cmp.s.s` | `1`, `1`, `1` | same |
| `true == 1`, `true == true`, `5L == 5L`, `5L == 5`, `5L == 5.0`, `-1L < 0` | `cmp.i.b`, `cmp.b.b`, `cmp.l.l`, `cmp.i.l`, `cmp.d.l` | all `1` | same |
| `1.0 == 1.0 + 1e-12 / 1e-10 / 1e-6` | `cmp.d.d` | all `1` | same |
| `1.0 == 1.0 + 1e-5`, `1.0 < 1.0 + 1e-6` | `cmp.d.d` | all `0` | same |
| `NaN == NaN` | `cmp.d.d` | all `0` | same |
| `NaN != NaN` | `cmp.d.d` | `0` | `1` |
| `inf == inf` | `cmp.d.d` | `0` | `1` |

### A value of a known kind in a Variable (`mixed`, `div` and `handle` rows)

The compiler converts an operand to Variable only when the other operand or the operation needs
it, so `add.i.v` (an Int32 added to a Variable) is the usual form in a game. "All" means all eight
runners.

| operand held in a Variable | result |
|---|---|
| Int32 or Double | all: the operation on two Reals. `2147483647 + 2` is `2147483649` (`mixed.add.i.v`), without the wraparound of `add.i.i` |
| Bool | all: the Real 1 or 0. `true + 2` is `3`, `-true` is `-1` |
| String, with a String | all: `add` concatenates, `cmp` is the comparison of `cmp.s.s` |
| Int64 | 64-bit integer arithmetic (`arith.add.v.v` of Int64 max and 1 wraps) |
| the result of `ds_list_create`, `ds_map_create`, `ds_grid_create`, `ds_stack_create`, `ds_queue_create`, `ds_priority_create`, `buffer_create` | bytecode 15, 16: a number (`+ 0.5` works). Bytecode 17: `+ 0.5` stops the runner; `> -1` is true |

- The six comparisons of a Variable with a typed operand agree with the comparison of two typed
  operands, epsilon included, on every runner.
- `Div` (GML `/`) is IEEE division for a Double or a Variable operand on every runner, with a zero
  divisor too: `5.0 / 0.0` is `inf`, `5.0 / -0.0` is `-inf`, `0.0 / 0.0` is `NaN` (the bytecode 15
  Windows runner prints `1.#J`). `div.i.i` is integer division: `5 / 2` is `2` and `5 / 0` stops
  the runner.
- `Rem` with a divisor that truncates to 0 (`0.1`, `false`) and `Mod` by `false` stop every runner.
- `Shl` and `Shr` of a Variable are 64-bit whatever it holds (`shift.shl.v.v 1i 31i` is
  `2147483648`, where `shl.i.i` gives `-2147483648`).

### Instances (`instance` rows)

An object without events, in a room. On the bytecode 17 runners the room needs the flags
`IsGMS2 | IsGMS2_3` (and `IsGM2024_13` for that version): without them the 2023.8 runner takes a
null pointer fault when it creates an instance.

| case | result, all eight runners |
|---|---|
| `instance_create(x, y, obj)` (bytecode 15, 16), `instance_create_depth` (17) | `100001`, a number (`is_real` is 1, `typeof` is `number`) |
| `instance_create_layer` (17) | `100003`, a number |
| `with (inst) show_debug_message(x)` with a second instance in the room, compiled as `inst; conv.v.i; pushenv` (15, 16) or `inst; pushi.e -9; pushenv` (17) | the `x` of `inst` only: `-9` before `pushenv` means that the target is the Variable below it |
| `inst.x += 5` for `x` 37, compiled with the new value on top of the instance and written by `pop.i.v` | `42` |
| `visible`, `solid`, `persistent`, `depth`, `sprite_index`, `mask_index`, `image_blend`, `object_index`, `id`, `path_index`, `path_endaction`, `timeline_index`, `timeline_running`, `timeline_loop`, `bbox_left`, `image_alpha` of a new instance | a number each. What `visible` or `sprite_index` holds after a Boolean or an asset reference is stored was not probed |

### Elements outside an array (`array` rows)

`runner_array_cases`, run on 2026-12-25; results in `<runner>.arrays.tsv`. `a` is a global holding `[10, 20, 30]` unless stated. The
runners of a column agree in every case; the Windows bytecode 15 dialog cuts the message off after `out of`.

| case | bytecode 15, 16 | bytecode 17 |
|---|---|---|
| `a[3]`, `a[100]` | error `Push :: Execution Error - Variable Index [0,3] out of range [1,3] - -5.a(100000,3)` | error `Push :: Execution Error - Variable Index [3] out of range [3] - -5.a(100000,3)` |
| `a[-1]` | the same error, `[0,-1]` | the same error, `[-1]` |
| `a[32000]` | the same error, `[1,0] out of range [1,-1]`: the first element of the second row | the same error, `[32000]` |
| `a[2.9]`, `a[-0.5]` | `30`, `10`: the index truncates toward zero | the same |
| `a = 5; a[0]` | error `trying to index a variable which is not an array` | the same |
| `a[3] = 7`, `a[5] = 7` | the length becomes 4, 6; the skipped elements are the number 0 | the same |
| `a[32000] = 7` | the length (`array_length_1d`) stays 3, and `a[32000]` is 7: it is `a[1, 0]` | the length becomes 32001 |
| `a[-1] = 7` | error `Pop :: Execution Error - Variable Index [0,-1] out of range [1,3] - -5.a(100000,-1)` | the same error, `[-1] out of range [3]` |
| `a = 5; a[2] = 7` | `a` becomes an array of length 3, `[0, 0, 7]` | the same |
| `array_get(a, 3)`, `array_get(a, -1)` | not probed | error `array_get :: Index [3] out of range [3]` |
| `array_set(a, 3, 7)` | not probed | the length becomes 4 |
| `array_set(a, -1, 7)` | not probed | error `array_set :: variable Index [-1] out of range [3]` |
| `array_resize(a, 5)`, `array_create(3)` | not probed | the new elements are the number 0 |
| `a = [[10, 20, 30]]`: `a[0][3]`, `a[0][-1]`, `a[0][-1] = 7` | not applicable | error `Variable Index [3] out of range [3]`, with no `Push ::` or `Pop ::` and no variable |
| `a[0][5] = 7` | not applicable | grows, the skipped elements are 0 |

What the number `100000` in the message is was not determined.

### `Conv` from String (the `v` rows are `conv.s.v` then `conv.v.<to>`; they agree with the typed rows in every case)

| string | to | bytecode 15 | bytecode 16 | 17 (2023.8, 2024.4) | 17 (2024.11, 2024.13) |
|---|---|---|---|---|---|
| `"12abc"` | d, i | `12` | `12` | `12` | error `unable to convert string "12abc" to float` / `to int64` |
| `"12abc"` | b | `0` | `0` | `1` | error `... to bool` |
| `" 12"` | d, i; b | `12`; `0` | `12`; `0` | `12`; `1` | `12`; `1` |
| `"12 "` | d, i | `12` | `12` | `12` | error |
| `"0x10"` | d; i; b | `0`; `0`; `0` | `16`; `0`; `0` | `16`; `0` (2023.8) or `16` (2024.4); `1` | `16`; `16`; `1` |
| `"0"` | d, i, b | `0` | `0` | `0` | `0` |
| `"abc"`, `""` | d, i, b | `0` | `0` | error `unable to convert string "abc" to float` / `int64` / `bool` | same |
| `"1.5"` | d; i; b | `1.50`; `1`; `0` | same | `1.50`; `1`; `1` | `1.50`; error; `1` |
| `"-5"` | d, i; b | `-5`; `0` | `-5`; `0` | `-5`; `0` | same |
| `"1e3"` | d; i | `1000`; `1` | same | `1000`; `1` | `1000`; error |
| `"+3"` | d, i; b | `3`; `0` | `3`; `0` | `3`; `1` | same |
| `".5"` | d; i; b | `0.50`; `0`; `0` | same | `0.50`; error; `0` | same |
| `"$FF"` | d, i, b | `0` | `0` | error | error |

For bytecode 15 and 16 `conv.s.b` is `0` for every string tried (13 strings); for 17 it is `1`
when the parsed number is above 0.5 (`".5"` is `0`, `"-5"` is `0`).

### `Conv` to String

| value | instruction | bytecode 15 (Windows) | bytecode 16 (Linux) | bytecode 17 (Windows) |
|---|---|---|---|---|
| `0.5`, `0.125`, `1.0`, `100.0`, `-0.5`, `0.1` | `conv.d.s`, `conv.v.s` | `0.5`, `0.125`, `1`, `100`, `-0.5`, `0.1` | same | same |
| `3000000000.0` | same | `3e+009` | `3e+09` | `3e+09` |
| `1e20`, `1e16`, `1e15` | same | `1e+020`, `1e+016`, `1e+015` | `1e+20`, ... | `1e+20`, ... |
| `1e-7` | same | `1e-007` | `1e-07` | `1e-07` |
| `123456789.123` | same | `1.23457e+008` | `1.23457e+08` | `1.23457e+08` |
| `NaN`, `inf` | same | `1.#QNAN`, `1.#INF` | `nan`, `inf` | `nan`, `inf` |
| `5`, `-7`, `2147483647`, `0` | `conv.i.s` | `5`, `-7`, `2147483647`, `0` | same | same |
| `2147483647` | `conv.v.s` (after `conv.i.v`) | `2.14748e+009` | `2.14748e+09` | `2.14748e+09` |
| Int64 5, max, min | `conv.l.s`, `conv.v.s` | `5`, `9223372036854775807`, `-9223372036854775808` | same | same |
| `true`, `false` | `conv.b.s` | `true`, `false` | same | same |
| `true`, `false` | `conv.v.s` (after `conv.b.v`) | `1`, `0` | same | same |

The conversion prints a real like C's `%g` (six significant digits, exponent form beyond
that), with the C library's exponent width and NaN/inf spelling (*inferred*: three-digit
exponents and `1.#QNAN` on the Windows C runtime of the bytecode 15 runner, two-digit and `nan`
on Linux and on the bytecode 17 Windows runners). It is not the two-decimal output of
`show_debug_message`/`string()` of a non-whole real, which the probes also show (`1.50` for 1.5).

### Shifts and 64-bit conversions

| expression | instruction | bytecode 15 | bytecode 16 | bytecode 17 |
|---|---|---|---|---|
| `-5 >> 1` | `shr.l.l`, `shr.v.v` | `-3` | `-3` | `-3` |
| `5 >> 1`, `-8 >> 1`, `-1 >> 63` | `shr.l.l` | `2`, `-4`, `-1` | same | same |
| `-5 >> 1` | `shr.i.i` | `-3` | `-3` | `-3` |
| `1 << 40`, `1 << 63` | `shl.l.l` | `1099511627776`, `-9223372036854775808` | same | same |
| `1 << 40`, `1 << 31` | `shl.i.i` | `256`, `-2147483648` (count taken mod 32) | same | same |
| `1e19`, `-1e19`, `2^63`, `-2^63`, `1e300`, NaN, `inf`, `-inf` | `conv.d.l`, `conv.v.l` | `-9223372036854775808` | same | same |
| `1.5`, `-1.5`, `0.99`, `4294967296.5` | `conv.d.l` | `1`, `-1`, `0`, `4294967296` | same | same |
| `3e9`, `-3e9`, `2147483648.0`, `-2147483649.0`, `2^32`, `1e20`, NaN, `inf` | `conv.d.i`, `conv.v.i` | `-2147483648` | same | same |
| `2147483647.5`, `-0.5`, `1.9`, `-1.9` | `conv.d.i` | `2147483647`, `0`, `1`, `-1` | same | same |
| Int64 max | `conv.l.i` | `-1` | `-1` | `-1` |
| Int64 max | `conv.l.d` | `9223372036854775808` | same | same |
| `true`, `7`, `0.5`, `0.0`, `-1.0` | `conv.b.d`, `conv.i.b`, `conv.d.b` | `1`; `1`; `0`, `0`, `0` | same | same |

(`conv.l.d` of Int64 max prints `9223372036854775800.00` on the bytecode 15 runner: its
print routine, the value is the same double.) `conv.d.b` is false for 0.5 and for negative
values: a Real is true above 0.5.

#### Shift counts (`shl.l.l`, `shr.l.l`, 28 counts each; `shiftc` rows in the results)

Left operand `1` for `<<` and `-8` for `>>`. Counts 31, 32, 33 and 63 agree everywhere
(`1 << 63` is `-9223372036854775808`). Counts of 64 and above and negative counts:

| count | `1 << n`, bytecode 15 | `1 << n`, bytecode 16 and 17 (all five) | `-8 >> n`, bytecode 15 | `-8 >> n`, bytecode 16 and 17 |
|---|---|---|---|---|
| 64 | `0` | `1` | `-1` | `-8` |
| 65 | `0` | `2` | `-1` | `-4` |
| 127 | `0` | `-9223372036854775808` | `-1` | `-1` |
| 128 | `0` | `1` | `-1` | `-8` |
| 129 | `0` | `2` | `-1` | `-4` |
| -1 | `0` | `-9223372036854775808` | `-1` | `-1` |
| -2 | `0` | `4611686018427387904` | `-1` | `-1` |
| -63 | `0` | `2` | `-1` | `-4` |
| -64 | `0` | `1` | `-1` | `-8` |
| -65 | `0` | `-9223372036854775808` | `-1` | `-1` |

Bytecode 16 and 17: the count is taken modulo 64 (`n & 63`), negative counts included. Bytecode 15: the
rows above show `0` for 64 to 129 and for -1 to -65, but `1 << 128` is `0` too while
`1 << -2^31` is `1`: it is not "64 or more or negative" (an earlier version of this paragraph said
that; the counts 128, 256 and 2^31 refute it). The rule fitted from the sweep is below. The `v.v`
(Variable) forms are in the results.

Counts of 2^31 and above (`shiftbig` rows; typed `l.l` and `v.v` agree on every runner and count):

| count | `1 << n`, bytecode 15 | `1 << n`, bytecode 16 and 17 | `-8 >> n`, all six |
|---|---|---|---|
| 2^31 | `1` | `1` | `-8` |
| 2^31 + 1 | `2` | `2` | `-4` |
| 2^32 | `1` | `1` | `-8` |
| 2^32 + 1 | `2` | `2` | `-4` |
| 2^63 - 1 | **`0`** | `-9223372036854775808` | `-1` |
| -2^31 | `1` | `1` | `-8` |
| -2^63 | `1` | `1` | `-8` |

#### The bytecode 15 rule, fitted

Sweep (`shiftsweep` rows, typed `l.l`, every runner): `1 << n` and `-8 >> n` for every n from -130 to
130 and for 2^k - 1, 2^k, 2^k + 1 with k from 5 to 63, both signs (those that fit an Int64): 594
counts, 1188 points per runner.

- **Bytecode 16 and 17 (five runners):** `result = x << (n & 63)` / `x >> (n & 63)` explains all 1188
  points on each.
- **Bytecode 15:** with `b = n & 0xFF` (the low 8 bits of the count, unsigned): if `b >= 64` the
  result is `0` for `<<` and `-1` for `>>` (of the negative operand); otherwise it is `x << b` /
  `x >> b`. This explains all 1188 sweep points, and also all 84 `shiftc`/`shiftbig` points (typed and
  Variable), so the rule is established for the points probed. (It is the rule of a count held in an
  8-bit unsigned: 64 to 255 give zero, 256 wraps to 0, -1 is 255. That is the observation, not a
  claim about how the runner is written.) Probed examples: `1 << 128 = 0`, `1 << 256 = 1`,
  `1 << -1 = 0`, `1 << -256 = 1`, `1 << (2^63 - 1) = 0` (low byte 255), `1 << -2^31 = 1` (low byte 0).

For counts of 2^31 and above the five later runners take the count modulo 64.

### `Push` with data type Float or Boolean

`pushi.e 1001; pushi.e 1000; push.<type> W1; pushi.e 222`, then pops (`W1` is the word of
`pushi.e 111`, `0x840F006F`; the next word, `0x840F00DE`, is `pushi.e 222`). The push is written
with `datawin`'s encoder (`Operand::Word`). Pops are Int32 (`i`), Int64 (`l`, `conv.l.v`) or Double
(`d`), top first; the id is `push.<f|b>.pop.<types>`. Identical on all six runners, except that the
word below the sentinels (not part of the push) differs, so it is left out:

| probe | Float | Boolean |
|---|---|---|
| `pop.iiiii` | `222`, `-2079391633` (`W1`), `-2079391522` (`0x840F00DE`), `1000`, `1001` | `222`, `-2079391633` (`W1`), `1000`, `1001`, (below the sentinels) |
| `pop.ilii` | `222`, `-8930918580354088849` (= `0x840F00DE840F006F`, low word `W1`), `1000`, `1001` | `222`, `4297182871663` (= `1000 << 32 | W1`), `1001`, (below) |
| `pop.iili` | `222`, `-2079391633`, `4297182871774` (= `0x3E8840F00DE`: `0x840F00DE` and `1000`), `1001` | `222`, `-2079391633`, `4299262264296` (= `1001 << 32 | 1000`), (below) |
| `pop.idii` | `222`, `-0.00` (the double `-3.98e-289` of those 8 bytes), `1000`, `1001` | `222`, `0.00`, `1001`, (below) |

Observed: the instruction after the operand word ran (`222` is on top), so a Float or Boolean push
**advances the instruction pointer by exactly one 4-byte operand word**, as an Int32 push does. A
Boolean push leaves **4 bytes**, the operand word raw (an Int64 pop takes it and `1000`). A Float push
leaves **8 bytes**: the operand word and the 4 bytes after it, copied raw (not converted from a
32-bit float: the Int64 pop returns the two words unchanged); a Double pop takes exactly those 8 bytes
and `1000`, `1001` are intact below them. The stack grows downward (the lower word is popped first).
The 8 bytes are read past the instruction's end, so a Float push is not a self-contained
instruction; no compiler output holds one. `datawin` now reads and writes both with one word.

## Points the translation follows beyond the first probes

`speculation_cases` (ids `remx`, `cmpx`, `convsx`, `convbx`, `tostrx`, `tostrt`; 2175 cases per runner, 128
more `tostrt` on some; rows in the results files, runners `bc15-1.0.0.1255`, `bc15-linux-1.0.0.1757`,
`bc15-linux-1.0.0.1763`, `bc16-1.0.0.1539` and the four bytecode 17 runners). The ids use groups the
translation's result checker (`runner_results.rs`) does not read. A model is called **established** only
if it explains every probed point; a count is given with each. "Translation" is the rule in
`translate/ops.rs`, `translate/runner_results.rs` and `runtime_bodies.rs` as of commit `08ab8c6e`.

### `Rem` dividends (`remx`: 30 dividends against 15 Double, 4 Int32 and 5 Variable divisors, all of magnitude at least 1; plus Int32 and Int64 edge pairs)

Dividends: 0, -0, +-0.5, +-1.5, +-7.9, 2^31 + 0.5 forms, 2^32 (+ fractions), 1e15 + 0.5, +-(2^53 - 1), +-2^53,
+-(2^53 + 2), 2^54, +-1e18, 2^63, +-1e19, +-1e300, NaN, -NaN, +-inf.

- **Fitted rule, established on 732 points, identical on the bytecode 15 Windows, bytecode 15 Linux (two) and
  bytecode 16 runners:** both operands become Int64 (truncation toward zero; a value outside the Int64 range,
  a NaN and an infinity become `-9223372036854775808`), the 64-bit quotient is truncated division,
  and `-9223372036854775808 div -1` is `-9223372036854775808`; the result is read back as a Real.
  Example points: `1e19 div 2` is `-4611686018427387904`, `NaN div 3` is `-3074457345618258432`, `inf div 1`
  is `-9223372036854775808`, `-0 div 3` is `0`, `9007199254740994 div 3` is `3002399751580331`.
- **Translation** `trunc(a / trunc(c))`: **confirmed** for every finite dividend below 2^63 in magnitude,
  fractional ones and ones above 2^53 included (no point differs); **contradicted** for NaN, both infinities
  (the runner gives the Int64 value above, the translation NaN or infinity: 96 points) and for a dividend of
  2^63 or more in magnitude (117 points). A divisor of -1 with those dividends is the `INT64_MIN` case above.
- **Int32 minimum div -1** (`rem.i.i -2147483648i -1i`, and `rem.d.i` with an Int32 dividend): the Linux runners
  die with SIGFPE (exit code 136), the Windows runners show a dialog whose text could not be read, on all eight runners.
  The bytecode 17 runners also show a dialog (text not read) for `-9223372036854775808 div -1` (Int64), where bytecode 15 and 16
  answer `-9223372036854775808`. All bytecode 17 runners agree with each other on every point and agree with the
  fitted rule where they do not stop.
- **Int64 operands** (`rem.l.l`): the 1.0.0.1757 runner differs from the others at `INT64_MAX div -1`
  (`-9223372036854775808`, the others `-9223372036854775807`) and at `-(2^63 - 1) div 2` (`-4611686018427387904`, the others
  `...903`), as if the quotient went through a Double there; not otherwise probed.

### `Cmp` of NaN and infinity (`cmpx`: 7 specials, all pairs, 6 kinds, typed and Variable, plus NaN and inf against Int32 and Int64: 618 points)

- **Bytecode 15 and 16 (all four runners), established on all 618 points:** let `f = a - b` (NaN when either is NaN
  or the two are equal infinities). If `f` is NaN every comparison, `==` `!=` `<` `<=` `>` `>=`, is false.
  Otherwise `==` is `|f| <= eps`, `!=` is `|f| > eps`, `<` is `f < -eps`, `>` is `f > eps`, `<=` is `f <= eps`,
  `>=` is `f >= -eps` (eps 1e-5).
- **Translation:** `eps_eq_diff_f64` / `eps_ne_diff_f64` (`|diff| <= eps` / `> eps`, false for a NaN difference) **confirmed**,
  including the two speculated points (`NaN != finite` is false, `inf != inf` is false). `eps_lt/gt` confirmed. `eps_le_f64` and
  `eps_ge_f64` **contradicted** for two equal infinities (`inf <= inf`, `-inf <= -inf`, `inf >= inf`, `-inf >= -inf`): the
  runners give false, the translation's `a == b` clause gives true (16 points).
- **Bytecode 17 (four runners, identical)**, not translated: `inf == inf` and `-inf == -inf` are true, `NaN != NaN` is true, but `NaN != x` is
  false for any other `x`, `inf != inf` is false, and `NaN >= NaN` is true; a rule `Eq = (a == b) or |f| <= eps`,
  `Ne = (both NaN) or |f| > eps` leaves 64 of 618 points unexplained (`NaN >= NaN` and similar), so no rule is established.

### `Conv` from String to Double and Int32 (`convsx`: 227 strings, typed `conv.s.d`/`conv.s.i`; a quarter also via Variable)

Strings: signs and sign pairs, white space of every kind before and after (space, tab, LF, VT, FF, CR, NBSP, U+2000, U+2003, U+3000,
ZWSP, NEL, BOM), exponents (`1e`, `1e+`, `.e3`, `1e400`, `5e-324`, `1d3`), `0x`, `0X`, `$`, `&H`, octal and binary prefixes,
hex floats (`0x1p3`, `0x1.8`), `inf`/`infinity`/`nan` in several cases and with suffixes, `1.#INF`, `1.#QNAN`, integers
at the 32- and 64-bit limits, 20 to 400 digit strings, 50 leading zeros, a 40-digit mantissa with `e-300`, the empty
string, text, and Arabic-Indic, full-width, superscript, fraction and Devanagari digits. The Double result is read back
twice, with the runner's two-decimal print and as `%g` (`conv.d.s`).

- **To Int32, established on all 227 points of each of the four runners:** `atoi`: optional C white space (`" \t\n\v\f\r"` only),
  optional sign, decimal digits, 0 if there are none, clamped to the 32-bit range (a 40-digit string and `18446744073709551616` give
  `2147483647`; `-9223372036854775809` gives `-2147483648`). **Translation `string_to_int_f64` (C `atoi`): confirmed**, on Windows and Linux alike. A hexadecimal
  prefix gives 0 (`0x10`, `$FF`), on Linux too.
- **To Double:** `strtod` fits every point except the following, so the translation's `strtod_f64` (decimal only, hexadecimal
  integer only when `hex`) is **contradicted** at these:
  - **Windows bytecode 15:** `1d3` is `1000` (the `d` exponent is accepted). Every other one of the 227 strings (every
    white space and unicode case included) agrees with the translation; `0x10` is 0 as modeled; `inf` and `nan` spellings give 0.
  - **Linux bytecode 15 (two runners) and 16, identical:** hexadecimal floats (`0x1p3` is 8, `0x1.8` is 1.5, `0x.8` is 0.5, `0x1.8p1` is 3),
    and `inf`, `Inf`, `INF`, `+inf`, `-inf`, `infinity` (any case), `infin` and `infx` give infinity, and `nan`, `NaN`, `NAN`, `-nan`,
    `+nan`, `nan(0x1)`, `nan()`, `nane` give NaN (a `-nan` is a negative NaN). The translation gives 0 for all of these; it
    models the hexadecimal integer form only.
  - Both platforms agree with the translation on: no white space other than C's, `1e` and `1e+` (1), `.e3` (0), `1e400` (infinity), `5e-324`
    and `2.2250738585072014e-308` (exact), 400 nines (infinity), 50 leading zeros, `1.5.5` (1.5), `1..5` (1), `1,5` (1),
    unicode digits (0), `-0` (`-0` printed as `0` by the runner's print, the `%g` readback gives `-0`).
- **The hexadecimal and the NaN/infinity spellings follow the platform, not the bytecode version** (next section): the translation
  turns hexadecimal on for bytecode 16 only; the Linux bytecode 15 runners also read it.
- **Bytecode 17** (not translated): prefix parsing as in bytecode 15 up to 2024.4 and strict from 2024.11 (`12abc`, `12 ` and `1.5` to Int32
  are errors from 2024.11: 208 points differ between the 2024.4 and 2024.11 runners in `convsx`, 6 more in `convbx`); the 2023.8 runner parses
  `0x10` to Int32 as 0 and the later ones as 16 (18 points differ between 2023.8 and 2024.4).

### `Conv` from String to Bool (`convbx`: 55 strings, typed and Variable)

- **Bytecode 15 and 16 (four runners, identical), established on all 110 points:** the result is 1 for the string `true` (exactly; `TRUE`,
  `True`, `true1`, `t`, `1`, `2`, `10`, `0.6`, `yes` and all others are 0) and 0 for every other string tried (54).
- **Translation** "false for every string": **contradicted** for `true`. Everything else confirmed.
- **Bytecode 17** (not translated): `true`, `TRUE`, `True` and numbers above 0.5 give 1; a non-number is an error; `nan` gives 0 and
  `inf` 1; from 2024.11 a number with trailing text (`1x`, `1  `, `12abc`) is an error.

### Characters that are not ASCII in `Conv` from String (`nonascii` rows; `runner_non_ascii_cases`)

Observed 2026-10-23/24 on all eight runners. The translation's rule was "a character that is not ASCII ends what is read"; it had
28 probed characters (`convsx`) and was extended to the rest on no evidence. The sweep (`non_ascii_groups` in `gm_probe.rs`):

- every byte 0x80 to 0xFF alone (invalid UTF-8 for 0x80 to 0xC1 and 0xF5 to 0xFF, a truncated sequence for a lead byte);
  every lead byte 0xC2 to 0xF4 with valid continuation bytes (2-, 3- and 4-byte forms); truncated, continuation-only,
  overlong (also of the ASCII `1`, `0`, `-`, `+`, `.`, space and `e`), surrogate, above-U+10FFFF, 5- and 6-byte sequences;
- code points of every general category (Cc, Cf, Cn, Co, Lm, Lo, Lt, Ll, Lu, Mc, Me, Mn, Nd, Nl, No, Pc, Pd, Pe, Pf, Pi,
  Po, Ps, Sc, Sk, Sm, So, Zl, Zp, Zs; Cs cannot be written in UTF-8, the surrogate sequences stand for it) of 2, 3 and 4
  bytes: all Zs (U+00A0, U+1680, U+2000 to U+200A, U+202F, U+205F, U+3000), U+2028, U+2029, the format controls (U+00AD,
  U+0600, U+061C, U+180E, U+200B to U+200F, U+202A to U+202E, U+2060 to U+2064, U+2066 to U+2069, U+FEFF, U+FFF9 to U+FFFB,
  plane 1 and 14 ones), 19 Nd from 15 scripts (including full-width and mathematical digits), 14 No, 6 Nl, 23 signs (U+2212,
  U+FF0B, U+FF0D, U+FE62, U+FE63, the dashes U+2010 to U+2015, superscript and subscript signs, U+00B1, heavy plus and
  minus), 11 points (U+FF0E, U+066B, U+066C, U+2024, ...), 18 letters that a reader could take for `e`, `x`, `d`, `i`,
  `n`, `f`, `t` (full-width `E e X D d i n f t`, script `e`, Kelvin sign, long s, dotless i, infinity sign);
- each in the positions `X12` (leading), `12X` (trailing), `1X2` (embedded) and, for the bytes, sequences, white space,
  format controls, digits, signs, points and letters, also `X-12`, `-X12`, `1.X5`, `1eX3`, `1e-X3`, `0xX1`; converted to
  Double (`conv.s.d`, read back with `%g` too) and Int32 (`conv.s.i`, `atoi`), and to Bool (`X true`, `true X`, `tr X ue`,
  `X12`, `12X`, `1X2`). Also the ASCII prefix of each string, converted the same ways (`[prefix]` rows), and four controls.
  The bytecode 15 and 16 runners ran all of it (8853 distinct strings per runner, 2093 of them Bool); the bytecode 17
  runners the reduced sweep (3327 strings, 1298 Bool): no sign/fraction/exponent positions, Int32 only for code points.
- Strings that are not UTF-8 cannot be a `Strg` entry (`String`): the build writes a placeholder of the same length and
  overwrites it in the built file (`patch_raw_strings`). **Controls** that the bytes arrive: `string_length("\xe9")` is 1,
  `ord` of `"\xc0\xb1"` (the overlong `1`) is 49, of `"\xe9"` 36864 on all four bytecode 15 and 16 runners (identical
  output on the Windows one): the runner's string functions decode UTF-8 leniently, while the conversions below read the
  raw bytes (the overlong `1` does not count as a digit).

**Rule, fitted and established for every point:** the conversion reads the *ASCII prefix* of the string, the part before the
first byte of 128 or more or the first NUL, as the C library does on a string of its own, and ignores the rest.

- Bytecode 15 and 16 (four runners): Double and Int32 are the prefix's (`strtod` / `atoi`, the platform's grammar; 0 for an
  empty prefix); Bool is 1 exactly when the C string (to the first NUL) is `true` (`"true\0"` is 1; `"true\x80"`, `"\0true"`,
  `"tr\0ue"` are 0). Explains all 8853 points on each (no mismatch against the prefix rows, nor against glibc's `strtod`/`atoi` on the
  prefix, which also fits the Windows runner for these strings).
- Bytecode 17, 2023.8 and 2024.4 (prefix parse): a string gives what its prefix gives, a value or the runtime error (an empty
  or non-numeric prefix is `unable to convert string ... to float`, so a leading character that is not ASCII is an error),
  on all 3327 points of each.
- Bytecode 17, 2024.11 and 2024.13 (strict): every string with a byte of 128 or more before its first NUL is an error (3305
  points; the 22 others are the prefix rows and strings ending at a NUL, which give the prefix's answer). White space that is not
  ASCII is not skipped (U+00A0, U+2000 to U+200A, U+3000, U+0085 ... all error, on every runner).
- The one error dialog read (`"\x8012"`, 2023.8 and 2024.11): `unable to convert string "\ufffd12" to float`. The other stops
  were not read (`GM_PROBE_NO_TRACE`); they are taken to be the same by the same silence signature (UNVERIFIED).
- No position, character or byte differed from the rule; no runner treats any non-ASCII character or byte as white space, a
  sign, a digit, a point, an exponent letter or a hexadecimal digit. The IR bodies already followed this (`c_library_unit_at`
  returns the unit, every unit of 128 or more fails every test); the only difference found was the NUL in the Bool comparison,
  fixed (`string_to_bool_c`). `translate/runner_results.rs` checks the rows: every bytecode 15 and 16 row is translated,
  run under `bun` and equal to the runner's (8853 added per file), and `non_ascii_rule_*` fits all eight files to the rule.
- What this does not cover: the locale the runners set (the rule is what they did), a `Variable` operand, the Linux bytecode
  17 runners (none ran), and what a string of the IR holds for an invalid byte (an IR string is a Rust string; the check maps
  a byte to the character of that number, and the conversions only ask whether a unit is below 128).

### `Conv` Double to String (`tostrx` 57 values, `tostrt` 128 values written with a 5 in the seventh significant digit)

- **Windows bytecode 15, established on all 178 points:** the C `%g` conversion at six digits from the double's 17-significant-digit
  decimal expansion (`%.17g`), rounded half up. `12345.65` (exactly `12345.649999999999636...`) gives `12345.7`; `100000.5`
  gives `100001`, `100002.5` gives `100003`; `1234565` gives `1.23457e+006`.
- **Linux bytecode 15 and 16, and the bytecode 17 Windows runners, established on all 178 points:** the exactly rounded `%g`, ties to even
  (`100000.5` gives `100000`, `100002.5` gives `100002`, `1234565` gives `1.23456e+06`, `12345.65` gives `12345.6`).
- **Translation** `format_g_f64` (JavaScript `toExponential`/`toFixed`: exact value, a tie goes to the larger digit): it is the Windows
  rule on exact ties and the Linux rule off them, so it is **contradicted** on both: it differs from the Windows runner at 13 of the 128
  `tostrt` points (for example `12345.65`: translation `12345.6`, runner `12345.7`) and from the Linux and bytecode 17 runners at 16 (for
  example `100000.5`: translation `100001`, runner `100000`). The 50 non-tie values of `tostrx` agree with it on all runners.
- **Spellings** (infinity, NaN, zero): `-inf` is `-1.#INF` (Windows 15), `-inf` (Linux), `-inf` (Windows 17); `-0` is `-0` on all; `NaN` is
  `1.#QNAN`, `nan`, `nan`. **The sign of a NaN is printed:** the x86 default NaN (sign bit set, `0xFFF8000000000000`) prints `-1.#IND`
  (Windows 15), `-nan` (Linux), `-nan(ind)` (Windows 17), a quiet NaN with the sign clear prints `1.#QNAN`, `nan`, `nan`, a signaling NaN
  `1.#QNAN`, `nan`, `nan(snan)`; a negative one `-1.#QNAN`, `-nan`, `-nan(snan)`. The translation's `1.#QNAN` / `nan` for every NaN
  is right for the sign-clear quiet NaN only; the NaN that `0/0` or `inf - inf` produces on x86 has its sign set, and JavaScript cannot
  tell the two apart. `-inf` and `-0` as the translation spells them: **confirmed**.

### Platform or bytecode version

The data file does not say which platform its runner is. Local runners: Windows bytecode 15 (10 Second Ninja X) and 17; Linux bytecode 15
(VA-11 Hall-A 1.0.0.1757, 12 is Better Than 6 1.0.0.1763) and 16 (Undertale). **No Windows bytecode 16 runner and no other bytecode 16
runner exists locally.** Linux bytecode 17 runners exist (Chronicon, SPACE_MECH_PILOT) but produced no result (above). The Windows runners have a statically linked CRT and call wine's kernel32 for locale and character-class work; there's no evidence the Windows rows measure anything other than Microsoft's CRT.

- The three Linux runners (bytecode 15 twice, 16) give **identical** output on `convsx` (0 of 586 differ), `tostrx`/`tostrt`, `convbx`, `cmpx`; the Windows
  bytecode 15 runner differs from them in 61 `convsx` points (hexadecimal, `inf`/`nan` spellings, `1d3`) and 48 `tostrx` points (exponent
  width, tie rounding, NaN/infinity spelling). So those differences belong to the **platform's C runtime**, not to the bytecode version.
- The only differences among the three Linux runners are the Int64 `Rem` points of the 1757 build (above); nothing between 15 and 16.
- The bytecode 17 Windows runners match the Linux runners on tie rounding and exponent width (two digits) and differ only in NaN spelling
  (`nan(ind)`, `nan(snan)`), i.e. the newer Windows C runtime.
- **The translation selects `crt3` (three-digit exponents, `1.#QNAN`), `crt2` and hexadecimal by bytecode version** (15 / 16, 17): the data
  here show the selector should be the runner's platform and C runtime, which the data file does not record. A bytecode 15 game that
  ran on Linux (VA-11 Hall-A, 12 is Better Than 6 are such, both local ones) would print `3e+09`, accept `0x10` and `inf`; the translation
  treats every bytecode 15 game as the Windows runner.
  The translation now selects them by the runner's platform and bytecode version (`translate/runner.rs`, `CLibrary`), the
  platform being read from the input file (`game.unx` is Linux, a `.exe` or a `data.win` beside one is Windows, anything else
  unknown and refused).

### Functions of numbers and strings (`fn.` rows, `*.functions.tsv`; `runner_function_cases`)

Observed on 2026-12-25 on all thirteen runners: 101 built-in functions with number and string arguments that read no
state of the game, as many of them as the runner has, 24,000 to 27,300 calls per runner. A row's id is the call (`fn.string_pos "a" "banana"`); the output of
a number is `value | kind | the 64 bits of the double, as an Int64`, of a string `<text> | kind | string_byte_length`.
The IR bodies are in the frontend's `function_bodies.rs`, and `translate/function_results.rs` compares each one with every row.

"15W" is the two Windows bytecode 15 runners (466 and 1255), "15L" the two Linux ones (1757 and 1763), "16" `bc16-1.0.0.1539`, "17" the eight bytecode 17
runners, "2022" the first two of those. 2022.11 and later runtimes were compared too: 2023.11 differs from 2022.11 in most
of the rules below, 2024.4.0 and 2024.4.1 only in `string_delete`, `sqrt` and `point_in_triangle` from 2023.11, 2024.11 only in `string_delete` and the refused `string_upper` (of `ÿ`) from 2024.4, 2024.13 only in
`string_format` of 1e300 from 2024.11, and 2024.14 in `string_delete`, the last bit of three
`arccos` and `darccos` results, and the refused `filename_dir` and `filename_path` from 2024.13.

**A number argument read as an integer** (positions, counts, colors) truncates. On 15 and 16 what is outside 32 bits is
-2^31; a NaN and an infinity are 0 on 15 and -2^31 on 16. On 17 it is the low 32 bits of the number, and 0 for a NaN,
an infinity and what is outside 64 bits.

| function | rule | differs by runner |
|---|---|---|
| `round` | nearest, ties to even | 15, 16: outside 32 bits -2^31, a NaN too, but 0 on 466 and 1757; 2022: a NaN and an infinity are 0; 17: a NaN and an infinity unchanged, 2^63 is -2^63, beyond 0 |
| `string_length` | code points | no |
| `string_char_at`, `string_ord_at` | a position below 1 is the first character | past the end `""`, -1; on 17 from 2023 on `string_ord_at` just after the end is 0 |
| `string_copy` | count below 1 is `""` | 466 and 1757 end the copy with an extra NUL when it reaches the end; 1255, 1763, 16 and 2022 return other memory from a start after the end; 15W and 16 stop for a start of 2^31 - 1 |
| `string_insert` | | only for a position of -2^31 |
| `string_delete` | | 15, 16: a start outside the string deletes nothing, a count below 1 returns the end of the string alone. 17 up to 2023.11: a position outside the string or a count below 1 deletes nothing. From 2024.4 on: a negative position counts from the end, one before the string is its first character and one after it its last (2024.4: its end; 2024.14: either deletes nothing), a negative count deletes backward; 2024.14 also writes a line to the debug output for a position outside the string |
| `string_pos` | 0 when absent | an empty string is at 0 on 15, 16 and 2022, at 1 later |
| `string_count` | occurrences overlap; an empty string counts the characters | no |
| `string_replace`, `string_replace_all` | an empty string to replace changes nothing | no |
| `string_digits`, `string_letters`, `string_lettersdigits` | ASCII only | no |
| `ord` | `""` is 0 | no |
| `chr` | 0 is `""` | 15, 16: the low 16 bits (the low 7 of a negative number), so some results are not UTF-8; 2022: the low 7 bits of a negative number; 17: code points, a negative number or one above U+10FFFF gives bytes that are not UTF-8 |
| `string_format` | `%{total + decimals}.0{decimals}f` with `printf` on 15 and 16, so a negative total pads on the right | 15W rounds the 17-digit expansion half up and writes `1.#INF`; the others round the exact value, ties to even; a negative number of decimals gives `-2f` on 15W, `%10.0-2f` on 15L and 16, and is 0 on 17; a NaN and an infinity are 0 on 466 and 1757; 2022.1 formats 0.5 as `1`; 17 counts the point in the width |
| `color_get_value`, `color_get_saturation`, `color_get_hue` | single precision | 15, 16 round to an integer, 17 does not; 15W has the wider intermediates of the x87 unit |
| `make_color_hsv` | single precision | 15, 16 take the low 8 bits of each component, 17 clamps it to 0 to 255 without rounding |
| `merge_color` | each channel rounded to even, its low 8 bits kept | 15W in double precision, the others single; a NaN or infinite amount is 0 on 15 and gives color 0 on 16 and 17 |
| `rectangle_in_circle` | corners given the wrong way round are not swapped | a NaN and an infinity are 0 on 15 |
| `dot_product_normalised`, `dot_product_3d_normalised` | single precision | 15W only stores singles; a NaN and an infinity are 0 on 15 |
| `filename_name` | after the last separator | 15 looks for `/` only when there is no `\\`, 16 and 17 take the later one |
| `filename_ext` | from the last point | 15W looks in the name only; 1763 stops on most arguments |
| `filename_change_ext` | | 15 and 16 return `""` or stop; 17 replaces from the last point, and adds a point only when there was none |
| `string_starts_with`, `string_ends_with`, `string_last_pos`, `string_pos_ext`, `string_last_pos_ext` | a search back from after the end returns a position as much too large | 17 only; the two searches from a position follow other rules in 2022 (not fitted) |
| `string_hash_to_newline` | `#` is CR LF | not on 15; `\\#` stays on 16 and 2022 and is `#` later |
| `abs`, `floor`, `ceil`, `sqr`, `exp`, `ln`, `log10`, `log2` (`ln(x) / ln(2)`), `logn` (`ln(x) / ln(n)`), `lerp`, `dot_product_3d` | in doubles | a NaN and an infinity are 0 on 466 and 1757, here and in the next five rows |
| `sign`, `frac` | the sign of a NaN is -1 and of -0 is 0; `frac` keeps the sign of the argument, for a zero and an infinity too | |
| `power` | as C: 1 to any power is 1 | 15W: a NaN on either side gives a NaN |
| `sqrt` | outside its domain it stops the runner | from 2024 on -0.00001 to 0 gives 0 |
| `clamp`, `max`, `min` | comparisons from left to right (`x < low`, then `> high`; `so far < next`), so a NaN limit does not limit | 466 and 1757 compare a NaN and an infinity as 0, `max` and `min` return them |
| `mean`, `dot_product` | the sum starts at 0 | 466: `dot_product(a, b, c, d)` is `a * b + c * d` |
| `sin`, `cos`, `tan`, `arcsin`, `arccos`, `arctan`, `arctan2` | the C functions | 15, 16: the argument and the result are singles; before 2023 a result within 0.00001 of 0 is 0; `arcsin` and `arccos` stop outside -1 to 1, but 17 takes up to 0.00001 outside as the limit |
| `dsin` and the other degree forms, `degtorad`, `radtodeg` | `x * PI / 180`, `x * 180 / PI` in this order | 15, 16: with PI as a single |
| `lengthdir_x`, `lengthdir_y`, `angle_difference`, `point_direction` | singles; a component within 0.0001 of 0 is 0; a direction is from 0 to 360 | 15W stores fewer singles |
| `point_distance`, `point_distance_3d`, `point_in_circle`, `point_in_rectangle` | singles | 15W stores fewer singles; 15L and 16 do not round the distance |
| `point_in_triangle` | an edge from the second to the third corner is outside, the other two are inside | before 2024 in singles |
| `rectangle_in_rectangle` | 1 when the first is inside the second, 2 when they overlap; the corners may come in any order | |
| `color_get_red`, `color_get_green`, `color_get_blue` | | 15, 16: a signed division and remainder, so a negative color has negative channels; 17: the byte |
| `make_color_rgb` | `red + green * 256 + blue * 65536` in 32 bits: a channel over 255 carries into the next | |
| `matrix_build` | rotation about y, x, z in singles, columns scaled | 15W stores fewer singles |
| `db_to_lin`, `time_bpm_to_seconds`, `time_seconds_to_bpm` | `pow(10, x / 20)`; `60 / x`, infinity for `x` of 0 or less or a NaN | 17 only |

**Not compared.** The checker leaves out rows by their arguments, and counts them: on 15 and 16 a string with a character
above U+FFFF (the runner reads its four UTF-8 bytes as if they were three; 732 rows, 430 on 466 and 1757), and before 2023 `string_copy` from after the end (198 or 211 rows,
memory after the string); `string_format` of 1e300 before 2024.13 (the text overflows a buffer: garbled on Linux, a stop on
Windows; 11 rows) and with a width or number of decimals of 10^9 or more (mostly stops; 4 to 7 rows). For the 3 (15, 16) or 4 (17) `chr` rows whose result
is not UTF-8 the body returns U+FFFD. On 15W an angle of 10^15 or more is left out (the x87 unit reduces it with its own pi). Where `sqrt`,
`arcsin`, `arccos`, `darcsin` or `darccos` stops the runner the body returns a NaN, and the checker counts it.

**Not to the last bit.** The logarithms, `exp`, `power` and the trigonometric functions come from the C library of the runner and
from the JavaScript engine here, and neither rounds them exactly. The checker counts the results that are off and by how much
(`off` in `translate/function_results.rs`).

466 and 1757 print the bits of a double through a double, so their rows have 53 of the 64 bits and are compared at that.

**Probed, with no body:** `string_upper` and `string_lower` (outside ASCII the runner asks the host's tables, so
the rows show wine's and glibc's), `string_byte_at` (reads memory before or after the string), `ansi_char` and `base64_decode` (results that are not
UTF-8), `filename_path`, `filename_dir` and `filename_drive` (part of the results depends on the save directory), `rectangle_in_triangle`
and `base64_encode` (not fitted or not written yet), `lin_to_db` (20 times the correctly rounded logarithm, which no IR primitive promises: `Math.log10` differs in the last bit for 44 of 217 values), `string_copy` on 466 and 1757, `filename_ext` on 1763,
`string_pos_ext` and `string_last_pos_ext` on 2022, and `string_format`, `sin`, `cos`, `tan`, `dsin`, `dcos` and `dtan` on 2022.1. A runner that was not run
has none of the bodies.

## What this settles or contradicts in TODO.md and the translation

The frontend's translation of these operators follows these results since the commits after this
section was written (`crates/frontends/reincarnate-frontend-gamemaker/src/translate/runner_results.rs`
checks every typed case of the result files; TODO.md lists what stays refused and why). What the
observations settled or contradicted, against the entries in "GameMaker bytecode operators refused
because a source does not establish them" and the rules that were translated from HTML5:

- **`Rem`.** Settled by observation on all six runners: `7 div 0.5` is a divide-by-zero error
  (the divisor is truncated to an integer first, as HTML5 `yyfdiv` does); `5 div 0` is the same
  error; the result truncates toward zero (`-7 div 2` is `-3`). **Contradicted:** HTML5's truncation of
  both operands to int32 (`2^40 div 3` is `366503875925`, not a 32-bit result). `Mod` is `fmod`
  with the dividend's sign and a zero divisor is an error "DoMod :: Divide by zero"; the translated
  `%` (NaN for a zero divisor) differs from it.
- **Arithmetic on two Int32/Int16 operands.** Settled for typed `Int32`: add, sub and mul wrap at 32
  bits; typed `Int64` wraps at 64 bits; through Variable the result is a Real (no wrap). A typed
  Boolean operand of `add` or `rem` is a runtime error, through Variable it is the number.
- **Non-`+` string arithmetic.** Bytecode 15 and 16 raise an error for `-` and `div` on a String; bytecode 17
  parses the string as a number (and raises `unable to convert string ... to float` if it is not a
  number). `+` with a string on the left and a number on the right is an error on all; with the number
  on the left it is a sum on 17 and an error on 15 and 16. `number * string` (through Variable)
  repeats the string; `string * number` is an error; the typed `mul.s.i` stops the runner with no
  readable message.
- **`Cmp` String against number.** Bytecode 15 and 16: always false, no error; bytecode 17: the
  string is parsed (`"5" == 5` is true) and a non-number is an error. The translated number-against-number
  comparison is consistent (approximately equal within about 1e-5, ordered comparison false inside the
  band, NaN equal false); **contradicted** on the bytecode 15 and 16 runners for `NaN != NaN` (false there)
  and `inf == inf` (false there; true on 17).
- **`Conv` from String.** HTML5's regular-expression prefix parse matches bytecode 15 and 16 (and 17
  up to 2024.4) for Double and Int32; it does not match bytecode 17 from 2024.11 (strict) or any 17
  for a non-number (error where HTML5 and 15/16 give 0). `Conv` String to Bool is 0 on 15 and 16 for
  every string tried.
- **`Conv` Real to String.** Not HTML5's two decimals: `%g`-like, six significant digits, with a
  platform-dependent exponent and NaN spelling. A Bool converts to `true`/`false` when typed and to `1`/`0`
  through Variable.
- **`Shr` of a negative Int64.** `-5 >> 1` is `-3` on all six runners: HTML5's `-2` is
  contradicted; Underanalyzer's C# and `Long.shiftRight` are confirmed.
- **`Shl` count (`emit_gml_bitwise_int64`, commit `5e9f61f8`).** The translation gives 0 for a count
  in [64, 2^31) (HTML5 `yyfbitshiftleft`, Underanalyzer's folding) and masks every other count to 6
  bits through `shl_i64`. **Contradicted on bytecode 16 and 17**: all five runners take every count
  modulo 64 (`1 << 64` is `1`, `1 << 65` is `2`, `1 << 128` is `1`, `1 << -1` is `1 << 63`).
  **Also contradicted on bytecode 15**, for a negative count: that runner gives `0`, where the
  translation masks it (`1 << -1` would be `-9223372036854775808`). Only the bytecode 15 runner
  agrees with the translation, and only for counts from 64 up to 2^31. The `shl_i64` builtin
  itself (mask the count to 6 bits, `lower.rs`, `const_fold.rs`) is exactly the bytecode 16 and 17
  behavior. The same masking holds for `>>` on those runners (`-8 >> 64` is `-8`); on bytecode 15 `>>`
  follows the same low-byte rule with the sign fill (`-1`) in place of 0.
- **Real to Int32.** The translated rule (ToInt32, modular) is **contradicted**: every out-of-range
  value, NaN and infinity gives `-2147483648`; in range it truncates toward zero.
- **Real to Int64.** HTML5's saturation and NaN-is-0 are **contradicted**: every out-of-range value,
  NaN and both infinities give `-9223372036854775808`; in range it truncates toward zero.
- **`Push` Float/Boolean.** Observed on all six runners (stack contents, not inferred): the
  instruction pointer advances by one 4-byte operand word; a Boolean leaves a 4-byte slot with that
  word, a Float leaves an 8-byte slot with that word and the 4 bytes after it. This settles
  UndertaleModTool's contradiction in favor of `CalculateInstructionSize` (one operand word) and
  `datawin` `decode`/`encode` and the CODE scan no longer refuse these two types (`Operand::Word`).
  Not tested: pushes with bits outside the low nibble of the third byte (still refused).

The platform question is answered in the next section (the two Linux bytecode 15 runners).

## Running it

```sh
Xvfb :77 -screen 0 1024x768x24 -nolisten tcp &
scripts/prepare-gm-linux-runner.sh ~/path/to/Undertale /tmp/gm-linux-runner
GM_PROBE_DISPLAY=:77 GM_PROBE_WORK=/tmp/gm-probes GM_PROBE_LINUX_RUNNER_DIR=/tmp/gm-linux-runner \
  cargo test -p datawin --test gm_runner_probes -- --include-ignored --nocapture
```

Without `GM_PROBE_DISPLAY` the ignored tests print `SKIPPED` and pass. The disputed cases take
about 20 minutes per Windows runner (`runner_value_cases` about 2, `runner_instance_cases` a few seconds, `runner_array_cases` 95 for all eight with `GM_PROBE_PATIENCE=3` on a loaded machine) and about an hour for the Linux runner (each runtime error
costs a restart and a trace run); `GM_PROBE_RUNNERS` and `GM_PROBE_CASES` narrow a run, and `GM_PROBE_PATIENCE=3` triples every time limit for a loaded machine. The runners of installed games that are not corpora are found in
`GM_PROBE_GAMES_DIR` (Steam's `steamapps/common`). `runner_function_cases` takes 4 to 6 minutes per runner. `runner_non_ascii_cases` also takes `GM_PROBE_PART=k/n` (every n-th case; give each part its own `GM_PROBE_WORK`, a wine prefix cannot be shared by two runs), `GM_PROBE_PREFIXES_ONLY` and `GM_PROBE_BOOLS_ONLY`; a bytecode 17 runner restarts for every error (about 7 seconds each, the 3327-string sweep took under an hour in four parts per runner), the others run it in about 10 seconds.
