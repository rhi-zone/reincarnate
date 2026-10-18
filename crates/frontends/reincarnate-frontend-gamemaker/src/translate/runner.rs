//! What the real GameMaker VM runners do, and how a refusal cites it.
//!
//! The authority for the GML operator semantics translated here is the
//! measurement of six VM runners (`docs/gamemaker-runner-probes.md`; per-case
//! output in `docs/gamemaker-runner-probes/results/*.tsv`, one file per runner,
//! a case is named by the second column). It overrides the GameMaker-HTML5
//! rules the operators were first translated from.
//!
//! | runner id | bytecode | runtime version of the data file |
//! |---|---|---|
//! | `bc15-1.0.0.1255` | 15 | 1.0.0.1255 |
//! | `bc16-1.0.0.1539` | 16 | 1.0.0.1539 |
//! | `bc17-2023.8`, `bc17-2024.4`, `bc17-2024.11`, `bc17-2024.13` | 17 | 2023.8, 2024.4, 2024.11, 2024.13 |
//!
//! The runner is chosen by the bytecode version of the input file (GEN8). The
//! runtime version is known to the frontend only through `datawin`'s detection,
//! which is a lower bound read from the chunk layouts, not the version of the
//! runner the game shipped with; no translated case depends on it. The one
//! measured difference between runtime versions (a string that is not
//! entirely a number, converted to a number, is accepted up to 2024.4 and an
//! error from 2024.11) is on a conversion that raises an error for other
//! strings on every bytecode 17 runner, so that conversion is refused there
//! whatever the version.
//!
//! The IR has no primitive that raises a GML error (TODO.md), so a case the
//! runner answers with an error is not translated unless the operands prove
//! that the error cannot happen; the refusal quotes the error text the runner
//! showed.

use datawin::BytecodeVersion;

/// The runner family whose behaviour a translation follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Runner {
    /// Bytecode 15 (measured on a Windows runner).
    Bc15,
    /// Bytecode 16 (measured on a Linux runner).
    Bc16,
    /// Bytecode 17 (measured on four runtime versions, 2023.8 to 2024.13).
    Bc17,
}

impl Runner {
    /// The runner family of a bytecode version, or `None` for a version that
    /// was not measured.
    pub(super) fn of(version: BytecodeVersion) -> Option<Runner> {
        match version.0 {
            15 => Some(Runner::Bc15),
            16 => Some(Runner::Bc16),
            17 => Some(Runner::Bc17),
            _ => None,
        }
    }
}

/// The directory of the per-runner result files.
pub(super) const RESULTS: &str = "docs/gamemaker-runner-probes/results";

/// A sentence saying that `version` was not measured, to follow the name of
/// what is refused.
pub(super) fn unprobed_version(version: BytecodeVersion) -> String {
    format!(
        "bytecode {} was not run on a real runner (only 15, 16 and 17 were; {RESULTS})",
        version.0
    )
}
