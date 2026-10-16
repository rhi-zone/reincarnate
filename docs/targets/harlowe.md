# Twine — Harlowe

**Status: Active** — Frontend and runtime functional. Test games: 19 titles including arceus-garden, delta-labs-1, shifter-labs-3, artifact.

Harlowe is the Twine 2 default format. It is fundamentally different from SugarCube — a proper expression language with hook-based layout, changers, lambda syntax, and a content-as-values model. Its runtime is slower and its save system is barely functional, making it a high-value lifting target. (Unverified: no source is cited for the runtime-speed and save-system claims.)

## Format

Same HTML container as SugarCube. Harlowe passage content uses:

- **Hooks**: `[content]`, `|name>[content]`, `<name|[content]`
- **Macros**: `(macro: args)[hook]`
- **Changers**: applied to hooks — `(if: $x)[...]`, `(color: red)[...]`
- **Changer composition**: `(color: red)+(text-style: "bold")[hook]`
- **Variables**: `$story_var`, `_temp_var`
- **`it` shorthand**: refers to the last-assigned/compared variable in expression context
- **Links**: `(link: "text")[hook]` or `[[text]]`

Story JavaScript is not lifted. `extract_harlowe` (`lib.rs`) drops it silently. The only exception is that HAL (Harlowe Audio Library) setup is replaced via `hal_audio`. **Open:** a loud diagnostic for dropped Story JavaScript, and its lowering, depend on the JavaScript-as-source decision (TODO.md).

## Dispatch Architecture

The parser normalizes every macro name with `normalize_macro_name` (`macros.rs`). It lowercases the name and strips all non-alphanumeric characters, so `(text-style:)` becomes `textstyle`. Three dispatch paths in `translate.rs` consume the normalized name:

- **`emit_macro`**: macro in passage content (statement position).
- **`lower_macro_as_value`**: macro node used as a value child.
- **`lower_call`**: macro inside an expression (`ExprKind::Call`). Examples: `(if: (visited: "X"))`, `(set: $c to (text-style: "bold"))`, `(colour: (rgb: 1, 2, 3))[...]`. It has its own match arms. Unmatched names go to `Harlowe.Engine.call(name, ...)`, which logs a warning and returns `undefined` (`engine.ts` `call`).

In the first two paths, the `_` arm routes by `macro_kind()`: Changer → `lower_changer_as_value`, Value → `lower_value_macro_as_value` (`Engine.value_macro`), Command → `lower_unknown_macro` (`Engine.unknown_macro`, which warns and does nothing).

Two code-level gaps decide most of the table below. Both are code bugs, tracked in TODO.md and not fixed here:

- **Dash mismatch.** Several runtime switches match dashed names, but the frontend passes normalized names. Affected: `Engine.value_macro` (`current-date`, `rotated-to`, `some-pass`, `str-find`, `dm-names`, `saved-games`, …), `applyChanger`/`applyChangers` in `context.ts` (`text-style`, `text-colour`, `text-size`, `text-rotate-z`, `hover-style`, `b4r-colour`, `transition-depart`, …), `click_macro` (`click-replace`, …), and `input_macro` (`input-box`). Those cases are unreachable. A changer works only when it reaches the runtime through an `H.<builder>` call, which supplies the dashed name itself. That covers only the changers listed explicitly in `lower_changer_as_value`, and only when written with an attached hook.
- **Expression position.** `lower_call` has no arm for many value macros, so in an expression they evaluate to `undefined`. Among them: `visited`, `cond`, `nth`, `text`, `current-date`, `current-time`, `weekday`, `monthday`, `monthname`, `yearday`, `passages`, `source`, `metadata`, `save-game`, `load-game`, `prompt`, `confirm`.

In the tables below, "top level" means a macro written directly in passage content and "in expressions" means a macro nested inside another macro's arguments.

## Macro Implementation Status

Legend: ✅ Implemented · ⚠️ Partial/stub · ❌ Missing or no effect

### Basics

