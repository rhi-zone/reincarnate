//! Reader/writer for GameMaker's compiled data.win format.
//!
//! Three-layer architecture:
//! - **Layer 1** (`reader`/`writer`): Raw chunk I/O — FORM envelope, chunk index
//! - **Layer 2** (`chunks`): Typed parsers for individual chunk formats
//! - **Layer 3** (`datawin`): High-level lazy wrapper with cached accessors

pub mod bytecode;
pub mod chunk;
pub mod chunks;
pub mod context;
pub mod cursor;
pub mod datawin;
pub mod detect;
pub mod error;
pub mod form;
pub(crate) mod layout;
pub mod reader;
pub mod reference_chain;
pub mod roundtrip;
pub mod string_table;
pub mod version;
pub mod writer;

pub use datawin::DataWin;
pub use error::{Error, Result};
pub use reader::ChunkIndex;
pub use string_table::StringRef;
pub use version::{Branch, BytecodeVersion, FormatVersion, RuntimeVersion};
