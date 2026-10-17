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

- The frontend emits `Harlowe.H.*` system calls. The TypeScript backend's
  `output_node_system = ("Harlowe.H", "h")` rewrites them to method calls on the
  `h` variable.
- `HarloweContext` holds a container stack. `h.text(...)` and `h.br()` create
  DOM nodes and append them to the current container immediately.
- Nesting is by argument or callback: `el(tag, ...children)` accepts child DOM
  nodes, strings, and `() => void` callbacks.
- `h.get`, `h.set` and `h.goto` give passage code access to state and
  navigation.
- Navigation constructs the `HarloweContext`, calls the passage function, and
  calls `h.closeAll()` in a `finally` block.
