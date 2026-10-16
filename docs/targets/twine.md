# Twine

Twine games are distributed as self-contained HTML files. The game engine and all passage content are embedded in the HTML. Reincarnate supports two Twine story formats:

| Format | Status | Notes |
|--------|--------|-------|
| [SugarCube](./sugarcube) | ✅ Active | Dominant format for large/complex games |
| [Harlowe](./harlowe) | ✅ Active | Twine 2 default; high-value lifting target |

Two other formats exist but are not planned:

- **Snowman** — Passages contain raw JavaScript with `<% %>` template tags. There is no macro DSL to lift, and the JavaScript is not passed through to the output, so lifting it needs JavaScript as a source language (open question: see [Supported Targets](./index)).
- **Chapbook** — Minimal adoption, niche syntax, no significant ecosystem.

## Shared Infrastructure

Both formats use the same HTML extraction pipeline (`extract.rs`, `scraper` over the `<tw-storydata>` container; inline HTML tags inside passages go through the html5ever tokenizer in `html_util.rs`), the same IR, transform passes, and TypeScript backend. They differ in:

- Frontend parser (`sugarcube/` vs `harlowe/` modules)
- Replacement runtime (`runtime/twine/ts/` — separate namespaces)
- Runtime config (`runtime.json` for SugarCube, `runtime.harlowe.json` for Harlowe)
- SystemCall namespaces: `SugarCube.*` vs `Harlowe.{State,H,Navigation,Engine,Audio}` (`runtime.harlowe.json` `system_modules`). Both frontends still emit `Op::SystemCall`, which is slated for replacement by ordinary `Op::Call` to registered FuncIds (TODO.md, "`Op::SystemCall` full elimination").
- Scaffold HTML structure (`<div id="passages">` vs `<tw-story>`)
