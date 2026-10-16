# TyranoBuilder

**Status: Planned** — No implementation started.

## Format

TyranoBuilder games ship as Electron apps or web packages. The script format is **TyranoScript** (`.ks` files), derived from KiriKiri/KAG. Tags drive all game logic:

```
[bg storage="bg01.jpg" time=1000]
[cm]
[chara_show name="hero" face="normal"]
Hello, world.[l]
[chara_hide name="hero"]
[s]
```

- `[tag attr=val ...]` — command tags (show image, play audio, branch, jump, call subroutine)
- Plain text — dialogue output, accumulated until a wait tag (`[l]`, `[p]`, `[s]`)
- `@tag` — shorthand for a tag on its own line
- `*label` — jump targets
- `[if exp="..."]` / `[elsif]` / `[else]` / `[endif]` — conditionals (expressions are JavaScript)
- `[jump storage="scene02.ks" target="*start"]` — cross-file jumps
- `[call storage="sub.ks" target="*label"]` / `[return]` — subroutine calls
- Variables: `f.*` (file-persistent), `sf.*` (shared-persistent), `tf.*` (temp), `mp.*` (parameters of the current macro call; `kag.js` `evalScript` / `embScript` bind `mp = this.stat.mp`)

Expressions in `exp=` attributes are evaluated JavaScript — the TyranoScript interpreter calls `eval()` on them.

## Runtime

Tag-dispatch interpreter written in JavaScript. Tags are registered handlers; the engine steps through the script, dispatching each tag. Dialogue waits on player input via `[l]` (wait for click) / `[p]` (page break). Each `.ks` file is parsed to a linear tag sequence. Cross-file jumps (`[jump storage=...]`) break the sequential model — the runtime maintains a call stack for `[call]`/`[return]`.

## Lifting Strategy

Full recompilation (Tier 2).

1. Parse `.ks` files to a tag sequence per file
2. Map labels to IR function entry points; `[jump]` → tail transfer to the target label's function (`Op::Call` followed by `Terminator::Return`; how jump differs from call on the source engine's call stack is open); `[call]`/`[return]` → `Op::Call` / `Terminator::Return`
3. Dialogue text → `Op::Call` to an engine-runtime function the frontend registers (e.g. `Tyrano.Output`) + `Yield` at wait points
4. Choice tags (`[select]`, `[button]`) → `Op::Call` to e.g. `Tyrano.ShowChoices` + `Yield`
5. Image/audio/effect tags → `Op::Call` to frontend-registered engine-runtime functions (e.g. `Tyrano.Show`, `Tyrano.Play`)
6. Variable reads/writes → `Op::GlobalRef` / `Op::Store` on `f.*`/`sf.*`/`tf.*`
7. JavaScript `exp=` expressions require a JS parser to lift into IR

## What Needs Building

- [ ] `.ks` parser (tag tokenizer + attribute parser)
- [ ] IR emitter: labels → functions, tags → ops, expressions → IR
- [ ] JS expression lifter for `exp=` attributes
- [ ] Engine-runtime functions registered by the frontend and called with `Op::Call` (names illustrative): `Tyrano.Output`, `Tyrano.ShowChoices`, `Tyrano.Show`, `Tyrano.Play`, `Tyrano.Transition`. Bodies via `attach_runtime_body`; backend primitives only for operations IR cannot express (e.g. platform APIs).
- [ ] Replacement runtime (`runtime/tyranobuilder/ts/`)

## References

- [TyranoBuilder Steam page](https://store.steampowered.com/app/345370/TyranoBuilder_Visual_Novel_Studio/)
- [TyranoScript tag reference](https://tyrano.jp/usage/tech/all_tag)
- [TyranoScript source (GitHub)](https://github.com/ShikemokuMK/tyranoscript)
