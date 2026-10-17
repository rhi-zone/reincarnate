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
    let (class_name, inc_ptrs) = match layout {
        Layout::Inline => {
            let class_name = StringRef(c.read_u32()?);
            (class_name, c.read_pointer_list()?)
        }
        Layout::Referenced => {
            let _version = StringRef(c.read_u32()?); // e.g. "2.0.0"; not read
            let class_name = StringRef(c.read_u32()?);
            let includes_ptr = chunk.check(c.read_u32()?, "include list")?;
            // The options list (name, value, kind triples) is not read.
            let _options_ptr = chunk.check(c.read_u32()?, "option list")?;
            let mut lc = Cursor::new(data);
            lc.seek(includes_ptr);
            (class_name, lc.read_pointer_list()?)
        }
    };

    let mut includes = Vec::with_capacity(inc_ptrs.len());
    for inc_p in inc_ptrs {
        includes.push(parse_include(chunk.check(inc_p, "include")?, data, chunk)?);
    }

    Ok(ExtEntry {
        name,
        class_name,
        includes,
    })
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
