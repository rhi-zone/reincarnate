# RPG Maker

**Status: Planned** — No implementation started. Two very different versions exist.

---

## RPG Maker VX Ace (and earlier)

### Format

RPG Maker VX Ace stores game data in a proprietary binary format:
- **`Scripts.rvdata2`** — all Ruby/RGSS3 scripts, Marshal-serialized array of `[id, name, zlib(source)]`
- **`*.rvdata2`** — actors, classes, skills, items, weapons, armors, enemies, troops, states, animations, tilesets, commonevents, system, areas (unverified for VX Ace), maps (Marshal-serialized)
- **Map files** — `MapXXX.rvdata2` — room data with tile layers and event lists
- **`Game.exe`** — launcher, not user code; the RGSS3 (Ruby Game Scripting System) runtime is `System/RGSS30x.dll` (or comes from the installed RTP)
- **`Audio/`**, **`Graphics/`**, **`Fonts/`** — asset directories

RGSS3 (VX Ace) / RGSS2 (VX) / RGSS (XP) are wrappers around Ruby with game-specific extensions for sprites, windows, audio, and input.

### Lifting Strategy

Full recompilation (Tier 2).

1. Extract Ruby source from `Scripts.rvdata2` (decompress each entry with zlib)
2. Parse Ruby source — well-documented language with parser gems (RubyParser, Parser gem)
3. Convert to IR — Ruby is dynamically typed; type recovery needed
4. Identify RGSS API boundaries

### What Needs Building (VX Ace)

- [ ] `Scripts.rvdata2` extractor (Ruby Marshal format parser)
- [ ] Map/event data extractor (`*.rvdata2` for event commands)
- [ ] Ruby AST → IR lowering (significant: Ruby closures, blocks, modules, mixins)
- [ ] RGSS3 replacement runtime:
  - [ ] `Sprite` — bitmap + transform + viewport
  - [ ] `Window` / `Window_Base` / `Window_Command` — the standard menu/dialogue system
  - [ ] `Viewport` — z-ordered rendering layers
  - [ ] `Bitmap` — software raster (fill, blt, draw_text, etc.)
  - [ ] `Font` — typeface selection
  - [ ] `Input` — key polling (RPG Maker uses a fixed key map)
  - [ ] `Audio` — BGM/BGS/ME/SE playback
  - [ ] `Graphics` — frame timing, transition effects, freeze/transition
  - [ ] `RPG::*` data classes (auto-generated from Marshal data)

### Known Challenges

- **Ruby complexity** — Blocks, procs, lambdas, method_missing, `eval`, `require` make full static analysis hard. Most game code is straightforward but the default scripts use advanced patterns.
- **Default scripts** — A large portion of the game is built-in RGSS "default scripts" (`Scene_Map`, `Scene_Battle`, `Game_Player`, etc.). Whether these are lifted from the Ruby like any other script or recognized and replaced with reimplementations (as IR runtime bodies) is the same open question as for MV/MZ below; replacing them interacts with the plugin problem in the next item, since plugins patch these scripts. Recorded in TODO.md ("Planned-engine lifting strategies: open design questions").
- **Battle system plugins** — VX Ace games often use community plugins (Yanfly, Fallen Angel, etc.) that heavily monkey-patch the default scripts. These require case-by-case handling.

---

## RPG Maker MV / MZ

### Format

MV and MZ are JavaScript-based; the engine, the plugins and the event interpreter are all JS source:
- **`js/rpg_*.js`** (MV) / **`js/rmmz_*.js`** (MZ) — bundled engine source (obfuscated in some distributions)
- **`data/*.json`** — all game data: actors, maps, events, skills, items, etc.
- **`js/plugins.js`** — plugin loading manifest
- **`js/plugins/`** — community plugins (JavaScript)
- **`audio/`**, **`img/`**, **`fonts/`** — assets

Map events are JSON arrays of command lists. The event command format is well-documented (integer command codes with parameter arrays).

### Lifting Strategy

Full recompilation (Tier 2): frontend → IR → any backend. The original engine JS is not kept, tree-shaken, patched, shimmed or passed through to the output: the emitted code is the artifact (CLAUDE.md Goal), and the IR is the only channel between pipeline stages (Law 1).

1. **Compile event scripts** — JSON event command lists → IR functions. The command-code format is documented and finite; each code lowers to IR ops or calls into the engine runtime.
2. **Extract game data** — `data/*.json` → typed IR struct types and data. **Open:** how the aggregate, mostly-static database instances are represented in the IR is not settled — `ir::Constant` and `Global.init` are scalar-only (TODO.md, "Static aggregate data in IR").
3. **Engine behavior** — the behavior of `js/rpg_*.js` / `js/rmmz_*.js` (scenes, windows, sprites, battle, `Game_*` objects) and of community plugins has to reach the IR somehow. See the open question below.
4. **Platform-facing parts** — rendering (the engine's Pixi.js usage), audio, input, persistence — go through the platform interface and are implemented per backend. They are not replaced with "direct canvas" calls.

**Open question — how the engine and plugin JS reach the IR.** The repo does not settle between:

- **A. A JavaScript frontend** lowers `rpg_*.js` / `rmmz_*.js` and the plugin JS to IR, so engine, plugins and events all go through the same pipeline. The same frontend could serve [SRPG Studio](./srpg-studio) and other JS-sourced material. Cost: JS is highly dynamic, and untyped JS must still yield concrete types in the emitted code.
- **B. Reimplement the engine's behavior** as IR runtime bodies (plus backend primitives for platform-facing operations), and lower only events and plugins. Cost: the engine surface must be recovered by hand, and plugins depend on how complete it is.

Either route also has to answer how community plugins are handled. In MV/MZ, plugins commonly wrap or override engine methods rather than only calling a public API (general knowledge of the plugin ecosystem, not verified in this repo), so what a lifted plugin attaches to depends on how the engine's classes are represented in the IR. This is the MV/MZ counterpart of the VX Ace "battle system plugins" challenge above. Recorded in TODO.md ("Planned-engine lifting strategies: open design questions").

### What Needs Building (MV/MZ)

- [ ] JSON event command compiler — map each command code to IR ops or engine runtime calls
  - Movement commands: move route, change direction, transfer
  - Message commands: show message, show choices, input number, select item
  - Control commands: switches, variables, self switches, conditions, loops, labels
  - Audio/video commands: BGM/BGS/ME/SE, video playback
  - System commands: battle processing, shop processing, name input, menu, save, game over
  - Character commands: show/erase/rotate/change graphic, animation, movement
  - Picture commands: show/move/rotate/tint/erase picture
  - Screen commands: fadeout/fadein, flash/shake/tint screen, weather
- [ ] Data extractor — JSON → typed IR struct types for actors, items, skills, etc. (population of instances: see the static-aggregate-data open question above)
- [ ] Plugin lowering — `js/plugins.js` gives load order and parameters (resolvable at lift time); how plugin code is lowered depends on the open question above. A runtime `PluginManager` compatibility shim over the original plugin API is not an option

## References

- [RPG Maker VX Ace Help (Ruby)](https://www.rpgmakerweb.com/support/products/rpg-maker-vx-ace)
- [RPGMakerMV Event Command Reference](https://rpgmaker.net/tutorials/2506/)
- [MV/MZ Plugin API](https://forums.rpgmakerweb.com/index.php?threads/rpg-maker-mv-plugin-creation-tutorial.27721/)
