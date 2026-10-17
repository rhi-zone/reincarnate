use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::version::BytecodeVersion;

/// Argument/return type for an extension function parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtArgType {
    /// String argument (type tag 1).
    String,
    /// Real/double argument (type tag 2).
    Real,
}

impl ExtArgType {
    /// Decode a type tag. Only 1 and 2 occur in any corpus; any other tag is
    /// an error rather than a guess.
    fn from_i32(v: i32) -> Result<Self> {
        match v {
            1 => Ok(Self::String),
            2 => Ok(Self::Real),
            v => Err(Error::Parse {
                context: "EXTN",
                message: format!("unknown extension argument type tag {v}"),
            }),
        }
    }
}

/// How an extension option's value is to be read.
///
/// Values 0, 1 and 2 are those of UndertaleModTool's `UndertaleExtensionOption.OptionKind`
/// (Boolean, Number, String). The value itself is always stored as a string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtOptionKind {
    /// Boolean (kind 0).
    Boolean,
    /// Number (kind 1).
    Number,
    /// String (kind 2).
    String,
}

impl ExtOptionKind {
    /// Decode a kind tag; any other tag is an error rather than a guess.
    fn from_u32(v: u32) -> Result<Self> {
        match v {
            0 => Ok(Self::Boolean),
            1 => Ok(Self::Number),
            2 => Ok(Self::String),
            v => Err(Error::Parse {
                context: "EXTN",
                message: format!("unknown extension option kind {v}"),
            }),
        }
    }
}

/// A single extension option: a `(name, value, kind)` triple, e.g. the Steamworks
/// `appID` and `debug` options.
#[derive(Debug)]
pub struct ExtOption {
    /// Option name (e.g. `appID`).
    pub name: StringRef,
    /// Option value, as the string stored in the file. It is not decoded: in the
    /// corpora it is base64 text.
    pub value: StringRef,
    /// How the value is to be read.
    pub kind: ExtOptionKind,
}

/// A single exported function from an extension include file.
#[derive(Debug)]
pub struct ExtFunction {
    /// GML-side name of the function (e.g. `FS_unique_fname`).
    pub name: StringRef,
    /// External (native) symbol name (e.g. `find_unique_fname`).
    pub external_name: StringRef,
    /// Return type.
    pub return_type: ExtArgType,
    /// Argument types (length = arity).
    pub args: Vec<ExtArgType>,
}

/// A single include file entry within an extension.
#[derive(Debug)]
pub struct ExtInclude {
    /// Filename (e.g. `GMResource.dll`).
    pub filename: StringRef,
    /// Init function name (called at extension load).
    pub init_fn: StringRef,
    /// Cleanup function name (called at extension unload).
    pub final_fn: StringRef,
    /// Include-file kind: 1=DLL, 2=GML placeholder, others.
    pub kind: u32,
    /// Exported functions from this include file.
    pub functions: Vec<ExtFunction>,
}

/// A single extension (one entry in the EXTN chunk pointer list).
#[derive(Debug)]
pub struct ExtEntry {
    /// Extension name (e.g. `GMFileSystem`).
    pub name: StringRef,
    /// Class name (typically empty).
    pub class_name: StringRef,
    /// Include files (DLLs or GML placeholder files).
    pub includes: Vec<ExtInclude>,
    /// Extension options, in file order. Only the BC17 entry layout has an option
    /// list; under the BC15 layout this is empty.
    pub options: Vec<ExtOption>,
}

/// Parsed EXTN chunk.
#[derive(Debug)]
pub struct Extn {
    pub extensions: Vec<ExtEntry>,
}

impl Extn {
    /// Parse the EXTN chunk.
    ///
    /// `chunk_data` is the raw chunk content (after the 8-byte chunk header)
    /// and `chunk_data_offset` its absolute file offset. `data` is the full
    /// file data for following absolute pointers.
    ///
    /// Extension entry layout is verified for bytecode versions 15 and 17
    /// only; a chunk with entries under any other version is an error. Every
    /// pointer followed must lie inside the chunk.
    pub fn parse(
        chunk_data: &[u8],
        chunk_data_offset: usize,
        data: &[u8],
        version: BytecodeVersion,
    ) -> Result<Self> {
        let mut c = Cursor::new(chunk_data);
        let ext_ptrs = c.read_pointer_list()?;
        let layout = match version.0 {
            15 => Layout::Inline,
            17 => Layout::Referenced,
            _ if ext_ptrs.is_empty() => Layout::Inline,
            v => {
                return Err(Error::Parse {
                    context: "EXTN",
                    message: format!(
                        "extension entry layout is unverified for bytecode version {v}"
                    ),
                })
            }
        };
        let chunk = Chunk(chunk_data_offset..chunk_data_offset + chunk_data.len());

        let mut extensions = Vec::with_capacity(ext_ptrs.len());
        for ext_ptr in ext_ptrs {
            let ext = parse_extension(chunk.check(ext_ptr, "extension")?, data, layout, &chunk)?;
            extensions.push(ext);
        }

        Ok(Self { extensions })
    }

