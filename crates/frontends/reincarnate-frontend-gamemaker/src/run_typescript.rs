//! Running emitted TypeScript in a test.

use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::LazyLock;

/// The most memory the program may take. A wrong body can build a string without end, which took
/// 24 GB before it was noticed.
const MEMORY: &str = "MemoryMax=2G";

/// Whether systemd can start a scope for this user, which is what caps the memory: `bun` reserves
/// far more address space than it uses, so a limit on that (`ulimit -v`) stops every program.
static SCOPES: LazyLock<bool> = LazyLock::new(|| {
    let works = Command::new("systemd-run")
        .args(["--user", "--scope", "-q", "--", "true"])
        .output()
        .is_ok_and(|output| output.status.success());
    if !works {
        eprintln!("no systemd user scope: `bun` runs with no memory cap");
    }
    works
});

/// Run `code` with `bun`, with a cap on its memory and no swap, and give what it prints.
pub(crate) fn run_typescript(code: &str) -> String {
    static RUNS: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "gml-test-{}-{}",
        std::process::id(),
        RUNS.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("test.ts");
    std::fs::write(&file, code).unwrap();
    let mut command = if *SCOPES {
        let mut command = Command::new("systemd-run");
        command
            .args(["--user", "--scope", "-q", "-p", MEMORY])
            .args(["-p", "MemorySwapMax=0", "--", "bun"]);
        command
    } else {
        Command::new("bun")
    };
    let output = command
        .arg("run")
        .arg(&file)
        .output()
        .expect("bun is required for this test");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        output.status.success(),
        "bun failed ({}):\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn a_program_without_end_is_stopped_at_the_memory_cap() {
    if !*SCOPES {
        return;
    }
    let code = "const all: Uint8Array[] = [];\n\
                while (all.length < 6000) all.push(new Uint8Array(1 << 20).fill(1));\n\
                console.log(all.length);\n";
    let ended = std::panic::catch_unwind(|| run_typescript(code));
    assert!(ended.is_err(), "it took 6 GB");
}
