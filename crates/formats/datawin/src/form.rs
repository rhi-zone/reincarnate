//! The whole file as typed values: parse a data.win into a [`Form`], build one
//! from typed chunks, serialize it back.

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
use crate::datawin::find_embedded_form;
use crate::detect;
use crate::error::{Error, Result};
use crate::reader::ChunkIndex;
use crate::version::FormatVersion;
use crate::writer::FormWriter;

/// One typed chunk. The set is every chunk in UndertaleModTool's
/// `UndertaleChunkFORM.ChunkConstructors` (UndertaleChunks.cs:27-64).
#[derive(Debug)]
pub enum Chunk {
    Gen8(Gen8),
    Optn(Optn),
    Lang(Lang),
    Extn(Extn),
    Sond(Sond),
    Agrp(Agrp),
    Sprt(Sprt),
    Bgnd(Bgnd),
    Path(Path),
    Scpt(Scpt),
    Glob(Glob),
    Gmen(Gmen),
    Shdr(Shdr),
    Font(Font),
    Tmln(Tmln),
    Objt(Objt),
    Room(Room),
    Uilr(Uilr),
    Dafl(Dafl),
    Embi(Embi),
    Tpag(Tpag),
    Tgin(Tgin),
    Code(Code),
    Vari(Vari),
    Func(Func),
    Strg(Strg),
    Txtr(Txtr),
    Audo(Audo),
    Acrv(Acrv),
    Seqn(Seqn),
    Tags(Tags),
    Feat(Feat),
    Feds(Feds),
    Psem(Psem),
    Psys(Psys),
}

/// Implemented by every chunk type so [`Form::get`] can find it by type.
pub trait FormChunk: ChunkData {
    fn from_chunk(c: &Chunk) -> Option<&Self>;
    fn from_chunk_mut(c: &mut Chunk) -> Option<&mut Self>;
    fn into_chunk(self) -> Chunk;
}

macro_rules! chunk_dispatch {
    ($($t:ident),* $(,)?) => {
        $(
            impl FormChunk for $t {
                fn from_chunk(c: &Chunk) -> Option<&Self> {
                    match c { Chunk::$t(x) => Some(x), _ => None }
                }
                fn from_chunk_mut(c: &mut Chunk) -> Option<&mut Self> {
                    match c { Chunk::$t(x) => Some(x), _ => None }
                }
                fn into_chunk(self) -> Chunk {
                    Chunk::$t(self)
                }
            }
        )*

        impl Chunk {
            /// The chunk's magic.
            pub fn magic(&self) -> [u8; 4] {
                match self { $(Chunk::$t(_) => $t::MAGIC,)* }
            }

            fn parse(cx: &ParseCx, magic: &[u8; 4], slice: ChunkSlice) -> Result<Chunk> {
                match magic {
                    $(m if *m == $t::MAGIC => Ok(Chunk::$t(<$t as ChunkData>::parse(cx, slice)?)),)*
                    other => Err(Error::Unsupported {
                        chunk: "FORM",
                        message: format!(
                            "unknown chunk {:?}: not in UndertaleModTool's chunk table",
                            String::from_utf8_lossy(other)
                        ),
                    }),
                }
            }

            fn push(&self, w: &mut FormWriter) -> Result<()> {
                match self { $(Chunk::$t(x) => w.push(x),)* }
            }
        }

        /// Run each present chunk's version probes in file order.
        pub(crate) fn probe_all(cx: &ParseCx) -> Result<()> {
            for entry in cx.index().chunks() {
                let slice = ChunkSlice {
                    start: entry.data_offset(),
                    end: entry.data_offset() + entry.size,
                };
                match &entry.magic {
                    $(m if *m == $t::MAGIC => <$t as ChunkData>::detect_version(cx, slice)?,)*
                    other => {
                        return Err(Error::Unsupported {
                            chunk: "FORM",
                            message: format!(
                                "unknown chunk {:?}: not in UndertaleModTool's chunk table",
                                String::from_utf8_lossy(other)
                            ),
                        })
                    }
                }
            }
            Ok(())
        }
    };
}

