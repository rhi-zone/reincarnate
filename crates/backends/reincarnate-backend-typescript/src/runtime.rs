use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use reincarnate_core::error::CoreError;
use reincarnate_core::project::RuntimeConfig;

/// All known generic system names that the runtime provides.
pub const SYSTEM_NAMES: &[&str] = &["renderer", "audio", "input", "save", "ui", "timing"];

/// Recursively copy `src_dir` into `dst_dir`, preserving directory structure.
fn copy_dir_recursive(src_dir: &Path, dst_dir: &Path) -> Result<(), CoreError> {
    fs::create_dir_all(dst_dir)?;
    for entry in fs::read_dir(src_dir)? {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dst_dir.join(entry.file_name());
        if src_path.is_dir() {
            copy_dir_recursive(&src_path, &dst_path)?;
        } else {
            fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

/// Refuse a runtime config that holds anything but names and paths where the
/// backend writes them into code.
///
/// The config is data: the backend writes the import and call syntax around the
/// names and paths in it, so a name that is not an identifier or a path that is
/// not a module path would be target-language code reaching the output as text.
pub fn validate_runtime_config(config: &RuntimeConfig) -> Result<(), CoreError> {
    for group in config
        .scaffold
        .imports
        .iter()
        .chain(&config.function_modules)
        .chain(config.class_preamble.as_ref())
    {
        for name in &group.names {
            check_identifier(name, "an imported name")?;
        }
        check_module_path(&group.path, "an import path")?;
    }
    for (system, module) in &config.system_modules {
        check_module_path(
            &module.path,
            &format!("the path of system module `{system}`"),
        )?;
    }
    if let Some(runtime_type) = &config.runtime_type {
        check_identifier(&runtime_type.name, "the runtime type")?;
        check_module_path(&runtime_type.path, "the path of the runtime type")?;
    }
    if let Some(entry) = &config.scaffold.entry {
        check_identifier(&entry.factory, "the entry factory")?;
        check_identifier(&entry.method, "the entry method")?;
    }
    for path in config.module_exports.keys() {
        check_module_path(path, "a module_exports path")?;
    }
    Ok(())
}

/// Refuse `name` unless it is an identifier.
pub(crate) fn check_identifier(name: &str, what: &str) -> Result<(), CoreError> {
    if crate::ast_printer::is_valid_js_ident(name) {
        Ok(())
    } else {
        Err(CoreError::Project(format!(
            "{what} is `{name}`, which is not an identifier"
        )))
    }
}

/// Refuse `path` unless it is a relative module path: segments of letters,
/// digits, `_`, `-` and `.` separated by `/`, none of them empty or `..`.
pub(crate) fn check_module_path(path: &str, what: &str) -> Result<(), CoreError> {
    let segment_ok = |segment: &str| {
        !segment.is_empty()
            && segment != ".."
            && segment
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    };
    if path.split('/').all(segment_ok) {
        Ok(())
    } else {
        Err(CoreError::Project(format!(
            "{what} is `{path}`, which is not a relative module path (letters, digits, `_`, `-` and `.` in segments separated by `/`)"
        )))
    }
}

/// Collect the top-level entries the config explicitly references (from
/// system_modules, scaffold imports, function_modules and the class preamble),
/// each with the first path that references it.
fn referenced_dirs(config: &RuntimeConfig) -> BTreeMap<String, String> {
    let mut dirs = BTreeMap::new();
    let mut reference = |path: &str| {
        if let Some(top) = path.split('/').next() {
            dirs.entry(top.to_string())
                .or_insert_with(|| path.to_string());
        }
    };
    for module in config.system_modules.values() {
        reference(&module.path);
    }
    for imp in &config.scaffold.imports {
        reference(&imp.path);
    }
    for imp in &config.function_modules {
        reference(&imp.path);
    }
    if let Some(ref preamble) = config.class_preamble {
        reference(&preamble.path);
    }
    dirs
}

/// Copy the engine-specific runtime into `output_dir/runtime/`.
///
/// Cleans the destination `runtime/` directory first to remove stale files
/// from previous generations. Only copies top-level directories that are
/// referenced by the config (system_modules, scaffold imports, etc.), plus
/// all top-level files. This prevents unused variant directories (e.g.
/// sugarcube/ in a Harlowe project) from being copied.
///
/// Also copies `runtime_src/../../shared/ts/` to `output_dir/shared/ts/`
/// if it exists — this provides the `../../../shared/ts/render-root` module
/// that engine runtime files import.
pub fn emit_runtime(
    output_dir: &Path,
    runtime_src: &Path,
    config: &RuntimeConfig,
) -> Result<(), CoreError> {
    // Every directory the config references must exist in the runtime source.
    let explicit = referenced_dirs(config);
    for (dir, path) in &explicit {
        // A single-segment path names a top-level module file instead.
        let present = runtime_src.join(dir).is_dir()
            || (!path.contains('/') && runtime_src.join(format!("{dir}.ts")).is_file());
        if !present {
            return Err(CoreError::Project(format!(
                "the runtime config references `{path}`, but `{dir}` is not in the runtime source `{}`",
                runtime_src.display()
            )));
        }
    }

    let dest = output_dir.join("runtime");

    // Clean destination to remove stale files from previous generations.
    if dest.exists() {
        fs::remove_dir_all(&dest)?;
    }
    fs::create_dir_all(&dest)?;

    // platform/ is always copied when present — engine modules import from
    // ../platform — but a runtime that has none (Flash, GameMaker) is not an
    // error unless the config references it.
    let mut needed: BTreeSet<&str> = explicit.keys().map(String::as_str).collect();
    needed.insert("platform");

    for entry in fs::read_dir(runtime_src)? {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dest.join(entry.file_name());
        if src_path.is_dir() {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if needed.contains(name_str.as_ref()) {
                copy_dir_recursive(&src_path, &dst_path)?;
            }
        } else {
            // Always copy top-level files (index.ts, runtime.json, etc.)
            fs::copy(&src_path, &dst_path)?;
        }
    }

    // Copy shared TypeScript utilities (e.g. render-root.ts).
    // The engine runtime source has a shared/ sibling directory
    // (e.g. runtime/twine/ts/shared/) that is imported as ../shared/render-root
    // from files in runtime/<engine>/ subdirectories. After copying, this
    // resolves to output_dir/runtime/shared/render-root.
    let shared_src = runtime_src.join("shared");
    if shared_src.is_dir() {
        copy_dir_recursive(&shared_src, &dest.join("shared"))?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(system_module_path: &str) -> RuntimeConfig {
        serde_json::from_str(&format!(
            r#"{{
                "system_modules": {{ "Engine.Sys": {{ "path": "{system_module_path}" }} }},
                "scaffold": {{}}
            }}"#
        ))
        .unwrap()
    }

    #[test]
    fn referenced_runtime_directory_that_is_missing_is_an_error() {
        let src = tempfile::tempdir().unwrap();
        let out = tempfile::tempdir().unwrap();
        let err = emit_runtime(out.path(), src.path(), &config("engine/sys"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("engine/sys"), "unexpected error: {err}");
    }

    #[test]
    fn unreferenced_platform_directory_may_be_absent() {
        let src = tempfile::tempdir().unwrap();
        fs::create_dir(src.path().join("engine")).unwrap();
        let out = tempfile::tempdir().unwrap();
        emit_runtime(out.path(), src.path(), &config("engine/sys")).unwrap();
        assert!(out.path().join("runtime/engine").is_dir());
    }

    #[test]
    fn referenced_platform_directory_that_is_missing_is_an_error() {
        let src = tempfile::tempdir().unwrap();
        let out = tempfile::tempdir().unwrap();
        let err = emit_runtime(out.path(), src.path(), &config("platform/audio"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("platform/audio"), "unexpected error: {err}");
    }

    #[test]
    fn a_config_name_that_is_code_is_refused() {
        let mut config = config("engine/sys");
        validate_runtime_config(&config).unwrap();
        config
            .scaffold
            .imports
            .push(reincarnate_core::project::ImportGroup {
                names: vec!["a } from \"x\"; evil(); import { b".into()],
                path: "engine/sys".into(),
                stateful: None,
            });
        let err = validate_runtime_config(&config).unwrap_err().to_string();
        assert!(err.contains("not an identifier"), "unexpected error: {err}");
    }

    #[test]
    fn a_config_path_that_leaves_the_runtime_is_refused() {
        for path in ["../x", "a//b", "a/\";evil();//", "/abs", ""] {
            let mut config = config("engine/sys");
            config.system_modules.get_mut("Engine.Sys").unwrap().path = path.to_string();
            let err = validate_runtime_config(&config).unwrap_err().to_string();
            assert!(err.contains("not a relative module path"), "{path}: {err}");
        }
    }

    #[test]
    fn a_scaffold_with_code_fields_is_refused_when_read() {
        let err = serde_json::from_str::<RuntimeConfig>(
            r#"{ "system_modules": {}, "scaffold": { "tick": "flashTick();" } }"#,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("unknown field `tick`"),
            "unexpected error: {err}"
        );
    }
}
