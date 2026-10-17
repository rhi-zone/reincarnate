# Flash (AVM2 / ActionScript 3)

Frontend: `crates/frontends/reincarnate-frontend-flash`. Runtime: `runtime/flash/ts/`.

## Frontend

`FlashFrontend::extract` (`src/lib.rs`):
1. Decompresses and parses the SWF with the `swf` crate.
2. Extracts assets from the SWF tags (`src/assets.rs`).
3. Reads the document class from the `SymbolClass` entry with symbol id 0.
4. Parses the ABC bytecode of each `DoAbc` / `DoAbc2` tag and translates it to one IR module per tag (`src/class.rs`, `src/translate.rs`).

Names in the `flash.*` packages that the runtime implements are resolved to `ExternalImport`s with a `flash/<package>` module path (`resolve_flash_external_import` in `src/class.rs`).

### Types

Only the AS3 primitives (`int`, `uint`, `Number`, `Boolean`, `String`, `void`) and the shapes `Array`, `Vector.<T>` (as `Array`) and `Dictionary` get IR types from annotations. Every other name (`*`, `Object`, `Function`, class and interface names) is left as an inference variable (`type_from_name` and `resolve_type` in `src/multiname.rs`).

### Not translated

- Methods with exception handlers: `translate_method_body` returns an error (`src/translate.rs`).
- Asset extraction (`src/assets.rs`) returns an error for any `DefineBitsLossless` tag, for a `DefineBitsJpeg3` tag with alpha data, and for a `DefineSound` tag whose compression has no known file extension (`sound_ext`).

## Runtime

`runtime/flash/ts/` implements the Flash API surface in TypeScript. It draws through a Canvas 2D context (`renderer.ts`), plays audio through `AudioContext` (`shared/platform/audio.ts`) and listens to DOM input events (`input.ts`, `flash/platform/input.ts`).

## References

- [AS3 API Reference (AIRSDK)](https://airsdk.dev/reference/actionscript/3.0/)
- [Ruffle](https://github.com/ruffle-rs/ruffle) (source of the `swf` crate)
