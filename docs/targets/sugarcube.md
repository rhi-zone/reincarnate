# Twine — SugarCube

**Status: Active** — Frontend and runtime functional. Test projects: DoL, TRC.

SugarCube is the dominant format for large, complex Twine games. It uses a macro DSL (`<<macro>>`) with a JavaScript-heavy runtime. The SugarCube source is open (MIT) and serves as the canonical reference for semantics.

## Format

- Single HTML file with `<tw-storydata>` containing `<tw-passagedata>` nodes
- Story JavaScript is a `<script id="twine-user-script" type="text/twine-javascript">` child of `<tw-storydata>`, not inside a passage (Twine 2 HTML output). The extractor matches it by id (`extract.rs`). The frontend lowers it to a single `SugarCube.Engine.eval(code)` call (`translate_user_script` in `sugarcube/translate.rs`), so the JavaScript is carried through as a string. **Open:** this contradicts the "lowered into the IR" rule in [Supported Targets](./index#rules-for-every-lifting-strategy) (TODO.md).
- Story Stylesheet is a `<style id="twine-user-stylesheet" type="text/twine-css">` child of `<tw-storydata>`. Passages tagged `stylesheet` are also collected as stylesheet assets (`lib.rs`).
- Passage content uses `<<macro args>>` syntax
- Variables: `$story_var`, `_temp_var`
- Links: `[[text|target]]` or `[[target]]`

SugarCube uses `desugar()` (regex keyword substitution from SugarCube operators to JS) + `eval()` at runtime. It is **not** a proper AST compiler — it's a text preprocessor feeding into `eval`. Our frontend models this correctly by desugaring expressions through the same substitution rules before parsing.

## Macro Implementation Status

Legend: ✅ Implemented · ⚠️ Partial/stub · ❌ Missing

### Variables

| Macro | Status | Notes |
|-------|--------|-------|
| `<<set>>` | ✅ | `lower_set` |
| `<<unset>>` | ✅ | `lower_unset` |
| `<<capture>>` | ✅ | `lower_capture` |

### Scripting

| Macro | Status | Notes |
|-------|--------|-------|
| `<<run>>` | ✅ | `lower_run`; the JS is parsed with oxc and lowered to IR |
| `<<script>>` | ✅ | `lower_script` emits `SugarCube.Engine.eval(code)`: the body is carried through as a string and run with `new Function` by the runtime (`engine.ts` `eval`), not lowered. **Open:** contradicts the [Supported Targets](./index#rules-for-every-lifting-strategy) rule (TODO.md). |

### Display

| Macro | Status | Notes |
|-------|--------|-------|
| `<<print>>` / `<<= >>` / `<<- >>` | ✅ | `lower_print` |
| `<<include>>` | ✅ | `lower_include` |
| `<<nobr>>` | ✅ | `lower_nobr` |
| `<<silent>>` | ❌ | missing — only deprecated `<<silently>>` is handled |
| `<<silently>>` | ✅ | `lower_silently` (deprecated alias) |
| `<<do>>` | ❌ | |
| `<<redo>>` | ❌ | |
| `<<type>>` | ⚠️ | `lower_timed_macro` → `Output.type_start/type_end`. The runtime reveals the rendered body's `textContent` one character at a time, then swaps in the body (`output.ts`). Whether this matches SugarCube's `<<type>>` (options, markup while typing) is unverified. |

### Control

| Macro | Child macros | Status | Notes |
|-------|-------------|--------|-------|
| `<<if>>` | `<<elseif>>`, `<<else>>` | ✅ | `lower_if` |
| `<<for>>` | `<<break>>`, `<<continue>>` | ✅ | `lower_for` |
| `<<switch>>` | `<<case>>`, `<<default>>` | ✅ | `lower_switch` |

### Interactive

| Macro | Child macros | Status | Notes |
|-------|-------------|--------|-------|
| `<<button>>` | — | ✅ | wired with link macros |
| `<<link>>` | — | ✅ | `lower_link` |
| `<<linkappend>>` | — | ✅ | |
| `<<linkprepend>>` | — | ✅ | |
| `<<linkreplace>>` | — | ✅ | |
| `<<checkbox>>` | — | ✅ | `lower_input_macro` |
| `<<radiobutton>>` | — | ✅ | `lower_input_macro` |
| `<<listbox>>` | `<<option>>`, `<<optionsfrom>>` | ✅ | `lower_input_macro` |
| `<<cycle>>` | `<<option>>`, `<<optionsfrom>>` | ✅ | `lower_input_macro` |
| `<<textarea>>` | — | ✅ | `lower_input_macro` |
| `<<textbox>>` | — | ✅ | `lower_input_macro` |
| `<<numberbox>>` | — | ✅ | `lower_input_macro` |

### Links

| Macro | Status | Notes |
|-------|--------|-------|
| `<<back>>` | ✅ | `lower_nav` |
| `<<return>>` | ✅ | `lower_nav` |
| `<<goto>>` | ✅ | `lower_goto` |
| `<<actions>>` (deprecated) | ❌ | rarely used |
| `<<choice>>` (deprecated) | ❌ | rarely used |

### DOM

| Macro | Status | Notes |
|-------|--------|-------|
| `<<replace>>` | ✅ | `lower_dom_macro` |
| `<<append>>` | ✅ | `lower_dom_macro` |
| `<<prepend>>` | ✅ | `lower_dom_macro` |
| `<<remove>>` | ✅ | `lower_dom_macro` |
| `<<copy>>` | ✅ | `lower_dom_macro` |
| `<<addclass>>` | ✅ | `lower_dom_macro` |
| `<<removeclass>>` | ✅ | `lower_dom_macro` |
| `<<toggleclass>>` | ✅ | `lower_dom_macro` |

### Audio

All audio macros go through `lower_audio_macro` → `SugarCube.Audio.<macro name>(args)`. The runtime methods are implemented in `SCAudio` (`runtime/twine/ts/sugarcube/audio.ts`) on top of the platform audio layer. Separately, the story-JS API `SimpleAudio.select()` is still a no-op (see [Runtime Stubs](#runtime-stubs)).

Known gaps, all macros:

- **Argument passing (found by code reading, not run).** Audio macro names are not listed in `parse_macro_args` (`sugarcube/parser.rs`), so they take the `_` arm and keep their argument text as one `MacroArgs::Raw` string. `collect_macro_args` turns that into a single string constant. `SCAudio` methods take separate arguments, e.g. `audio(name, action, ...args)`. As far as the code shows, a macro like `<<audio "bgm" play>>` reaches the runtime as one string argument.
- `audio()` takes a single track id and a single action. SugarCube's `<<audio>>` takes a track-id list and an action list (`audio.ts`).

| Macro | Status | Notes |
|-------|--------|-------|
| `<<audio>>` | ⚠️ | `SCAudio.audio`; see the gaps above |
| `<<cacheaudio>>` | ⚠️ | `SCAudio.cacheaudio`; see the gaps above |
| `<<masteraudio>>` | ⚠️ | `SCAudio.masteraudio`; see the gaps above |
| `<<playlist>>` | ⚠️ | `SCAudio.playlist`; see the gaps above |
| `<<createplaylist>>` | ⚠️ | `<<track>>` children are dropped: `lower_audio_macro` lowers only the macro's own args, and `SCAudio.createplaylist` expects the track list as arguments |
| `<<createaudiogroup>>` | ⚠️ | `<<track>>` children are dropped, the same as `<<createplaylist>>` |
| `<<removeaudiogroup>>` | ⚠️ | `SCAudio.removeaudiogroup`; see the gaps above |
| `<<removeplaylist>>` | ⚠️ | `SCAudio.removeplaylist`; see the gaps above |
| `<<waitforaudio>>` | ⚠️ | `SCAudio.waitforaudio` returns a promise, but the call is lowered as a `Void` statement, so nothing waits on it |

### Miscellaneous

| Macro | Child macros | Status | Notes |
|-------|-------------|--------|-------|
| `<<done>>` | — | ⚠️ | `lower_done` lowers the body inline between `Engine.done_start`/`done_end`. Those only toggle `doneBuffering`, which nothing reads, and nothing pushes to `doneQueue` (`engine.ts`). So the body runs at its position during rendering, not after the passage has rendered. **Open:** deferred bodies in IR (TODO.md) |
| `<<timed>>` | `<<next>>` | ⚠️ | `lower_timed_macro`; the runtime is implemented (`Output.timed_start/timed_end`, `output.ts`). Gaps: the body is evaluated eagerly at render time and only revealed after the delay. `<<next>>` is not a registered clause (`clause_parent` in `sugarcube/macros.rs`), so it is not lowered as a `<<timed>>` section. **Open:** deferred bodies in IR (TODO.md) |
| `<<repeat>>` | `<<stop>>` | ⚠️ | `lower_timed_macro`; the runtime is implemented (`Output.repeat_start/repeat_end`). Gap: the body is evaluated once at render time, and each tick appends a clone of the rendered DOM. SugarCube re-executes the contents on every tick. **Open:** deferred bodies in IR (TODO.md) |
| `<<stop>>` | — | ⚠️ | Lowered as `fb.ret(None)` (`translate.rs`), which returns from the whole passage function. In SugarCube it terminates the enclosing `<<repeat>>`. **Open:** depends on the deferred-body representation (TODO.md) |
| `<<widget>>` | — | ✅ | `lower_widget` |

## Systematic Gaps

### `<<silent>>` vs `<<silently>>`

`<<silent>>` is the current (non-deprecated) form. Only `<<silently>>` (the deprecated alias) is handled. Fix: add `"silent"` to the dispatch alongside `"silently"`.

### Deferred macro bodies (`<<timed>>`, `<<repeat>>`, `<<type>>`, `<<done>>`, `<<stop>>`)

The runtime schedules timers (`output.ts`). The frontend, however, lowers every body inline into the passage function, so the body runs once at render time. SugarCube runs these bodies later: after a delay, on each tick, or after the passage renders. How a deferred body is represented in IR is an open question (TODO.md). `<<stop>>` cannot be lowered correctly until that is settled.

### Audio

The audio runtime is implemented (`SCAudio`). The gaps are the argument passing from the frontend and the dropped `<<track>>` children (see [Audio](#audio)). The story-JS `SimpleAudio.select()` AudioRunner is still a no-op.

### `<<do>>` / `<<redo>>`

New in SugarCube 2.37+. `<<do>>` displays contents and listens for `<<redo>>` commands to update. Not yet extracted.

## Expression Parsing Status

- ✅ `skipArgs: true` macros: full arg string desugared via `args.full` → `lower_expr` / `lower_raw_statement_str`
- ✅ `parseArgs()` tokenizer macros: `$var`, `` `backtick` ``, `"string"`, `'string'`, numeric, null/true/false/NaN, `settings.x`/`setup.x` (evaluated as expressions via `CaseArg::Variable`), `[[...]]` (`CaseArg::SquareBracket` → `Engine.parseLink`) (de9c32bc)
- ⚠️ `undefined` token: lowered to `const_null` (`lower_case_arg` in `translate.rs`), because IR `Constant` has no undefined value. In SugarCube `<<case>>` matches with `===`, so `undefined` and `null` differ. **Open:** whether the IR needs an undefined constant (TODO.md)
- ✅ Template literal `${...}` preprocessing
- ✅ Single-param arrow functions (`x => expr`)
- ✅ HTML entity decoding: `scraper` decodes entities during story extraction (`extract.rs`; html-escape crate removed in 3804d8d9)
- ✅ Custom macro extraction from `Macro.add()` calls in Story JavaScript
- ✅ `skipArgs` and block/self-closing kind inferred from `Macro.add()` options

## Parse Error Status

DoL (Degrees of Lewdity): **4 remaining** oxc parse errors (down from 290)
TRC: **0** parse errors

Remaining 4 in DoL are edge cases in complex embedded JS expressions.

## Runtime Stubs

| Stub | Status |
|------|--------|
| `Scripting.parse()` | returns code unchanged (identity stub) |
| `SimpleAudio.select()` | AudioRunner is no-op |
| `L10n.get()` | returns key as-is |
| `Engine.forward()` | no-op; SugarCube's version moves forward one moment in history |
| `Engine.show()` | no-op. SugarCube re-renders the active passage without adding a history moment. `Navigation.goto` pushes a moment (`navigation.ts`, `State.pushMoment`), so calling it is not equivalent. |
| `State.isEmpty()` | always returns `true` — **correctness bug**: first-visit `<<if State.isEmpty()>>` blocks will always fire even after navigation |

## References

- [SugarCube Documentation](https://www.motoslave.net/sugarcube/2/docs/)
- [SugarCube Source (MIT)](https://github.com/tmedwards/sugarcube-2)
