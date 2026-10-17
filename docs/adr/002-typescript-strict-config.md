# ADR 002: TypeScript Strict Configuration for Generated Projects

The generated `tsconfig.json` is the `TSCONFIG` string in
`crates/backends/reincarnate-backend-typescript/src/scaffold.rs`. It is written
out inline; it does not extend `@tsconfig/strictest` or any other package.

## Decision

`strict: true` is not overridden. In particular there is no `noImplicitAny:
false` (the owner asked for it to be fixed: "fix the remaining noImplicitAny:
false too", 2026-02-20).

## Current options

`strict`, `strictNullChecks: true`, `verbatimModuleSyntax`, `noImplicitReturns`,
`noImplicitOverride`, `allowUnusedLabels: false`, `allowUnreachableCode: false`.

`exactOptionalPropertyTypes` is `false`. `noUncheckedIndexedAccess` and
`noFallthroughCasesInSwitch` are not set.

## Undecided

No owner-stated rationale is recorded for leaving `exactOptionalPropertyTypes`
off or for not setting `noUncheckedIndexedAccess` and
`noFallthroughCasesInSwitch`. Per CLAUDE.md, reducing TypeScript error counts is
not a valid reason for a configuration choice.
