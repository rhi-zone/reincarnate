//! Whole-file round trip: `Form::parse` then `Form::to_bytes` reproduces every
//! local corpus data.win byte for byte, with full version detection.

mod common;

use datawin::form::Form;

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn form_round_trip_on_corpora() {
    common::each_corpus("form round trip", |_, dw| {
        // `DataWin` has already cut the FORM out of a PE executable.
        let original = dw.data();
        let form = Form::parse(original).map_err(|e| format!("parse: {e}"))?;
        let rebuilt = form.to_bytes().map_err(|e| format!("serialize: {e}"))?;
        if rebuilt != original {
            let i = (0..original.len().min(rebuilt.len()))
                .find(|&i| original[i] != rebuilt[i])
                .unwrap_or(original.len().min(rebuilt.len()));
            return Err(format!(
                "differs at {i:#x} (original {} bytes, rebuilt {} bytes)",
                original.len(),
                rebuilt.len()
            ));
        }
        Ok(format!(
            "byte-identical, {} bytes, {} chunks, {:?}, alignment {}",
            original.len(),
            form.chunks.len(),
            form.version.runtime,
            form.chunk_alignment
        ))
    });
}
