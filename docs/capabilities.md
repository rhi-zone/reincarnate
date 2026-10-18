# Capabilities

What the repo has today, one line each, with its entry point.

Status: present in code; not tested working, except as stated here. Ran on 2026-10-18: `cargo test --workspace --offline -- --include-ignored` (1305 passed, 0 failed) and `cargo clippy --workspace --all-targets --offline` (no warnings). The datawin corpus tests (`#[ignore]`) read the manifests in `~/reincarnate/gamemaker/*/reincarnate.json`; a corpus whose data file is missing prints `SKIPPED` and the test fails if no corpus has data. On that run 13 of 18 corpora had data (absent: chronicon, csd2, downwell, forager, momodora). The runner probe tests (`gm_runner_probes`) skipped in that run (no `GM_PROBE_DISPLAY`); they were run separately, results in `docs/gamemaker-runner-probes.md`. Nothing else was run: no `extract`, `emit` or `check` against a project; during the frontend migration `emit` was observed to fail identically before and after on all 13 games.

## core (`crates/reincarnate-core`)

- IR: builder (`ir/builder.rs`), printer (`ir/printer.rs`), types (`ir/ty.rs`, `TypeInterner` and `Module.types` in `ir/module.rs`), cross-module linker (`pipeline/linker.rs`, `link_modules`).
- Structurizer (`ir/structurize.rs`): CFG to if/while/for shapes; refuses irreducible subgraphs and nesting beyond `MAX_DEPTH` with `UnsupportedLowering`.
- Core builtins (`ir/module.rs`, `NUM_CORE_BUILTINS` = 66): f64 arithmetic and math, wrapping `Int(32)` and `Int(64)` `add`/`sub`/`mul` (`div_i64` too), 32- and 64-bit bitwise operations and shifts (`shl_i64`, `shr_i64`: arithmetic, count modulo 64), `trunc_f64_i64`, the C library conversions `format_g_f64` (`printf("%.*g")`), `strtod_f64` and `atoi_i32`, boolean, comparison and `select`.
- Passes (`transforms/`): `inline`, `constant-folding`, `cfg-simplify`, `mem2reg`, `redundant-cast-elimination`, `dead-code-elimination`, `validate-no-escaped-type-vars`, `coroutine-lowering` (refuses every function carrying coroutine metadata).
- Pipeline traits `Frontend`, `Backend`, `Checker` (`pipeline/`); presets `literal` and `optimized` (`pipeline/config.rs`).
- Project model: manifest, assets, runtime config (`project/`).

## cli (`crates/reincarnate-cli`, binary `reincarnate`)

- `extract`, `emit`, `check`, `info`.
- `emit` flags: `--dump-ir`, `--dump-ast`, `--dump-function`, `--dump-ir-after <pass>` (use `frontend` for raw IR), `--skip-pass`, `--preset`, `--timing`, `--fixpoint`, `--no-emit`, `--all`, `--parallel`.
- `check` flags: `--json`, `--save-baseline`, `--baseline`, `--examples`, `--filter-code`, `--filter-file`, `--filter-message`, `--no-emit`, `--all`.
- `disasm` (GML bytecode for a named function; no `--function` lists CODE entry names), `list-functions`, `list-stubs`, `print-ir`, `stress`, `gml-docs`, `inspect-runtime`.
- Registry: `add`, `remove`, `list`.

## frontends (`crates/frontends`)

- `reincarnate-frontend-gamemaker`: data.win to IR (`lib.rs`); IR bodies for runtime functions (`runtime_bodies.rs`); textures and audio extracted from data.win, icon from a sibling `.exe` (`assets.rs`). The bytecode operators follow the real VM runners (`translate/ops.rs`, `translate/runner.rs`; the GEN8 bytecode version and, for what the C library decides, the platform of the runner read from the input: `game.unx` is Linux, a `.exe` or a `data.win` beside a `.exe` is Windows, otherwise unknown and refused): `Rem` (Int64 division) and `Mod` by a constant, 32- and 64-bit wraparound, `Shl`/`Shr` counts, real conversions to Int32/Int64/String, String conversions on bytecode 15 and 16, number comparisons (bytecode 17 only for finite operands), String against number comparison. The C library conversions are shared runtime functions (`InlineHint::Never`) emitted once. A value that may be a NaN is not formatted (the runners print its sign). Every case the runner answers with an error stays refused, quoting its message, because the IR cannot raise a GML error; `Variable` operands stay refused. `translate/runner_results.rs` translates every typed case of every file in `docs/gamemaker-runner-probes/results/` for the bytecode version of its runner, emits it as TypeScript, runs it under `bun` and compares with the runner's output (it needs `bun`; on this run 2629 (Windows bytecode 15), 1573 and 1573 (the two Linux bytecode 15), 2955 (16), 1949, 2077, 1949 and 2077 (17: 2023.8, 2024.4, 2024.11, 2024.13) cases matched, none differed, and every error case was refused).
- `reincarnate-frontend-flash`: swf/abc to IR (`lib.rs`); `check_tags` errors on tags it neither consumes nor judges irrelevant.
- `reincarnate-frontend-twine`: html to IR (`extract.rs`), SugarCube (`sugarcube/`) and Harlowe (`harlowe/`).

