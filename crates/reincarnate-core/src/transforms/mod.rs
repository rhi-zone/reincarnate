pub mod cfg_simplify;
pub mod const_fold;
pub mod coroutine_lower;
pub mod dce;
pub mod inline;
pub mod mem2reg;
pub mod red_cast_elim;
pub mod util;
pub mod validate_no_escaped_type_vars;

pub use cfg_simplify::CfgSimplify;
pub use const_fold::ConstantFolding;
pub use coroutine_lower::CoroutineLowering;
pub use dce::DeadCodeElimination;
pub use inline::Inline;
pub use mem2reg::Mem2Reg;
pub use red_cast_elim::RedundantCastElimination;
pub use validate_no_escaped_type_vars::ValidateNoEscapedTypeVars;

use crate::pipeline::{PassConfig, PassDescriptor, TransformPipeline};

/// All known transform passes in the standard pipeline, in preferred
/// registration order.
///
/// The actual execution order is determined by topo-sort on `requires()`
/// declarations plus invalidation expansion. Registration order is used only
/// as a tie-breaker when multiple passes have in-degree zero simultaneously.
///
/// There is no type inference pass: values the frontend left untyped stay
/// `InferVar`, and `ValidateNoEscapedTypeVars` stops the pipeline on them.
pub fn all_passes() -> Vec<PassDescriptor> {
    vec![
        PassDescriptor {
            name: "inline",
            factory: || Box::new(Inline),
            config_enabled: |c| c.inline,
        },
        PassDescriptor {
            name: "constant-folding",
            factory: || Box::new(ConstantFolding),
            config_enabled: |c| c.constant_folding,
        },
        PassDescriptor {
            name: "cfg-simplify",
            factory: || Box::new(CfgSimplify),
            config_enabled: |c| c.cfg_simplify,
        },
        PassDescriptor {
            name: "coroutine-lowering",
            factory: || Box::new(CoroutineLowering),
            config_enabled: |c| c.coroutine_lowering,
        },
        PassDescriptor {
            name: "mem2reg",
            factory: || Box::new(Mem2Reg),
            config_enabled: |c| c.mem2reg,
        },
        PassDescriptor {
            name: "redundant-cast-elimination",
            factory: || Box::new(RedundantCastElimination),
            config_enabled: |c| c.redundant_cast_elimination,
        },
        PassDescriptor {
            name: "dead-code-elimination",
            factory: || Box::new(DeadCodeElimination),
            config_enabled: |c| c.dead_code_elimination,
        },
        PassDescriptor {
            name: "validate-no-escaped-type-vars",
            factory: || Box::new(ValidateNoEscapedTypeVars),
            config_enabled: |_| true,
        },
    ]
}

/// Build a transform pipeline based on the given pass configuration.
///
/// Enabled passes are topo-sorted by their `requires()` declarations and
/// expanded by their `invalidates()` declarations, so re-runs (e.g. the
/// second ConstantFolding after Mem2Reg) are inserted automatically without
/// any hardcoded ordering logic.
///
/// # Errors
/// Returns an error if the enabled passes' `requires()` form a cycle.
pub fn build_pipeline(config: &PassConfig) -> Result<TransformPipeline, crate::error::CoreError> {
    let descriptors = all_passes();
    TransformPipeline::from_descriptors(&descriptors, config)
}

#[cfg(test)]
mod interaction_tests;
#[cfg(test)]
mod stress_tests;

#[cfg(test)]
mod pipeline_order_tests {
    use super::*;

    /// A pass disabled by the config must not be re-inserted by invalidation
    /// expansion (Mem2Reg invalidates constant-folding, which
    /// redundant-cast-elimination requires).
    #[test]
    fn skipped_pass_not_reinserted_by_invalidation() {
        let config = PassConfig::from_skip_list(&["constant-folding"]).unwrap();
        let pipeline = build_pipeline(&config).unwrap();
        assert!(
            !pipeline.pass_names().contains(&"constant-folding"),
            "skipped constant-folding was re-inserted: {:?}",
            pipeline.pass_names()
        );
    }

    /// Verify that the default pipeline produces the expected pass order,
    /// including the automatic ConstantFolding re-run after Mem2Reg via
    /// invalidation expansion.
    #[test]
    fn default_pipeline_pass_order() {
        let config = PassConfig::default();
        let pipeline = build_pipeline(&config).unwrap();
        let names = pipeline.pass_names();

        let pos_mem2reg = names
            .iter()
            .position(|&n| n == "mem2reg")
            .expect("mem2reg missing");
        let pos_cf: Vec<usize> = names
            .iter()
            .enumerate()
            .filter(|(_, &n)| n == "constant-folding")
            .map(|(i, _)| i)
            .collect();

        // ConstantFolding must appear twice: once before Mem2Reg, once after.
        assert_eq!(
            pos_cf.len(),
            2,
            "expected 2 constant-folding runs, got {:?}",
            pos_cf
        );
        assert!(
            pos_cf[0] < pos_mem2reg,
            "first constant-folding must be before mem2reg"
        );
        assert!(
            pos_cf[1] > pos_mem2reg,
            "second constant-folding must be after mem2reg"
        );

        // RedundantCastElimination must appear after the last ConstantFolding.
        let pos_rce = names
            .iter()
            .position(|&n| n == "redundant-cast-elimination")
            .expect("redundant-cast-elimination missing");
        assert!(
            pos_rce > pos_cf[1],
            "rce must be after last constant-folding"
        );

        // DeadCodeElimination must appear before the validation pass.
        let pos_dce = names
            .iter()
            .position(|&n| n == "dead-code-elimination")
            .expect("dead-code-elimination missing");

        // ValidateNoEscapedTypeVars must appear after DCE.
        let pos_vnetv = names
            .iter()
            .position(|&n| n == "validate-no-escaped-type-vars")
            .expect("validate-no-escaped-type-vars missing");
        assert!(
            pos_vnetv > pos_dce,
            "validate-no-escaped-type-vars must be after dead-code-elimination"
        );

        // Inline must appear before dce (run_once).
        let pos_inline = names
            .iter()
            .position(|&n| n == "inline")
            .expect("inline missing");
        assert!(
            pos_inline < pos_dce,
            "inline must be before dead-code-elimination"
        );

        pipeline.validate_ordering().unwrap();
    }

    /// The `literal` preset disables `dead-code-elimination`, which
    /// `validate-no-escaped-type-vars` requires: running it is refused with an
    /// error rather than a panic.
    #[test]
    fn literal_preset_pipeline_is_refused_not_panicked() {
        let (config, _) = crate::pipeline::resolve_preset("literal", &[]).unwrap();
        let pipeline = build_pipeline(&config).unwrap();
        let err = pipeline.validate_ordering().unwrap_err().to_string();
        assert!(err.contains("requires \"dead-code-elimination\""), "{err}");
        let module = crate::ir::Module::new("m".to_string());
        assert!(pipeline.run(module).is_err());
    }
}
