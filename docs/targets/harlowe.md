# Twine — Harlowe

Frontend: `crates/frontends/reincarnate-frontend-twine/src/harlowe/`. Runtime: `runtime/twine/ts/harlowe/`, configured by `runtime/twine/ts/runtime.harlowe.json`.

## Extraction (`src/lib.rs`, `extract_harlowe`)

- Each passage becomes a function named `passage_<sanitized name>` that receives the Harlowe renderer as a parameter.
- Passages tagged `Twine.private` or `annotation` are skipped.
- A non-blank story script is refused (`refuse_user_scripts`, `src/lib.rs`), as in the SugarCube path.
- With the `hal_audio` option (default `true`), a non-blank `hal.tracks` or `hal.config` passage is refused and a blank one is skipped.
- The format CSS and the user stylesheets are emitted as stylesheet assets.
- The frontend output sets `runtime_variant` to `"harlowe"`.

## Parsing

- `lexer.rs` and `expr.rs`: a lexer and Pratt parser for expressions inside macro arguments. Operators handled include `to`, `or`, `and`, `is`, `is not`, `contains`, `is in`, the comparison and arithmetic operators, `not`, `'s` and `of`.
- `markup.rs`: a port of Harlowe's markup lexer. `Dialect` holds what differs between versions; a version between two whose source was read is read as both, and what they read differently is refused, as is everything of a version before 3.0.2 or after 3.3.9.
- `html.rs`: a port of Harlowe's `renderer`, which makes HTML of the tokens. `html5ever` parses that HTML like a browser, so stray tags, misnesting and entities end up where a browser puts them. Macros, variables, links and hooks are placeholders in it.
- `parser.rs`: attaches hooks to the macros before them as Harlowe's `section` does, reads links as `(link-goto:)` does, and gives the AST. What cannot be translated is a node `Unsupported` with the reason.
- `macros.rs`: `normalize_macro_name` lowercases a macro name and strips every non-alphanumeric character (`text-style` becomes `textstyle`). `macro_kind` classifies a normalized name as Changer, Command, ControlFlow or Value; names not listed default to Command. `is_if_clause` and `expects_hook` also live there.

## Translation (`translate.rs`)

Both entry points dispatch on the normalized macro name:

- `emit_macro`: a macro in passage content. A name starting with `$` or `_` is a call of a stored custom macro (`call_indirect`). Names without an explicit arm are routed by `macro_kind`: Changer to `emit_changer`, Value to `emit_value_macro_standalone`, anything else records an error ("is not a macro this translator implements").
- `lower_call`: a macro inside an expression. Value macros it handles are lowered to core primitives where every operand's type is known, and otherwise to functions of the runtime (`random`, `either`, `str`, `num`, `array`, `datamap`, `dataset`, `math_sqrt`, `create_changer`, among others); `(passage:)` becomes a datamap of the passage's source, tags and name, built by a generated `current_passage_datamap` function if the call is about the current passage; a name with no arm records an error ("function call `(name:)`").

Errors are recorded through `unhandled` / `unhandled_macro`; for example `(exclusivity:)`, `(iconundo:)`, `(iconredo:)`, `(iconrestart:)` and an `(else:)` / `(else-if:)` outside an if-chain record one. `(macro:)`, `(output:)` and `(output-data:)` record an error (custom macros have no lowering).

What is shown is drawn with calls that open an element and close it (`h_open_element`, `h_open_link`, `h_close`, ...), so that whatever a macro shows is in the element around it. A passage with `{` `}` markup marks its macros and hooks for the runtime (`h_open_wrapper`), which collapses the whitespace when the passage is drawn (`collapse.ts`, a port of Harlowe's `collapse`).

Each passage becomes a function of the runtime (`_rt`) and the renderer (`h`). The runtime functions it calls and their signatures are listed in `runtime_fns.rs`; `runtime/twine/ts/runtime.harlowe.json` binds them to the runtime. A parameter or result whose type is not known is declared as an unresolved type variable, so the type checker refuses the call and names the function.

## Runtime

`runtime/twine/ts/harlowe/` contains `runtime.ts`, `state.ts`, `context.ts`, `collapse.ts`, `engine.ts`, `navigation.ts` and `audio.ts`; the platform modules are in `runtime/twine/ts/platform/`. The page scaffold uses a `<tw-story>` element.

## Tests

Unit tests are in `lexer.rs`, `expr.rs`, `parser.rs` and `translate.rs`.

## References

- [Harlowe Manual](https://twine2.neocities.org/)
- [Harlowe Source](https://foss.heptapod.net/games/harlowe)
- [ADR 001: Harlowe Content Emission via `h` Parameter](../adr/001-harlowe-h-parameter.md)
