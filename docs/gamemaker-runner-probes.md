# GameMaker runner probes

Behaviour of the real GameMaker VM runner, measured by running data files built from scratch
(`crates/formats/datawin/tests/common/gm_probe.rs`, `tests/gm_runner_probes.rs`). A probe is a
`Form` of typed chunks (a game with one room, no objects, no assets) whose room creation code
runs the instructions under test and prints what they leave on the stack with
`show_debug_message`. No game file is modified; runner executables are copied out of the game
directories into a work directory.

Everything below was observed on 2026-10-18. Statements marked *inferred* are readings of the
observations, not observations. Full per-case output: `docs/gamemaker-runner-probes/results/`
(tab separated: runner, case id, description, output; `| ` separates the printed value from the
printed kind).

## Runners

| id | game | executable | bytecode | data version of the probe | runner banner |
|---|---|---|---|---|---|
| `bc15-1.0.0.1255` | 10 Second Ninja X | `10SNX.exe` (Windows, x86) | 15 | 1.0.0.1255 | `v1.0(999)[r32908]` |
| `bc16-1.0.0.1539` | Undertale (Linux) | `runner` (Linux, 32-bit ELF) | 16 | 1.0.0.1539 | `Linux Runner V1.3`, `v1.0(999)[r32908]` |
| `bc17-2023.8` | Schism | `Schism Experimental.exe` | 17 | 2023.8 | `v2023.11(1)[r160]` |
| `bc17-2024.4` | Just Hit The Button | `Just Hit The Button.exe` | 17 | 2024.4 | `v2024.4(1)[r201]` |
| `bc17-2024.11` | Max Manos | `Max Manos.exe` | 17 | 2024.11 | not printed |
| `bc17-2024.13` | Max Manos 2 | `Max Manos 2.exe` | 17 | 2024.13 | `v2024.13(1)[r242]` |

All six run VM bytecode (none is YYC). The `data.win` of 10 Second Ninja X and Undertale has no
extension; those of Schism, Just Hit The Button, Max Manos and Max Manos 2 list the Steamworks
extension (every local bytecode 17 game does). The probe has an empty EXTN, so no extension is
loaded in any run.
Bytecode 16 has one corpus game with data, Undertale, which is a Linux game; there is no Windows
bytecode 16 runner locally.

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
  prefix needs `C:\users\<user>\AppData\Local\Temp`, which wine does not create; the 2023.11 runner
  stops with "Unable to create temporary directory" without it. A 2023.11 runner takes a null
  pointer fault after "Checking if INIFile exists" when there is no `options.ini` beside the data
  file; the harness writes `[Windows]\nSleepMargin=10`.
- **Linux runner.** It is a 32-bit ELF that needs OpenAL, OpenSSL 1.0.0, GLU, Xrandr and Xrender
  that NixOS lacks: `scripts/prepare-gm-linux-runner.sh` copies it, points its interpreter and RPATH
  at steam-run's 32-bit libraries and takes the rest from the Steam runtime under
  `~/.local/share/Steam/ubuntu12_32/steam-runtime` (read, not modified). It needs an X display
  too (`-headless` still opens one).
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

"All" below means all six runners. A runtime error is written `error "<message>"`.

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
  behaviour. The same masking holds for `>>` on those runners (`-8 >> 64` is `-8`); on bytecode 15 `>>`
  follows the same low-byte rule with the sign fill (`-1`) in place of 0.
- **Real to Int32.** The translated rule (ToInt32, modular) is **contradicted**: every out-of-range
  value, NaN and infinity gives `-2147483648`; in range it truncates toward zero.
- **Real to Int64.** HTML5's saturation and NaN-is-0 are **contradicted**: every out-of-range value,
  NaN and both infinities give `-9223372036854775808`; in range it truncates toward zero.
- **`Push` Float/Boolean.** Observed on all six runners (stack contents, not inferred): the
  instruction pointer advances by one 4-byte operand word; a Boolean leaves a 4-byte slot with that
  word, a Float leaves an 8-byte slot with that word and the 4 bytes after it. This settles
  UndertaleModTool's contradiction in favour of `CalculateInstructionSize` (one operand word) and
  `datawin` `decode`/`encode` and the CODE scan no longer refuse these two types (`Operand::Word`).
  Not tested: pushes with bits outside the low nibble of the third byte (still refused).

Bytecode 16 is one runner (Undertale, Linux build, 32-bit); its differences from the Windows
bytecode 15 runner (`"0x10"`, shift count, number formatting) cannot be separated into "bytecode 16"
and "Linux" with the runners available.

## Running it

```sh
Xvfb :77 -screen 0 1024x768x24 -nolisten tcp &
scripts/prepare-gm-linux-runner.sh ~/path/to/Undertale /tmp/gm-linux-runner
GM_PROBE_DISPLAY=:77 GM_PROBE_WORK=/tmp/gm-probes GM_PROBE_LINUX_RUNNER_DIR=/tmp/gm-linux-runner \
  cargo test -p datawin --test gm_runner_probes -- --include-ignored --nocapture
```

Without `GM_PROBE_DISPLAY` the ignored tests print `SKIPPED` and pass. The disputed cases take
about 20 minutes per Windows runner and about an hour for the Linux runner (each runtime error
costs a restart and a trace run); `GM_PROBE_RUNNERS` and `GM_PROBE_CASES` narrow a run.
