# GameMaker 5/6/7 (GM5–7)

**Status: Planned** — Not yet started. Test game: Seiklus (`~/reincarnate/gamemaker/seiklus/`). Which GameMaker version built Seiklus has not been determined.

> **Open question — frontend split.** Whether GM5–7 and GM8.x get separate frontends (this page and [gamemaker8.md](gamemaker8.md)) or one frontend for the whole pre-Studio family is undecided. The references below group the formats as GM 6.0–8.1 (gm_reader) or GM 8.0/8.1 only (OpenGMK); neither covers GM5 beyond detection. Tracked in TODO.md.

## Format

GM5–7 games compile to a self-contained Windows executable. The game data (sprites, rooms, scripts, objects with their event code) is appended to the PE and self-extracted at runtime. There is no separate `data.win`; `seiklus.dat` (73 bytes) is just a small config file.

GML is stored as **source text**, not bytecode: pre-Studio executables carry GML code as strings. OpenGMK's `gm8exe/src/asset/script.rs` defines `Script { name: PascalString, source: PascalString }` ("The GML code in the script"). Per yal.cc ("On GameMaker game decompilation"), data up to 8.1 is stored compressed and encrypted but recoverable without substantial post-processing — no decompilation step.

The format is documented by:
- [OpenGMK](https://github.com/OpenGMK/OpenGMK) — open-source GameMaker 8.0/8.1 runner in Rust; `gm8exe/src/{reader.rs,gamedata.rs,asset/*.rs}` parse the exe-embedded data. It recognises GM 8.0 and 8.1 only.
- [gm_reader](https://github.com/elipsitz/gm_reader) — reads GameMaker 6.0–8.1 EXEs; detects (but does not read) 5.3/5.3A.

Key format characteristics:
- Data is appended to the PE; its location is found by version-specific detection (e.g. OpenGMK's `gamedata.rs` searches for the GM8.1 header value `0xF7140067`; GM8.0 detection is delegated to its `gm80` module). The GM5–7 markers are not documented here yet — read gm_reader.
- Sections: general info, sprites, sounds, backgrounds, paths, scripts, fonts, objects, rooms; scripts and object events hold GML source strings
- Strings are Pascal-style (length-prefixed, not null-terminated)
- No concept of anonymous functions or closures (those came in GMS2.3+)

## Lifting Strategy

1. **PE unpacker** — locate the GM data in `seiklus.exe`; decrypt/decompress it
2. **New format reader** — parse the GM5/6/7 binary layout (entirely different from FORM/IFF)
3. **GML source parser** — the existing GameMaker frontend lifts GMS bytecode; GM5–7 needs a parser from GML source text to IR instead
4. **Frontend crate** — sharing IR construction with the existing GML frontend (crate layout open; see above)
5. **Runtime reuse** — the GameMaker runtime library applies; GML object/instance semantics are the same

## Implementation Plan

- [ ] **Locate and extract PE-embedded data** — read `seiklus.exe`, find the GM data (follow gm_reader for GM6/7 detection), decrypt/decompress
- [ ] **Parse GM5/6/7 format** — implement the section reader, using gm_reader and OpenGMK's `gm8exe` as references
- [ ] **Implement GML source parser** — lower GML source text to IR
- [ ] **Wire into CLI** — `"GameMaker5"` engine value in manifest
- [ ] **Emit Seiklus and run `reincarnate check`** — iterate until output is clean

## Reference

- `gm_reader` — GM 6.0–8.1 EXE reader; GM5.3 detection
- `OpenGMK/gm8exe/src/{reader.rs,gamedata.rs,asset/*.rs}` — Rust reader for the GM8.0/8.1 exe format
- `~/reincarnate/gamemaker/seiklus/seiklus.exe` (4 MB — small enough to inspect fully)
