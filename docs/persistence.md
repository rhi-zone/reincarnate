# Persistence

Describes the persistence code that exists in `runtime/`. The Twine runtimes have no save manager; the Flash runtime has no persistence code.

## Twine history: `runtime/twine/ts/platform/history.ts`

`HistoryStrategy` has `push`, `pop`, `peek`, `length`, `titles`, `countVisits`. Two implementations, neither taking parameters:

- `snapshotHistory()`: deep-clones all variables per moment.
- `diffHistory()`: the first moment is a full snapshot; later moments store the previous values of changed keys and the keys removed.

Harlowe's state (`runtime/twine/ts/harlowe/state.ts`) uses `snapshotHistory()`. Nothing in `runtime/twine/ts/` uses `diffHistory()`.

## GameMaker: `runtime/gamemaker/ts/shared/platform/persistence.ts`

A write-through in-memory cache of `Uint8Array` values (`PersistenceState`). `storePersistence` writes the cache and localStorage (base64) and throws if the localStorage write fails. `fetchPersistence` reads the cache and falls back to localStorage, promoting the entry to the cache, and returns `null` if not found. `removePersistence` removes from both and throws if the removal fails.
