# SRPG Studio

**Status: Planned** — No implementation started. Engine and game logic are JavaScript, so the frontend question is how JS reaches the IR (open question below).

## Background

SRPG Studio is a tactical RPG creation tool developed and published by SapphireSoft (srpgstudio.com), originally aimed at the Japanese market. Games use a Fire Emblem-like gameplay model with grid-based maps, unit management, and turn-based combat.

## Format

Published games ship two archive files:
- **`data.dts`** — custom encrypted archive containing all project data: maps, unit data, scripts, custom resources
- **`runtime.rts`** — unencrypted archive containing base engine resources: default graphics, audio, UI assets

The project format used during development is **`.srpgs`** (single project save file).

The archive format is proprietary and undocumented, but has been reverse-engineered:
- **[SRPG-ToolBox](https://github.com/Sinflower/SRPG-ToolBox)** — unpack/repack/translate `.dts` archives up to v1.317
- **[SRPG-Studio-extractor](https://github.com/godoway/SRPG-Studio-extractor)** — alternative extractor
- **[SRPG-Studio-asset-extractor](https://github.com/yiyuezhuo/SRPG-Studio-asset-extractor)**

## Runtime

**SRPG Studio runs on NW.js (Node.js + Chromium) as a desktop application (unverified).** The engine code is JavaScript. Game logic is written in JavaScript and executed in NW.js (unverified). The engine exposes a plugin API — developers extend behavior by writing `.js` plugin files. The base engine code is bundled JS (obfuscated in most distributions but not compiled to native code — unverified).

The engine being JavaScript does not change the strategy: JavaScript source is lifted into the IR like any other source language, never carried over as-is — the emitted code is the artifact (CLAUDE.md Goal), and the IR is the only channel between pipeline stages (Law 1). What it changes is the frontend's input: the engine's behavior and the game's plugin logic exist as JavaScript rather than bytecode.

## Lifting Strategy

Full recompilation (Tier 2): frontend → IR → any backend. The original engine JS is neither bundled, patched, nor run behind an API shim.

1. Unpack `data.dts` (SRPG-ToolBox) and `runtime.rts`
2. Extract game data (maps, units, classes, items, events) and the game's script/plugin JS
3. Lower game data and game logic to IR through the frontend. **Open:** how aggregate, mostly-static game data (maps, units, classes, items) is represented in the IR is not settled — `ir::Constant` and `Global.init` are scalar-only (TODO.md, "Static aggregate data in IR")
4. Provide the engine's behavior (the surface that plugin and game scripts call into) as engine runtime following the convention in [index.md](./index.md#engine-runtimes)
5. NW.js / Node.js facilities the engine and plugins use (`nw.App`, `nw.Window`, `fs`, `path`, `process`, `require`; the NW.js host is unverified) are not stubbed with browser equivalents. Window management, persistence and file access are platform-interface concerns each backend implements natively; how `require()` of plugin modules is handled is part of the open question.

**Open question — how the engine's JS reaches the IR.** Two routes are visible and the repo does not settle between them:

- **A. A JavaScript frontend** lowers the engine JS and the game/plugin JS to IR. One frontend could also serve other JS-sourced material (RPG Maker MV/MZ engine and plugins, TyranoScript `exp=` expressions, Snowman passages). Cost: JS is highly dynamic (prototype mutation, `eval`) and the engine source is obfuscated; inference over untyped JS must recover concrete types for the emitted code to be acceptable.
- **B. Reimplement the engine's behavior** as IR runtime bodies (and backend primitives for platform-facing operations), and lower only the game's own scripts/plugins. Cost: the engine surface must be recovered by hand from obfuscated source, and plugins that reach into engine internals depend on how complete that surface is.

Recorded in TODO.md ("Planned-engine lifting strategies: open design questions"). Nothing below depends on the answer except the "Engine behavior" item.

## What Needs Building

### Extractor (new tool or crate: `reincarnate-frontend-srpgstudio`)

- [ ] `data.dts` decryption and extraction (adapt from SRPG-ToolBox)
- [ ] `runtime.rts` extraction (unencrypted, simpler)
- [ ] Asset catalog (images, audio, fonts referenced in engine data)
- [ ] Game data model: maps, units, classes, items, events, custom scripts

### Frontend

- [ ] Game script/plugin lowering to IR (route depends on the open question above)
- [ ] Engine behavior: JS frontend input (route A) or IR runtime bodies (route B)

### Platform Interface

- [ ] Window, file and persistence needs identified in engine/plugin code (`nw.App`, `nw.Window`, `fs`, `path`, `process`; NW.js host unverified) mapped onto the platform interface, not onto browser shims
- [ ] `require()` handling for plugin modules (depends on the open question above)

### Save / Load

SRPG Studio likely uses Node.js file I/O for save files (unverified). Save I/O goes through the platform interface's persistence concern; each backend implements it natively (browser storage, filesystem, etc.).

## Known Challenges

- **`data.dts` encryption versions** — SRPG-ToolBox supports up to v1.317; newer versions may use updated encryption
- **Obfuscation** — The base engine JS is obfuscated (unverified), making it harder to recover engine semantics (either route)
- **NW.js privilege model** (NW.js host unverified) — Some features (e.g., local file dialogs, OS integration) have no equivalent on every backend; each needs an explicit platform-interface decision rather than a silent stub
- **Rendering API** — SRPG Studio may use WebGL for rendering; the rendering surface must be expressed through the platform interface's 2D graphics concern so non-browser backends can implement it (needs investigation of what the engine actually calls)

## References

- [SRPG Studio official site](https://srpgstudio.com/)
- [SRPG-ToolBox](https://github.com/Sinflower/SRPG-ToolBox)
- [SRPG-Studio-extractor](https://github.com/godoway/SRPG-Studio-extractor)
