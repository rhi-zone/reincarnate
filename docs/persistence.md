# Persistence & Save System

> **Status:** most of this document is a planned design, not a description of
> the current runtime. What exists today: the Twine runtimes use `SaveManager`
> (`runtime/twine/ts/platform/save.ts`) with the combinators `tee`, `debounced`
> and `rolling`, and the history strategies `snapshotHistory()` / `diffHistory()`
> (`runtime/twine/ts/platform/history.ts`). The GameMaker and Flash runtimes do
> not use `SaveManager` or any `commit` mechanism.
>
> **Open question (not settled):** lifted defaults that add autosave or slots
> change the game's observable behavior, which conflicts with Law 3 (behavioral
> equivalence). Whether the default should be the source engine's own save
> behavior (with these features as deployer opt-ins), or whether persistence is
> deliberately outside Law 3, is undecided — tracked in TODO.md. The "upgrade"
> framing below is part of that open question.

## Overview

Reincarnate provides a unified, composable persistence architecture that
deployers configure to their needs. Original engines have different persistence:
Harlowe has named save slots via `(save-game:)` / `(load-game:)` /
`(saved-games:)`; SugarCube has localStorage-backed slots plus an optional
autosave slot (`Config.saves.autosave`); GameMaker games may have custom
save/load code.

## Design Principles

**Save state and history are separate concerns.** A save is the current moment
(current passage/state + current variables). History (the undo stack) is a UI
feature with its own retention policy. They compose independently.

**The engine produces state; the platform persists it.** The engine calls
`commit()` after each transition (today: `SaveManager.commit()`, no arguments —
it serializes through the engine-supplied `SaveableState`). It does not know or care about storage
backends, retention policies, or slot counts. Persistence strategy is injected
by the deployer at initialization.

**Compose, don't enumerate.** The save system is not a menu of mutually
exclusive options. It's a set of independent, composable pieces that deployers
wire together. A deployer might want rolling autosave *and* manual slots *and*
writes to multiple backends simultaneously.

## Architecture

Three independent axes of composition:

### 1. State Transforms (what to save)

Transforms run on the state before it reaches any backend.

| Transform | Effect |
|-----------|--------|
| **identity** | Pass through unchanged (default) |
| **truncateHistory(n)** | Keep only the last *n* moments in the undo stack |
| **stripHistory** | Remove history entirely, save only current state |

### 2. Timing (when to save)

Controls when `commit()` calls propagate to backends.

| Strategy | Behavior |
|----------|----------|
| **immediate** | Every commit writes immediately |
| **debounced(ms)** | Coalesces rapid transitions (e.g. `<<goto>>` chains) |
| **manual** | Only writes on explicit user action (save button, keybind) |

### 3. Backends (where to save)

Storage implementations that the platform provides.

| Backend | Scope | Use case |
|---------|-------|----------|
| **localStorage** | Persistent, per-origin | Web default |
| **sessionStorage** | Session-scoped, per-tab | Temporary/undo only |
| **opfs** | Persistent, per-origin, larger quota | Durable web storage (Chrome 86+, Firefox 111+, Safari 15.2+) |
| **filesystem** | Persistent, user-visible | Desktop via FS Access API |
| **IndexedDB** | Persistent, large storage | WASM, large saves |
| **onedrive** | Persistent, cross-device | Microsoft account sync |
| **gdrive** | Persistent, cross-device | Google account sync |
| **dropbox** | Persistent, cross-device | Dropbox account sync |
| **s3** / **r2** / **b2** | Persistent, cross-device | Self-hosted / operator cloud |

> **Current state:** the `gamemaker` and `flash` platform implementations
> (byte-identical `runtime/{gamemaker,flash}/ts/shared/platform/persistence.ts`)
> bake OPFS into the localStorage backend as a fire-and-forget write. This is a temporary shortcut.
> OPFS should be its own backend, composed via `tee(localStorage, opfs)` —
> tracked in TODO.

### Composition

Deployers compose these pieces at initialization. The combinators that exist
today are `tee(...backends)`, `debounced(inner, ms)` and `rolling(inner, n, prefix)`
(`runtime/twine/ts/platform/save.ts`):

```
commit()
  -> debounced(200ms)
    -> tee(
        rolling(sessionBackend, 50, prefix),   // fast, session-scoped
        rolling(localBackend, 10, prefix),     // durable, cross-session
        fsBackend,                             // user-visible file (planned backend)
      )
```

