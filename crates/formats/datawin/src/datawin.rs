use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::acrv::Acrv;
use crate::chunks::agrp::Agrp;
use crate::chunks::audo::Audo;
use crate::chunks::bgnd::Bgnd;
use crate::chunks::code::Code;
use crate::chunks::dafl::Dafl;
use crate::chunks::embi::Embi;
use crate::chunks::extn::Extn;
use crate::chunks::feat::Feat;
use crate::chunks::feds::Feds;
use crate::chunks::font::Font;
use crate::chunks::func::Func;
use crate::chunks::gen8::Gen8;
use crate::chunks::glob::Glob;
use crate::chunks::gmen::Gmen;
use crate::chunks::lang::Lang;
use crate::chunks::objt::Objt;
use crate::chunks::optn::Optn;
use crate::chunks::path::Path;
use crate::chunks::psem::Psem;
use crate::chunks::psys::Psys;
use crate::chunks::room::Room;
use crate::chunks::scpt::Scpt;
use crate::chunks::seqn::Seqn;
use crate::chunks::shdr::Shdr;
use crate::chunks::sond::Sond;
use crate::chunks::sprt::Sprt;
use crate::chunks::strg::Strg;
use crate::chunks::tags::Tags;
use crate::chunks::tgin::Tgin;
use crate::chunks::tmln::Tmln;
use crate::chunks::tpag::Tpag;
use crate::chunks::txtr::Txtr;
use crate::chunks::uilr::Uilr;
use crate::chunks::vari::Vari;
use crate::context::ParseCx;
use crate::detect;
use crate::error::{Error, Result};
use crate::reader::ChunkIndex;
use crate::version::FormatVersion;

/// High-level lazy wrapper over a GameMaker data.win file.
///
/// Typed chunk accessors parse on first access and cache the result.
/// The full file data is retained for string resolution and raw chunk access.
pub struct DataWin {
    /// Raw file data.
    data: Vec<u8>,
    /// Chunk index (always parsed eagerly).
    index: ChunkIndex,
    /// Lazily parsed chunks, stored as type-erased boxes keyed by chunk magic.
    cache: RefCell<HashMap<[u8; 4], Box<dyn std::any::Any>>>,
    /// Detected format version, computed on first use.
    version: OnceCell<FormatVersion>,
}

impl DataWin {
    /// Parse a data.win file (or a PE exe containing an embedded data.win) from raw bytes.
    ///
    /// If `data` begins with the PE magic `MZ`, the file is a Windows executable with an
    /// embedded GameMaker FORM blob (e.g. `MomodoraRUtM.exe`). In that case, the FORM header
    /// is located by scanning for the `FORM` signature and the data is trimmed to start there.
    ///
    /// Only the FORM envelope and chunk index are parsed eagerly.
    /// Individual chunk contents are parsed lazily on first access.
    pub fn parse(mut data: Vec<u8>) -> Result<Self> {
        // Detect PE-wrapped data.win and strip the PE prefix.
        if data.starts_with(b"MZ") {
            let offset = find_embedded_form(&data).ok_or_else(|| Error::Parse {
                context: "PE executable",
                message: "no embedded GameMaker FORM blob found".into(),
            })?;
            data.drain(..offset);
        }
        let index = ChunkIndex::parse(&data)?;
        Ok(Self {
            data,
            index,
            cache: RefCell::new(HashMap::new()),
            version: OnceCell::new(),
        })
    }

    /// Raw file data.
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// Chunk index.
    pub fn index(&self) -> &ChunkIndex {
        &self.index
    }

    /// Whether a chunk with the given magic exists.
    pub fn has_chunk(&self, magic: &[u8; 4]) -> bool {
        self.index.find(magic).is_some()
    }

    /// The detected format version (bytecode version, runtime version, branch).
    pub fn version(&self) -> Result<FormatVersion> {
        if let Some(v) = self.version.get() {
            return Ok(*v);
        }
        let v = detect::detect_version(&self.data, &self.index)?;
        Ok(*self.version.get_or_init(|| v))
    }

    /// Bytecode version (shortcut for `version().bytecode`).
    pub fn bytecode_version(&self) -> Result<crate::version::BytecodeVersion> {
        Ok(self.version()?.bytecode)
    }

    /// Resolve an inline string reference (e.g. a name field) to its text.
    pub fn string(&self, r: crate::StringRef) -> Result<&str> {
        self.require::<Strg>()?.get(r)
    }

