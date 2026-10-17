use crate::error::{Error, Result, Site};

/// Read cursor over a byte slice. All reads are little-endian.
#[derive(Clone)]
pub struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

/// A resource id as `UndertaleResourceById.UnserializeById` accepts it
/// (UndertaleIO.cs:103-109): -1 is "none", anything below is invalid. The error
/// names the kind of resource the site's `what` stands for, if it has one
/// ("invalid code resource id -2").
pub fn check_resource_id(id: i32, site: impl Into<Site>) -> Result<i32> {
    if id < -1 {
        let site = site.into();
        let kind = if site.what.is_empty() {
            String::new()
        } else {
            format!("{} ", site.what)
        };
        return Err(Error::Parse {
            context: site.chunk,
            message: format!(
                "invalid {kind}resource id {id} (UndertaleResourceById.UnserializeById, \
                 UndertaleIO.cs:103-109)"
            ),
        });
    }
    Ok(id)
}

/// Convert an absolute file offset to an offset relative to the start of the
/// chunk data at `chunk_data_offset`. An offset before the chunk is a parse error.
pub fn chunk_relative(abs: usize, chunk_data_offset: usize) -> Result<usize> {
    abs.checked_sub(chunk_data_offset).ok_or(Error::Parse {
        context: "chunk offset",
        message: format!(
            "absolute offset {abs:#x} lies before its chunk data at {chunk_data_offset:#x}"
        ),
    })
}