chunk_dispatch!(
    Gen8, Optn, Lang, Extn, Sond, Agrp, Sprt, Bgnd, Path, Scpt, Glob, Gmen, Shdr, Font, Tmln, Objt,
    Room, Uilr, Dafl, Embi, Tpag, Tgin, Code, Vari, Func, Strg, Txtr, Audo, Acrv, Seqn, Tags, Feat,
    Feds, Psem, Psys
);

/// A complete data.win as typed chunks, in file order.
#[derive(Debug)]
pub struct Form {
    /// The format version every layout decision was made under.
    pub version: FormatVersion,
    /// Chunk alignment (1 = none). When the format pads (GMS2+), every chunk but
    /// the last is zero-padded to this alignment, padding counted in its size
    /// (`UndertaleChunk.Serialize`, UndertaleChunkTypes.cs:31-47; the 4 and 1
    /// fallbacks are `PaddingAlignException`, UndertaleChunkTypes.cs:100-112).
    pub chunk_alignment: usize,
    pub chunks: Vec<Chunk>,
}

impl Form {
    /// An empty form for `version`, with the alignment the format implies.
    pub fn new(version: FormatVersion) -> Self {
        Self {
            version,
            chunk_alignment: if version.pads_chunks() { 16 } else { 1 },
            chunks: Vec::new(),
        }
    }

    /// Parse a data.win (or a PE executable embedding one). Refuses unknown
    /// chunks and trailing bytes after the FORM.
    pub fn parse(data: &[u8]) -> Result<Self> {
        let data = if data.starts_with(b"MZ") {
            let offset = find_embedded_form(data).ok_or_else(|| Error::Parse {
                context: "PE executable",
                message: "no embedded GameMaker FORM blob found".into(),
            })?;
            &data[offset..]
        } else {
            data
        };
        let index = ChunkIndex::parse(data)?;
        let form_end = 8 + u32::from_le_bytes(
            data[4..8]
                .try_into()
                .expect("ChunkIndex checked the header"),
        ) as usize;
        if form_end != data.len() {
            return Err(Error::Parse {
                context: "FORM",
                message: format!(
                    "FORM ends at {form_end:#x} but the data is {:#x} bytes",
                    data.len()
                ),
            });
        }
        let version = detect::detect_version(data, &index)?;
        let cx = ParseCx::new(data, &index, version);
        let mut chunks = Vec::with_capacity(index.len());
        for entry in index.chunks() {
            let slice = ChunkSlice {
                start: entry.data_offset(),
                end: entry.data_offset() + entry.size,
            };
            chunks.push(Chunk::parse(&cx, &entry.magic, slice)?);
        }
        let mut chunk_alignment = 1;
        if version.pads_chunks() {
            let ends: Vec<usize> = index
                .chunks()
                .iter()
                .rev()
                .skip(1)
                .map(|c| c.data_offset() + c.size)
                .collect();
            chunk_alignment = [16, 4, 1]
                .into_iter()
                .find(|a| ends.iter().all(|e| e % a == 0))
                .expect("1 divides everything");
        }
        Ok(Self {
            version: cx.version(),
            chunk_alignment,
            chunks,
        })
    }

    /// The chunk of type `T`, if present.
    pub fn get<T: FormChunk>(&self) -> Option<&T> {
        self.chunks.iter().find_map(T::from_chunk)
    }

    /// The chunk of type `T`, mutably, if present.
    pub fn get_mut<T: FormChunk>(&mut self) -> Option<&mut T> {
        self.chunks.iter_mut().find_map(T::from_chunk_mut)
    }

    /// Append a chunk.
    pub fn push<T: FormChunk>(&mut self, chunk: T) {
        self.chunks.push(chunk.into_chunk());
    }

    /// Serialize to file bytes.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut w = FormWriter::new(self.version, self.chunk_alignment);
        for c in &self.chunks {
            c.push(&mut w)?;
        }
        w.finish()
    }
}