| Macro | Aliases | Status | Notes |
|-------|---------|--------|-------|
| `(set:)` | — | ✅ | `lower_set` |
| `(put:)` | — | ✅ | `lower_put` |
| `(move:)` | — | ❌ | In `macros.rs` as Command but has no arm in `emit_macro`, so it goes to `lower_unknown_macro` (no-op) |
| `(print:)` | — | ✅ | `emit_print` |
| `(display:)` | — | ✅ | `emit_display` |
| `(if:)` | — | ✅ | `emit_if` |
| `(unless:)` | — | ✅ | `emit_if` |
| `(else-if:)` | `(elseif:)` | ✅ | `emit_if_clauses` (clause of `if` chain) |
| `(else:)` | — | ✅ | `emit_if_clauses` (clause of `if` chain) |
| `(for:)` | `(loop:)` | ✅ | `emit_for`; `loop` alias wired in translate.rs |
| `(either:)` | — | ✅ | explicit arms (`value_macro("either")`, `lower_call` → `Engine.either`) |
| `(cond:)` | — | ⚠️ | top level: `value_macro("cond")`; in expressions: no `lower_call` arm, returns `undefined` |
| `(nth:)` | — | ⚠️ | top level: `value_macro("nth")`; in expressions: no `lower_call` arm, returns `undefined` |
| `(verbatim:)` | `(v6m:)` | ⚠️ | `verbatim` → `H.verbatim`. The `v6m` alias is not in `macros.rs`, so it goes to `unknown_macro` |
| `(verbatim-print:)` | `(v6m-print:)` | ❌ | |
| `(change:)` | — | ❌ | |
| `(enchant:)` | — | ✅ | `lower_enchant_macro` |
| `(enchant-in:)` | — | ✅ | `lower_enchant_macro` |
| `(hooks-named:)` | — | ❌ | In `macros.rs` as Value, but `value_macro` has no case for it |

### Borders

Harlowe 3.3.8 documents `(border:)` as a built-in changer with the alias `(b4r:)`, and `(border-colour:)` with the aliases `(b4r-colour:)`, `(border-color:)`, `(b4r-color:)` (Harlowe manual).

| Macro | Aliases | Status | Notes |
|-------|---------|--------|-------|
| `(border:)` | `(b4r:)` | ⚠️ | Only the `b4r` spelling works: `create_changer("b4r")` matches `applyChanger`'s `b4r` case. `border` is not in `macros.rs`, so it goes to `unknown_macro`. |
| `(border-colour:)` | `(b4r-colour:)`, `(border-color:)`, `(b4r-color:)` | ❌ | `b4rcolour`/`b4rcolor` reach `applyChanger`, which only matches `b4r-colour`/`b4r-color` (dash mismatch). `border-colour`/`border-color` are not in `macros.rs`. |
| `(border-size:)` | `(b4r-size:)` | ❌ | |
| `(corner-radius:)` | — | ❌ | |

### Colour

`(rgb:)`/`(hsl:)` in expressions (e.g. `(colour: (rgb: 255, 0, 0))`) go through `lower_call` → `Engine.color_op`. The TS backend rewrites that call to `Colors.<name>` (`rewrites/twine/engine.rs`). At top level they go through `value_macro`, which has no colour cases.

| Macro | Aliases | Status | Notes |
|-------|---------|--------|-------|
| `(hsl:)` | `(hsla:)` | ⚠️ | in expressions: `Colors.hsl/hsla`; top level: `value_macro` has no case, returns `undefined` |
| `(rgb:)` | `(rgba:)` | ⚠️ | in expressions: `Colors.rgb/rgba`; top level: `value_macro` has no case, returns `undefined` |
| `(lch:)` | `(lcha:)` | ❌ | `color_op` warns; `Colors` has no LCH |
| `(complement:)` | — | ❌ | `color_op` warns; not implemented |
| `(palette:)` | — | ❌ | |
| `(gradient:)` | — | ❌ | in `macros.rs` as Value; no `lower_call` arm or `value_macro` case |
| `(stripes:)` | — | ❌ | |
| `(mix:)` | — | ❌ | `color_op` warns; not implemented |

### Custom Macros

| Macro | Aliases | Status | Notes |
|-------|---------|--------|-------|
| `(macro:)` | — | ⚠️ | `lower_macro_definition` builds a closure (`lower_macro_as_value`); calls via `($var: args)` lower to `call_indirect`. Fidelity to Harlowe's typed parameters is not verified. |
| `(output:)` | `(out:)` | ⚠️ | Inside a `(macro:)` body it lowers to a return (`emit_macro`/`lower_macro_as_value`). The `out` alias is not in `macros.rs`, so it goes to `unknown_macro`. |
| `(output-data:)` | `(out-data:)` | ⚠️ | Same as `(output:)`. The `out-data` alias goes to `unknown_macro`. |
| `(error:)` | — | ❌ | |
| `(datatype:)` | — | ❌ | |
| `(datapattern:)` | — | ❌ | |
| `(partial:)` | — | ❌ | |

