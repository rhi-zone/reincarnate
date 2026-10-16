# GameMaker (GML)

**Status: Active** — one frontend (`reincarnate-frontend-gamemaker`) handles GMS1 and GMS2/GMS2.3+. Test projects: Bounty (GMS1) and Dead Estate (GMS2.3+). Current per-code diagnostic counts for both are in `scripts/corpus-baselines.txt`.

## Format

GameMaker games ship as `data.win` files (Windows), with platform variants for other targets. The format contains:
- **GML bytecode** — a stack-based VM with typed operands
- **Asset tables** — sprites (SPRT), sounds (SOND), objects (OBJT), rooms (ROOM), fonts (FONT), scripts (SCPT), and more
- **String pool** — all strings referenced by bytecode
- **Texture pages** — atlas images for sprites/backgrounds/fonts

The format is partially documented through community reverse-engineering (UndertaleModTool, GameMaker Data Reader). GMS2.3+ introduced significant changes (anonymous functions as closures, structs, sequences, animation curves).

## Lifting Strategy

Full recompilation. The `reincarnate-frontend-gamemaker` crate (backed by the `datawin` crate for format parsing):
1. Parses `data.win` using the `datawin` crate
2. Decodes GML bytecode per object/event/script
3. Emits IR per function, with instance variable access modeled as field reads/writes
4. Identifies `GameMaker.*` system call boundaries

The replacement runtime in `runtime/gamemaker/ts/` implements GML object instances, room management, drawing, input, and audio (through `runtime/gamemaker/ts/shared/platform/audio.ts`).

## Implementation Status

### Frontend completeness — GMS1

- ✅ All standard opcodes (push, pop, call, branch, comparison, arithmetic)
- ✅ VARI scope dispatch (self, global, local, builtin, stacked instances)
- ✅ 2D array access (ref_type==0 with instance field as scope owner, not target)
- ✅ Object event handlers (Create, Destroy, Step, Draw, Alarm, Keyboard, Mouse, Collision, User)
- ✅ `argument` variable mapping to function parameters
- ✅ `PushEnv`/`PopEnv` → `with`-body lowering (`translate/with_body.rs`)
- ✅ Object inheritance via `event_inherited`
- ✅ Object properties (persistent, visible) emitted as class fields when non-default

### Frontend completeness — GMS2.3+

- ✅ `Dup(N)` byte-based semantics (duplicates N+1 type-sized chunks, not items)
- ✅ DupExtra swap mode (high byte of N, reorders stack without duplicating)
- ✅ Break signals decoded: pushref (-11), chknullish (-10), isstaticok (-6), setstatic/savearef/restorearef (-7/-8/-9) (`translate/ops.rs`; `crates/formats/datawin/gml_bytecode.ksy`)
- ⚠️ **Open question — `static` variables.** `isstaticok` is lowered to constant `false` and `setstatic` to a no-op (`translate/ops.rs`), so static initialisers run on every call; GameMaker runs them once per function. How the IR represents per-function persistent statics with an init-once guard is undecided. Tracked in TODO.md.
- ⚠️ **Open question — `pushref` asset tags.** `gml_bytecode.ksy` documents tag 0 as FUNC, while the translator treats tag 0 as OBJT (`translate/ops.rs`, `translate/with_body.rs`); tags 4/5 lack a primary source. Tracked in TODO.md.
- ✅ Shared blob child function length computation (gap-based from sorted offsets)
- ⚠️ Anonymous functions as closures — references are emitted (pushref → GlobalRef), but the callee FuncId is not carried through IR, so calls through them stay indirect (TODO.md, "Indirect-call evidence loss for GMS2.3 closures and method-vars")
- ⚠️ Struct literal construction — basic support, edge cases possible
- ⚠️ Sequences API — not yet extracted from data.win
- ⚠️ Animation curves API — not yet extracted

### Transform pass completeness

All core passes run. The GML frontend adds (`frontend_passes` in `crates/frontends/reincarnate-frontend-gamemaker/src/lib.rs`): `CallSiteArityWiden`, `GmlDefaultArgRecovery`, `IntToBoolPromotion` (core), `GmlLogicalOpNormalize`, `GmlBoolArithCoerce`, `GmlInstanceTypeFlow`, `GmlClassRefResolve`, `GmlConstructorParent`, `RedundantInheritedFieldPrune` (core).

### TypeScript backend (GML-specific)

These are TS backend rewrites and runtime mappings, not transform passes:
- ✅ `GameMaker.*` system calls rewritten to runtime calls / imports (`crates/backends/reincarnate-backend-typescript/src/rewrites/gamemaker.rs`, `emit/imports.rs`)
- ✅ `int`/`uint`/`real`/`string` resolve to `runtime/gamemaker/ts/gamemaker/math.ts` via `runtime.json`
- ✅ `GameMaker.Global.get` with a constant name rewritten to `global.<name>`; `GameMaker.Global.set` to `variable_global_set` (`rewrites/gamemaker.rs`)

