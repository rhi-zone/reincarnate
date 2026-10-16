# Introduction

Reincarnate is a framework for lifting legacy software from obsolete runtimes into modern equivalents on the selected target platform.

## The Problem

Millions of interactive applications are trapped in dying runtimes:

- **Flash/Shockwave**: Browser plugins deprecated, content inaccessible
- **Director/Authorware**: Museum kiosks, corporate training, educational CD-ROMs
- **Visual Basic 6**: Enterprise line-of-business apps nobody dares touch
- **HyperCard/ToolBook**: Early interactive media, lost to hardware rot
- **Java Applets/Silverlight**: The brief dark age before HTML5

## The Approach

Reincarnate works on **bytecode and script**, not native binaries.

### Tier 1: Native Patching

> **Open question (not settled):** this tier contradicts "not native binaries" above and "never kept, hooked or patched" below, and no code implements it. Whether native patching is in scope at all is undecided — tracked in TODO.md.

For targets you *can't* fully lift (obscure compiled binaries):
- Pointer relocation, hex editing
- Font texture replacement
- Limited by original rendering constraints

### Tier 2: Full Recompilation

For engines whose logic can be extracted (Ren'Py, RPG Maker, Flash, GMS):
1. A frontend extracts the bytecode or script and lowers it to the IR
2. Transform passes recover types and optimize
3. A backend emits code in the target language
4. The engine's behavior is provided as a replacement runtime; the original engine is never kept, hooked or patched

## Components

- **Frontends**: Engine-specific extractors that parse bytecode, decompile scripts, and dump assets into a common IR
- **Transform pipeline**: Type inference, optimization passes (constant folding, Mem2Reg, DCE), coroutine lowering, and engine-specific IR normalization
- **Backends**: Code generators for target languages — TypeScript (active); Love2D/Lua, Bevy/Rust, Godot and Android/Kotlin (planned)
- **Replacement runtime**: Modern reimplementation of the original engine's API surface (Flash, GameMaker, Twine)

## What Reincarnate Is Not

- Not a VM or emulator (use Wine/DOSBox for native code)
- Not a "remaster" tool (we preserve, not improve)
- Not magic (some targets require significant manual work)