### Data Structure

In expressions (the usual position), collection macros go through `lower_call` → `Engine.collection_op` or `lower_predicate_collection_op`. The TS backend rewrites these to `Collections.<camelCase>` from the normalized name (`rewrites/twine/engine.rs` `kebab_to_camel`). At top level they go through `value_macro`, whose cases for dashed names are unreachable (dash mismatch).

| Macro | Aliases | Status | Notes |
|-------|---------|--------|-------|
| `(a:)` | `(array:)` | ✅ | explicit arms |
| `(dm:)` | `(datamap:)` | ✅ | explicit arms |
| `(ds:)` | `(dataset:)` | ✅ | explicit arms |
| `(all-pass:)` | `(pass:)` | ⚠️ | in expressions ✅; top level: `pass` ✅, `allpass` hits no case |
| `(altered:)` | — | ✅ | `collection_op` / `Collections.altered` |
| `(count:)` | — | ✅ | `collection_op` / `Collections.count` |
| `(dm-altered:)` | `(datamap-altered:)` | ⚠️ | in expressions → `Collections.dmAltered`; top level hits no case |
| `(dm-entries:)` | `(data-entries:)` | ⚠️ | in expressions → `Collections.dataentries`; top level: `dataentries` ✅, `dmentries` hits no case |
| `(dm-names:)` | `(data-names:)` | ⚠️ | in expressions → `Collections.datanames`; top level: `datanames` ✅, `dmnames` hits no case |
| `(dm-values:)` | `(data-values:)` | ⚠️ | in expressions → `Collections.datavalues`; top level: `datavalues` ✅, `dmvalues` hits no case |
| `(find:)` | — | ✅ | `collection_op` |
| `(folded:)` | — | ✅ | `collection_op` |
| `(interlaced:)` | — | ✅ | `collection_op` |
| `(none-pass:)` | — | ⚠️ | in expressions ✅; top level hits no case |
| `(permutations:)` | — | ✅ | `collection_op` |
| `(range:)` | — | ✅ | `collection_op` |
| `(repeated:)` | — | ✅ | `collection_op` |
| `(reversed:)` | — | ✅ | `collection_op` |
| `(rotated-to:)` | — | ⚠️ | in expressions → `Collections.rotatedTo`; top level hits no case |
| `(rotated:)` | — | ✅ | `collection_op` |
| `(shuffled:)` | — | ✅ | `collection_op` |
| `(some-pass:)` | — | ⚠️ | in expressions ✅; top level hits no case |
| `(sorted:)` | — | ✅ | `collection_op` |
| `(subarray:)` | — | ✅ | `collection_op` |
| `(split:)` | `(splitted:)` | ✅ | `Collections.splitStr` |
| `(unique:)` | — | ✅ | `Collections.unique` |
| `(unpack:)` | — | ❌ | needs special assignment semantics |

### Date and Time

| Macro | Aliases | Status | Notes |
|-------|---------|--------|-------|
| `(current-date:)` | — | ❌ | top level: `value_macro` receives `currentdate`, but its case is `current-date`; in expressions: no `lower_call` arm |
| `(current-time:)` | — | ❌ | same as `(current-date:)` |
| `(monthday:)` | — | ⚠️ | top level: `value_macro` → `getDate()`; in expressions: no `lower_call` arm |
| `(monthname:)` | — | ⚠️ | top level: `value_macro` → `toLocaleString("default", { month: "long" })`; in expressions: no `lower_call` arm |
| `(weekday:)` | — | ❌ | top level: `value_macro` returns a number (`getDay()+1`), but Harlowe 3.3.8 documents `(weekday:)` → String; in expressions: no `lower_call` arm |
| `(yearday:)` | — | ⚠️ | top level: `value_macro` → day-of-year calculation; in expressions: no `lower_call` arm |

### Debugging

| Macro | Aliases | Status | Notes |
|-------|---------|--------|-------|
| `(ignore:)` | — | ✅ | no-op |
| `(test-true:)` | — | ❌ | |
| `(test-false:)` | — | ❌ | |
| `(assert:)` | — | ❌ | |
| `(assert-exists:)` | — | ❌ | |
| `(debug:)` | — | ❌ | |
| `(mock-turns:)` | — | ❌ | |
| `(mock-visits:)` | — | ❌ | |
| `(verbatim-source:)` | `(v6m-source:)` | ❌ | |

### Game State

