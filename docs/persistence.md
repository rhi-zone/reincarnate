# Persistence

Describes the persistence code that exists in `runtime/`. Only the Twine runtimes use `SaveManager`; the GameMaker and Flash runtimes do not.

## Twine: `runtime/twine/ts/platform/save.ts`

- `SaveBackend`: `load(key)`, `save(key, value)`, `remove(key)`, string values.
- `SaveableState`: `serialize()` and `deserialize(data)` (returns a passage title or `undefined`), supplied by the engine runtime.
- `SaveManager`: wraps a `SaveableState` and a `SaveBackend`.
  - `commit()` writes the serialized state under `<prefix>_autosave`; it does nothing when autosave is disabled (enabled unless `autosave === false`) and swallows write errors.
  - `tryResume()`, `clearAutosave()`, `saveSlot(name)`, `loadSlot(name)`, `deleteSlot(name)`, `hasSlot(name)`, `slotCount()`, `totalSlots()`.
  - A fixed 8 manual slots (names `"0"`..`"7"`).
  - Registers input commands: `quicksave`, `quickload`, `save-to-slot-N`, `load-from-slot-N`, `open-saves`, `export-save`.
- Backend wrappers: `tee(...backends)` (writes to all, reads from the first), `debounced(inner, ms)`, `rolling(inner, n, prefix)`. Outside `save.ts`, only `debounced` is used (Harlowe and SugarCube `runtime.ts`, when `debounce_ms` is set).
- `PersistenceOpts`: `autosave`, `resume`, `history`, `slot_count`, `debounce_ms`.

`commitSave()` is called from `runtime/twine/ts/harlowe/navigation.ts` and `runtime/twine/ts/sugarcube/navigation.ts`.

## Twine history: `runtime/twine/ts/platform/history.ts`

`HistoryStrategy` has `push`, `pop`, `peek`, `length`, `titles`, `countVisits`, `hasVisited`, `forgetUndos`, `forgetVisits`. Two implementations, neither taking parameters:

- `snapshotHistory()`: deep-clones all variables per moment.
- `diffHistory()`: the first moment is a full snapshot; later moments store the previous values of changed keys and the keys removed.

Harlowe selects `diffHistory()` when `persistence.history === "diff"`, otherwise `snapshotHistory()` (`runtime/twine/ts/harlowe/runtime.ts`).

## GameMaker and Flash: `runtime/{gamemaker,flash}/ts/shared/platform/persistence.ts`

The two files are byte-identical. They keep an in-memory cache of `Uint8Array` values, preloaded in `initPersistence()` from OPFS (or from localStorage when OPFS is unavailable). Stores write to the cache, localStorage (base64) and OPFS (async).