    /// A parse context over this file at its detected version.
    pub fn cx(&self) -> Result<ParseCx<'_>> {
        Ok(ParseCx::new(&self.data, &self.index, self.version()?))
    }

    /// The typed chunk `T`, parsed on first access and cached. `None` when the
    /// file has no such chunk.
    pub fn chunk<T: ChunkData + 'static>(&self) -> Result<Option<&T>> {
        let Some(entry) = self.index.find(&T::MAGIC) else {
            return Ok(None);
        };
        if !self.cache.borrow().contains_key(&T::MAGIC) {
            let cx = self.cx()?;
            let slice = ChunkSlice {
                start: entry.data_offset(),
                end: entry.data_offset() + entry.size,
            };
            let value = T::parse(&cx, slice)?;
            self.cache.borrow_mut().insert(T::MAGIC, Box::new(value));
        }
        let cache = self.cache.borrow();
        let boxed = cache.get(&T::MAGIC).expect("chunk was just cached");
        let ptr = boxed.downcast_ref::<T>().expect("type mismatch") as *const T;
        // SAFETY: the value lives in a Box owned by the map, entries are never
        // removed or replaced, and `self` is borrowed immutably for the result's lifetime.
        Ok(Some(unsafe { &*ptr }))
    }

    /// Like [`DataWin::chunk`], but a missing chunk is an error.
    pub fn require<T: ChunkData + 'static>(&self) -> Result<&T> {
        self.chunk::<T>()?
            .ok_or(Error::ChunkNotFound { magic: T::MAGIC })
    }

    /// GEN8 metadata (bytecode version, game info, etc.).
    pub fn gen8(&self) -> Result<&Gen8> {
        self.require::<Gen8>()
    }

    /// CODE chunk (bytecode entries).
    pub fn code(&self) -> Result<&Code> {
        self.require::<Code>()
    }

    /// FUNC chunk (function definitions + code locals).
    pub fn func(&self) -> Result<&Func> {
        self.require::<Func>()
    }

    /// VARI chunk (variable definitions).
    pub fn vari(&self) -> Result<&Vari> {
        self.require::<Vari>()
    }

    /// OBJT chunk (object definitions with events).
    pub fn objt(&self) -> Result<&Objt> {
        self.require::<Objt>()
    }

    /// SCPT chunk (script entries).
    pub fn scpt(&self) -> Result<&Scpt> {
        self.require::<Scpt>()
    }

    /// OPTN chunk (game options).
    pub fn optn(&self) -> Result<&Optn> {
        self.require::<Optn>()
    }

    /// SOND chunk (sound definitions).
    pub fn sond(&self) -> Result<&Sond> {
        self.require::<Sond>()
    }

    /// SPRT chunk (sprite definitions).
    pub fn sprt(&self) -> Result<&Sprt> {
        self.require::<Sprt>()
    }

    /// BGND chunk (background/tileset definitions).
    pub fn bgnd(&self) -> Result<&Bgnd> {
        self.require::<Bgnd>()
    }

    /// SHDR chunk (shader definitions).
    pub fn shdr(&self) -> Result<&Shdr> {
        self.require::<Shdr>()
    }

    /// TPAG chunk (texture page items).
    pub fn tpag(&self) -> Result<&Tpag> {
        self.require::<Tpag>()
    }

    /// TXTR chunk (texture pages).
    pub fn txtr(&self) -> Result<&Txtr> {
        self.require::<Txtr>()
    }

    /// AUDO chunk (embedded audio data).
    pub fn audo(&self) -> Result<&Audo> {
        self.require::<Audo>()
    }

    /// FONT chunk (font definitions).
    pub fn font(&self) -> Result<&Font> {
        self.require::<Font>()
    }

    /// ROOM chunk (room definitions).
    pub fn room(&self) -> Result<&Room> {
        self.require::<Room>()
    }

    /// STRG chunk (the string table).
    pub fn strings(&self) -> Result<&Strg> {
        self.require::<Strg>()
    }

    /// EXTN chunk (extensions). `None` when the file has no such chunk.
    pub fn extn(&self) -> Result<Option<&Extn>> {
        self.chunk::<Extn>()
    }

    /// SEQN chunk (sequences, GMS 2.3+). `None` when the file has no such chunk.
    pub fn seqn(&self) -> Result<Option<&Seqn>> {
        self.chunk::<Seqn>()
    }

    /// GLOB chunk (global scripts). `None` when the file has no such chunk.
    pub fn glob(&self) -> Result<Option<&Glob>> {
        self.chunk::<Glob>()
    }

    /// LANG chunk (language settings). `None` when the file has no such chunk.
    pub fn lang(&self) -> Result<Option<&Lang>> {
        self.chunk::<Lang>()
    }

    /// AGRP chunk (audio groups). `None` when the file has no such chunk.
    pub fn agrp(&self) -> Result<Option<&Agrp>> {
        self.chunk::<Agrp>()
    }

    /// PATH chunk (paths). `None` when the file has no such chunk.
    pub fn path(&self) -> Result<Option<&Path>> {
        self.chunk::<Path>()
    }

    /// TMLN chunk (timelines). `None` when the file has no such chunk.
    pub fn tmln(&self) -> Result<Option<&Tmln>> {
        self.chunk::<Tmln>()
    }

    /// DAFL chunk (data files). `None` when the file has no such chunk.
    pub fn dafl(&self) -> Result<Option<&Dafl>> {
        self.chunk::<Dafl>()
    }

    /// GMEN chunk. `None` when the file has no such chunk.
    pub fn gmen(&self) -> Result<Option<&Gmen>> {
        self.chunk::<Gmen>()
    }

    /// UILR chunk (UI root nodes, GM 2024.13+). `None` when the file has no such chunk.
    pub fn uilr(&self) -> Result<Option<&Uilr>> {
        self.chunk::<Uilr>()
    }

    /// EMBI chunk (embedded images). `None` when the file has no such chunk.
    pub fn embi(&self) -> Result<Option<&Embi>> {
        self.chunk::<Embi>()
    }

    /// TGIN chunk (texture group info). `None` when the file has no such chunk.
    pub fn tgin(&self) -> Result<Option<&Tgin>> {
        self.chunk::<Tgin>()
    }

    /// ACRV chunk (animation curves, GMS 2.3+). `None` when the file has no such chunk.
    pub fn acrv(&self) -> Result<Option<&Acrv>> {
        self.chunk::<Acrv>()
    }

    /// TAGS chunk (asset tags, GMS 2.3+). `None` when the file has no such chunk.
    pub fn tags(&self) -> Result<Option<&Tags>> {
        self.chunk::<Tags>()
    }

    /// FEAT chunk (feature flags). `None` when the file has no such chunk.
    pub fn feat(&self) -> Result<Option<&Feat>> {
        self.chunk::<Feat>()
    }

    /// FEDS chunk (filter effects). `None` when the file has no such chunk.
    pub fn feds(&self) -> Result<Option<&Feds>> {
        self.chunk::<Feds>()
    }

    /// PSEM chunk (particle system emitters, GM 2023.2+). `None` when the file has no such chunk.
    pub fn psem(&self) -> Result<Option<&Psem>> {
        self.chunk::<Psem>()
    }

    /// PSYS chunk (particle systems, GM 2023.2+). `None` when the file has no such chunk.
    pub fn psys(&self) -> Result<Option<&Psys>> {
        self.chunk::<Psys>()
    }
}

