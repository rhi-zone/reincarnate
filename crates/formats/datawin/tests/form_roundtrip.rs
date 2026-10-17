//! Whole-file round trip: `Form::parse` then `Form::to_bytes` reproduces every
//! local corpus data.win byte for byte, with full version detection.

mod common;

use datawin::form::Form;

fn forms_bytes(path: &std::path::Path) -> Vec<u8> {
    let data = std::fs::read(path).unwrap();
    if data.starts_with(b"MZ") {
        let at = data.windows(4).position(|w| w == b"FORM").expect("FORM in PE");
        data[at..].to_vec()
    } else {
        data
    }
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn form_round_trip_on_corpora() {
    let mut with_data = 0;
    let mut failures = Vec::new();
    for c in common::corpora() {
        if !c.path.exists() {
            eprintln!("SKIPPED form round trip: corpus {} (missing {})", c.name, c.path.display());
            continue;
        }
        with_data += 1;
        let original = forms_bytes(&c.path);
        let form = match Form::parse(&original) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("FAILED {}: parse: {e}", c.name);
                failures.push(format!("{}: parse: {e}", c.name));
                continue;
            }
        };
        let rebuilt = match form.to_bytes() {
            Ok(b) => b,
            Err(e) => {
                eprintln!("FAILED {}: serialize: {e}", c.name);
                failures.push(format!("{}: serialize: {e}", c.name));
                continue;
            }
        };
        if rebuilt == original {
            eprintln!(
                "ok form round trip: corpus {}: byte-identical, {} bytes, {} chunks, {:?}, alignment {}",
                c.name,
                original.len(),
                form.chunks.len(),
                form.version.runtime,
                form.chunk_alignment
            );
        } else {
            let i = (0..original.len().min(rebuilt.len()))
                .find(|&i| original[i] != rebuilt[i])
                .unwrap_or(original.len().min(rebuilt.len()));
            let msg = format!(
                "{}: differs at {i:#x} (original {} bytes, rebuilt {} bytes)",
                c.name,
                original.len(),
                rebuilt.len()
            );
            eprintln!("FAILED {msg}");
            failures.push(msg);
        }
    }
    assert!(with_data > 0, "no corpus data file exists; nothing was tested");
    assert!(failures.is_empty(), "{} failure(s):\n{}", failures.len(), failures.join("\n"));
}
