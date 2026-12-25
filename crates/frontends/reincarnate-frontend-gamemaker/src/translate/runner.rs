//! What the real GameMaker VM runners do, and how a refusal cites it.
//!
//! The authority for the GML operator semantics translated here is the
//! measurement of real VM runners (`docs/gamemaker-runner-probes.md`; per-case
//! output in `docs/gamemaker-runner-probes/results/*.tsv`, one file per runner,
//! a case is named by the second column). It overrides the GameMaker-HTML5
//! rules the operators were first translated from.
//!
//! | runner id | bytecode | runtime version of the data file |
//! |---|---|---|
//! | `bc15-1.0.0.1255` | 15 | 1.0.0.1255 |
//! | `bc15-linux-1.0.0.1757`, `bc15-linux-1.0.0.1763` | 15 | 1.0.0.1757, 1.0.0.1763 |
//! | `bc16-1.0.0.1539` | 16 | 1.0.0.1539 |
//! | `bc17-2023.8`, `bc17-2024.4`, `bc17-2024.11`, `bc17-2024.13` | 17 | 2023.8, 2024.4, 2024.11, 2024.13 |
//!
//! The functions (`function_bodies.rs`) were also run on 1.0.0.466 and four more bytecode 17 runtimes.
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
//! The exact version of the runner is known where the input establishes it
//! ([`shipped_runtime`]); `datawin`'s detection from the chunk layouts is a lower
//! bound. The bodies of the functions follow the exact version. No translated
//! instruction does: those follow the bytecode version and the platform, also for a
//! version that was not run (TODO.md). The one measured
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

/// The Windows bytecode 17 runtimes that were run, by the link time in the PE header of their
/// executable. A game's executable is the runtime's with another icon and version resource: games
/// with the same link time have the same code sections, and each time is some minutes to a day
/// before the publication of the release beside it in GameMaker's own feed
/// (`docs/gamemaker-runner-probes.md`, "The runtime of a bytecode 17 game").
pub(crate) const WINDOWS_17_RUNTIMES: [(u32, RuntimeVersion); 8] = [
    (1_643_997_417, RuntimeVersion::new(2022, 1, 1, 483)),
    (1_670_932_894, RuntimeVersion::new(2022, 11, 1, 75)),
    (1_702_456_727, RuntimeVersion::new(2023, 11, 1, 160)),
    (1_714_577_915, RuntimeVersion::new(2024, 4, 0, 168)),
    (1_716_227_151, RuntimeVersion::new(2024, 4, 1, 201)),
    (1_734_017_691, RuntimeVersion::new(2024, 11, 0, 226)),
    (1_744_822_638, RuntimeVersion::new(2024, 13, 1, 242)),
    (1_765_819_142, RuntimeVersion::new(2024, 14, 2, 256)),
];

/// Whether the Windows bytecode 17 runtime `runtime` was run.
pub(crate) fn is_measured_windows_17(runtime: RuntimeVersion) -> bool {
    WINDOWS_17_RUNTIMES.iter().any(|(_, v)| *v == runtime)
}

/// The time in the COFF header of the PE file `path`, in seconds since 1970; `None` when it is not
/// one.
fn link_time(path: &Path) -> Option<u32> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let mut dos = [0; 64];
    file.read_exact(&mut dos).ok()?;
    let header = u32::from_le_bytes(dos[60..64].try_into().ok()?);
    file.seek(SeekFrom::Start(header.into())).ok()?;
    let mut coff = [0; 12];
    file.read_exact(&mut coff).ok()?;
    (dos.starts_with(b"MZ") && coff.starts_with(b"PE\0\0"))
        .then(|| u32::from_le_bytes([coff[8], coff[9], coff[10], coff[11]]))
}

/// The exact version of the runtime the data file `source` was shipped with, or `None` when the
/// input does not establish it.
///
/// GEN8 has it on bytecode 15 and 16 (`stored`). On bytecode 17 GEN8 has 2.0.0.0 for every
/// release, so it is known only from the Windows executable, and only for a runtime that was run.
pub fn shipped_runtime(
    source: &Path,
    bytecode: BytecodeVersion,
    stored: RuntimeVersion,
) -> Option<RuntimeVersion> {
    match bytecode.0 {
        15 | 16 => Some(stored),
        17 => {
            let known = |path: &Path| {
                let time = link_time(path)?;
                let (_, version) = WINDOWS_17_RUNTIMES.iter().find(|(t, _)| *t == time)?;
                Some(*version)
            };
            let is_exe = |path: &Path| {
                path.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            };
            if is_exe(source) {
                return known(source);
            }
            // An uninstaller may be beside the runner.
            let files = std::fs::read_dir(source.parent()?).ok()?;
            files
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| is_exe(path))
                .find_map(|path| known(&path))
        }
        _ => None,
    }
}

/// What a translation targets: the bytecode version of the input file, the
/// platform of its runner, when known, and the runtime version of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub bytecode: BytecodeVersion,
    pub platform: Option<Platform>,
    /// The exact version of the runner, when the input establishes it
    /// ([`shipped_runtime`]).
    pub runtime: Option<RuntimeVersion>,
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The headers of a PE file linked at `time`.
    fn exe(time: u32) -> Vec<u8> {
        let mut bytes = vec![0; 0x80];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[60] = 0x80;
        bytes.extend(b"PE\0\0\x64\x86\x05\0");
        bytes.extend(time.to_le_bytes());
        bytes
    }

    #[test]
    fn a_bytecode_17_runtime_is_known_from_the_executable_beside_the_data() {
        let dir = std::env::temp_dir().join(format!("runtime-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (data, uninstaller, game) = (
            dir.join("data.win"),
            dir.join("unins000.exe"),
            dir.join("Game.EXE"),
        );
        let stored = RuntimeVersion::new(2, 0, 0, 0);
        let of = |source: &Path| shipped_runtime(source, BytecodeVersion(17), stored);
        std::fs::write(&data, b"FORM").unwrap();
        assert_eq!(of(&data), None);
        std::fs::write(&uninstaller, exe(1_000_000_000)).unwrap();
        assert_eq!(of(&data), None);
        std::fs::write(&game, exe(1_702_456_727)).unwrap();
        let schism = Some(RuntimeVersion::new(2023, 11, 1, 160));
        assert_eq!(of(&data), schism);
        assert_eq!(of(&game), schism);
        // A second one linked at any other time is not a runtime that was run.
        std::fs::write(&game, exe(1_702_456_728)).unwrap();
        assert_eq!(of(&data), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_data_of_bytecode_15_and_16_has_its_runtime() {
        let stored = RuntimeVersion::new(1, 0, 0, 1255);
        let of =
            |bytecode| shipped_runtime(Path::new("data.win"), BytecodeVersion(bytecode), stored);
        assert_eq!(of(15), Some(stored));
        assert_eq!(of(16), Some(stored));
        assert_eq!(of(14), None);
    }
}
