# ADR 001: Harlowe Content Emission via `h` Parameter

## Decision

Harlowe passage functions receive an `h` context parameter (a `HarloweContext`,
`runtime/twine/ts/harlowe/context.ts`) and emit content through side-effecting
method calls on it (`h.text`, `h.em`, `h.strong`, `h.br`, `h.link`, ...). There
is no intermediate content tree.

The name `h` follows the hyperscript convention; the owner chose it over other
names ("why not hyperscript convention? notice anything about our function
names?", 2026-02-16).

## Properties of the current implementation

- `h` is a declared parameter of the passage function, after the runtime. The
  frontend calls declared functions that take it as their first argument
  (`h_text`, `h_link`, ...), and `runtime.harlowe.json` binds each to a method
  of `HarloweContext`.
- `HarloweContext` holds a container stack. `h.text(...)` and `h.br()` create
  DOM nodes and append them to the current container immediately.
- Nesting is by argument or callback: `el(tag, ...children)` accepts child DOM
  nodes, strings, and `() => void` callbacks.
- Navigation constructs the `HarloweContext`, calls the passage function, and
  calls `h.closeAll()` in a `finally` block.
