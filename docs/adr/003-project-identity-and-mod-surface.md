# ADR 003: Mod Surface

## Decision

The goal of Reincarnate is maintainable emitted code (CLAUDE.md: the emitted
code is the artifact). Modding is done by editing the emitted code. No IR
mutation API is needed for this.

The owner's statements (2026-03-09):

- "since our explicit goal *is* maintainable code then like... just edit the
  code right??? can always cherry-pick in the worst case"
- "proper 'semantic' modding seems like a cool concept? and a *tangent* we may
  look into one day? but explicitly not a priority whatsoever since lifting dead
  engines is way more important"

Semantic modding (IR overlays that survive re-lifts) is therefore not a priority
and must not influence core pipeline architecture decisions.