impl<'a> Cursor<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    /// Current byte position.
    pub fn position(&self) -> usize {
        self.pos
    }

    /// Total length of underlying data.
    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// Whether we've reached the end.
    pub fn is_empty(&self) -> bool {
        self.pos >= self.data.len()
    }

    /// Remaining bytes from current position.
    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    /// Seek to an absolute position.
    pub fn seek(&mut self, pos: usize) {
        self.pos = pos;
    }

    /// Skip `n` bytes forward.
    pub fn skip(&mut self, n: usize) -> Result<()> {
        self.ensure(n)?;
        self.pos += n;
        Ok(())
    }

    /// Read a slice of `n` bytes without copying.
    pub fn read_bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        self.ensure(n)?;
        let slice = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(slice)
    }

    /// Read a 4-byte magic/tag.
    pub fn read_magic(&mut self) -> Result<[u8; 4]> {
        let bytes = self.read_bytes(4)?;
        let mut magic = [0u8; 4];
        magic.copy_from_slice(bytes);
        Ok(magic)
    }

    pub fn read_u8(&mut self) -> Result<u8> {
        self.ensure(1)?;
        let v = self.data[self.pos];
        self.pos += 1;
        Ok(v)
    }

    pub fn read_i16(&mut self) -> Result<i16> {
        let bytes = self.read_bytes(2)?;
        Ok(i16::from_le_bytes([bytes[0], bytes[1]]))
    }

    pub fn read_u16(&mut self) -> Result<u16> {
        let bytes = self.read_bytes(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    pub fn read_i32(&mut self) -> Result<i32> {
        let bytes = self.read_bytes(4)?;
        Ok(i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    pub fn read_u32(&mut self) -> Result<u32> {
        let bytes = self.read_bytes(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    pub fn read_i64(&mut self) -> Result<i64> {
        let bytes = self.read_bytes(8)?;
        Ok(i64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    pub fn read_u64(&mut self) -> Result<u64> {
        let bytes = self.read_bytes(8)?;
        Ok(u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    pub fn read_f32(&mut self) -> Result<f32> {
        let bytes = self.read_bytes(4)?;
        Ok(f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    pub fn read_f64(&mut self) -> Result<f64> {
        let bytes = self.read_bytes(8)?;
        Ok(f64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    /// Read a GameMaker string at the current position: u32 length + bytes + null terminator.
    pub fn read_gm_string(&mut self) -> Result<String> {
        let offset = self.pos;
        let len = self.read_u32()? as usize;
        let bytes = self.read_bytes(len)?;
        // Skip null terminator
        self.skip(1)?;
        String::from_utf8(bytes.to_vec()).map_err(|e| Error::InvalidString { offset, source: e })
    }

    /// Read a boolean stored as a 32-bit word that must be 0 or 1
    /// (`UndertaleReader.ReadBoolean`, UndertaleIO.cs:366-375); any other value
    /// is an error.
    pub fn read_bool32(&mut self, site: impl Into<Site>) -> Result<bool> {
        let at = self.pos;
        match self.read_u32()? {
            0 => Ok(false),
            1 => Ok(true),
            v => Err(site.into().err(format!(
                "invalid boolean value {v}: the boolean field is {v}, not 0 or 1 (offset \
                 {at:#x}; UndertaleModTool accepts only 0 and 1, UndertaleIO.cs:366-375)"
            ))),
        }
    }

    /// Read a resource id (`UndertaleResourceById.UnserializeById`,
    /// UndertaleIO.cs:103-109): -1 is "none", anything below is invalid.
    pub fn read_resource_id(&mut self, site: impl Into<Site>) -> Result<i32> {
        let id = self.read_i32()?;
        check_resource_id(id, site)
    }

    /// Skip zero bytes until the absolute position is a multiple of `align`
    /// (`UndertaleReader.Align`, UndertaleIO.cs:745-754); a non-zero byte is an
    /// error ("Invalid alignment padding").
    pub fn skip_zero_padding(&mut self, align: usize, site: impl Into<Site>) -> Result<()> {
        while !self.pos.is_multiple_of(align) {
            let at = self.pos;
            if self.read_u8()? != 0 {
                return Err(site.into().err(format!(
                    "non-zero alignment padding byte at {at:#x} (UndertaleModTool throws \
                     \"Invalid alignment padding\", UndertaleIO.cs:745-754, or \"Padding \
                     error!\" in the chunk code, for example UndertaleChunks.cs:2562)"
                )));
            }
        }
        Ok(())
    }

    /// Require that `count` elements of at least `elem_bytes` bytes each fit in
    /// the rest of the data, so that a corrupt count fails instead of allocating.
    pub fn check_room(&self, count: usize, elem_bytes: usize, site: impl Into<Site>) -> Result<()> {
        match count.checked_mul(elem_bytes) {
            Some(n) if n <= self.remaining() => Ok(()),
            _ => Err(site.into().err(format!(
                "count {count} of {elem_bytes}-byte elements exceeds the {} bytes left in the file",
                self.remaining()
            ))),
        }
    }

    /// Read a `u32` count of elements of at least `elem_bytes` bytes each and
    /// check (see [`Cursor::check_room`]) that they fit in the rest of the data.
    pub fn read_count(&mut self, elem_bytes: usize, site: impl Into<Site>) -> Result<usize> {
        let count = self.read_u32()? as usize;
        self.check_room(count, elem_bytes, site)?;
        Ok(count)
    }

    /// The cursor must stand exactly where pointer `ptr` says the next object of
    /// a pointer list starts. UndertaleModTool reads the objects of a pointer list
    /// one after another and, when a pointer disagrees with the position it
    /// reaches, realigns (with a warning, or refuses: "Reading misaligned",
    /// UndertaleIO.cs:641-660), which can lose data; the writer lays the objects
    /// out back to back (UndertaleLists.cs:422-490), so a file where a pointer
    /// disagrees is not one this crate can reproduce.
    pub fn expect_object_at(&self, ptr: u32, site: impl Into<Site>) -> Result<()> {
        if ptr as usize == self.pos {
            return Ok(());
        }
        let site = site.into();
        Err(Error::Parse {
            context: site.chunk,
            message: format!(
                "{} pointer {ptr:#x} does not point at the next object ({:#x}); UndertaleModTool \
                 realigns here (UndertaleIO.cs:641-660), which can lose data, and the gap cannot \
                 be reproduced",
                site.label(),
                self.pos
            ),
        })
    }

    /// Read a pointer list whose entries are all present: u32 count, then
    /// count × u32 absolute offsets.
    ///
    /// A null (0) entry is a hard error: no corpus data.win has one in these
    /// lists, so how a null slot would be meant is unverified. Lists known to
    /// contain null slots use [`Cursor::read_nullable_pointer_list`].
    pub fn read_pointer_list(&mut self, site: impl Into<Site>) -> Result<Vec<u32>> {
        let site = site.into();
        let at = self.pos;
        self.read_nullable_pointer_list(site)?
            .into_iter()
            .enumerate()
            .map(|(i, ptr)| {
                ptr.ok_or_else(|| {
                    site.err(format!("entry {i} of the list at offset {at:#x} is null"))
                })
            })
            .collect()
    }

    /// Read a pointer list that may contain null slots: u32 count, then
    /// count × u32 absolute offsets, where 0 is `None` (an empty slot that
    /// still occupies its index).
    pub fn read_nullable_pointer_list(
        &mut self,
        site: impl Into<Site>,
    ) -> Result<Vec<Option<u32>>> {
        let count = self.read_count(4, site)?;
        let mut offsets = Vec::with_capacity(count);
        for _ in 0..count {
            offsets.push(match self.read_u32()? {
                0 => None,
                ptr => Some(ptr),
            });
        }
        Ok(offsets)
    }

    /// Access the full underlying data (for absolute offset reads).
    pub fn data(&self) -> &'a [u8] {
        self.data
    }

    /// Create a cursor positioned at an absolute offset into the same data.
    pub fn at_offset(&self, offset: usize) -> Self {
        Self {
            data: self.data,
            pos: offset,
        }
    }

    fn ensure(&self, n: usize) -> Result<()> {
        if self.pos + n > self.data.len() {
            return Err(Error::UnexpectedEof {
                offset: self.pos,
                need: n,
                have: self.remaining(),
            });
        }
        Ok(())
    }
}

/// Writer that builds a byte buffer. All writes are little-endian.
pub struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }

    pub fn with_capacity(cap: usize) -> Self {
        Self {
            buf: Vec::with_capacity(cap),
        }
    }

    pub fn position(&self) -> usize {
        self.buf.len()
    }

    /// The bytes written so far.
    pub fn as_slice(&self) -> &[u8] {
        &self.buf
    }

    pub fn write_bytes(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    pub fn write_magic(&mut self, magic: &[u8; 4]) {
        self.buf.extend_from_slice(magic);
    }

    pub fn write_u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub fn write_u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_f32(&mut self, v: f32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    /// Write a GameMaker string: u32 length + bytes + null terminator.
    pub fn write_gm_string(&mut self, s: &str) -> Result<()> {
        let len = u32::try_from(s.len()).map_err(|_| Error::Parse {
            context: "write_gm_string",
            message: format!("string length {} does not fit in u32", s.len()),
        })?;
        self.write_u32(len);
        self.buf.extend_from_slice(s.as_bytes());
        self.buf.push(0);
        Ok(())
    }

    /// Patch a u32 at a specific position (for backpatching sizes).
    pub fn patch_u32(&mut self, pos: usize, v: u32) -> Result<()> {
        let len = self.buf.len();
        let dest = pos
            .checked_add(4)
            .and_then(|end| self.buf.get_mut(pos..end))
            .ok_or(Error::UnexpectedEof {
                offset: pos,
                need: 4,
                have: len.saturating_sub(pos),
            })?;
        dest.copy_from_slice(&v.to_le_bytes());
        Ok(())
    }

    /// Pad to 4-byte alignment.
    pub fn align4(&mut self) {
        while !self.buf.len().is_multiple_of(4) {
            self.buf.push(0);
        }
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }
}

impl Default for Writer {
    fn default() -> Self {
        Self::new()
    }
}
