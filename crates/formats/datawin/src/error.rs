use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("invalid magic: expected {expected:?}, found {found:?}")]
    InvalidMagic { expected: [u8; 4], found: [u8; 4] },

    #[error("unexpected end of data at offset {offset:#x} (need {need} bytes, have {have})")]
    UnexpectedEof {
        offset: usize,
        need: usize,
        have: usize,
    },

    #[error("invalid chunk magic at offset {offset:#x}: {magic:?}")]
    InvalidChunkMagic { offset: usize, magic: [u8; 4] },

    #[error("chunk {magic:?} not found")]
    ChunkNotFound { magic: [u8; 4] },

    #[error("string at offset {offset:#x} is not valid UTF-8: {source}")]
    InvalidString {
        offset: usize,
        source: std::string::FromUtf8Error,
    },

    #[error("invalid string offset {offset:#x}: outside STRG chunk")]
    InvalidStringOffset { offset: usize },

    #[error("unsupported bytecode version {version}")]
    UnsupportedVersion { version: u8 },

    /// A chunk layout that no source establishes for this format version.
    /// Parsing and serialization refuse rather than guess.
    #[error("{chunk}: layout not established for this format version: {message}")]
    Unsupported {
        chunk: &'static str,
        message: String,
    },

    #[error("{context}: {message}")]
    Parse {
        context: &'static str,
        message: String,
    },
}

pub type Result<T> = std::result::Result<T, Error>;

/// Where a field or a list lives, for error messages: the chunk, optionally
/// the name of the field in it, and optionally the index of the element within a
/// list. A bare chunk magic converts to a `Site` with no field name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Site {
    pub chunk: &'static str,
    /// The field or list; empty when only the chunk is known.
    pub what: &'static str,
    /// The element of the list `what` names.
    pub index: Option<usize>,
}

impl Site {
    pub const fn new(chunk: &'static str, what: &'static str) -> Self {
        Self {
            chunk,
            what,
            index: None,
        }
    }

    /// The same site, narrowed to element `index` of the list.
    pub const fn at(self, index: usize) -> Self {
        Self {
            index: Some(index),
            ..self
        }
    }

    /// The name of the field or element: the field and its index, or `object`
    /// when the site names neither.
    pub fn label(self) -> String {
        match (self.what.is_empty(), self.index) {
            (true, None) => "object".to_owned(),
            (true, Some(i)) => format!("object {i}"),
            (false, None) => self.what.to_owned(),
            (false, Some(i)) => format!("{} {i}", self.what),
        }
    }

    /// A parse error at this site.
    pub fn err(self, message: impl Into<String>) -> Error {
        let message = message.into();
        let message = if self.what.is_empty() && self.index.is_none() {
            message
        } else {
            format!("{}: {message}", self.label())
        };
        Error::Parse {
            context: self.chunk,
            message,
        }
    }
}

impl From<&'static str> for Site {
    fn from(chunk: &'static str) -> Self {
        Self::new(chunk, "")
    }
}