### Output quality

Key remaining issues:
- **Numeric booleans** — GML compiles `if (self.active)` as `push; pushi 1; cmp.eq; bf`. Lifted output compared the value against 1/0 instead of testing a boolean; whether this still occurs now that the frontend runs `IntToBoolPromotion` and `GmlBoolArithCoerce` is unverified. (An earlier note proposed identifying fields only assigned 0/1/true/false across all functions.)
- **Enum detection** — Many GML games use string or numeric constants as enums. Could be lifted to named enum constants. Reference code uses `Advantages.none`, `MouseButtons.pressed`, etc.
- **Type inference gaps** — unresolved inference sites are reported as RC0006 diagnostics; values typed `Type::Value` emit as the target's dynamic type. Current per-code counts are in `scripts/corpus-baselines.txt`.

### Runtime coverage

Per-function tracking lives in **[API-COVERAGE-GML.md](../API-COVERAGE-GML.md)**, but that file predates much of the runtime and is out of date (e.g. it lists `variable_struct_*`, buffers and DS functions as not started). The table below reflects which functions have bodies in `runtime/gamemaker/ts/gamemaker/runtime.ts` (and the files it imports) as of 2026-10-17; per-function correctness against GameMaker has not been audited.

| Category | Coverage |
|----------|----------|
| Variable functions | ⚠️ Partial — `variable_global_*`, `variable_instance_get`/`set`/`exists`, `variable_struct_exists`/`get`/`remove`/`names_count`/`get_names`, `struct_get`/`struct_set` implemented; no `variable_struct_set`, `variable_instance_get_names` |
| Sprites | ⚠️ Partial — `sprite_get_*` implemented; `sprite_add`/`sprite_replace` throw "not yet implemented"; `sprite_delete` is a no-op |
| Audio | ⚠️ Implemented through the platform audio module (`shared/platform/audio.ts`); `audio_play_sound_at` ignores position/falloff |
| Paths | ❌ `path_add`/`path_get_length` exist; `path_start` is a no-op, `path_end`/`path_exists` throw "not yet implemented" |
| Timelines | ❌ Not started |
| Cameras & Views | ⚠️ Partial — `camera_*`/`view_*` getters/setters present; completeness not audited |
| Physics (Box2D) | ❌ Not started |
| Particles | ✅ Present — `part_*` (`runtime.ts`, `particles.ts`) |
| Surfaces | ✅ Present — `surface_*` on `OffscreenCanvas` |
| GPU / Shaders | ⚠️ `gpu_*` present; `shader_*` compiled via WebGL2 when available, no-op otherwise; `shader_current` returns -1 |
| Buffers | ✅ Present — `buffer_*` |
| Networking | ❌ Not started |
| Date/Time functions | ⚠️ Partial — `date_current_*`, `date_second_span`, `date_datetime_string` present |
| Data Structures (ds_list, ds_map, ds_grid, ds_stack, ds_queue, ds_priority) | ✅ Present |
| INI files | ✅ Present — through the platform persistence module (`storage.ts` → `shared/platform/persistence.ts`) |
| Async functions | ❌ Not started (mostly irrelevant for offline lifting) |
| Gamepad input | ✅ Present — through the platform input module; vibration/colour/threshold are no-ops |
| Time Sources (GMS2.3+) | ❌ Not started |
| Sequences / Animation Curves (GMS2.3+) | ❌ Not started |

### Platform abstraction gaps

- Networking — no platform module (only `isNetworkConnected` in `shared/platform/system.ts`)
- Dialog/Modal — no platform module; `get_string`/`get_integer` call `prompt()` directly in `runtime.ts`, `show_message` logs to the console

## Known Limitations

- **GMS2.3+ structs** — Anonymous structs and method binding are partially supported
- **Room transitions** — room_goto / room_restart modeled but room initialization order may differ from original
- **Instance deactivation** — `instance_deactivate_object`/`_region`/`_all` and the matching `instance_activate_*` are implemented; `instance_deactivate_layer`/`instance_activate_layer` are no-ops (layer data not available)
- **Paths** — `path_start` is a no-op; there is no path execution logic
- **Collision system** — `place_meeting`, `collision_rectangle`, `instance_place` etc. test bounding-box overlap; `collision_rectangle` ignores its precise-collision argument

## References

- [GML Reference (GameMaker Manual)](https://manual.gamemaker.io/lts/en/GameMaker_Language/GML_Reference/GML_Reference.htm)
- [UndertaleModTool](https://github.com/UndertaleMod/UndertaleModTool) — data.win editor and bytecode reference
- [API Coverage Tracker](../API-COVERAGE-GML.md)