## backend and checker

- `reincarnate-backend-typescript`: modules and classes (`emit/`), per-engine rewrites (`rewrites/`), scaffold `index.html`, `tsconfig.json`, `package.json` (`scaffold.rs`); native lowering of the core builtins (`lower.rs`; the C library conversions as immediately called arrow functions in `lower_c_library.rs`).
- `reincarnate-checker-typescript`: runs tsgo via `bunx` (`src/lib.rs`).

## datawin (`crates/formats/datawin`)

- Chunks: every chunk in UndertaleModTool's table has a typed struct in `chunks/` implementing `ChunkData` (`chunk.rs`): GEN8, OPTN, LANG, EXTN, SOND, AGRP, SPRT, BGND, PATH, SCPT, GLOB, GMEN, SHDR, FONT, TMLN, OBJT, ROOM, UILR, DAFL, EMBI, TPAG, TGIN, CODE, VARI, FUNC, STRG, TXTR, AUDO, ACRV, SEQN, TAGS, FEAT, FEDS, PSEM, PSYS. Layouts cite UndertaleModTool file:line at commit f43e12c445c37d50dc6244caa12ccab232983f3f. Parsing does not skip fields; layouts no source establishes return `Error::Unsupported`.
- Versions: `FormatVersion` (`version.rs`) carries bytecode version, runtime version and branch; `detect::detect_version` ports UndertaleModTool's version probes (chunk set plus per-chunk `ChunkData::detect_version`). Bytecode 14 to 17 are accepted (14 by fixtures only; GEN8 also accepts 13). Lower or higher bytecode versions are refused.
- References: string references are indices into `Strg::strings`; cross-chunk pointers are slot indices; VARI/FUNC reference-chain heads are `CodeRef` (entry, offset). Absolute offsets exist only on disk.
- Reading: `DataWin` (`datawin.rs`) is the lazy typed wrapper (`chunk::<T>()`, `require::<T>()`, named accessors, `version()`); `Form::parse` (`form.rs`) parses a whole file into typed chunks, including a PE-embedded FORM.
- Writing: `ChunkData::serialize` into `ChunkWriter`; `FormWriter` lays chunks out, applies chunk alignment padding, and resolves string, object and CODE-blob pointers (`writer.rs`); `Form::to_bytes` serializes a whole `Form`. A complete data.win can be built from typed values with no hand-computed offsets or chain words (`tests/reference_chains.rs`); `src/bin/gen_fixtures.rs` does so for the fixtures.
- Reference chains: `VariableEntry::references` and `FunctionEntry::references` list the instructions of each VARI/FUNC chain as `CodeRef`s; the counts, the heads and the next-occurrence words inside the CODE bytes are recomputed when writing (`reference_chain.rs`, run by `FormWriter::finish`), as UndertaleModTool does (`UndertaleCode.cs:400-465`). `name_string_id` carries the last occurrence's word where it is not the owner's name index. Parsing refuses a chain the writer would not reproduce; the writer refuses an unordered chain, an instruction in two chains, a position that is not an instruction start, and an instruction outside the set of pop, push, call and break (an unsourced restriction: UndertaleModTool has no such check; see TODO.md).
- Round trip (`roundtrip.rs`, `tests/common`): per chunk, parse then serialize equals the original bytes (modulo zero alignment padding), and `Form::parse` then `Form::to_bytes` is byte-identical for the 13 corpora that were present (bytecode 15, 16, 17; runtime 1.0.0.466 to 2024.13), `tests/form_roundtrip.rs`.
- Bytecode: `bytecode::decode` and `bytecode::encode`. All five push opcodes, `PushI` included, are read and written by data type as UndertaleModTool does (one `PushInstruction`, `UndertaleCode.cs:105-107`; reader :742-770, writer :549-599, size :1165-1185, which agree for Double, Int32, Int64, Variable, String and Int16); `encode` requires the operand the type selects. A push with data type Float or Boolean has one 4-byte operand word (`Operand::Word`, bits kept as they are): six real runners advance by that word (`docs/gamemaker-runner-probes.md`), as `CalculateInstructionSize` counts and UndertaleModTool's reader and writer do not; no local corpus holds one. A push with an unknown nibble is refused by both, with a message citing both sides. A push whose third byte has bits outside its low nibble is refused the same way unless the low nibble is Int16 (the reader types it by the whole byte, the writer and `CalculateInstructionSize` by the low nibble, `UndertaleCode.cs:745`, :562-596, :1165-1185; an Int16 push has no operand on all three sides), and so is the instruction scan in `chunks/code.rs`, through the same predicate (`push_high_nibble_conflict`); no local corpus holds one. 
- Runner probes (`tests/common/gm_probe.rs`, `tests/gm_runner_probes.rs`, `#[ignore]`): data files built from typed chunks (one room whose creation code runs the instructions under test and prints with `show_debug_message`) and run on eight real VM runners under wine/Xvfb (bytecode 15 `10SNX.exe` on Windows, bytecode 15 on Linux twice (VA-11 Hall-A, 12 is Better Than 6) and 16 on Linux (Undertale), all three prepared by `scripts/prepare-gm-linux-runner.sh`, 17 on Windows at 2023.11, 2024.4, 2024.11, 2024.13). Tests: `runner_hello`, `runner_disputed_cases` (436 cases), `runner_push_operand_size` (patches the type nibble of a `push.i` after writing, since the typed API refuses a Float/Boolean push), `runner_needed_chunks`, `runner_speculation_cases` (2175 cases: `Rem` dividends, NaN and infinity comparisons, String conversion sweep, Real to String ties); `probes_build` runs without a runner. They skip (print `SKIPPED`) without `GM_PROBE_DISPLAY`. Every runner process runs in a `systemd-run --user --scope` unit with a memory cap and a hard timeout. Results, method and the operator behaviour found: `docs/gamemaker-runner-probes.md`.
- Kaitai specs: `game_maker_data.ksy`, `gml_bytecode.ksy`; they no longer describe several layouts (LANG, FONT glyphs, SPRT masks and others, listed in TODO.md); `tests/kaitai_validate.py` fails on `lang.entry_count`.