| Macro | Aliases | Status | Notes |
|-------|---------|--------|-------|
| `(history:)` | — | ✅ | top level: `value_macro` → `State.historyTitles()`; in expressions: `Engine.meta("history")`. The lambda filter argument is not passed through `meta`. |
| `(visited:)` | — | ⚠️ | top level: `value_macro` → `State.hasVisited()`; in expressions: no `lower_call` arm, so `(if: (visited: "X"))` is always false |
| `(passage:)` | — | ✅ | `Engine.current_passage()` (both positions) |
| `(passages:)` | — | ⚠️ | top level: `value_macro` → all passage info objects; in expressions: no `lower_call` arm |
| `(saved-games:)` | — | ⚠️ | in expressions: `Engine.saved_games()`; top level: `savedgames` hits no case (`value_macro` has `saved-games`) |
| `(forget-visits:)` | — | ✅ | `emit_macro` |
| `(forget-undos:)` | — | ✅ | `emit_macro` |
| `(metadata:)` | — | ⚠️ | top level: `value_macro` returns `undefined`; in expressions: no `lower_call` arm. Harlowe attaches the data to the passage (readable via `(passage:)`), but `current_passage` returns only name, source and tags. |
| `(seed:)` | — | ❌ | |

### Input and Interface

| Macro | Aliases | Status | Notes |
|-------|---------|--------|-------|
| `(cycling-link:)` | — | ⚠️ | wired: `lower_cycling_link` → `Engine.cycling_link`; fidelity to Harlowe not verified |
| `(seq-link:)` | `(sequence-link:)` | ⚠️ | wired: `lower_cycling_link` → `Engine.cycling_link`; the `sequence-link` alias is not in `macros.rs`; fidelity not verified |
| `(input:)` | — | ❌ | in `macros.rs` as Command, no `emit_macro` arm → `unknown_macro` |
| `(force-input:)` | — | ❌ | in `macros.rs` as Command, no `emit_macro` arm → `unknown_macro` |
| `(input-box:)` | — | ❌ | `lower_input_macro` passes `inputbox`, but `input_macro` only matches `input-box`, so nothing is rendered (dash mismatch) |
| `(force-input-box:)` | — | ❌ | not in `macros.rs` |
| `(checkbox:)` | — | ⚠️ | wired: `lower_input_macro` → `input_macro("checkbox")`; fidelity not verified |
| `(checkbox-fullscreen:)` | — | ❌ | not in `macros.rs` |
| `(dropdown:)` | — | ⚠️ | wired: `lower_input_macro` → `input_macro("dropdown")`; fidelity not verified |
| `(meter:)` | — | ✅ | `lower_meter_macro` |

### Links

| Macro | Aliases | Status | Notes |
|-------|---------|--------|-------|
| `(link:)` | `(link-replace:)` | ✅ | `lower_link_macro_as_value` |
| `(link-reveal:)` | `(link-append:)` | ⚠️ | `lower_link_reveal` → `Engine.link_reveal`. The `link-append` alias is not in `macros.rs` or `emit_macro`, so it goes to `unknown_macro` |
| `(link-repeat:)` | — | ⚠️ | Routed to `lower_link_rerun`/`Engine.link_rerun`, which replaces the hook output on each click. Harlowe's `(link-repeat:)` appends the hook each time (manual). |
| `(link-rerun:)` | — | ✅ | `lower_link_rerun` in translate.rs; `Engine.link_rerun` |
| `(link-goto:)` | — | ✅ | `lower_link_goto_as_value` |
| `(link-reveal-goto:)` | — | ✅ | `lower_link_reveal_goto` in translate.rs; `Engine.link_reveal_goto` |
| `(link-undo:)` | — | ✅ | `lower_link_undo` in translate.rs; `Engine.link_undo` |
| `(link-fullscreen:)` | — | ✅ | `lower_simple_command` → `Engine.link_fullscreen` |
| `(link-show:)` | — | ❌ | not in `macros.rs` |
| `(link-storylet:)` | — | ❌ | not in `macros.rs` |
| `(click:)` | — | ✅ | `lower_click_macro` → `click_macro("click")` |
| `(click-replace:)` | — | ⚠️ | `click_macro` receives `clickreplace` but compares against `click-replace` (dash mismatch), so it behaves like plain `(click:)` |
| `(click-rerun:)` | — | ⚠️ | Same dash mismatch: behaves like plain `(click:)`, and the listener is registered `once`, so it does not rerun |
| `(click-append:)` | — | ⚠️ | dash mismatch; behaves like plain `(click:)` |
| `(click-goto:)` | — | ❌ | not in `macros.rs` |
| `(click-undo:)` | — | ❌ | not in `macros.rs` |
| `(click-prepend:)` | — | ⚠️ | dash mismatch; behaves like plain `(click:)` (appends instead of prepending) |
| `(action:)` | — | ⚠️ | changer; marks element with `data-action` attribute; no interaction wired |

