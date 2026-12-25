# Twine — SugarCube

Frontend: `crates/frontends/reincarnate-frontend-twine/src/sugarcube/`. Runtime: `runtime/twine/ts/sugarcube/`, configured by `runtime/twine/ts/runtime.json`.

## Extraction (`src/extract.rs`, `src/lib.rs`)

- Passages come from the `<tw-passagedata>` nodes of `<tw-storydata>`.
- Story JavaScript is read from `script[id="twine-user-script"]` and story CSS from `<style id="twine-user-stylesheet">`. A non-blank story script is refused (`refuse_user_scripts`, `src/lib.rs`).
- Passages tagged `stylesheet` and the user styles are emitted as stylesheet assets. Passages tagged `Twine.private` or `annotation` are skipped.

## Parsing

- `preprocess.rs` rewrites the TwineScript keyword operators (`is`, `isnot`, `to`, `and`, `or`, `not`, `def`, `ndef`, `clone`, `eq`, `neq`, `lt`, `lte`, `gt`, `gte`) to JavaScript, and the result is parsed with oxc.
- `macros.rs` classifies built-in macro names as block, self-closing or raw. Clauses: `elseif`/`else` belong to `if`; `case`/`default` belong to `switch`.
  - Block: `if`, `switch`, `for`, `link`, `linkappend`, `linkprepend`, `linkreplace`, `button`, `replace`, `append`, `prepend`, `repeat`, `timed`, `type`, `nobr`, `silently`, `capture`, `createplaylist`, `createaudiogroup`, `widget`, `done`, `listbox`, `cycle`.
  - Self-closing: `set`, `unset`, `run`, `print`, `=`, `-`, `include`, `goto`, `back`, `return`, `break`, `continue`, `stop`, `audio`, `masteraudio`, `cacheaudio`, `waitforaudio`, `removeaudiogroup`, `removeplaylist`, `addclass`, `removeclass`, `toggleclass`, `copy`, `remove`, `playlist`, `radiobutton`, `checkbox`, `textbox`, `numberbox`, `textarea`, `option`, `optionsfrom`.
  - Raw: `script`.
- Parse errors are accumulated in `PassageAst.errors` instead of aborting the parse.

## Translation (`translate.rs`, `TranslateCtx::lower_macro`)

Each passage becomes a function named `passage_<sanitized name>` that receives the runtime (`_rt`). The runtime functions it calls, and JavaScript's operators and built-ins, are listed with their signatures in `runtime_fns.rs`; `runtime/twine/ts/runtime.json` binds them. A parameter or result whose type is not known is declared as an unresolved type variable, so the type checker refuses the call and names the function. A function that the runtime does not implement (`<<goto>>`, `<<timed>>` and others) has no binding, and the backend refuses the call by name. Dispatch on the macro name:

| Macros | Lowered by |
|--------|------------|
| `set`, `unset`, `run` | `lower_set`, `lower_unset`, `lower_run` |
| `print`, `=`, `-` | `lower_print` |
| `if`, `for` | `lower_if`, `lower_for` |
| `goto`, `back`, `return` | `lower_goto`, `lower_nav` |
| `link` | `lower_link_macro` |
| `include`, `nobr`, `silently` | `lower_include`, `lower_nobr`, `lower_silently` |
| `widget` | `lower_widget`: the body is translated as a separate function named `widget_<name>` |
| `audio`, `masteraudio`, `cacheaudio` | `lower_audio_macro`: runtime function `audio_<macro name>` with the arguments from `collect_macro_args` |
| `replace`, `append`, `prepend`, `remove`, `addclass`, `removeclass`, `toggleclass` | `lower_dom_macro`: runtime functions `dom_<name>_start` / `dom_<name>_end` around the lowered body |
| `timed`, `repeat` | `lower_timed_macro`: runtime functions `output_<name>_start` / `output_<name>_end` around the lowered body, which `require_inert_body` lets through only if it runs nothing |
| a `<<widget>>` defined in the story | nothing: records an error, since a widget reads its arguments from `_args` |

These macros do not lower: each records an error via `unhandled`, and the passage's translation fails with the collected errors (`TranslateCtx::check`): `switch`, `break`, `continue`, `linkappend`, `linkprepend`, `linkreplace`, `button`, `capture`, `option`, `optionsfrom`, `next`, `script`, `waitforaudio`, `removeaudiogroup`, `removeplaylist`, `playlist`, `createplaylist`, `createaudiogroup`, `copy`, `textbox`, `textarea`, `numberbox`, `radiobutton`, `checkbox`, `listbox`, `cycle`, `type`, `done`, `stop`.

Any other macro name (including `silent`, `do`, `redo`, `actions` and `choice`) that is not a `<<widget>>` defined in the story records an error.

## Tests

`crates/frontends/reincarnate-frontend-twine/tests/sugarcube_e2e.rs` parses games from local paths; its tests are `#[ignore]`d. Unit tests are in `macros.rs`, `parser.rs`, `preprocess.rs` and `translate.rs`. `crates/reincarnate-cli/tests/twine_stories.rs` takes a small SugarCube and a small Harlowe story through the whole pipeline, checks and runs the output, and compares it with what the real formats draw.

## References

- [SugarCube Documentation](https://www.motoslave.net/sugarcube/2/docs/)
- [SugarCube Source](https://github.com/tmedwards/sugarcube-2)
