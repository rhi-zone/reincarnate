# Reincarnate

Legacy software lifting framework.

Part of the [rhi.zone](https://rhi.zone) ecosystem.

## Overview

Reincarnate translates games from a source engine into code on a target platform: a frontend lowers the source to an intermediate representation (IR), transform passes run over the IR, and a backend emits code in the target language together with a replacement runtime. The original engine is not bundled or interpreted. The aim is preservation, migration, and cross-platform deployment, with emitted code that reads like a skilled human port rather than merely compiling or running.

Frontends in the workspace: Flash (AVM2), GameMaker (data.win), Twine (SugarCube and Harlowe). Backend in the workspace: TypeScript. Further planned frontends and backends are listed in `docs/targets/index.md`.

## Crates

| Crate | Path |
|-------|------|
| `reincarnate-core` | `crates/reincarnate-core` |
| `reincarnate-cli` | `crates/reincarnate-cli` |
| `reincarnate-frontend-flash` | `crates/frontends/reincarnate-frontend-flash` |
| `reincarnate-frontend-gamemaker` | `crates/frontends/reincarnate-frontend-gamemaker` |
| `reincarnate-frontend-twine` | `crates/frontends/reincarnate-frontend-twine` |
| `reincarnate-backend-typescript` | `crates/backends/reincarnate-backend-typescript` |
| `reincarnate-checker-typescript` | `crates/checkers/reincarnate-checker-typescript` |
| `datawin` | `crates/formats/datawin` |
| `gen-gml-builtins` | `tools/gen-gml-builtins` |

TypeScript runtimes: `runtime/flash/ts`, `runtime/gamemaker/ts`, `runtime/twine/ts`.

## Usage

```bash
cargo run -p reincarnate-cli -- emit path/to/reincarnate.json
cargo run -p reincarnate-cli -- print-ir <ir-json-file>
cargo run -p reincarnate-cli -- extract path/to/reincarnate.json
cargo run -p reincarnate-cli -- info path/to/reincarnate.json
cargo run -p reincarnate-cli -- check path/to/reincarnate.json
```

Project commands take a positional target (registry name, manifest path, or a directory containing `reincarnate.json`) or `--manifest <path>`. `--skip-pass` disables named transform passes. `cargo run -p reincarnate-cli -- --help` lists all subcommands.

## Building

```bash
cargo build
cargo clippy --all-targets --all-features -- -D warnings && cargo test -q -- --include-ignored
```

## License

MIT OR Apache-2.0 (`LICENSE-MIT`, `LICENSE-APACHE`).
