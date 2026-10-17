# Twine

Frontend: `crates/frontends/reincarnate-frontend-twine`. Runtime: `runtime/twine/ts/`.

Twine games are single HTML files with the story data in a `<tw-storydata>` element. `TwineFrontend::extract` (`src/lib.rs`) reads the story with `extract::extract_story` (`src/extract.rs`, using `scraper`) and dispatches on the story's `format` attribute:

| Format | Frontend module | Runtime config |
|--------|-----------------|----------------|
| `SugarCube` ([SugarCube](./sugarcube)) | `src/sugarcube/` | `runtime/twine/ts/runtime.json` |
| `Harlowe` ([Harlowe](./harlowe)) | `src/harlowe/` | `runtime/twine/ts/runtime.harlowe.json` |

Any other format name is a parse error ("unsupported Twine story format").

## Shared and separate parts

- Shared: HTML extraction (`extract.rs`), inline HTML tag tokenization with html5ever (`html_util.rs`), the IR, and the TypeScript backend.
- Separate: the parser and translator per format, the runtime directory (`runtime/twine/ts/sugarcube/` vs `runtime/twine/ts/harlowe/`), and the system-call namespaces (`SugarCube.*`, and `Harlowe.State`, `Harlowe.H`, `Harlowe.Navigation`, `Harlowe.Engine`, `Harlowe.Audio` per `runtime.harlowe.json`).
- The generated page scaffold differs: `<div id="passages">` for SugarCube, `<tw-story>` for Harlowe (`crates/backends/reincarnate-backend-typescript/src/scaffold.rs`).
