//! Shared corpus harness for the `#[ignore]`d corpus tests.
//!
//! Corpora are discovered from the manifests at
//! `$HOME/reincarnate/gamemaker/*/reincarnate.json` (field `source`). A corpus
//! whose data file is absent is reported on stderr as `SKIPPED`; if no corpus
//! data exists at all the test fails, so a machine without game files cannot
//! pass silently. Run with `--nocapture` to see the per-corpus lines.
//!
//! The per-chunk round trip is in `common/roundtrip.rs`, which a test file declares
//! with `#[path = "common/roundtrip.rs"] mod roundtrip;` when it uses it: every test
//! file is its own crate, and a shared module an item of which a crate does not use
//! is dead code there.

use std::path::PathBuf;

use datawin::DataWin;

pub struct Corpus {
    pub name: String,
    pub path: PathBuf,
}

/// Every manifest-listed corpus, present or not, sorted by manifest directory.
pub fn corpora() -> Vec<Corpus> {
    let home = std::env::var("HOME").expect("HOME is not set");
    let root = PathBuf::from(home).join("reincarnate/gamemaker");
    let mut dirs: Vec<PathBuf> = match std::fs::read_dir(&root) {
        Ok(rd) => rd.filter_map(|e| e.ok().map(|e| e.path())).collect(),
        Err(_) => return Vec::new(),
    };
    dirs.sort();
    let mut out = Vec::new();
    for dir in dirs {
        let manifest = dir.join("reincarnate.json");
        let Ok(text) = std::fs::read_to_string(&manifest) else {
            continue;
        };
        let json: serde_json::Value =
            serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", manifest.display()));
        let source = json["source"]
            .as_str()
            .unwrap_or_else(|| panic!("{}: no `source`", manifest.display()));
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        // A relative source is relative to the manifest's directory; it is then
        // simply absent, which is reported as skipped.
        let path = dir.join(source);
        out.push(Corpus { name, path });
    }
    out
}

/// Run `f` on every corpus whose data file exists. Missing corpora are reported
/// as skipped; failures are collected and reported together. Fails if no corpus
/// had data, or if any run failed.
pub fn each_corpus(test: &str, mut f: impl FnMut(&Corpus, &DataWin) -> Result<String, String>) {
    let mut ran = 0;
    let mut skipped = Vec::new();
    let mut failures = Vec::new();
    for c in corpora() {
        let Ok(bytes) = std::fs::read(&c.path) else {
            eprintln!(
                "SKIPPED {test}: corpus {} (missing {})",
                c.name,
                c.path.display()
            );
            skipped.push(c.name);
            continue;
        };
        let dw = match DataWin::parse(bytes) {
            Ok(dw) => dw,
            Err(e) => {
                failures.push(format!("{}: DataWin::parse: {e}", c.name));
                continue;
            }
        };
        ran += 1;
        match f(&c, &dw) {
            Ok(msg) => eprintln!("ok {test}: corpus {}: {msg}", c.name),
            Err(e) => {
                eprintln!("FAILED {test}: corpus {}: {e}", c.name);
                failures.push(format!("{}: {e}", c.name));
            }
        }
    }
    eprintln!(
        "{test}: ran {ran} corpora, skipped {} ({})",
        skipped.len(),
        skipped.join(", ")
    );
    assert!(
        ran > 0,
        "{test}: no corpus data file exists; nothing was tested (skipped: {})",
        skipped.join(", ")
    );
    assert!(
        failures.is_empty(),
        "{test}: {} failure(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}
