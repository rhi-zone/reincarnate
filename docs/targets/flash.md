# Flash (AVM2 / ActionScript 3)

Frontend: `crates/frontends/reincarnate-frontend-flash`. Runtime: `runtime/flash/ts/`.

## Frontend

`FlashFrontend::extract` (`src/lib.rs`):
1. Decompresses and parses the SWF with the `swf` crate.
2. Extracts assets from the SWF tags (`src/assets.rs`).
3. Reads the document class from the `SymbolClass` entry with symbol id 0.
4. Parses the ABC bytecode of each `DoAbc` / `DoAbc2` tag and translates it to one IR module per tag (`src/class.rs`, `src/translate.rs`).

### Types

Only the AS3 primitives (`int`, `uint`, `Number`, `Boolean`, `String`, `void`) get IR types from annotations. `Object` and the program's own classes are left as an inference variable (`resolve_type` in `src/multiname.rs`).

### Not translated

- Methods with exception handlers: `translate_method_body` returns an error (`src/translate.rs`).
- Asset extraction (`src/assets.rs`) returns an error for any `DefineBitsLossless` tag, for a `DefineBitsJpeg3` tag with alpha data, and for any `DefineSound` tag.

## References

- [AS3 API Reference (AIRSDK)](https://airsdk.dev/reference/actionscript/3.0/)
- [Ruffle](https://github.com/ruffle-rs/ruffle) (source of the `swf` crate)
