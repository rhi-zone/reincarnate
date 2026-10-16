# Artemis Engine

**Status: Planned** — No implementation started.

## Overview

Artemis Engine is a proprietary Japanese visual novel engine. Its official page is [ies-net.com](https://www.ies-net.com/?page_id=24), which gives the developer contact as Mikage (mikage@ies-net.com). Notable titles (unverified): Hatsukoi 1/1, Otoboku — Maidens Are Falling for Me! series, Nante Suteki ni Japanesque, and others.

Scenario scripts are tag-based. For complex processing the engine embeds Lua, which the official page describes as a full embedded programming language. Assets ship in PFS archives.

## Format

### Archive: PFS (`pf2` / `pf6` / `pf8`)

Assets and scripts are packed into PFS archives (GARbro [`ArcFormats/Artemis/ArcPFS.cs`](https://github.com/morkt/GARbro/blob/master/ArcFormats/Artemis/ArcPFS.cs), "Artemis engine resource archive"; extensions `.pfs`, `.000`–`.005`, `.010`). The signature is `pf` plus a version digit; GARbro opens `pf2`, `pf6` and `pf8`. In `pf8` archives the entry data is XOR-encrypted with a key that is the SHA-1 hash of the archive's own index, so no game-specific key is needed.

### Script: `.ast`

Scripts are `.ast` files in a Lua-table-literal syntax: `astver = <number>`, an optional `astname = "<string>"`, then `ast = { ... }` (the parser in [lifegpc/artemis_tools](https://github.com/lifegpc/artemis_tools), `src/parser.rs`).

The official page shows scenario tags in bracket form, for example:

```
[lyc id=0 file=logo]
[trans type=1 time=1000]
[splay file=title time=1000]
```

How these bracket tags relate to the `.ast` table contents is not verified here.

Elements below are unverified (carried over from an earlier draft that cited no source; that draft's `.asf`/`.asd` file types and `#tag` syntax have no supporting source and were removed):

- `*label` — entry point / jump target
- Plain text — dialogue output accumulated until a wait
- `[l]` — click-wait
- `[p]` — page break
- `[jump target=*label]` — unconditional jump
- `[call target=*label]` / `[return]` — subroutine call/return
- `[if exp="..."]` / `[else]` / `[endif]` — conditionals with expression strings
- Variable syntax — unverified; an earlier draft assumed a KAG-style `f.*` / `sf.*` / `tf.*` convention

### Approximate Tag Set (unverified)

Not derived from any source; kept only as a placeholder until checked against real `.ast` files.

| Tag | Purpose |
|-----|---------|
| `#bg` / `#background` | Set background image |
| `#chara_show` / `#chara_hide` | Show/hide character sprite |
| `#bgm` | Start background music |
| `#se` | Play sound effect |
| `#vo` | Play voice |
| `#fade` | Screen fade transition |
| `[l]` | Wait for click |
| `[p]` | Page break |
| `[jump]` | Unconditional jump |
| `[call]` / `[return]` | Subroutine call/return |
| `[if]` / `[else]` / `[endif]` | Conditional block |

The expression language of conditionals is not documented externally. The engine embeds Lua (official page), but whether conditionals are Lua expressions has not been checked; this needs to be determined from `.ast` files.

**OPEN: Lua as a source language.** Games can carry Lua code. Whether the frontend lowers that Lua to IR (a Lua frontend) or something else is undecided; it is not covered by the source-language questions in TODO.md.

## Runtime

Tag-dispatch interpreter. The engine steps through the script sequentially, dispatching each tag to its handler. Execution state:

- Script position (file + line)
- Call stack for subroutine calls
- Variable store
- Sprite layer state
- Audio state (BGM, SE, voice)

Click-wait (`[l]`) suspends until player input. Page break (`[p]`) clears dialogue and waits. The engine supports the standard visual novel interaction loop.

## Lifting Strategy

Full recompilation (Tier 2). No KiriKiri frontend exists yet; whether a KAG tokenizer would apply depends on whether Artemis's bracket tag syntax matches KAG's, which is unverified. The primary unknowns are the `.ast` contents (tag vocabulary, how labels and control flow are encoded) and the expression language of conditionals.

1. Extract assets and scripts from PFS archives (`pf8`: XOR with the SHA-1 of the archive index, per GARbro)
2. Parse `.ast` files (Lua-table-literal syntax, `astver` / `astname` / `ast`)
3. Recover the tag sequence from the `ast` table (structure to be determined)
4. Labels → IR function entry points
5. `[jump]` → tail transfer to the target label's function (`Op::Call` followed by `Terminator::Return`; how jump differs from call on the source engine's call stack is open); `[call]`/`[return]` → `Op::Call` / `Terminator::Return`
6. `[if exp="..."]` → expression parse + `Terminator::BrIf` (requires understanding the expression language)
7. Variable reads/writes → `Op::GlobalRef` / `Op::Store`
8. Dialogue text → `Op::Call` to an engine-runtime function the frontend registers (e.g. `Artemis.Output`) + `Yield` at `[l]`/`[p]`
9. Media and display tags → `Op::Call` to frontend-registered engine-runtime functions

The meaning of the `.ast` table contents is the main unknown. GARbro's `ArcPFS.cs` is the reference for archive extraction; lifegpc/artemis_tools is a reference for the `.ast` surface syntax.

## What Needs Building

- [ ] PFS extractor (`pf2`/`pf6`/`pf8`; GARbro `ArcPFS.cs` as reference)
- [ ] `.ast` parser (Lua-table-literal syntax)
- [ ] `.ast` table → tag sequence decoder
  - Tag sequence structure
  - Expression encoding
- [ ] Lua handling (open; see above)
- [ ] IR emitter:
  - Labels → functions
  - `[jump]` / `[call]` / `[return]` / `[if]` → IR control flow
  - Variable ops → `Op::GlobalRef` / `Op::Store`
  - `[l]` / `[p]` → `Yield`
  - Dialogue text → `Op::Call` to `Artemis.Output`
  - `[if exp="..."]` → conditional eval (expression language TBD)
- [ ] Engine-runtime functions registered by the frontend and called with `Op::Call` (names illustrative): `Artemis.Output`, `Artemis.ShowChoices`, `Artemis.Bg`, `Artemis.Ch`, `Artemis.Bgm`, `Artemis.Se`, `Artemis.Vo`, `Artemis.Fade`. Bodies via `attach_runtime_body`; backend primitives only for operations IR cannot express (e.g. platform APIs).
- [ ] Replacement runtime (`runtime/artemis/ts/`)
  - Dialogue display with click-wait / page-break
  - Character sprite layers
  - Background display
  - BGM/SE/voice channels
  - Fade and transition effects
  - Save/load

## Known Unknowns

- The `.ast` table layout (beyond its surface syntax) has no public specification
- The expression language of conditionals is undocumented externally
- How embedded Lua is lifted (open)
- Variable naming convention and scope (global/save-persistent/temp) is not confirmed
- The tag set varies across engine versions; no authoritative tag reference exists

## References

- [Artemis Engine official page](https://www.ies-net.com/?page_id=24)
- [GARbro (archive extractor, includes PFS support)](https://github.com/morkt/GARbro)
- [lifegpc/artemis_tools (`.ast` parser; unmaintained, points to msg-tool)](https://github.com/lifegpc/artemis_tools)
