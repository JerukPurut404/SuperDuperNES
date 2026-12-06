//! Save-state byte format.
//!
//! Layout:  MAGIC (8 bytes) | VERSION (u32, little-endian) | chunk...
//! Chunk:   TAG (4 bytes) | LENGTH (u32) | PAYLOAD (LENGTH bytes)
//!
//! Writers never fail (they grow a Vec). Readers return errors, because their
//! input can come from disk, a network, or an older version of the program.

pub const STATE_MAGIC: &[u8; 8] = b"SDNESv01";
pub const STATE_VERSION: u32 = 18;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateError {
    InvalidMagic,
    UnsupportedVersion(u32),
    Truncated,
    WrongChunk,
    BadValue,
    RomMismatch,
}

/// Builds a byte buffer. Owns its Vec, so it has no lifetime parameter.
#[derive(Debug, Default)]
pub struct StateWriter {
    bytes: Vec<u8>,
}

impl StateWriter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    pub fn put_u8(&mut self, value: u8) {
        self.bytes.push(value);
    }

    pub fn put_bool(&mut self, value: bool) {
        self.put_u8(u8::from(value));
    }

    pub fn put_u16(&mut self, value: u16) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    pub fn put_u32(&mut self, value: u32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    pub fn put_u64(&mut self, value: u64) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    pub fn put_bytes(&mut self, value: &[u8]) {
        self.bytes.extend_from_slice(value);
    }

    pub fn put_chunk(&mut self, tag: [u8; 4], payload: &[u8]) {
        self.put_bytes(&tag);
        self.put_u32(payload.len() as u32);
        self.put_bytes(payload);
    }
}

/// Reads values back out of a byte buffer it owns.
#[derive(Debug)]
pub struct StateReader {
    bytes: Vec<u8>,
    pos: usize,
}

impl StateReader {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self { bytes, pos: 0 }
    }

    /// Returns the next `len` bytes and advances the cursor.
    fn take(&mut self, len: usize) -> Result<&[u8], StateError> {
        let end = self.pos.checked_add(len).ok_or(StateError::Truncated)?;
        if end > self.bytes.len() {
            return Err(StateError::Truncated);
        }
        let start = self.pos;
        self.pos = end;
        Ok(&self.bytes[start..end])
    }

    pub fn get_u8(&mut self) -> Result<u8, StateError> {
        let b = self.take(1)?;
        Ok(b[0])
    }

    pub fn get_bool(&mut self) -> Result<bool, StateError> {
        match self.get_u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(StateError::BadValue),
        }
    }

    pub fn get_u16(&mut self) -> Result<u16, StateError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub fn get_u32(&mut self) -> Result<u32, StateError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn get_u64(&mut self) -> Result<u64, StateError> {
        let b = self.take(8)?;
        let mut arr = [0u8; 8];
        arr.copy_from_slice(b);
        Ok(u64::from_le_bytes(arr))
    }

    pub fn get_bytes(&mut self, len: usize) -> Result<Vec<u8>, StateError> {
        Ok(self.take(len)?.to_vec())
    }

    /// Reads one chunk, checks its tag, and returns a reader over its payload.
    pub fn get_chunk(&mut self, expected: [u8; 4]) -> Result<StateReader, StateError> {
        let tag = self.take(4)?;
        if tag != &expected[..] {
            return Err(StateError::WrongChunk);
        }
        let len = self.get_u32()? as usize;
        let payload = self.take(len)?.to_vec();
        Ok(StateReader::new(payload))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primitives_round_trip() {
        let mut w = StateWriter::new();
        w.put_u8(0xAB);
        w.put_u16(0xBEEF);
        w.put_u32(0xDEAD_BEEF);
        w.put_u64(1 << 40);
        w.put_bool(true);
        let mut r = StateReader::new(w.into_bytes());
        assert_eq!(r.get_u8(), Ok(0xAB));
        assert_eq!(r.get_u16(), Ok(0xBEEF));
        assert_eq!(r.get_u32(), Ok(0xDEAD_BEEF));
        assert_eq!(r.get_u64(), Ok(1 << 40));
        assert_eq!(r.get_bool(), Ok(true));
    }

    #[test]
    fn reading_past_the_end_is_an_error_not_a_panic() {
        let mut r = StateReader::new(vec![1, 2]);
        assert_eq!(r.get_u32(), Err(StateError::Truncated));
    }

    #[test]
    fn chunks_check_their_tag() {
        let mut w = StateWriter::new();
        w.put_chunk(*b"TEST", &[1, 2, 3]);
        let bytes = w.into_bytes();

        let mut wrong = StateReader::new(bytes.clone());
        assert_eq!(
            wrong.get_chunk(*b"NOPE").err(),
            Some(StateError::WrongChunk)
        );

        let mut right = StateReader::new(bytes);
        let mut payload = right.get_chunk(*b"TEST").expect("chunk should parse");
        assert_eq!(payload.get_bytes(3), Ok(vec![1, 2, 3]));
    }
}
