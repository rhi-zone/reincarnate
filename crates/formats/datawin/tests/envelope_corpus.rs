//! Corpus tests for the FORM envelope and the `DataWin` wrapper: the chunk index, the
//! raw chunk extraction and reassembly, and the lazy typed accessors.
//!
//! Corpora are discovered by `tests/common`; a corpus whose data file is missing is
//! reported as `SKIPPED`, and the tests fail if no corpus has data. Run with
//! `--include-ignored --nocapture`.
//!
//! The whole-file typed round trip (`Form::parse` and `Form::to_bytes`) is in
//! `tests/form_roundtrip.rs`; this file keeps the checks of the envelope itself.

mod common;

use datawin::chunks::glob::Glob;
use datawin::chunks::lang::Lang;
use datawin::version::BytecodeVersion;
use datawin::writer::{assemble_form, extract_chunks};

fn str_err(e: impl ToString) -> String {
    e.to_string()
}

fn ensure(ok: bool, what: impl FnOnce() -> String) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(what())
    }
}

/// The chunk index of the corpora whose layout is known: Bounty (22 chunks, GEN8 of
/// 252 bytes right after the FORM header), Undertale (24, with LANG and GLOB) and
/// Chronicon (31, a GameMaker 2 file with TGIN, FEAT, FEDS and EMBI and no CODE).
#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn chunk_index_of_known_corpora() {
    common::each_corpus("chunk index", |c, dw| {
        let index = dw.index();
        match c.name.as_str() {
            "bounty" => {
                ensure(index.len() == 22, || format!("{} chunks", index.len()))?;
                let magics: Vec<&str> = index.chunks().iter().map(|c| c.magic_str()).collect();
                ensure(
                    magics
                        == [
                            "GEN8", "OPTN", "EXTN", "SOND", "AGRP", "SPRT", "BGND", "PATH", "SCPT",
                            "SHDR", "FONT", "TMLN", "OBJT", "ROOM", "DAFL", "TPAG", "CODE", "VARI",
                            "FUNC", "STRG", "TXTR", "AUDO",
                        ],
                    || format!("chunks {magics:?}"),
                )?;
                let gen8 = index.find(b"GEN8").ok_or("no GEN8")?;
                ensure(gen8.offset == 8 && gen8.size == 252, || {
                    format!("GEN8 at {} of {} bytes", gen8.offset, gen8.size)
                })?;
                // The raw bytes: the debugger flag, then the bytecode version.
                let data = index.chunk_data(dw.data(), b"GEN8").map_err(str_err)?;
                ensure(data.len() == 252, || {
                    format!("GEN8 data {} bytes", data.len())
                })?;
                ensure(data[0] == 1, || "debugger flag".into())?;
                ensure(data[1] == 15, || "bytecode version byte".into())?;
            }
            "undertale" => {
                ensure(index.len() == 24, || format!("{} chunks", index.len()))?;
                ensure(index.find(b"LANG").is_some(), || "no LANG".into())?;
                ensure(index.find(b"GLOB").is_some(), || "no GLOB".into())?;
            }
            "chronicon" => {
                ensure(index.len() == 31, || format!("{} chunks", index.len()))?;
                for magic in [b"TGIN", b"FEAT", b"FEDS", b"EMBI"] {
                    ensure(index.find(magic).is_some(), || {
                        format!("no {}", String::from_utf8_lossy(magic))
                    })?;
                }
                ensure(index.find(b"CODE").is_none(), || "CODE present".into())?;
            }
            _ => return Ok(format!("{} chunks", index.len())),
        }
        Ok(format!("{} chunks as expected", index.len()))
    });
}