### Live / Timed

| Macro | Aliases | Status | Notes |
|-------|---------|--------|-------|
| `(live:)` | — | ✅ | `emit_live` / `lower_live_as_value` |
| `(stop:)` | — | ✅ | emits `requestStop` |
| `(event:)` | — | ❌ | in `macros.rs` as Command, no `emit_macro` arm → `unknown_macro` |
| `(after:)` | — | ✅ | `lower_after_macro` → `Engine.after_macro` (setTimeout) |
| `(after-error:)` | — | ❌ | not in `macros.rs` |
| `(more:)` | — | ❌ | not in `macros.rs` |

### Maths

Top level: `value_macro` → `math()`. In expressions: `lower_call` → `Engine.math`, which the TS backend rewrites to `Math.*` (`rewrites/twine/engine.rs`).

| Macro | Status | Notes |
|-------|--------|-------|
| `(abs:)`, `(cos:)`, `(exp:)`, `(log:)`, `(log10:)`, `(log2:)`, `(max:)`, `(min:)`, `(pow:)`, `(sign:)`, `(sin:)`, `(sqrt:)`, `(tan:)` | ✅ | `math()` in both positions |

### Navigation

| Macro | Aliases | Status | Notes |
|-------|---------|--------|-------|
| `(go-to:)` | `(goto:)` | ✅ | `lower_goto` |
| `(redirect:)` | — | ❌ | In `macros.rs` as Command, no `emit_macro` arm, so it goes to `Engine.unknown_macro`, which warns and does nothing. It does not reach `Navigation.goto`. |
| `(undo:)` | — | ✅ | explicit arm in `emit_macro` → `Navigation.undo()` |
| `(restart:)` | `(reload:)` | ✅ | explicit arm in `emit_macro` → `Navigation.restart()` |

### Number

| Macro | Aliases | Status | Notes |
|-------|---------|--------|-------|
| `(ceil:)` | — | ✅ | `math("ceil")` |
| `(floor:)` | — | ✅ | `math("floor")` |
| `(num:)` | `(number:)` | ✅ | explicit arms |
| `(random:)` | — | ✅ | explicit arms |
| `(round:)` | — | ✅ | `math("round")` |
| `(trunc:)` | — | ✅ | in `macros.rs`; `math("trunc")` in both positions |
| `(clamp:)`, `(lerp:)` | — | ✅ | `math()` |

### Patterns

All `(p:)` / `(p-*:)` macros:

| Status | Notes |
|--------|-------|
| ❌ | Not in `macros.rs`. The default kind is Command, so they go to `unknown_macro` |

Macros: `(p:)`, `(p-either:)`, `(p-opt:)`, `(p-many:)`, `(p-not:)`, `(p-before:)`, `(p-not-before:)`, `(p-start:)`, `(p-end:)`, `(p-ins:)` and their aliases.

### Popup

| Macro | Aliases | Status | Notes |
|-------|---------|--------|-------|
| `(dialog:)` | `(alert:)` | ⚠️ | `(dialog:)` → `lower_dialog_macro` → `Engine.dialog_macro`. `(alert:)` has its own arm and lowers to `Engine.alert` (`window.alert`), not `lower_dialog_macro`. |
| `(confirm:)` | — | ⚠️ | statement position: `lower_simple_command`; in expressions (where its Boolean result is used): no `lower_call` arm, returns `undefined` |
| `(prompt:)` | — | ⚠️ | statement position: `lower_simple_command`; in expressions (e.g. `(set: $n to (prompt: …))`): no `lower_call` arm, returns `undefined` |

### Revision

| Macro | Aliases | Status | Notes |
|-------|---------|--------|-------|
| `(replace:)` | — | ✅ | `lower_dom_macro` |
| `(append:)` | — | ✅ | `lower_dom_macro` |
| `(prepend:)` | — | ✅ | `lower_dom_macro` |
| `(replace-with:)` | — | ❌ | not in `macros.rs` |
| `(append-with:)` | — | ❌ | not in `macros.rs` or `emit_macro` → `unknown_macro` |
| `(prepend-with:)` | — | ❌ | not in `macros.rs` or `emit_macro` → `unknown_macro` |
| `(rerun:)` | — | ✅ | `lower_dom_macro` |

