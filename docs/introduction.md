# Introduction

Reincarnate translates games from a source engine into code on a target platform, for preservation, migration and cross-platform deployment. It works on bytecode and script, not native binaries.

## Pipeline

1. A frontend extracts the source (bytecode, scripts, assets) and lowers it to the IR.
2. Transform passes run over the IR (`crates/reincarnate-core/src/transforms/`: constant folding, CFG simplification, Mem2Reg, inlining, redundant-cast elimination, dead-code elimination, coroutine lowering).
3. A backend structurizes the IR and emits code in the target language.
4. The engine's behavior is provided by a replacement runtime; the original engine is not kept, hooked or patched.

## Components

- Frontends: Flash (AVM2), GameMaker (data.win), Twine (SugarCube, Harlowe).
- Backend: TypeScript.
- Replacement runtimes: `runtime/flash/ts`, `runtime/gamemaker/ts`, `runtime/twine/ts`.

## Not

- Not a VM or emulator.
- Not a remaster tool: source-language behavior, including bugs, is preserved.
