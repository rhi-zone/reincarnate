//! Two small stories through the whole pipeline: translated, checked by the IR
//! type checker and by TypeScript, and run.
//!
//! The expected content is what the real story formats draw for the same
//! passages in Chrome: SugarCube 2.36.1 the same elements, and Harlowe 3.3.7
//! the same once its `<tw-expression>` and `<tw-transition-container>`
//! wrappers and `data-raw` attributes are removed, which the runtime does not
//! draw.

use std::path::Path;
use std::process::Command;
use std::sync::{Mutex, PoisonError};

/// `check` runs the TypeScript compiler with `bunx`, and two that install it at the same
/// time break each other's copy.
static CHECK: Mutex<()> = Mutex::new(());

/// Translate `tests/twine/<format>.html`, and run it with `<format>.ts`.
fn run_story(format: &str) -> String {
    let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/twine");
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("twine-{format}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for file in ["dom.ts", &format!("{format}.ts"), &format!("{format}.html")] {
        std::fs::copy(sources.join(file), dir.join(file)).unwrap();
    }
    let manifest = dir.join("reincarnate.json");
    let project = serde_json::json!({
        "name": format,
        "version": "0.1.0",
        "engine": "Twine",
        "source": format!("{format}.html"),
        "targets": [{ "backend": "TypeScript", "output_dir": "./out" }],
    });
    std::fs::write(&manifest, project.to_string()).unwrap();

    {
        let _one_at_a_time = CHECK.lock().unwrap_or_else(PoisonError::into_inner);
        run(Command::new(env!("CARGO_BIN_EXE_reincarnate"))
            .arg("check")
            .arg("--manifest")
            .arg(&manifest));
    }
    run(Command::new("bun")
        .arg("run")
        .arg(dir.join(format!("{format}.ts"))))
}

fn run(command: &mut Command) -> String {
    let output = command.output().expect("the program is installed");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "{command:?} failed:\n{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    stdout
}

#[test]
#[ignore = "requires bun and the TypeScript compiler; run with --include-ignored"]
fn a_sugarcube_story_draws_what_sugarcube_draws() {
    assert_eq!(
        run_story("sugarcube").lines().collect::<Vec<_>>(),
        [
            concat!(
                "<div>Hello, world. <b>Bold</b><br>",
                "Two and two make 4, cut to 3.<br><br>",
                r#"<a data-passage="Hall" class="link-internal" role="link" tabindex="0">Go on</a> "#,
                r#"<a data-passage="Hall" class="link-internal" role="link" tabindex="0">Hall</a> "#,
                r#"<a data-passage="Nowhere here" class="link-broken" role="link" tabindex="0">Lost</a>"#,
                "</div>"
            ),
            "<div>The hall is dark.</div>",
        ]
    );
}

#[test]
#[ignore = "requires bun and the TypeScript compiler; run with --include-ignored"]
fn a_harlowe_story_draws_what_harlowe_draws() {
    assert_eq!(
        run_story("harlowe").lines().collect::<Vec<_>>(),
        [
            concat!(
                "<tw-passage>Hello, world<br>",
                "Two and two make 4, cut to 3<br><tw-consecutive-br></tw-consecutive-br>",
                r#"<tw-link tabindex="0">Go on</tw-link> "#,
                r#"<tw-broken-link passage-name="Nowhere">Lost</tw-broken-link>"#,
                "</tw-passage>"
            ),
            concat!(
                r#"<tw-passage>The hall is dark<br><b class="x">Very</b> "#,
                r#"<tw-link tabindex="0" class="visited">Back</tw-link></tw-passage>"#,
            ),
        ]
    );
}
