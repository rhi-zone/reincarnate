# Capabilities

What the repo has today, one line each, with its entry point.

Status: present in code; not tested working, except as stated here. Ran on 2026-10-18: `cargo test --workspace -- --include-ignored` (899 passed, 0 failed) and `tooling/claude-hooks/verify-hooks.sh` (passed). The `#[ignore]` corpus tests return early when their local game files are absent, so their passing does not show they exercised a corpus. Nothing else was run: no `extract`, `emit` or `check` against a project.

## core (`crates/reincarnate-core`)

- IR: builder (`ir/builder.rs`), printer (`ir/printer.rs`), types (`ir/ty.rs`, `TypeInterner` and `Module.types` in `ir/module.rs`), cross-module linker (`pipeline/linker.rs`, `link_modules`).
- Structurizer (`ir/structurize.rs`): CFG to if/while/for shapes; refuses irreducible subgraphs and nesting beyond `MAX_DEPTH` with `UnsupportedLowering`.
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

- `reincarnate-frontend-gamemaker`: data.win to IR (`lib.rs`); IR bodies for runtime functions (`runtime_bodies.rs`); textures and audio extracted from data.win, icon from a sibling `.exe` (`assets.rs`).
- `reincarnate-frontend-flash`: swf/abc to IR (`lib.rs`); `check_tags` errors on tags it neither consumes nor judges irrelevant.
- `reincarnate-frontend-twine`: html to IR (`extract.rs`), SugarCube (`sugarcube/`) and Harlowe (`harlowe/`).

## backend and checker

- `reincarnate-backend-typescript`: modules and classes (`emit/`), per-engine rewrites (`rewrites/`), scaffold `index.html`, `tsconfig.json`, `package.json` (`scaffold.rs`).
- `reincarnate-checker-typescript`: runs tsgo via `bunx` (`src/lib.rs`).

## datawin (`crates/formats/datawin`)

- Reads: `DataWin::parse` (`datawin.rs`) indexes every chunk; typed parsers exist for GEN8, OPTN, EXTN, SOND, SPRT, BGND, SCPT, SHDR, FONT, SEQN, OBJT, ROOM, TPAG, CODE, VARI, FUNC, STRG, TXTR, AUDO, GLOB, LANG (`chunks/`, `string_table.rs`). AGRP, PATH, TMLN and DAFL have no typed parser.
- Bytecode: `bytecode::decode` and `bytecode::encode`; round-trip tests in `tests/read_files.rs`.
- Writing: `writer::assemble_form` wraps caller-supplied chunk bytes in a FORM envelope; `writer::extract_chunks` plus `assemble_form` reproduces a parsed file's bytes. There is no typed chunk serializer: no function turns a `Gen8`, `Code`, `Strg` or any other parsed chunk struct back into chunk bytes.
- Building from nothing: yes, but only as test fixtures. `src/bin/gen_fixtures.rs` hand-builds each chunk's bytes (`build_gen8`, `build_strg`, `build_code_v15`, `build_vari_v15`, `build_func_v15`, `build_scpt`, and others) with `cursor::Writer`, then calls `assemble_form`. These are minimal synthetic files (for example `build_v15_minimal`: GEN8, STRG, CODE), not a general builder, and the helpers are private to that binary. Output: `tests/fixtures/*.bin` for v14, v15 and v17 (`v17_extn`).
- Kaitai specs: `game_maker_data.ksy`, `gml_bytecode.ksy`.

## tools and scripts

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

- 899 tests passed in the run above: datawin 122 (5 unit, 66 fixture, 51 corpus), core 319 (318 unit, 1 doc test), backend-typescript 121, twine 206, gamemaker 70, flash 56, checker-typescript 5.
- Fixtures: `crates/formats/datawin/tests/fixtures` (v14, v15, v17).
- `#[ignore]` corpus tests: `datawin/tests/read_files.rs` (51), `reincarnate-frontend-twine/tests` (`debug_errors.rs` 2, `sugarcube_e2e.rs` 2).
