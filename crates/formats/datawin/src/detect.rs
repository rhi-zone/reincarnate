//! Format version detection.
//!
//! GEN8 stores `2.0.0.0` for every GMS2+ file, so the real runtime version is
//! recovered the way UndertaleModTool does it: from the chunk set
//! (`UndertaleGeneralInfo.TestForCommonGMSVersions`, UndertaleGeneralInfo.cs:450-470)
//! and from per-chunk layout probes that run during its object-counting pass in
//! file order (each chunk's `CheckFor...` functions, e.g. UndertaleChunks.cs:244-351).
//! Probes live with their chunk as [`crate::chunk::ChunkData::detect_version`].

use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::reader::ChunkIndex;
use crate::version::{Branch, BytecodeVersion, FormatVersion, RuntimeVersion};

/// The version as GEN8 and the chunk set alone establish it
/// (`UndertaleChunkGEN8.UnserializeGeneralData`, UndertaleChunks.cs:204-219, then
/// `TestForCommonGMSVersions`, UndertaleGeneralInfo.cs:450-470).
///
/// Bytecode versions outside 14..=17 are refused: no layout in this crate is
/// sourced for them (UndertaleModTool flags < 13 and > 17 as unsupported,
/// UndertaleChunks.cs:212-213; 13 is not covered by this crate's sources).
pub fn initial_version(file: &[u8], index: &ChunkIndex) -> Result<FormatVersion> {
    let gen8 = index
        .find(b"GEN8")
        .ok_or(Error::ChunkNotFound { magic: *b"GEN8" })?;
    if index.chunks().first().map(|c| &c.magic) != Some(b"GEN8") {
        return Err(Error::Parse {
            context: "version detection",
            message: "GEN8 is not the first chunk".into(),
        });
    }
    let mut c = Cursor::new(file);
    c.seek(gen8.data_offset());
    c.skip(1)?; // IsDebuggerDisabled
    let bytecode = c.read_u8()?;
    if !(14..=17).contains(&bytecode) {
        return Err(Error::UnsupportedVersion { version: bytecode });
    }
    c.skip(42)?;
    let major = c.read_u32()?;
    let minor = c.read_u32()?;
    let release = c.read_u32()?;
    let build = c.read_u32()?;
    let mut runtime = RuntimeVersion::new(major, minor, release, build);
    let mut branch = Branch::Pre2022;
    let has = |m: &[u8; 4]| index.find(m).is_some();
    if has(b"UILR") {
        runtime = RuntimeVersion::new(2024, 13, 0, 0);
        branch = Branch::Post2022;
    } else if has(b"PSEM") {
        runtime = RuntimeVersion::new(2023, 2, 0, 0);
        branch = Branch::Post2022;
    } else if has(b"FEAT") {
        runtime = RuntimeVersion::new(2022, 8, 0, 0);
    } else if has(b"FEDS") {
        runtime = RuntimeVersion::new(2, 3, 6, 0);
    } else if has(b"SEQN") {
        runtime = RuntimeVersion::new(2, 3, 0, 0);
    } else if has(b"TGIN") {
        runtime = RuntimeVersion::new(2, 2, 1, 0);
    }
    Ok(FormatVersion::new(
        BytecodeVersion(bytecode),
        runtime,
        branch,
    ))
}

/// Run every chunk's probes in file order starting from [`initial_version`],
/// then the LTS rule (`UndertaleChunkFORM.UnserializeChunk`, UndertaleChunks.cs:149-153).
pub fn detect_version(file: &[u8], index: &ChunkIndex) -> Result<FormatVersion> {
    let initial = initial_version(file, index)?;
    let cx = ParseCx::new(file, index, initial);
    crate::form::probe_all(&cx)?;
    let mut v = cx.version();
    if v.is_at_least(2023, 1, 0, 0) && v.branch == Branch::Pre2022 {
        v.branch = Branch::Lts2022;
    }
    Ok(v)
}