Manual slots are handled by `SaveManager` itself (8 slots), not by a combinator.

The `tee()` combinator fans out writes to multiple backends. Each backend
operates independently -- writing to sessionStorage does not block the
filesystem write.

### Engine Integration

The engine's only responsibility is calling `commit()` after each state
transition. For Twine, this happens via `commitSave()` in navigation
(`harlowe/navigation.ts`, `sugarcube/navigation.ts`). GameMaker and Flash have
no commit integration today.

## History Strategies

History (the undo stack) has its own persistence and retention policies,
independent of save state.

### What is a moment?

A moment is a snapshot of game state at a point in time. The naive approach
stores a full deep clone of all variables at each passage transition. This
works for small games but scales poorly -- a game like Degrees of Lewdity
with thousands of variables would clone the entire state on every click.

### Diff-based history

Instead of storing full snapshots, store **diffs** -- only the variables that
changed in each transition:

```typescript
interface Moment {
  title: string;
  diff: Record<string, { old: any; new: any }>;
}
```

- **Push**: diff current vars against previous, store only changes
- **Pop (undo)**: apply reverse diff (restore `old` values)
- **Current state**: always kept in full as the live working copy

A passage that changes 3 variables out of 2000 stores 3 key-value pairs, not
2000. Undo applies 3 reversals, not a full state replacement.

### Snapshot-based history

The simple approach: deep clone all variables at each transition.

```typescript
interface Moment {
  title: string;
  variables: Record<string, any>;
}
```

Appropriate for small games where the variable count is low and cloning is
cheap. No diff computation overhead.

### Choosing a strategy

| Strategy | Memory | Undo cost | Complexity | Best for |
|----------|--------|-----------|------------|----------|
| **Diff** | O(changes per step) | Apply reverse diff | Medium | Large state (DoL, Dead Estate) |
| **Snapshot** | O(total state per step) | Replace state | Simple | Small state (short Twine, Harlowe games) |

Both implement the same `HistoryStrategy` interface. Neither takes a retention
setting today (`snapshotHistory()` / `diffHistory()` have no parameters; the
interface only has `forgetUndos`); the retention policies below are planned.

### Retention

How many moments to keep is a deployer decision:

- **Unbounded**: keep all moments (default for small games)
- **Windowed(n)**: keep last *n* moments, prune oldest (default for large games)

Pruning means the back button only goes *n* steps. This is a conscious deployer
tradeoff, not a hidden side effect.

### Persistence

History persistence is orthogonal to retention:

- **In-memory**: history dies when the app closes (simplest)
- **Session-scoped**: history survives refresh, dies on app close
- **Persistent**: history survives across launches

These use the same backend infrastructure as save state -- a
`persistedHistory(backend)` wrapper writes the moment stack to a backend on
each push.

## Default Configurations

*(Planned; see the open question at the top.)* We ship sensible defaults that deployers can use without configuration:

### Web (small game)

```
autosave: immediate -> singleSlot(localStorage)
history:  snapshot, unbounded, in-memory
manual:   8 slots, localStorage
```

### Web (large game)

```
autosave: debounced(200ms) -> singleSlot(localStorage)
history:  diff, windowed(100), in-memory
manual:   8 slots, localStorage
```

### Desktop

```
autosave: debounced(500ms) -> singleSlot(filesystem)
history:  diff, windowed(200), in-memory
manual:   8 slots, filesystem
```

## Migration from Original Engines

| Engine | Original behavior | Lifted behavior |
|--------|------------------|-----------------|
| **Harlowe** | Named save slots via `(save-game:)` / `(load-game:)`, no autosave | Continuous autosave + 8 manual slots |
| **SugarCube** | localStorage slots plus optional autosave slot (`Config.saves.autosave`) | Continuous autosave + manual slots + export |
| **GameMaker** | Custom `game_save`/`game_load`, author-defined | Planned: continuous autosave + manual slots (not implemented) |
| **Flash** | SharedObject (localStorage equivalent), author-defined | Planned: continuous autosave + manual slots (not implemented) |

The "lifted behavior" column is the planned default and is subject to the open
Law 3 question at the top of this document. The original framing was that the
lifted version is always an upgrade. Authors who relied on "closing the tab
= no save" can configure `manual`-only persistence if needed, but the default
is continuous autosave.
