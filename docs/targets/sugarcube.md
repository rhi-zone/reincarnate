# Twine — SugarCube

Frontend: `crates/frontends/reincarnate-frontend-twine/src/sugarcube/`. Runtime: `runtime/twine/ts/sugarcube/`, configured by `runtime/twine/ts/runtime.json`.

## Extraction (`src/extract.rs`, `src/lib.rs`)

- Passages come from the `<tw-passagedata>` nodes of `<tw-storydata>`.
- Story JavaScript is read from `script[id="twine-user-script"]` and story CSS from `<style id="twine-user-stylesheet">`.
- Each story script becomes a function `__user_script_<i>` whose body is one `SugarCube.Engine.eval(code)` system call with the script text as a string (`translate_user_script`).
- Passages tagged `stylesheet` and the user styles are emitted as stylesheet assets. Passages tagged `Twine.private` or `annotation` are skipped.
- `Macro.add()` calls in the story scripts are scanned (`custom_macros.rs`) for the macro name, whether the macro has a block body (`tags` property) and `skipArgs`; the result is passed to the passage parser.

## Parsing

- `preprocess.rs` rewrites the TwineScript keyword operators (`is`, `isnot`, `to`, `and`, `or`, `not`, `def`, `ndef`, `clone`, `eq`, `neq`, `lt`, `lte`, `gt`, `gte`) to JavaScript, and the result is parsed with oxc.
- `macros.rs` classifies built-in macro names as block, self-closing or raw. Clauses: `elseif`/`else` belong to `if`; `case`/`default` belong to `switch`.
  - Block: `if`, `switch`, `for`, `link`, `linkappend`, `linkprepend`, `linkreplace`, `button`, `replace`, `append`, `prepend`, `repeat`, `timed`, `type`, `nobr`, `silently`, `capture`, `createplaylist`, `createaudiogroup`, `widget`, `done`, `listbox`, `cycle`.
  - Self-closing: `set`, `unset`, `run`, `print`, `=`, `-`, `include`, `goto`, `back`, `return`, `break`, `continue`, `stop`, `audio`, `masteraudio`, `cacheaudio`, `waitforaudio`, `removeaudiogroup`, `removeplaylist`, `addclass`, `removeclass`, `toggleclass`, `copy`, `remove`, `playlist`, `radiobutton`, `checkbox`, `textbox`, `numberbox`, `textarea`, `option`, `optionsfrom`.
  - Raw: `script`.
- Parse errors are accumulated in `PassageAst.errors` instead of aborting the parse.

## Translation (`translate.rs`, `TranslateCtx::lower_macro`)

Each passage becomes a function named `passage_<sanitized name>`. Dispatch on the macro name:

| Macros | Lowered by |
|--------|------------|
| `set`, `unset`, `run`, `capture` | `lower_set`, `lower_unset`, `lower_run`, `lower_capture` |
| `print`, `=`, `-` | `lower_print` |
| `if`, `for` | `lower_if`, `lower_for` |
| `break`, `continue` | system calls `SugarCube.Engine.break` / `continue` |
| `goto`, `back`, `return` | `lower_goto`, `lower_nav` |
| `link`, `linkappend`, `linkprepend`, `linkreplace`, `button` | `lower_link_macro` |
| `include`, `nobr`, `silently` | `lower_include`, `lower_nobr`, `lower_silently` |
| `widget` | `lower_widget`: the body is translated as a separate function named `widget_<name>` |
| `script` | `lower_script`: one `SugarCube.Engine.eval(code)` system call per text node, with the code as a string |
| `audio`, `masteraudio`, `cacheaudio`, `waitforaudio`, `removeaudiogroup`, `removeplaylist`, `playlist`, `createplaylist`, `createaudiogroup` | `lower_audio_macro`: system call `SugarCube.Audio.<macro name>` with the arguments from `collect_macro_args`; clause bodies are not lowered |
| `replace`, `append`, `prepend`, `remove`, `copy`, `addclass`, `removeclass`, `toggleclass` | `lower_dom_macro`: system calls `SugarCube.DOM.<name>_start` / `<name>_end` around the lowered body |
| `textbox`, `textarea`, `numberbox`, `radiobutton`, `checkbox`, `listbox`, `cycle` | `lower_input_macro`: system call `SugarCube.Input.<name>` |
| `timed`, `repeat`, `type` | `lower_timed_macro`: system calls `SugarCube.Output.<name>_start` / `<name>_end` around the lowered body |
| `done` | `lower_done`: system calls `SugarCube.Engine.done_start` / `done_end` around the lowered body |
| any other name | `lower_unknown_macro`: system call `SugarCube.Widget.call` with the macro name and arguments, and `content_start` / `content_end` around the body when there is one |

A macro name that a story overrides with `Macro.add()` is lowered by `lower_unknown_macro`, except `widget`.

`switch` and `stop` do not lower: each records an error via `unhandled`, and the passage's translation fails with the collected errors (`TranslateCtx::check`).

`silent`, `do`, `redo`, `actions` and `choice` are not in the dispatch, so they are lowered as widget calls.

## Runtime values that are placeholders

In `runtime/twine/ts/sugarcube/engine.ts`:
- `Scripting.parse(code)` returns `code`.
- `Engine.show()` and `Engine.forward()` have empty bodies.
- `L10n.get(key)` returns `key`.
- `State.isEmpty()` returns `true`.
- `SimpleAudio.select()` returns an object whose `play`, `pause` and `stop` are empty.

## Tests

`crates/frontends/reincarnate-frontend-twine/tests/sugarcube_e2e.rs` parses and translates games from local paths; its tests are `#[ignore]`d. Unit tests are in `macros.rs`, `custom_macros.rs`, `parser.rs`, `preprocess.rs` and `translate.rs`.

## References

- [SugarCube Documentation](https://www.motoslave.net/sugarcube/2/docs/)
- [SugarCube Source](https://github.com/tmedwards/sugarcube-2)