### Saving

| Macro | Aliases | Status | Notes |
|-------|---------|--------|-------|
| `(load-game:)` | `(loadgame:)` | ⚠️ | statement position: `lower_load_game`; in expressions: no `lower_call` arm |
| `(save-game:)` | `(savegame:)` | ⚠️ | statement position: `lower_save_game`; in expressions (e.g. `(if: (save-game: "A"))`, using its Boolean result): no `lower_call` arm, returns `undefined` |
| `(saved-games:)` | — | ⚠️ | see [Game State](#game-state) |

### Showing and Hiding

| Macro | Aliases | Status | Notes |
|-------|---------|--------|-------|
| `(hidden:)` | — | ✅ | changer arm |
| `(hide:)` | — | ✅ | `lower_dom_macro` |
| `(show:)` | — | ✅ | emit_macro |

### Sidebar

| Macro | Status | Notes |
|-------|--------|-------|
| `(icon-undo:)` | ⚠️ | in `macros.rs`; deliberate no-op arm in `emit_macro` (arguments ignored) |
| `(icon-redo:)` | ⚠️ | in `macros.rs`; deliberate no-op arm in `emit_macro` (arguments ignored) |
| `(icon-fullscreen:)` | ❌ | not in `macros.rs` |
| `(icon-restart:)` | ⚠️ | in `macros.rs`; deliberate no-op arm in `emit_macro` (arguments ignored) |
| `(icon-counter:)` | ❌ | not in `macros.rs` |

### Storylet

| Macro | Status | Notes |
|-------|--------|-------|
| `(storylet:)` | ⚠️ | Command with an explicit arm: `lower_storylet_macro` builds a condition function. Fidelity not verified. |
| `(open-storylets:)` | ⚠️ | explicit arms in `lower_macro_as_value` and `lower_call` → `Engine.open_storylets`; fidelity not verified |
| `(exclusivity:)` | ⚠️ | Command with an explicit no-op arm; exclusivity is not applied to storylet selection |
| `(urgency:)` | ❌ | not in `macros.rs` |

### String

String macros in expressions go through `lower_call` → `Engine.str_op`, which the TS backend rewrites to `StringOps.<method>` from the normalized name (`rewrites/twine/engine.rs` `str_op_to_method`). At top level, `value_macro`'s cases for dashed names are unreachable (dash mismatch).

| Macro | Aliases | Status | Notes |
|-------|---------|--------|-------|
| `(str:)` | `(string:)`, `(text:)` | ⚠️ | `str`/`string`: explicit arms. `text` is in `macros.rs`, but neither `value_macro` nor `lower_call` handles it, so it returns `undefined` |
| `(digit-format:)` | — | ⚠️ | in expressions → `StringOps.digitFormat`; top level: `digitformat` hits no case |
| `(joined:)` | — | ✅ | `collection_op` → `Collections.joined` |
| `(lowercase:)` | — | ✅ | `collection_op` → `Collections.lowercase` |
| `(lowerfirst:)` | — | ✅ | `str_op("lowerfirst")` |
| `(plural:)` | — | ✅ | `str_op("plural")` in both positions |
| `(source:)` | — | ❌ | top level: `value_macro` returns the current passage's source; Harlowe's `(source: value)` returns the source code of its argument (manual); in expressions: no `lower_call` arm |
| `(split:)` | `(splitted:)` | ✅ | `Collections.splitStr` |
| `(str-find:)` | `(string-find:)` | ⚠️ | in expressions → `StringOps.strFind`; top level hits no case |
| `(str-nth:)` | `(string-nth:)` | ⚠️ | in expressions → `StringOps.strNth`; top level hits no case |
| `(str-repeated:)` | `(string-repeated:)` | ⚠️ | in expressions → `StringOps.strRepeated`; top level hits no case |
| `(str-replaced:)` | `(string-replaced:)`, `(replaced:)` | ⚠️ | in expressions → `StringOps.strReplaced`; top level: `replaced` ✅, the others hit no case |
| `(str-reversed:)` | `(string-reversed:)` | ⚠️ | in expressions → `StringOps.strReversed`; top level hits no case |
| `(substring:)` | — | ✅ | `collection_op` → `Collections.substring` |
| `(trimmed:)` | — | ✅ | `str_op("trimmed")` in both positions |
| `(uppercase:)` | — | ✅ | `collection_op` → `Collections.uppercase` |
| `(upperfirst:)` | — | ✅ | `str_op("upperfirst")` |
| `(words:)` | — | ✅ | `str_op("words")` in both positions |

### Styling (Changers)

"With hook" means `(changer: …)[hook]` with the hook attached directly. In that form, the changers explicitly listed in `lower_changer_as_value` lower to an `H.<builder>` call that supplies the runtime's dashed name. Every other form goes through `Engine.create_changer(normalized name)` and then `applyChanger`, where dashed names never match. That includes changers composed with `+`, stored in variables, or passed as arguments (e.g. to `(hover-style:)`), and changers not in the explicit list.

| Macro | Aliases | Status | Notes |
|-------|---------|--------|-------|
| `(align:)` | — | ✅ | explicit → `H.align` |
| `(bg:)` | `(background:)` | ⚠️ | `background` → `H.background` with hook, and `create_changer("background")` matches otherwise. The `bg` alias → `create_changer("bg")`, which has no `applyChanger` case |
| `(box:)` | — | ❌ | in `macros.rs` as Changer; `applyChanger` has no `box` case (no effect) |
| `(button:)` | — | ❌ | not in `macros.rs` |
| `(char-style:)` | — | ❌ | in `macros.rs` as Changer; `applyChanger` has no `char-style` case (no effect) |
| `(collapse:)` | — | ✅ | explicit → `H.collapse` |
| `(css:)` | — | ✅ | explicit → `H.css`; `create_changer("css")` also matches |
| `(float-box:)` | — | ❌ | in `macros.rs` as Changer; `applyChanger` has no `float-box` case (no effect) |
| `(font:)` | — | ✅ | explicit → `H.font`; `create_changer("font")` also matches |
| `(hook:)` | — | ❌ | in `macros.rs` as Value; `value_macro` has no `hook` case (Harlowe 3.3.8 documents `(hook:)` as a Changer) |
| `(hover-style:)` | — | ⚠️ | with hook → `H.hoverStyle`. Its argument is a changer value built by `create_changer`, so only dash-free inner changers (e.g. `(color:)`) take effect |
| `(line-style:)` | — | ❌ | in `macros.rs` as Changer; `applyChanger` has no case |
| `(link-style:)` | — | ❌ | not in `macros.rs` |
| `(nobr:)` | — | ✅ | explicit → `H.nobr` |
| `(opacity:)` | — | ✅ | explicit → `H.opacity`; `create_changer("opacity")` also matches |
| `(text-colour:)` | `(colour:)`, `(color:)`, `(text-color:)` | ✅ | With hook, all four → `H.color`. Without a hook, `colour`/`color` match, but `textcolour`/`textcolor` do not (dash mismatch). |
| `(text-indent:)` | — | ❌ | in `macros.rs` as Changer; `applyChanger` has no case |
| `(text-rotate-x:)` | — | ❌ | in `macros.rs` as Changer; `applyChanger` has no case |
| `(text-rotate-y:)` | — | ❌ | in `macros.rs` as Changer; `applyChanger` has no case |
| `(text-rotate-z:)` | `(text-rotate:)` | ⚠️ | with hook → `H.textRotateZ`; without a hook: dash mismatch, no effect |
| `(text-size:)` | `(size:)` | ⚠️ | `text-size` with hook → `H.textSize`. The `size` alias, and any use without a hook: dash mismatch / no case, no effect |
| `(text-style:)` | — | ⚠️ | with hook → `H.textStyle`. Without a hook (e.g. `(color: red)+(text-style: "bold")[…]`, or stored in a variable): `create_changer("textstyle")` does not match `text-style`, so no effect |
| `(verbatim:)` | `(v6m:)` | ⚠️ | see [Basics](#basics) |

### Transitions (Changers)

`applyChangers` (`context.ts`) recognizes `transition`, `transition-arrive`, `transition-depart`, `transition-time`, `transition-delay` and `transition-skip`. The `H.transition*` builders supply those names, but `create_changer` passes the normalized name.

| Macro | Aliases | Status | Notes |
|-------|---------|--------|-------|
| `(transition:)` | `(t8n:)` | ⚠️ | with hook, both → `H.transition`; without a hook, only `transition` matches |
| `(transition-delay:)` | `(t8n-delay:)` | ⚠️ | with hook → `H.transitionDelay`; without a hook, no effect |
| `(transition-time:)` | `(t8n-time:)` | ⚠️ | with hook → `H.transitionTime`; without a hook, no effect |
| `(transition-depart:)` | `(t8n-depart:)` | ⚠️ | `transition-depart` with hook → `H.transitionDepart`. `t8n-depart` is not in the explicit list, and `create_changer("t8ndepart")` matches nothing |
| `(transition-arrive:)` | `(t8n-arrive:)` | ⚠️ | `transition-arrive` with hook → `H.transition`. `t8n-arrive` → `create_changer("t8narrive")` matches nothing |
| `(transition-skip:)` | `(t8n-skip:)` | ⚠️ | With hook → `H.transitionSkip`. The macro's numeric argument is passed in the position where `H.transitionSkip(...children)` expects hook children (code reading; effect not run). Without a hook, no effect. |
| `(animate:)` | — | ✅ | explicit arm in `emit_macro` → `Engine.animate_macro` |

### Window

| Macro | Aliases | Status | Notes |
|-------|---------|--------|-------|
| `(goto-url:)` | `(open-url:)`, `(openurl:)` | ✅ | explicit arm in `emit_macro` → `Engine.goto_url` |
| `(page-url:)` | — | ❌ | not in `macros.rs` |
| `(scroll:)` | — | ✅ | explicit arm in `emit_macro` → `Engine.scroll_macro` |

## Systematic Gaps

### 1. Dispatch shortcut via `macro_kind()` — ✅ DONE

Both `emit_macro` and `lower_macro_as_value` have a `macro_kind()` fallback in their `_` arm that routes:
- `MacroKind::Changer` → `emit_changer` / `lower_changer_as_value`
- `MacroKind::Value` → `emit_value_macro_standalone` / `lower_value_macro_as_value`
- `MacroKind::Command` → `lower_unknown_macro`

### 2. Missing aliases in `macros.rs` — not done

Aliases still missing from `macros.rs` (they go to `unknown_macro`): `v6m`, `border`, `border-colour`/`border-color`, `out`, `out-data`, `link-append`, `sequence-link`. Some aliases are present but hit no runtime case: `bg`, `size`, `t8n-arrive`, `t8n-depart`, `text`.

### 3. Normalized names vs dashed runtime cases — code bug

See [Dispatch Architecture](#dispatch-architecture). Tracked in TODO.md; not fixed here.

### 4. Macros in expression position — code bug

`lower_call` has no arm for many value macros, which then evaluate to `undefined` via `Engine.call`. See [Dispatch Architecture](#dispatch-architecture). Tracked in TODO.md.

### 5. Unimplemented interactive/link macros

Still missing:
- `(link-show:)`, `(link-storylet:)` — no translate.rs wiring or runtime
- `(click-goto:)`, `(click-undo:)` — not in macros.rs
- `(input:)`, `(force-input:)` — in macros.rs, no arm (`unknown_macro`); `(input-box:)` wired but broken by the dash mismatch; `(force-input-box:)` not in macros.rs; `(force-checkbox:)`, `(force-dropdown:)`, `(radiobutton:)` in macros.rs, no arm

## Extraction & Parsing Status

- ✅ Engine detection from HTML (Harlowe format prefix)
- ✅ Lexer + parser: hooks, macros, expressions, verbatim backtick spans, links
- ✅ `is ... or ...` / `is not ... or ...` shorthand expansion
- ✅ `it` keyword in `(set:)` context resolved to target variable's current value
- ✅ Named hooks `|name>[...]` and `<name|[...]` top-level (inline-only; enchant targeting partially done)
- ✅ `(else-if:)` / `(else:)` collected across newlines and backslash continuations

## Output Quality

- ✅ Text coalescing pass — adjacent string-literal `text()` calls merged
- ✅ O(n) batch AST passes for `fold_single_use_consts` and `narrow_var_scope`
- ✅ Full `tw-*` custom element structure

**Correctness status (arceus-garden):** 0 unknown_macro warnings
**Correctness status (artifact):** 25 unknown macros (see Systematic Gaps above)

These counts only cover `Engine.unknown_macro`. They do not count the other silent failures: `Engine.call` (expression-position misses), `value_macro`'s "unknown value macro" warnings, and changers that match no `applyChanger` case. A count of 0 does not mean every macro works.

## References

- [Harlowe Manual](https://twine2.neocities.org/)
- [Harlowe Source](https://foss.heptapod.net/games/harlowe)
- [ADR 001: Harlowe Content Emission via `h` Parameter](../adr/001-harlowe-h-parameter.md)
