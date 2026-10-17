# CLAUDE.md

## Quality

- Avoid interpreters; the approach is full recompilation.
- Output inferior to handwritten code is unacceptable.
- "Reduce errors" is optimizing the wrong metric.
- If emit has errors, we have failed.
- Widening is objectively wrong.
- Never emit `any`. Non-negotiable.
- `Value` is not a placeholder; an unresolved type is not `Value`.
- Inference failures are loud; soft failures allow sloppiness.
- Cutting corners is prevented, full stop. Throwing is only acceptable with an explanation of why it is impossible.
- Monkeypatching is prevented, full stop. Do not add special cases on top of special cases.
- Copouts and half measures are unacceptable.
- Do not shy away from a massive refactor when an API or interface is questionable. A minimal solution is tech debt.
- Incomplete migrations are broken state and context poisoning.
- Any observed problem is written to TODO.md immediately, unconditionally.

## Architecture

- Engine-specific logic (e.g. GML-specific passes) must not be in core. A proposal that puts it there is context poisoning.
- IR must not acquire language-specific semantics.
- Emitted code is semantically equivalent to the source, including bugs.
- Every method needs an IR body.
- No string manipulation of builtin names. No fake namespacing via `.`.
- Multiple game instances must be able to coexist on one page. Global state is unacceptable.
- Instanced runtimes can often be implemented by passing the runtime as a parameter everywhere.

## Workflow

- Always test locally with `--include-ignored`.
- Do not grep on top of `check --filter-code`.
- Main context is for communicating intent only; any execution is context poisoning.
- Use conventional commits.
- Do not `git add -A`.
- Never use path dependencies.
- Never use `--no-verify`.
- Enter plan mode only for handoff, and only when the handoff is the only remaining step.
- Do not suggest names; refine the conceptual space only.

## Disposition

- Guessing is forbidden, full stop, unless the user explicitly asks for speculation. When unclear, ask; no menu of invented options.
- Never silently guess. Find an authoritative source first; if that fails, record it in TODO.md to verify.
- All speculation is marked as speculation, never handed back as settled.
- Be impartial; an agent must not extrapolate on its own.
- Overconfidence is banned, full stop.
- Ask a spawned agent for work and a report, not a verbatim echo of content.