/// Scan `data` (a Windows PE executable) for an embedded GameMaker FORM blob.
///
/// Searches every `FORM` occurrence and validates that the declared FORM size fits
/// within the remaining file. Returns the byte offset of the first valid FORM header,
/// or `None` if no valid FORM is found.
///
/// A PE file may contain false-positive `FORM` byte sequences (e.g. inside the
/// import table or resource section), so each candidate is validated before accepting.
pub(crate) fn find_embedded_form(data: &[u8]) -> Option<usize> {
    const FORM: &[u8] = b"FORM";
    // Walk every byte looking for the FORM signature. The PE prefix is typically
    // several MB so this linear scan is acceptable (done once at startup).
    for offset in 0..data.len().saturating_sub(7) {
        if &data[offset..offset + 4] != FORM {
            continue;
        }
        // Read the 4-byte little-endian size field immediately after the magic.
        let size_bytes: [u8; 4] = data[offset + 4..offset + 8].try_into().ok()?;
        let form_size = u32::from_le_bytes(size_bytes) as usize;
        // Validate: 8-byte header + content must fit within the file.
        if offset + 8 + form_size <= data.len() {
            return Some(offset);
        }
    }
    None
}

impl std::fmt::Debug for DataWin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DataWin")
            .field("size", &self.data.len())
            .field("chunks", &self.index.len())
            .finish()
    }
}
