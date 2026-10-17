//! Corpus tests for the CODE, VARI and FUNC chunks.
//!
//! Version detection of the bytecode 17 corpora depends on the probes of every chunk
//! (they all have PSEM, some UILR; see `tests/common`). While other chunks' probes are
//! scaffolds, `dw.version()` only reflects what the chunk set and CODE/FUNC's own probes
//! imply; a failure in a bytecode 17 corpus is reported with the version in use so that
//! one caused by a missing probe elsewhere can be told from one in these chunks.

mod common;

use datawin::bytecode::{decode, encode};
use datawin::chunks::code::{Code, CodeBody};
use datawin::chunks::func::Func;
use datawin::chunks::vari::Vari;
use datawin::DataWin;

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn code_round_trip_on_corpora() {
    common::assert_chunk_roundtrip::<Code>();
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn vari_round_trip_on_corpora() {
    common::assert_chunk_roundtrip::<Vari>();
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn func_round_trip_on_corpora() {
    common::assert_chunk_roundtrip::<Func>();
}

/// The version the corpus parses under, for failure messages.
fn describe(dw: &DataWin) -> String {
    match dw.version() {
        Ok(v) => format!(
            "bytecode {} runtime {}.{}.{}.{} {:?}",
            v.bytecode,
            v.runtime.major,
            v.runtime.minor,
            v.runtime.release,
            v.runtime.build,
            v.branch
        ),
        Err(e) => format!("version detection failed: {e}"),
    }
}

/// Run `f` on the named corpus, if its data file is present.
fn on_corpus(name: &str, mut f: impl FnMut(&DataWin) -> Result<String, String>) {
    let Some(c) = common::corpora().into_iter().find(|c| c.name == name) else {
        panic!("no manifest for corpus {name}");
    };
    let Ok(bytes) = std::fs::read(&c.path) else {
        eprintln!("SKIPPED: corpus {name} (missing {})", c.path.display());
        return;
    };
    let dw = DataWin::parse(bytes).unwrap_or_else(|e| panic!("{name}: DataWin::parse: {e}"));
    match f(&dw) {
        Ok(msg) => eprintln!("ok {name}: {msg}"),
        Err(e) => panic!("{name}: {e} ({})", describe(&dw)),
    }
}

/// Informational: the version each corpus is detected as. Bytecode 17 corpora need every
/// chunk's probes for their full version; until all chunks implement theirs this only
/// shows what CODE's and FUNC's probes and the chunk set imply.
#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn detected_versions() {
    common::each_corpus("detected versions", |_, dw| {
        dw.version()
            .map(|_| describe(dw))
            .map_err(|e| e.to_string())
    });
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn bounty_code_vari_func_values() {
    on_corpus("bounty", |dw| {
        let code = dw.code().map_err(|e| e.to_string())?;
        assert_eq!(code.entries().len(), 197);
        let first = &code.entries()[0];
        assert_eq!(dw.string(first.name).unwrap(), "gml_Script_button_click");
        assert_eq!(code.entry_length(0), Some(324));
        assert_eq!(first.header.unwrap().locals_count, 1);

        let func = dw.func().map_err(|e| e.to_string())?;
        assert_eq!(func.functions().len(), 101);
        assert_eq!(func.code_locals().len(), 197);
        let f0 = &func.functions()[0];
        assert_eq!(dw.string(f0.name).unwrap(), "mouse_check_button_pressed");
        assert_eq!(f0.references.unwrap().occurrences, 2);
        let cl0 = &func.code_locals()[0];
        assert_eq!(dw.string(cl0.name).unwrap(), "gml_Script_button_click");
        assert_eq!(cl0.locals.len(), 1);
        assert_eq!(dw.string(cl0.locals[0].name).unwrap(), "arguments");

        let vari = dw.vari().map_err(|e| e.to_string())?;
        assert_eq!(vari.variables().len(), 610);
        let counts = vari.body.as_ref().unwrap().counts.unwrap();
        assert_eq!(counts.instance_var_count_max, 206);
        assert_eq!(counts.max_local_var_count, 12);
        let v0 = &vari.variables()[0];
        assert_eq!(dw.string(v0.name).unwrap(), "prototype");
        let scope = v0.scope.unwrap();
        assert_eq!(scope.instance_type, -1);
        assert_eq!(scope.var_id, 0);
        Ok("values match".into())
    });
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn undertale_code_vari_func_sizes() {
    on_corpus("undertale", |dw| {
        let code = dw.code().map_err(|e| e.to_string())?;
        assert!(code.entries().len() > 100);
        let func = dw.func().map_err(|e| e.to_string())?;
        assert!(func.functions().len() > 100);
        assert!(func.code_locals().len() > 100);
        let vari = dw.vari().map_err(|e| e.to_string())?;
        assert!(vari.variables().len() > 100);
        Ok(format!(
            "{} entries, {} functions, {} code locals, {} variables",
            code.entries().len(),
            func.functions().len(),
            func.code_locals().len(),
            vari.variables().len()
        ))
    });
}

/// Decode every root entry's bytes, re-encode, and require the original bytes
/// (children are windows into their root's blob, so roots cover them).
fn decode_encode_round_trip(dw: &DataWin) -> Result<String, String> {
    let code = dw.code().map_err(|e| e.to_string())?;
    let mut roots = 0;
    let mut instructions = 0;
    for (i, e) in code.entries().iter().enumerate() {
        let CodeBody::Root(bytes) = &e.body else {
            continue;
        };
        let name = dw.string(e.name).map_err(|e| e.to_string())?;
        let decoded = decode::decode(bytes).map_err(|err| format!("entry {i} ({name}): {err}"))?;
        let encoded =
            encode::encode(&decoded).map_err(|err| format!("entry {i} ({name}): {err}"))?;
        if &encoded != bytes {
            let at = bytes
                .iter()
                .zip(&encoded)
                .position(|(a, b)| a != b)
                .unwrap_or(bytes.len().min(encoded.len()));
            return Err(format!(
                "entry {i} ({name}): encode(decode(bytes)) differs at byte {at:#x} \
                 (lengths {} and {})",
                bytes.len(),
                encoded.len()
            ));
        }
        roots += 1;
        instructions += decoded.len();
    }
    Ok(format!("{roots} root entries, {instructions} instructions"))
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn bytecode_decode_encode_round_trip_bounty() {
    on_corpus("bounty", decode_encode_round_trip);
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn bytecode_decode_encode_round_trip_undertale() {
    on_corpus("undertale", decode_encode_round_trip);
}