    /// Iterate over all exported extension functions across all extensions and
    /// include files.
    pub fn all_functions(&self) -> impl Iterator<Item = &ExtFunction> {
        self.extensions
            .iter()
            .flat_map(|e| e.includes.iter())
            .flat_map(|i| i.functions.iter())
    }
}

/// Extension entry layout, by bytecode version.
#[derive(Clone, Copy)]
enum Layout {
    /// BC15: `folder, name, class_name`, then the include pointer list inline.
    Inline,
    /// BC17: `folder, name, version, class_name, includes_ptr, options_ptr`,
    /// where both pointers address a pointer list elsewhere in the chunk.
    Referenced,
}

/// Absolute byte range of the EXTN chunk data.
struct Chunk(std::ops::Range<usize>);

impl Chunk {
    fn check(&self, ptr: u32, what: &str) -> Result<usize> {
        let p = ptr as usize;
        if self.0.contains(&p) {
            Ok(p)
        } else {
            Err(Error::Parse {
                context: "EXTN",
                message: format!("{what} pointer {ptr:#x} lies outside the EXTN chunk"),
            })
        }
    }
}

fn parse_extension(p: usize, data: &[u8], layout: Layout, chunk: &Chunk) -> Result<ExtEntry> {
    let mut c = Cursor::new(data);
    c.seek(p);

    let _folder_name = StringRef(c.read_u32()?); // "" in every corpus
    let name = StringRef(c.read_u32()?);
    let (class_name, inc_ptrs, opt_ptrs) = match layout {
        Layout::Inline => {
            let class_name = StringRef(c.read_u32()?);
            (class_name, c.read_pointer_list()?, Vec::new())
        }
        Layout::Referenced => {
            let _version = StringRef(c.read_u32()?); // e.g. "2.0.0"; not read
            let class_name = StringRef(c.read_u32()?);
            let includes_ptr = chunk.check(c.read_u32()?, "include list")?;
            let options_ptr = chunk.check(c.read_u32()?, "option list")?;
            let mut lc = Cursor::new(data);
            lc.seek(includes_ptr);
            let inc_ptrs = lc.read_pointer_list()?;
            lc.seek(options_ptr);
            (class_name, inc_ptrs, lc.read_pointer_list()?)
        }
    };

    let mut includes = Vec::with_capacity(inc_ptrs.len());
    for inc_p in inc_ptrs {
        includes.push(parse_include(chunk.check(inc_p, "include")?, data, chunk)?);
    }

    let mut options = Vec::with_capacity(opt_ptrs.len());
    for opt_p in opt_ptrs {
        options.push(parse_option(chunk.check(opt_p, "option")?, data)?);
    }

    Ok(ExtEntry {
        name,
        class_name,
        includes,
        options,
    })
}

fn parse_option(p: usize, data: &[u8]) -> Result<ExtOption> {
    let mut c = Cursor::new(data);
    c.seek(p);

    let name = StringRef(c.read_u32()?);
    let value = StringRef(c.read_u32()?);
    let kind = ExtOptionKind::from_u32(c.read_u32()?)?;

    Ok(ExtOption { name, value, kind })
}

fn parse_include(p: usize, data: &[u8], chunk: &Chunk) -> Result<ExtInclude> {
    let mut c = Cursor::new(data);
    c.seek(p);

    let filename = StringRef(c.read_u32()?);
    let final_fn = StringRef(c.read_u32()?);
    let init_fn = StringRef(c.read_u32()?);
    let kind = c.read_u32()?;
    let func_ptrs = c.read_pointer_list()?;

    let mut functions = Vec::with_capacity(func_ptrs.len());
    for func_p in func_ptrs {
        functions.push(parse_function(chunk.check(func_p, "function")?, data)?);
    }

    Ok(ExtInclude {
        filename,
        init_fn,
        final_fn,
        kind,
        functions,
    })
}

fn parse_function(p: usize, data: &[u8]) -> Result<ExtFunction> {
    let mut c = Cursor::new(data);
    c.seek(p);

    let name = StringRef(c.read_u32()?);
    let _function_id = c.read_i32()?;
    let _kind = c.read_i32()?;
    let return_type = ExtArgType::from_i32(c.read_i32()?)?;
    let external_name = StringRef(c.read_u32()?);
    let arg_count = c.read_u32()? as usize;

    let mut args = Vec::with_capacity(arg_count);
    for _ in 0..arg_count {
        args.push(ExtArgType::from_i32(c.read_i32()?)?);
    }

    Ok(ExtFunction {
        name,
        external_name,
        return_type,
        args,
    })
}

// Scaffold: replaced wholesale by the typed implementation of this chunk.
impl crate::chunk::ChunkData for Extn {
    const MAGIC: [u8; 4] = *b"EXTN";

    fn parse(
        _cx: &crate::context::ParseCx,
        _chunk: crate::chunk::ChunkSlice,
    ) -> crate::error::Result<Self> {
        Err(crate::error::Error::Unsupported {
            chunk: "EXTN",
            message: "typed parser not implemented yet".into(),
        })
    }

    fn serialize(&self, _w: &mut crate::writer::ChunkWriter) -> crate::error::Result<()> {
        Err(crate::error::Error::Unsupported {
            chunk: "EXTN",
            message: "typed serializer not implemented yet".into(),
        })
    }
}
