# KiriKiri / KiriKiri2 / KiriKiriZ

**Status: Planned** — No implementation started.

## Variants

- **KiriKiri 1** — older, rare
- **KiriKiri 2** (KS/KAG) — dominant format; the vast majority of commercial KiriKiri VNs
- **KiriKiriZ** (KZS) — modern successor; same KAG script format, updated engine

TyranoBuilder is derived from KiriKiri/KAG — `reincarnate-frontend-tyranobuilder` should share most of its parser and IR emitter with this crate.

## Format

### Archive: `.xp3`
KiriKiri packages assets and scripts in `.xp3` archives (often encrypted). A custom extractor is needed before parsing. Several open-source tools exist (`crass`, `GARbro`).

### Script: KAG (KiriKiri Adventure Game Script, `.ks`)

Same tag syntax as TyranoScript (which derives from it), but a different tag set: KAG3 has no `bg` or `chara_show` (those are TyranoScript tags). KAG3 tags ([tag reference](https://kirikirikag.sourceforge.net/contents/Tags.html); handlers in KAG3 `MainWindow.tjs`) include `image`, `cm`, `l`, `p`, `s`, `jump`, `call`, `return`, `if`/`elsif`/`else`/`endif`, `macro`/`endmacro`, `iscript`/`endscript`, `eval`, `emb`.

```
*start
[image storage="bg01" layer=base page=fore]
[cm]
こんにちは。[l]
[jump target="*next"]
```

- `[tag attr=val ...]` — command tags
- `*label` — jump targets (entry points)
- Plain text — dialogue
- `[l]` / `[p]` / `[s]` — wait for click / page break / stop
- `[if exp="..."]` / `[elsif]` / `[else]` / `[endif]` — conditionals; `exp=` is TJS2 (not JavaScript)
- `[jump]` / `[call]` / `[return]` — control flow
- `[macro]` / `[endmacro]` — inline macro definitions
- `[iscript]` ... `[endscript]` — inline TJS2 block, executed with `Scripts.exec` (KAG3 `MainWindow.tjs` `onConductorScript`)
- `[eval exp="..."]` — evaluate a TJS2 expression (`Scripts.eval`); `[emb exp="..."]` — embed an expression's value in the text
- Variables: `f.*` (save-persistent), `sf.*` (system-persistent), `tf.*` (temp)

### Expression language: TJS2

KiriKiri uses **TJS2** (a full scripting language, not JavaScript) for `exp=` attributes, `[iscript]` blocks and `.tjs` files. TJS2 is a class-based OOP language with C-like syntax. TyranoScript evaluates its expressions as JavaScript with `eval()`; KAG evaluates TJS2 the same way, through `Scripts.eval`/`Scripts.exec`.

The KAG tag handlers themselves are TJS2 code: in KAG3 they are the functions returned by `getHandlers()` in `MainWindow.tjs` (`image`, `cm`, `l`, `p`, `eval`, ...). `.tjs` files are therefore part of what defines tag behavior, not an optional extension layer.

**OPEN (TJS2 system scripts vs tag reimplementation):** whether the frontend lifts the KAG system TJS2 (including the tag handlers) to IR, or reimplements tags as IR runtime bodies and lifts only game-specific TJS2, is not decided.

## Lifting Strategy

Full recompilation (Tier 2). Shares structure with TyranoBuilder:

1. Extract `.xp3` archive (encryption varies; may require game-specific keys)
2. Parse `.ks` files — same tag tokenizer as TyranoBuilder
3. Labels → IR function entry points; `[jump]`/`[call]`/`[return]` → IR control flow
4. Dialogue → `Op::Call` to an engine-runtime function the frontend registers (e.g. `KiriKiri.Output`) + `Yield`
5. Choices → `Op::Call` to e.g. `KiriKiri.ShowChoices` + `Yield`
6. Media tags → `Op::Call` to frontend-registered engine-runtime functions
7. TJS2 `exp=` expressions and `[iscript]` blocks → IR ops (requires a TJS2 parser)
8. Tag handler semantics: open (see **OPEN** above)

## Relationship to TyranoBuilder

TyranoScript copied the KAG tag format. The `.ks` parser and IR emitter should be shared — `reincarnate-frontend-tyranobuilder` likely becomes a thin wrapper over `reincarnate-frontend-kirikiri` with TyranoScript-specific tag handlers.

## What Needs Building

- [ ] `.xp3` extractor (with common encryption schemes)
- [ ] `.ks` KAG parser (shared with TyranoBuilder)
- [ ] TJS2 expression parser → IR ops
- [ ] TJS2 script (`.tjs`) lifter (scope depends on the **OPEN** item above)
- [ ] Engine-runtime functions registered by the frontend and called with `Op::Call` (names illustrative): `KiriKiri.Output`, `KiriKiri.ShowChoices`, `KiriKiri.Show`, `KiriKiri.Play`, `KiriKiri.Transition`. Bodies via `attach_runtime_body`; backend primitives only for operations IR cannot express (e.g. platform APIs).
- [ ] Replacement runtime (`runtime/kirikiri/ts/`)

## References

- [KiriKiri2 source (GitHub mirror)](https://github.com/krkrz/krkr2)
- [KiriKiriZ source](https://github.com/krkrz/krkrz)
- TJS2 language reference: krkrz.github.io/tjs2doc/ returned 404 when checked (2026-10-17); no replacement found.
- [GARbro (archive extractor)](https://github.com/morkt/GARbro)
- crass (xp3 extractor): github.com/logicplace/crass returned 404 when checked (2026-10-17); no replacement found.
- [KAG3 tag reference](https://kirikirikag.sourceforge.net/contents/Tags.html)
