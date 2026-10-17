# Twine — Harlowe

Frontend: `crates/frontends/reincarnate-frontend-twine/src/harlowe/`. Runtime: `runtime/twine/ts/harlowe/`, configured by `runtime/twine/ts/runtime.harlowe.json`.

## Extraction (`src/lib.rs`, `extract_harlowe`)

- Each passage becomes a function named `passage_<sanitized name>` that receives the Harlowe renderer as a parameter; callbacks (link hooks, live intervals) become separate functions.
- Passages tagged `Twine.private` or `annotation` are skipped.
- Parse errors are printed as warnings and the passage is still translated.
- The story's `user_scripts` are not read by `extract_harlowe` (they are read only by the SugarCube path).
- Passage source strings for `(source:)` are embedded according to the `source_strings` option (`always`, `gamewide` (default), `conservative`, `never`).
- The `hal_audio` option (default `true`) enables reading the `hal.tracks` and `hal.config` passages (Harlowe Audio Library setup); they are turned into a `__user_script_hal_init` function of `Harlowe.Audio.configure` / `define_track` calls.
- Passages with the `storylet` macro get a condition function registered with `add_passage_storylet`.
- The format CSS and the user stylesheets are emitted as stylesheet assets.
- The frontend output sets `runtime_variant` to `"harlowe"`.

## Parsing

- `lexer.rs` and `expr.rs`: a lexer and Pratt parser for expressions inside macro arguments. Operators handled include `to`, `or`, `and`, `is`, `is not`, `contains`, `is in`, the comparison and arithmetic operators, `not`, `'s` and `of`.
- `parser.rs`: recursive descent over passage content for `(macro: args)`, `[hooks]`, `[[links]]`, `$var` / `_var` interpolation, HTML tags and text. Errors are accumulated instead of aborting.
- `macros.rs`: `normalize_macro_name` lowercases a macro name and strips every non-alphanumeric character (`text-style` becomes `textstyle`). `macro_kind` classifies a normalized name as Changer, Command, ControlFlow or Value; names not listed default to Command. `is_if_clause` and `expects_hook` also live there.

## Translation (`translate.rs`)

All three entry points dispatch on the normalized macro name:

- `emit_macro`: a macro in passage content. A name starting with `$` or `_` is a call of a stored custom macro (`call_indirect`). Names without an explicit arm are routed by `macro_kind`: Changer to `emit_changer`, Value to `emit_value_macro_standalone`, anything else records an error ("is not a macro this translator implements").
- `lower_macro_as_value`: a macro node used as a value.
- `lower_call`: a macro inside an expression. Value macros it handles are lowered to `Harlowe.Engine` system calls (`collection_op`, `open_storylets`, `saved_games`, `current_passage`, `meta`, `color_op`, `create_changer`, among others); a name with no arm records an error ("function call `(name:)`").

Errors are recorded through `unhandled` / `unhandled_macro`; for example `(exclusivity:)`, `(iconundo:)`, `(iconredo:)`, `(iconrestart:)` and an `(else:)` / `(else-if:)` outside an if-chain record one. `(macro:)` as a statement is a no-op; `(output:)` / `(output-data:)` inside a `(macro:)` body lower to a return.

System-call namespaces used by the translator: `Harlowe.State`, `Harlowe.H`, `Harlowe.Navigation`, `Harlowe.Engine`, `Harlowe.Audio`.

## Runtime

`runtime/twine/ts/harlowe/` contains `runtime.ts`, `state.ts`, `context.ts`, `engine.ts`, `navigation.ts` and `audio.ts`; the platform modules are in `runtime/twine/ts/platform/`. The page scaffold uses a `<tw-story>` element.

## Tests

Unit tests are in `lexer.rs`, `expr.rs`, `parser.rs` and `translate.rs`.

## References

- [Harlowe Manual](https://twine2.neocities.org/)
- [Harlowe Source](https://foss.heptapod.net/games/harlowe)
- [ADR 001: Harlowe Content Emission via `h` Parameter](../adr/001-harlowe-h-parameter.md)
