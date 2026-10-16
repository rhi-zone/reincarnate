# Supported Targets

Reincarnate lifts applications from **bytecode and script-based runtimes** — not native binaries. Each engine target has a frontend (extraction + decompilation), a set of IR transform passes, a backend (any target language; TypeScript is the active one), and a replacement runtime.

## Implementation Status

| Engine | Frontend | Runtime | Status |
|--------|----------|---------|--------|
| [Flash (AVM2)](./flash) | ✅ | ✅ | Active |
| [GameMaker (GML)](./gamemaker) | ✅ | ✅ | Active |
| [Twine SugarCube](./sugarcube) | ✅ | ✅ | Active |
| [Twine Harlowe](./harlowe) | ✅ | ✅ | Active |
| [Ren'Py](./renpy) | — | — | Planned |
| [RPG Maker](./rpgmaker) | — | — | Planned |
| [Director/Shockwave](./director) | — | — | Planned |
| [Inform (Z-machine/Glulx)](./inform) | — | — | Planned |
| [Ink by Inkle](./ink) | — | — | Planned |
| [Visual Basic 6](./vb6) | — | — | Planned |
| [Java Applets](./java-applets) | — | — | Planned |
| [Silverlight](./silverlight) | — | — | Planned |
| [HyperCard / ToolBook](./hypercard) | — | — | Planned |
| [WolfRPG](./wolfrpg) | — | — | Planned |
| [SRPG Studio](./srpg-studio) | — | — | Planned |
| [RAGS](./rags) | — | — | Planned |
| [QSP](./qsp) | — | — | Planned |
| [PuzzleScript](./puzzlescript) | — | — | Planned |

## Scope

Reincarnate targets **bytecode and script** runtimes where the user logic can be extracted and recompiled. Native code targets (C/C++, DirectX games with no scripting layer) are not a current priority — they are much harder to lift and require a different approach (disassembly + decompilation rather than bytecode decoding). Native decompilation is not planned but is not ruled out in the long run.

Two formats are deliberately excluded from the Twine frontend:

- **Snowman** — Passages are raw JavaScript with `<% %>` templates. There is no macro DSL to lift. The JavaScript is not passed through to the output (see [Rules for Every Lifting Strategy](#rules-for-every-lifting-strategy)), so lifting Snowman needs JavaScript as a source language. That is an open question (see [RPG Maker](./rpgmaker#lifting-strategy-1) and [SRPG Studio](./srpg-studio#lifting-strategy)); Snowman stays excluded until it is decided.
- **Chapbook** — Minimal adoption and a niche "inserts + modifiers" syntax with no significant ecosystem. Not worth the investment without demonstrated demand.

## Common Pipeline

All Tier 2 targets share the same pipeline:

```
Source binary / scripts
        │
        ▼
   Frontend          (engine-specific: parse bytecode, extract scripts)
        │  IR: concrete types where the frontend knows them,
        │      InferVar placeholders elsewhere
        ▼
   Type Inference    (ConstraintSolveHM: solves the placeholders from
        │             constraints collected over the IR ops)
        │  typed IR (unresolved placeholders are reported as RC0006 errors)
        ▼
   Transform Passes  (constant folding, mem2reg, DCE, coroutine lowering, …)
        │  optimized IR
        ▼
   Backend           (target-language codegen: TypeScript today;
                      Love2D/Lua, Bevy/Rust, Godot, Android planned)
        │
        ▼
   Emitted code + Replacement runtime
```

Each target's roadmap page describes what remains to complete that pipeline.

## Rules for Every Lifting Strategy

A strategy in these docs must hold for every planned backend, not only the active one.

- **Every target goes frontend → IR → backend.** No strategy skips the IR, including data-driven engines and engines whose source is already a scripting language.
- **The original engine or interpreter is never bundled, patched, tree-shaken or shimmed.** This applies equally to engines that are themselves JavaScript (RPG Maker MV/MZ, SRPG Studio, TyranoScript, Narrat, PuzzleScript). Existing interpreters and ports are mentioned in some pages only as "quick deploy" alternatives, not as the strategy.
- **Source-language material (including JavaScript) is lowered into the IR.** It is never carried through to the output as-is: the emitted code is the artifact (CLAUDE.md Goal), and the IR is the only channel between pipeline stages (Law 1). **Open:** the SugarCube frontend currently carries Story JavaScript and `<<script>>` bodies through as strings that the runtime evaluates (see [SugarCube](./sugarcube#scripting)). Whether that is tracked as a violation of this rule, and how it relates to the existing oxc lowering of SugarCube expressions, is not decided (TODO.md).
- **Web and desktop APIs are not lifting concerns.** Canvas, DOM, CSS, `localStorage`, `fetch`, Web Workers, Node.js and NW.js facilities in a source engine map onto the platform interface (rendering, audio, input, persistence, windowing, clipboard, network), which each backend implements natively.

### Engine runtimes

An engine's own behavior (what `MovieClip`, a Ren'Py `show`, or an Inform `Glk` window does) is the engine runtime. The intended shape is that runtime logic is written once in IR (`attach_runtime_body`) and emitted by every backend, with operations that cannot be expressed in IR left as backend primitives. The existing runtimes under `runtime/<engine>/ts/` predate that mechanism and are hand-written per backend, and the planned engine pages still name `runtime/<engine>/ts/` for the same reason. How and when that changes is tracked in TODO.md ("Runtime-bodies M+N" under the cross-engine generalization debts); the engine pages do not decide it.

