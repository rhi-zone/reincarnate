/// A reference to a string: its index in the STRG chunk's string list
/// ([`crate::chunks::strg::Strg::strings`]).
///
/// On disk, string references are absolute file offsets of the string's
/// character data (the u32 length prefix is 4 bytes before). Parsing converts
/// each such offset to the index of the STRG entry it points at, and
/// serialization converts the index back to the offset once the STRG chunk's
/// position is known. A pointer that does not land on a STRG entry is a parse
/// error (UndertaleModTool refuses the same: `UndertaleReader.ThrowIfUnreadObjects`,
/// `UndertaleIO.cs:707-716`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StringRef(pub u32);

impl StringRef {
    /// Index into the STRG string list.
    pub fn index(self) -> usize {
        self.0 as usize
    }
}