/// `extract_chunks` and `assemble_form` rebuild every corpus file from its raw chunks.
#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn raw_envelope_round_trip_on_corpora() {
    common::each_corpus("raw envelope round trip", |_, dw| {
        let chunks = extract_chunks(dw.index(), dw.data()).map_err(str_err)?;
        let reassembled = assemble_form(&chunks).map_err(str_err)?;
        ensure(reassembled.len() == dw.data().len(), || {
            format!(
                "size mismatch: {} vs {}",
                dw.data().len(),
                reassembled.len()
            )
        })?;
        ensure(reassembled == dw.data(), || "byte mismatch".into())?;
        Ok(format!(
            "{} bytes, {} chunks",
            reassembled.len(),
            chunks.len()
        ))
    });
}

/// The lazy accessors on the two corpora with known contents: each chunk is parsed on
/// first access, and the optional ones are absent where the file has no such chunk.
#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn datawin_lazy_accessors_of_known_corpora() {
    common::each_corpus("DataWin lazy accessors", |c, dw| {
        match c.name.as_str() {
            "bounty" => {
                let gen8 = dw.gen8().map_err(str_err)?;
                ensure(gen8.bytecode_version == BytecodeVersion::V15, || {
                    "GEN8 bytecode version".into()
                })?;
                ensure(
                    dw.bytecode_version().map_err(str_err)? == BytecodeVersion::V15,
                    || "bytecode version".into(),
                )?;
                let counts = [
                    ("strings", dw.strings().map_err(str_err)?.len(), 2281),
                    ("code", dw.code().map_err(str_err)?.entries().len(), 197),
                    (
                        "functions",
                        dw.func().map_err(str_err)?.functions().len(),
                        101,
                    ),
                    (
                        "variables",
                        dw.vari().map_err(str_err)?.variables().len(),
                        610,
                    ),
                    ("objects", dw.objt().map_err(str_err)?.objects.len(), 86),
                    ("scripts", dw.scpt().map_err(str_err)?.scripts.len(), 61),
                    ("sprites", dw.sprt().map_err(str_err)?.sprites.len(), 41),
                    (
                        "texture page items",
                        dw.tpag().map_err(str_err)?.items.len(),
                        118,
                    ),
                    ("textures", dw.txtr().map_err(str_err)?.textures.len(), 1),
                    ("fonts", dw.font().map_err(str_err)?.fonts.len(), 3),
                    ("rooms", dw.room().map_err(str_err)?.rooms.len(), 30),
                    (
                        "option constants",
                        dw.optn().map_err(str_err)?.constants.len(),
                        0,
                    ),
                ];
                for (what, got, want) in counts {
                    ensure(got == want, || format!("{got} {what}, expected {want}"))?;
                }

                // Optional chunks the file does not have.
                ensure(dw.glob().map_err(str_err)?.is_none(), || "GLOB".into())?;
                ensure(dw.lang().map_err(str_err)?.is_none(), || "LANG".into())?;

                // String resolution.
                let name = dw.string(gen8.name).map_err(str_err)?;
                ensure(!name.is_empty(), || "the game name is empty".into())?;
            }
            "undertale" => {
                ensure(
                    dw.bytecode_version().map_err(str_err)? == BytecodeVersion::V16,
                    || "bytecode version".into(),
                )?;
                ensure(dw.index().len() == 24, || "chunk count".into())?;
                ensure(dw.has_chunk(b"LANG") && dw.has_chunk(b"GLOB"), || {
                    "LANG and GLOB".into()
                })?;
                ensure(dw.glob().map_err(str_err)?.is_some(), || "GLOB".into())?;
                ensure(dw.lang().map_err(str_err)?.is_some(), || "LANG".into())?;
                ensure(dw.chunk::<Glob>().map_err(str_err)?.is_some(), || {
                    "GLOB through chunk".into()
                })?;
                ensure(dw.chunk::<Lang>().map_err(str_err)?.is_some(), || {
                    "LANG through chunk".into()
                })?;
            }
            _ => return Ok("no value assertions for this corpus".into()),
        }
        Ok("lazy accessors as expected".into())
    });
}
