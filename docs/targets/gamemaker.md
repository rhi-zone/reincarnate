# GameMaker (GML)

Frontend: `crates/frontends/reincarnate-frontend-gamemaker`. Format parser: `crates/formats/datawin`. Runtime: `runtime/gamemaker/ts/`. Backend rewrites: `crates/backends/reincarnate-backend-typescript/src/rewrites/gamemaker.rs`.

## Format parser (`datawin`)

`DataWin::parse` reads a `data.win` FORM file, or a PE executable with an embedded FORM blob (the `MZ` prefix is stripped by scanning for the `FORM` signature). Typed chunk parsers exist for AUDO, BGND, CODE, EXTN, FONT, FUNC, GEN8, GLOB, LANG, OBJT, OPTN, ROOM, SCPT, SEQN, SHDR, SOND, SPRT, TPAG, TXTR and VARI (`src/chunks/`). The bytecode decoder and encoder are in `src/bytecode/`. Kaitai Struct descriptions are in `game_maker_data.ksy` and `gml_bytecode.ksy`; fixtures are in `tests/fixtures/`.

`BytecodeVersion::V17` (`src/version.rs`) is GameMaker Studio 2.x.

## Frontend

`GameMakerFrontend::extract` (`src/lib.rs`) parses the data file with `datawin` and reads CODE, FUNC, SCPT, VARI and OBJT. It emits a single IR module for the game, with:
- IR registered for scripts, object events and global initializers (`translate_scripts`, `translate_global_inits`);
- builtin functions registered before translation so calls have FuncIds (`src/builtins_generated.rs`, generated from `builtins.json` by `tools/gen-gml-builtins`);
- runtime function bodies expressed in IR (`src/runtime_bodies.rs`).

`PushEnv`/`PopEnv` are lowered to a `with` body (`src/translate/with_body.rs`).

### Break signals (`src/translate/ops.rs`)

- `chknullish` pushes the result of comparing the top of stack to null; the value stays on the stack.
- `isstaticok` is an error (the static initialization guard is not translated); `setstatic`, `savearef` and `restorearef` are no-ops.
- `pushref` pushes a global reference named from `build_asset_ref_names` (keyed by the operand `(type_tag << 24) | index`), falling back to the FUNC reference map. Tag 0 is treated as an object reference (typed as a class reference when one is known); other references are untyped (an inference variable). A `pushref` that resolves to neither is an error. `gml_bytecode.ksy` documents tag 0 as FUNC, which differs from the translator.

## Backend rewrites

`rewrites/gamemaker.rs` rewrites calls of the declared functions named `GameMaker.*` into runtime calls, among them `GameMaker.Instance.getInstances`, `GameMaker.Instance.withInstances`, `GameMaker.Instance.getOn`, `GameMaker.Global.set` (to `_rt.variable_global_set`) and `GameMaker.Global.get` with a constant name (to `global.<name>`).

## Runtime

`runtime/gamemaker/ts/gamemaker/` contains the GML runtime (`runtime.ts`, `object.ts`, `draw.ts`, `argument.ts`, `color.ts`, `constants.ts`, `math.ts`, `storage.ts`). `runtime/gamemaker/ts/shared/platform/` contains the platform modules (input, persistence, system, timing, window). Function signatures are in `runtime/gamemaker/ts/runtime.json`.

## References

- [GML Reference (GameMaker Manual)](https://manual.gamemaker.io/lts/en/GameMaker_Language/GML_Reference/GML_Reference.htm)
- [UndertaleModTool](https://github.com/UndertaleMod/UndertaleModTool)
