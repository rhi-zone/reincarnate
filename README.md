# Reincarnate

Legacy software lifting framework.

Part of the [rhi.zone](https://rhi.zone) ecosystem.

## Overview

Reincarnate extracts and transforms applications from obsolete runtimes into modern equivalents on the selected target platform. It targets bytecode and script-based runtimes — engines where user logic can be extracted and recompiled.

### Supported Targets

| Category | Targets | Format | Status |
|----------|---------|--------|--------|
| Interactive Media | Flash (AVM2) | ABC bytecode | ✅ Active |
| Interactive Media | Director/Shockwave | Lingo bytecode, RIFX | Planned |
| Enterprise | Visual Basic 6 | P-Code | Planned |
| Enterprise | Silverlight | .NET IL | Planned |
| Enterprise | Java Applets | JVM bytecode | Planned |
| No-Code Ancestors | HyperCard, ToolBook | Stack formats, HyperTalk | Planned |
| Game Engines | GameMaker (GMS1/GMS2) | GML bytecode | ✅ Active |
| Game Engines | RPG Maker VX Ace / MV / MZ | Ruby/RGSS, JSON events | Planned |
| Game Engines | Ren'Py | .rpyc AST pickle / .rpa archive | Planned |
| Game Engines | WolfRPG | Custom binary commands | Planned |
| Game Engines | SRPG Studio | JS + NW.js | Planned |
| Interactive Fiction | Twine SugarCube | HTML + macro DSL | ✅ Active |
| Interactive Fiction | Twine Harlowe | HTML + hook/macro syntax | ✅ Active |
| Interactive Fiction | Inform 7 | Z-machine / Glulx bytecode | Planned |
| Interactive Fiction | Ink by Inkle | .ink / compiled JSON | Planned |
| Interactive Fiction | RAGS | NRBF / SQL CE binary | Planned |
| Interactive Fiction | QSP | XOR-scrambled text/binary | Planned |
| Puzzle Games | PuzzleScript | Plain text DSL | Planned |

### Approach

Reincarnate lifts legacy application logic by decompiling bytecode or scripts to an intermediate representation (IR), running transformation passes, then re-emitting the logic in a modern target language alongside a replacement runtime. The emitted code is compiled output in the selected backend's language (TypeScript is the active backend; Love2D/Lua, Bevy/Rust, Godot and Android are planned) — not an interpreter bundle. The original runtime is fully replaced.

## Architecture

The pipeline: **Frontend** (extract + decompile) → **IR** (SSA-like, block arguments) → **Transform passes** → **Backend** (emit target code).

### Crates

| Crate | Description |
|-------|-------------|
| `reincarnate-core` | Core IR, entity arenas, system traits, transform pipeline |
| `reincarnate-cli` | CLI binary |
| `reincarnate-frontend-flash` | Flash/SWF frontend (ABC bytecode) |
| `reincarnate-frontend-gamemaker` | GameMaker frontend (GMS1/GMS2 data.win) |
| `reincarnate-frontend-twine` | Twine frontend (SugarCube + Harlowe) |
| `reincarnate-backend-typescript` | TypeScript code emitter |
| `reincarnate-checker-typescript` | TypeScript type checker used by the `check` subcommand (`crates/checkers/`) |
| `datawin` | GameMaker data.win format parser (`crates/formats/`) |

### Runtimes

Each engine has a TypeScript runtime in `runtime/<engine>/ts/` that provides engine-specific API shims on top of a swappable platform layer:

- `runtime/flash/ts/` — Flash display list, events, timeline
- `runtime/gamemaker/ts/` — GameMaker instances, rooms, drawing
- `runtime/twine/ts/` — Twine SugarCube + Harlowe engines

## Usage

```bash
# Full pipeline: extract → IR → transform → emit target code
cargo run -p reincarnate-cli -- emit path/to/reincarnate.json

# Print human-readable IR (for debugging)
cargo run -p reincarnate-cli -- print-ir <ir-json-file>

# Extract IR and run the transform pipeline, printing the transformed IR (no emit)
cargo run -p reincarnate-cli -- extract path/to/reincarnate.json

# Show project manifest info
cargo run -p reincarnate-cli -- info path/to/reincarnate.json
```

Project commands take a positional target: a registry name (see `add` / `list`), a path to a manifest file, or a directory containing `reincarnate.json`. With no target, the CLI searches for `reincarnate.json` in the current directory and then its ancestors. `--manifest <path>` is a legacy alias for a path target. Use `--skip-pass` to disable specific transform passes.

## Building

```bash
cargo build
cargo clippy --all-targets --all-features -- -D warnings && cargo test -q -- --include-ignored
```

## License

[MIT](LICENSE)
