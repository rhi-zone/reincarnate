# RAGS (Rich Authoring and Generation System)

**Status: Planned** — No implementation started. `rags2html` provides a working reference implementation.

## Background

RAGS is a Windows-only interactive fiction authoring tool popular in the NSFW IF community. Games are click-and-read affairs with an inventory system, branching narrative, image display, and timed events. Development of the engine stopped years ago; the game format is closed and proprietary.

## Format

RAGS uses two distinct binary formats depending on the engine version:

**Older versions (NRBF; rags2html says "perhaps before 1.7", so the version cutoff is not established):**
- .NET Remoting Binary Format — a serialization of the engine's internal C# classes using `BinaryFormatter`
- Encrypted with AES-256-CBC using a hardcoded key and IV
- Game data after decryption is a graph of C# object instances: rooms, characters, items, timers, and media references

**Later versions (SDF):**
- Microsoft SQL Server Compact Edition (SQL CE) database
- Each 4096-byte page is encrypted with AES-128-CBC; per-page keys are derived from a global key and a page checksum
- The SDF format is otherwise undocumented

Both formats store: rooms, characters, items, inventory, timers, variables, player state, and media file references (images, audio). Game logic is **data-driven** — there is no Turing-complete scripting language. Conditions are stored as structured predicates, not code.

## Existing Tool: rags2html

**[rags2html](https://github.com/Kassy2048/rags2html)** is an open-source tool that:
1. Decrypts both the NRBF and SDF formats using the known keys
2. Parses the game data
3. Generates a self-contained playable HTML file using a slightly modified copy of Regalia, a third-party web player (by selectivepaperclip) that improves on the web engine shipped with RAGS — Regalia is not the RAGS engine itself
4. Has been tested against ~100 games

This is the definitive reference for the format. The reincarnate approach would build on this work.

## Lifting Strategy

Data-driven extraction (Tier 2). Since game logic is stored as structured predicates rather than code:
1. Decrypt the `.rags` file (keys are known from rags2html)
2. Deserialize the NRBF or SDF structure
3. Lower room/item/character/event data to IR: conditions become IR comparisons and branches over game-state fields, actions become IR functions, timers and triggered events become IR functions invoked by the engine loop. Nothing is emitted except through the IR and the backend.
4. Provide the RAGS engine semantics (text display, inventory, images, choices, timers) as the engine runtime (rags2html's Regalia player is a reference), following the runtime convention in [index.md](./index.md#engine-runtimes)

The absence of a scripting language makes this one of the simpler engines to lift — the entire game state machine is in the data, not code.

**Open question — static content in IR.** `Constant` and `Global.init` in `reincarnate-core` are scalar-only, so rooms, items and characters (aggregate, mostly-static data) have no direct constant form. Whether the frontend emits an init function that builds the objects with IR ops, or core gains an aggregate constant, is a design decision not settled in the repo. Recorded in TODO.md ("Planned-engine lifting strategies: open design questions").

## What Needs Building

### Format Parser (new crate: `reincarnate-frontend-rags`)

- [ ] AES-256-CBC decryption (NRBF variant) — key/IV already documented in rags2html
- [ ] NRBF deserializer (older versions): parse .NET BinaryFormatter stream → game object graph
- [ ] SQL CE SDF parser (later versions): page-level AES decryption + SQL CE B-tree page format → game object graph
- [ ] Game data model: rooms, exits, items, characters, variables, timers, conditions, actions, media references

### IR / Code Generation

The game logic is data-driven, but it is still lowered through the IR like every other frontend's output; the backend decides how it is spelled in the target language:
- [ ] Rooms, items, characters → IR struct types with text, image, exit and item fields (population of instances: see the open question above)
- [ ] Conditions → IR comparison/boolean ops and branches over game-state fields
- [ ] Actions → IR functions (set variable, move item, print text, play audio, etc.)
- [ ] Event system → triggered actions on condition match, as IR functions

### Replacement Runtime (`runtime/rags/ts/`)

- [ ] Text output area: formatted text rendered through the platform interface
- [ ] Image display panel (room/character images)
- [ ] Inventory display
- [ ] Choice/button UI (exits, item interactions, conversation options)
- [ ] Variable state management
- [ ] Timer system (timed events)
- [ ] Audio playback (background music, sound effects)
- [ ] Save/load

## References

- [rags2html (GPL)](https://github.com/Kassy2048/rags2html)
- [RAGS — IFWiki](https://www.ifwiki.org/R.A.G.S.)
