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
//! The bytecode version of the input file (GEN8) and the platform of its runner
//! choose the behaviour. The platform decides what the C library of the runner
//! decides (the conversions between numbers and strings, and their formatting):
//! the Linux bytecode 15 runners match the Linux bytecode 16 runner at every
//! probed point, and the Windows bytecode 15 runner differs from them. The data
//! file does not record the platform; [`Platform::of_source`] reads it from the
//! input file name and its neighbours, and a conversion that depends on it is
//! refused when it cannot be determined.
//!
//! The runtime version is known to the frontend only through `datawin`'s
//! detection, which is a lower bound read from the chunk layouts, not the
//! version of the runner the game shipped with; no translated instruction depends
//! on it (the bodies of some functions do, `function_bodies.rs`). The one measured
//! difference between runtime versions in the instructions (a string that is
//! not entirely a number, converted to a number, is accepted up to 2024.4 and an
//! error from 2024.11) is on a conversion that raises an error for other
//! strings on every bytecode 17 runner, so that conversion is refused there
//! whatever the version.
//!
//! The IR has no primitive that raises a GML error (TODO.md), so a case the
//! runner answers with an error is not translated unless the operands prove
//! that the error cannot happen; the refusal quotes the error text the runner
//! showed.

use std::path::Path;

use datawin::{BytecodeVersion, RuntimeVersion};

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

/// The platform of the runner a data file belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Windows,
    Linux,
}

impl Platform {
    /// The platform of the runner of the data file `source`, or `None` when the
    /// input does not say.
    ///
    /// - A file named `game.unx` is the Linux runner's data file: the Linux
    ///   runner reads `game.unx` from its working directory
    ///   (`docs/gamemaker-runner-probes.md`, "Starting a runner with another
    ///   data file"), and the Linux games of the corpora (Undertale, VA-11
    ///   Hall-A, 12 is Better Than 6, Risk of Rain, Forager, Cook Serve
    ///   Delicious 2) keep it in `assets/`.
    /// - A `.exe` is a Windows executable with the data file embedded (the PE
    ///   form `datawin` reads).
    /// - A `data.win` with a Windows `.exe` beside it is the Windows runner's:
    ///   the sibling `.exe` the frontend looks for to extract the game icon
    ///   (`assets::extract_assets`, `find_exe_in_dir`). A `data.win` with no
    ///   `.exe` beside it (the Linux Chronicon keeps a `data.win` next to its
    ///   `Chronicon` runner and `run.sh`) says nothing.
    pub fn of_source(source: &Path) -> Option<Platform> {
        let name = source.file_name()?.to_str()?;
        if name.eq_ignore_ascii_case("game.unx") {
            return Some(Platform::Linux);
        }
        if source
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            return Some(Platform::Windows);
        }
        if name.eq_ignore_ascii_case("data.win") {
            let dir = match source.parent() {
                Some(dir) if !dir.as_os_str().is_empty() => dir,
                _ => Path::new("."),
            };
            if crate::assets::find_exe_in_dir(dir).is_some() {
                return Some(Platform::Windows);
            }
        }
        None
    }
}

/// What a translation targets: the bytecode version of the input file, the
/// platform of its runner, when known, and the runtime version of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub bytecode: BytecodeVersion,
    pub platform: Option<Platform>,
    /// On bytecode 15 and 16 the version GEN8 stores, which is the runner's; on
    /// bytecode 17 the lower bound the chunk layouts give.
    pub runtime: RuntimeVersion,
}

/// The C library of the runner a conversion between numbers and strings
/// follows. Each is a runner that was run (`docs/gamemaker-runner-probes.md`,
/// "Platform or bytecode version").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CLibrary {
    /// The Windows bytecode 15 runner: the old Windows C runtime (three-digit
    /// exponents, `1.#QNAN`, the 17-digit expansion rounded half up, `d`
    /// exponents).
    OldWindows,
    /// The Linux bytecode 15 and 16 runners: glibc (exact `%g` rounded to even,
    /// hexadecimal floats, `inf`, `nan`).
    Glibc,
    /// The Windows bytecode 17 runners: the universal C runtime (`%g` as glibc;
    /// only formatting was probed, a bytecode 17 string conversion is refused).
    UniversalWindows,
}

impl CLibrary {
    /// The C library of a runner, or `None` for one that was not run: Windows
    /// bytecode 16, Linux bytecode 17, a platform the input does not give and
    /// bytecode versions other than 15, 16 and 17.
    pub(super) fn of(version: BytecodeVersion, platform: Option<Platform>) -> Option<CLibrary> {
        match (Runner::of(version)?, platform?) {
            (Runner::Bc15, Platform::Windows) => Some(CLibrary::OldWindows),
            (Runner::Bc15 | Runner::Bc16, Platform::Linux) => Some(CLibrary::Glibc),
            (Runner::Bc17, Platform::Windows) => Some(CLibrary::UniversalWindows),
            _ => None,
        }
    }
}

/// The refusal text for a conversion that follows the C library of a runner
/// whose C library is not known.
pub(super) fn unknown_c_library(
    what: &str,
    version: BytecodeVersion,
    platform: Option<Platform>,
) -> String {
    match platform {
        None => format!(
            "{what} is not translated: its result follows the C library of the runner, which differs between the Windows and Linux runners of the same bytecode version (`{RESULTS}`), and the input does not say which platform it is for (no `game.unx`, no `.exe` beside a `data.win`)"
        ),
        Some(platform) => format!(
            "{what} is not translated: no {platform:?} runner of bytecode version {} was run (`{RESULTS}`)",
            version.0
        ),
    }
}
