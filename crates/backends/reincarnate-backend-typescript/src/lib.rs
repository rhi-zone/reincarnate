pub mod ast_passes;
pub mod ast_printer;
pub mod emit;
pub mod js_ast;
pub mod lower;
pub mod rewrites;
pub mod runtime;
pub mod scaffold;
pub mod types;

use std::fs;

use reincarnate_core::error::CoreError;
use reincarnate_core::ir::Module;
use reincarnate_core::pipeline::{Backend, BackendInput, BackendOutput, Diagnostic};

/// TypeScript codegen backend.
pub struct TypeScriptBackend;

impl Backend for TypeScriptBackend {
    fn name(&self) -> &str {
        "typescript"
    }

    fn emit(&self, input: BackendInput) -> Result<BackendOutput, CoreError> {
        fs::create_dir_all(&input.output_dir)?;

        // The engine being emitted is detected from the runtime config; without
        // one there is no engine to emit for.
        let runtime_pkg = input.runtime.as_ref().ok_or_else(|| {
            CoreError::Project("the TypeScript backend needs a runtime package".into())
        })?;
        runtime::emit_runtime(
            &input.output_dir,
            &runtime_pkg.source_dir,
            &runtime_pkg.config,
        )?;
        let runtime_config = Some(&runtime_pkg.config);
        let mut diagnostics: Vec<Diagnostic> = Vec::new();

        // Collect any IR-level diagnostics from transforms.
        for module in &input.modules {
            diagnostics.extend(module.module().diagnostics.iter().cloned());
        }

        // Emission renames functions and locals; the scaffold uses the new names.
        let mut modules: Vec<Module> = Vec::with_capacity(input.modules.len());
        for module in input.modules {
            modules.push(emit::emit_module(
                module,
                &input.output_dir,
                &input.lowering_config,
                runtime_config,
                &input.debug,
            )?);
        }

        scaffold::emit_scaffold(
            &modules,
            &input.output_dir,
            runtime_config,
            &input.assets,
            input.favicon.as_deref(),
        )?;

        // Write extracted assets to disk.
        for asset in &input.assets.assets {
            if asset.data.is_empty() && asset.size != 0 {
                return Err(CoreError::Project(format!(
                    "asset `{}` ({} bytes) has no data in memory to write",
                    asset.id, asset.size
                )));
            }
            let path = input.output_dir.join(&asset.path);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&path, &asset.data)?;
        }

        Ok(BackendOutput { diagnostics })
    }
}
