/// Bytecode version extracted from GEN8.
///
/// Known versions:
/// - 13: Early GameMaker: Studio
/// - 14: GameMaker: Studio 1.x (old instruction format)
/// - 15: GameMaker: Studio 1.4.x (new instruction format, VARI extended)
/// - 16: GameMaker: Studio 1.4.9999+ (adds LANG, GLOB chunks)
/// - 17: GameMaker Studio 2.x
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BytecodeVersion(pub u8);

impl BytecodeVersion {
    pub const V14: Self = Self(14);
    pub const V15: Self = Self(15);
    pub const V16: Self = Self(16);
    pub const V17: Self = Self(17);

    /// Whether the new instruction format is used (v15+).
    /// v14 and below use a different opcode numbering and instruction layout.
    pub fn has_new_instruction_format(self) -> bool {
        self.0 >= 15
    }

    /// Whether the VARI chunk has extended headers (instance count, etc).
    pub fn has_extended_vari(self) -> bool {
        self.0 >= 15
    }

    /// Whether CODE entries have the extended header (locals count, bytecode offset).
    pub fn has_extended_code_entries(self) -> bool {
        self.0 >= 15
    }

    /// Whether LANG and GLOB chunks may be present.
    pub fn has_lang_glob(self) -> bool {
        self.0 >= 16
    }

    /// Whether FUNC/VARI `first_address` points to the operand word (4 bytes
    /// into the instruction) rather than the instruction word itself.
    ///
    /// GMS2.x (BC 17+) changed the FUNC chunk so that `first_address` addresses
    /// the Call operand rather than the instruction word. Earlier formats
    /// (BC 15/16) use instruction-word addressing.
    pub fn func_first_address_is_operand(self) -> bool {
        self.0 >= 17
    }
}

impl std::fmt::Display for BytecodeVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// GameMaker runtime version, as UndertaleModTool's `RuntimeVersion`
/// (`UndertaleModLib/Models/UndertaleGeneralInfo.cs:195-227`).
///
/// For GMS2+ files the GEN8 chunk always stores `2.0.0.0`; the real version is
/// recovered by [`crate::detect`] from the chunk set and from layout probes.
/// Ordering is lexicographic over (major, minor, release, build), which is how
/// `UndertaleData.IsVersionAtLeast` compares (`UndertaleData.cs:570-590`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RuntimeVersion {
    pub major: u32,
    pub minor: u32,
    pub release: u32,
    pub build: u32,
}

impl RuntimeVersion {
    pub const fn new(major: u32, minor: u32, release: u32, build: u32) -> Self {
        Self {
            major,
            minor,
            release,
            build,
        }
    }
}

/// Release branch of the data file (`BranchType`, `UndertaleGeneralInfo.cs:274-279`).
/// The 2022 LTS branch has some but not all features of the same-numbered releases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Branch {
    Pre2022,
    Lts2022,
    Post2022,
}

/// Everything a chunk layout can depend on: the bytecode version from GEN8, the
/// runtime version, and the branch.
///
/// Layout decisions in UndertaleModTool are written as `IsVersionAtLeast(...)` and
/// `IsNonLTSVersionAtLeast(...)` against this state; the methods of the same
/// names below are the equivalents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FormatVersion {
    pub bytecode: BytecodeVersion,
    pub runtime: RuntimeVersion,
    pub branch: Branch,
}

impl FormatVersion {
    pub const fn new(bytecode: BytecodeVersion, runtime: RuntimeVersion, branch: Branch) -> Self {
        Self {
            bytecode,
            runtime,
            branch,
        }
    }

    /// `UndertaleData.IsVersionAtLeast` (`UndertaleData.cs:570-590`).
    pub fn is_at_least(&self, major: u32, minor: u32, release: u32, build: u32) -> bool {
        self.runtime >= RuntimeVersion::new(major, minor, release, build)
    }

    /// `UndertaleData.IsNonLTSVersionAtLeast` (`UndertaleData.cs:607-620`): always
    /// false on the LTS branch.
    pub fn is_non_lts_at_least(&self, major: u32, minor: u32, release: u32, build: u32) -> bool {
        self.branch >= Branch::Post2022 && self.is_at_least(major, minor, release, build)
    }

    /// `UndertaleData.IsGameMaker2` (`UndertaleData.cs:491-494`).
    pub fn is_gms2(&self) -> bool {
        self.runtime.major >= 2
    }

    /// Whether chunks are padded to an alignment: `generalInfo.Major >= 2 ||
    /// (Major == 1 && Build >= 9999)` (`UndertaleChunkTypes.cs:38`, `:99`).
    pub fn pads_chunks(&self) -> bool {
        self.runtime.major >= 2 || (self.runtime.major == 1 && self.runtime.build >= 9999)
    }

    /// `UndertaleData.GetBuiltinSoundGroupID` (UndertaleData.cs:625-630): the id of
    /// the audio group embedded in the data file, 0 from GMS 1.0.1250 (or the
    /// 1.0.161 beta before 1.0.1000) on and for GMS2, 1 before. This is
    /// `TestGMS1Version(1250, 161, allowGMS2: true)`, UndertaleData.cs:500-503.
    pub fn builtin_sound_group_id(&self) -> i32 {
        if self.is_at_least(1, 0, 0, 1250)
            || (self.is_at_least(1, 0, 0, 161) && !self.is_at_least(1, 0, 0, 1000))
        {
            0
        } else {
            1
        }
    }
}
