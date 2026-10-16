# GameMaker 8.x (GM8 / GM8.1)

**Status: Planned** — Not yet started. Intended test game: Hotline Miami (`~/reincarnate/gamemaker/hotlinemiami/`) — that directory is currently empty; no test file is present.

> **Open question — test game.** Hotline Miami is reported to have been made in Game Maker 7 (per its porting studio, Abstraction Games), not GM8; and what the Linux build's `HotlineMiami_GL.wad` contains (and whether it is GameMaker data at all) is unknown. Whether it is the right test game for this page is undecided. Tracked in TODO.md.
>
> **Open question — frontend split.** Whether GM8.x shares a frontend with GM5–7 ([gamemaker5.md](gamemaker5.md)) is undecided. Tracked in TODO.md.

## Format

GM8.x games ship as a self-contained Windows executable with the game data appended to the PE (not the FORM/IFF format used by GMS1+). The Linux Hotline Miami build packages its data in `HotlineMiami_GL.wad`, a custom asset container; earlier notes described its header as a file count + directory of offset/size pairs followed by path-prefixed entries (`GL/Assets/GL/<filename>`). That description is **unverified** — no copy of the file is present to check it against.

GML is stored as **source text**, not bytecode: OpenGMK's `gm8exe/src/asset/script.rs` defines `Script { name: PascalString, source: PascalString }` ("The GML code in the script"). Per yal.cc ("On GameMaker game decompilation"), data up to 8.1 is stored compressed and encrypted but recoverable without substantial post-processing.

The data layout is documented by:
- [OpenGMK](https://github.com/OpenGMK/OpenGMK) — open-source GameMaker 8.0/8.1 runner in Rust; `gm8exe/src/{reader.rs,gamedata.rs,asset/*.rs}`
- [gm_reader](https://github.com/elipsitz/gm_reader) — reads GameMaker 6.0–8.1 EXEs

Strings are length-prefixed (Pascal); GMS `data.win` files use a string table instead.

## Lifting Strategy

1. **Container reader** — read the Win32 PE (or, for the Linux Hotline Miami build, the `.wad` — see open question) to extract the GM8 data; decrypt/decompress
2. **Section reader** — parse the GM8 binary format (not FORM/IFF; sections for objects, scripts, rooms, etc.)
3. **GML source parser** — the existing `reincarnate-frontend-gamemaker` lifts GMS bytecode; GM8 needs a parser from GML source text to IR, sharing IR construction with the existing frontend
4. **Runtime reuse** — the GameMaker runtime library is largely applicable; GML semantics are the same

## Implementation Plan

- [ ] **Obtain a test file** — see open question above
- [ ] **Read GM8 binary format** — following OpenGMK `gm8exe` / gm_reader
- [ ] **Implement GML source parser** — lower GML source text to IR
- [ ] **Wire into CLI** — new `"GameMaker8"` engine value in manifest (crate layout open; see above)
- [ ] **Emit the test game and run `reincarnate check`** — iterate until output is clean

## Reference

- `OpenGMK/gm8exe/src/{reader.rs,gamedata.rs,asset/*.rs}` — Rust reader for the GM8.0/8.1 exe format
- `gm_reader` — GM 6.0–8.1 EXE reader
