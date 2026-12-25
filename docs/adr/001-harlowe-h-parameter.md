# ADR 001: Harlowe Content Emission via `h` Parameter

## Decision

Harlowe passage functions receive an `h` context parameter (a `HarloweContext`,
`runtime/twine/ts/harlowe/context.ts`) and emit content through side-effecting
method calls on it (`h.text`, `h.br`, `h.openElement`, `h.openLink`, `h.close`, ...). There
is no intermediate content tree.

The name `h` follows the hyperscript convention; the owner chose it over other
names ("why not hyperscript convention? notice anything about our function
names?", 2026-02-16).

## Properties of the current implementation

- `h` is a declared parameter of the passage function, after the runtime. The
  frontend calls declared functions that take it as their first argument
  (`h_text`, `h_open_link`, ...), and `runtime.harlowe.json` binds each to a method
  of `HarloweContext`.
- `HarloweContext` holds a container stack. `h.text(...)` and `h.br()` create
  DOM nodes and append them to the current container immediately.
- Nesting is by opening and closing: what is drawn after `h.openElement(tag)` is
  in that element until `h.close()`. (With content as an argument, what a macro
  between two parts of an element drew was not in the element.)
- Navigation constructs the `HarloweContext`, calls the passage function, and
  calls `h.end()` in a `finally` block.