## tools and scripts

- `scripts/prepare-gm-linux-runner.sh` (and `gm-vidmode-stub.c`): copies and patches the 32-bit Linux GameMaker runner so it runs on NixOS under Xvfb (for the runner probes).
- `tools/gen-gml-builtins`: generates `builtins.json` and `builtins_generated.rs` from a local clone of the GML manual (`.gml-manual/`).
- `scripts/gml-manual-sigs.ts`: extracts signatures from the manual; `--diff` compares against `runtime.json`.
- `scripts/check-corpora.sh`: runs `reincarnate check` on 5 corpora (deadestate, bounty, undertale, dol, flashcc).
- `scripts/setup-worktree-target.sh` and `.ps1`: share one `target/` across worktrees.

## runtimes (`runtime/`)

- `gamemaker/ts`: `gamemaker/runtime.ts` (1140 lines) plus object, async, host, storage and other modules; `runtime.json`.
- `twine/ts`: `sugarcube/` and `harlowe/` runtimes; `runtime.json`, `runtime.harlowe.json`.
- `flash/ts`: `flash/utils.ts` (32 lines); `runtime.json`.

## .claude

- Agents (`.claude/agents/`): `refuter`, `advance-attempt`, `Explore`, `Plan`, `claude`, `claude-code-guide`, `general-purpose`, `lily`.
- Skills (`.claude/skills/`): `handoff`, `domain-model`, `polish`, `improve-codebase-architecture`, `survey-open-threads`, `think-with-the-engineering-taste`, `claude-code-guide`.
- Hooks (`tooling/claude-hooks/`, wired in `.claude/settings.json`): main session restricted to orchestration; per-prompt injection of orchestrator rules, style rules and the answering procedure; `verify-hooks.sh`.

## tests

- 1305 tests passed in the run above: datawin 490 (5 lib unit tests, the rest integration tests under `tests/`, including the `#[ignore]` corpus tests listed below), core 318 plus 1 doc test, backend-typescript 126, twine 206, gamemaker 102, flash 56, checker-typescript 5.
- Fixtures: `crates/formats/datawin/tests/fixtures` (18 files, built by `src/bin/gen_fixtures.rs` from typed values), plus hand-derived golden byte sequences in `tests/*_fixtures.rs`.
- `#[ignore]` corpus tests: datawin `tests/{meta,gfx,audio,code,world,seq}_corpus.rs`, `strg.rs`, `form_roundtrip.rs`, `envelope_corpus.rs`, `linkage_corpus.rs`, `chronicon_corpus.rs`; `reincarnate-frontend-twine/tests` (`debug_errors.rs` 2, `sugarcube_e2e.rs` 2).
