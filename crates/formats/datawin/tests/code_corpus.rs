//! Corpus tests for the CODE, VARI and FUNC chunks.
//!
//! Version detection of the bytecode 17 corpora depends on the probes of every chunk
//! (they all have PSEM, some UILR; see `tests/common`). While other chunks' probes are
//! scaffolds, `dw.version()` only reflects what the chunk set and CODE/FUNC's own probes
//! imply; a failure in a bytecode 17 corpus is reported with the version in use so that
//! one caused by a missing probe elsewhere can be told from one in these chunks.

mod common;
#[path = "common/roundtrip.rs"]
mod roundtrip;

use datawin::bytecode::{decode, encode};
use datawin::chunks::code::{Code, CodeBody};
use datawin::chunks::func::Func;
use datawin::chunks::vari::Vari;
use datawin::DataWin;

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn code_round_trip_on_corpora() {
    roundtrip::assert_chunk_roundtrip::<Code>();
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn vari_round_trip_on_corpora() {
    roundtrip::assert_chunk_roundtrip::<Vari>();
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn func_round_trip_on_corpora() {
    roundtrip::assert_chunk_roundtrip::<Func>();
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
        assert_eq!(f0.references.len(), 2);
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

/// UMT's `ParseReferenceChain` (UndertaleCode.cs:366-398), checked against the raw file: the
/// parsed list of every chain is in code order, every element is an instruction of a root
/// entry's bytes whose address the file could store, and each element's operand word holds the
/// distance to the next one in its low 27 bits (:389). The last element's word is the
/// `NameStringID` (:393); it is the owner's name except where the entry says otherwise.
fn reference_chains(dw: &DataWin) -> Result<String, String> {
    let cx = dw.cx().map_err(|e| e.to_string())?;
    let code = dw.code().map_err(|e| e.to_string())?;
    let file = dw.data();
    let version = dw.version().map_err(|e| e.to_string())?;
    let mut chains = Vec::new();
    for v in dw.vari().map_err(|e| e.to_string())?.variables() {
        chains.push(("variable", v.name.0, v.name_string_id, &v.references));
    }
    for f in dw.func().map_err(|e| e.to_string())?.functions() {
        chains.push(("function", f.name.0, f.name_string_id, &f.references));
    }
    let entries = code.entries();
    let word_of = |addr: u32| -> Result<u32, String> {
        let at = addr as usize + 4;
        file.get(at..at + 4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            .ok_or_else(|| format!("operand at {at:#x} is outside the file"))
    };
    let (mut hops, mut in_parents, mut overridden, mut owners) = (0usize, 0usize, 0usize, 0usize);
    for (what, name, name_string_id, refs) in &chains {
        if refs.is_empty() {
            if name_string_id.is_some() {
                return Err(format!("{what} without references has a name_string_id"));
            }
            continue;
        }
        owners += 1;
        let head = refs[0];
        let Some(CodeBody::Root(_)) = entries.get(head.entry as usize).map(|e| &e.body) else {
            return Err(format!("{what} head {head:?} is not in a root entry"));
        };
        if matches!(
            entries.get(head.entry as usize + 1).map(|e| &e.body),
            Some(CodeBody::Child)
        ) {
            in_parents += 1;
        }
        let mut addrs = Vec::with_capacity(refs.len());
        for (i, r) in refs.iter().enumerate() {
            if i > 0 && *r <= refs[i - 1] {
                return Err(format!(
                    "{what} {head:?}: {r:?} is not after {:?}",
                    refs[i - 1]
                ));
            }
            if code.at(*r).is_none() {
                return Err(format!(
                    "{what} {head:?}: {r:?} is outside its entry's bytes"
                ));
            }
            let addr = cx.code_address(*r).map_err(|e| e.to_string())?;
            let back = cx
                .code_ref(addr)
                .map_err(|e| format!("{what} {head:?} hop {i}: {e}"))?;
            if back != *r {
                return Err(format!("{what} {head:?}: {r:?} resolves back to {back:?}"));
            }
            addrs.push(addr);
        }
        for (i, pair) in addrs.windows(2).enumerate() {
            let word = word_of(pair[0])?;
            if word & 0x07FF_FFFF != pair[1] - pair[0] {
                return Err(format!(
                    "{what} {head:?} hop {i}: operand {word:#010x} is not the distance {}",
                    pair[1] - pair[0]
                ));
            }
        }
        let last = word_of(*addrs.last().expect("non-empty"))? & 0x00FF_FFFF;
        if last != name_string_id.unwrap_or(*name) {
            return Err(format!(
                "{what} {head:?}: last operand holds {last}, entry says {:?} / name {name}",
                name_string_id
            ));
        }
        overridden += usize::from(name_string_id.is_some());
        hops += addrs.len();
    }
    Ok(format!(
        "{owners} chains, {hops} hops, {in_parents} heads in roots that have children, \
         {overridden} with a name_string_id other than the name, runtime {}.{}.{}.{}",
        version.runtime.major,
        version.runtime.minor,
        version.runtime.release,
        version.runtime.build
    ))
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn reference_chains_resolve_on_corpora() {
    common::each_corpus("reference chains", |_, dw| reference_chains(dw));
}

/// Count the push-family instructions of every root entry whose third byte has bits outside
/// its low nibble (`type2 != 0`). `decode` refuses the ones UndertaleModTool contradicts itself
/// on, so a corpus that holds one fails here with the refusal; a pass means it holds none.
fn push_high_nibble_count(dw: &DataWin) -> Result<String, String> {
    use datawin::bytecode::opcode::Opcode;
    let code = dw.code().map_err(|e| e.to_string())?;
    let (mut pushes, mut high) = (0usize, 0usize);
    for (i, e) in code.entries().iter().enumerate() {
        let CodeBody::Root(bytes) = &e.body else {
            continue;
        };
        let decoded = decode::decode(bytes).map_err(|err| format!("entry {i}: {err}"))?;
        for ins in &decoded {
            if matches!(
                ins.opcode,
                Opcode::Push | Opcode::PushLoc | Opcode::PushGlb | Opcode::PushBltn | Opcode::PushI
            ) {
                pushes += 1;
                if ins.type2.as_u8() != 0 {
                    high += 1;
                }
            }
        }
    }
    Ok(format!(
        "{pushes} pushes, {high} with bits outside the low nibble"
    ))
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn push_high_nibble_counts() {
    common::each_corpus("push high nibble", |_, dw| push_high_nibble_count(dw));
}
