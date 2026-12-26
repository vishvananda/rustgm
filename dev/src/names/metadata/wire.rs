use std::ops::Range;

pub(super) const MAGIC: &[u8] = b"RustGM-x64-v1";
pub(super) const VERSION: u16 = 25;
pub(super) const INDEXED_VERSION: u16 = 27;
pub(super) const GENERATED_VERSION: u16 = 16;
pub(super) const GENERATED_SCHEMA: &[u8; 4] = b"GBF1";
pub(super) const CAP_RESUMABLE_BODIES: u8 = 1;

/// Lengths, offsets and table indices share the same wire representation.
pub(in crate::names) fn wire_index(value: usize) -> Result<u32> {
    u32::try_from(value).map_err(|_| "metadata index exceeds 32 bits")
}

pub(in crate::names) type Result<T> = std::result::Result<T, &'static str>;

#[derive(Default)]
pub(in crate::names) struct Writer(pub(in crate::names) Vec<u8>);

impl Writer {
    pub(in crate::names) fn byte(&mut self, value: u8) {
        self.0.push(value);
    }

    pub(in crate::names) fn word(&mut self, value: u32) {
        self.0.extend(value.to_le_bytes());
    }

    pub(in crate::names) fn compact_word(&mut self, mut value: u32) {
        while value >= 0x80 {
            self.byte(value.to_le_bytes()[0] | 0x80);
            value >>= 7;
        }
        self.byte(value.to_le_bytes()[0]);
    }

    pub(in crate::names) fn compact_count(&mut self, count: usize) -> Result<()> {
        self.compact_word(wire_index(count)?);
        Ok(())
    }

    pub(in crate::names) fn wide(&mut self, value: u64) {
        self.0.extend(value.to_le_bytes());
    }

    pub(in crate::names) fn bits(&mut self, value: u128) {
        self.0.extend(value.to_le_bytes());
    }

    pub(in crate::names) fn string(&mut self, value: &str) -> Result<()> {
        self.bytes(value.as_bytes())
    }

    pub(in crate::names) fn bytes(&mut self, value: &[u8]) -> Result<()> {
        self.count(value.len())?;
        self.0.extend(value);
        Ok(())
    }

    pub(in crate::names) fn count(&mut self, count: usize) -> Result<()> {
        self.word(wire_index(count)?);
        Ok(())
    }

    // Row lengths frame payloads so readers can index the table without
    // allocating or interpreting the contents of each row.
    pub(in crate::names) fn row(
        &mut self,
        encode: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        let start = self.0.len();
        self.word(0);
        encode(self)?;
        let length =
            u32::try_from(self.0.len() - start - 4).map_err(|_| "oversized metadata row")?;
        self.0[start..start + 4].copy_from_slice(&length.to_le_bytes());
        Ok(())
    }
}

pub(in crate::names) struct Reader<'a> {
    // Keep the unread suffix so a scalar read needs only one length check.
    // Framed row ranges still use offsets relative to the original section.
    bytes: &'a [u8],
    section_len: usize,
    pub(in crate::names) proof_regions: bool,
}

impl<'a> Reader<'a> {
    pub(in crate::names) fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            section_len: bytes.len(),
            proof_regions: false,
        }
    }

    pub(in crate::names) fn remaining(&self) -> &'a [u8] {
        self.bytes
    }

    pub(super) fn take(&mut self, size: usize) -> Result<&'a [u8]> {
        let Some((prefix, rest)) = self.bytes.split_at_checked(size) else {
            return Err(if self.position().checked_add(size).is_none() {
                "oversized metadata range"
            } else {
                "truncated metadata"
            });
        };
        self.bytes = rest;
        Ok(prefix)
    }

    pub(in crate::names) fn byte(&mut self) -> Result<u8> {
        let Some((&byte, rest)) = self.bytes.split_first() else {
            return Err("truncated metadata");
        };
        self.bytes = rest;
        Ok(byte)
    }

    pub(in crate::names) fn boolean(&mut self) -> Result<bool> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err("invalid metadata boolean"),
        }
    }

    pub(super) fn fixed<const N: usize>(&mut self) -> Result<[u8; N]> {
        let Some((word, rest)) = self.bytes.split_first_chunk() else {
            return Err("truncated metadata");
        };
        self.bytes = rest;
        Ok(*word)
    }

    pub(in crate::names) fn word(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.fixed()?))
    }

    pub(in crate::names) fn compact_word(&mut self) -> Result<u32> {
        let mut value = 0;
        let mut shift = 0;
        loop {
            let byte = self.byte()?;
            // The fifth byte has four usable bits and cannot continue.
            if shift == 28 && byte > 0x0f {
                return Err("oversized metadata integer");
            }
            value |= u32::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                return Ok(value);
            }
            shift += 7;
        }
    }

    pub(in crate::names) fn wide(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.fixed()?))
    }

    pub(in crate::names) fn bits(&mut self) -> Result<u128> {
        Ok(u128::from_le_bytes(self.fixed()?))
    }

    pub(in crate::names) fn count(&mut self, min_size: usize) -> Result<usize> {
        let count = self.word()? as usize;
        self.bounded_count(count, min_size)
    }

    pub(in crate::names) fn compact_count(&mut self, min_size: usize) -> Result<usize> {
        let count = self.compact_word()? as usize;
        self.bounded_count(count, min_size)
    }

    pub(in crate::names) fn bounded_count(&self, count: usize, min_size: usize) -> Result<usize> {
        if count > self.bytes.len() / min_size {
            return Err("metadata table exceeds its section");
        }
        Ok(count)
    }

    pub(in crate::names) fn string(&mut self) -> Result<&'a str> {
        std::str::from_utf8(self.bytes()?).map_err(|_| "invalid metadata string")
    }

    pub(in crate::names) fn bytes(&mut self) -> Result<&'a [u8]> {
        let length = self.count(1)?;
        self.take(length)
    }

    pub(in crate::names) fn indices(&mut self) -> Result<impl Iterator<Item = u32> + 'a> {
        let count = self.count(4)?;
        Ok(self
            .take(count * 4)?
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(u32::from_le_bytes))
    }

    pub(super) fn rows(&mut self) -> Result<Vec<Range<u32>>> {
        self.decode_rows(|range, _| Ok(range))
    }

    pub(super) fn decode_rows<T>(
        &mut self,
        mut decode: impl FnMut(Range<u32>, &[T]) -> Result<T>,
    ) -> Result<Vec<T>> {
        let count = self.count(4)?;
        let mut rows = Ok(Vec::with_capacity(count));
        for _ in 0..count {
            let size = self.word()? as usize;
            let start = self.position();
            self.take(size)?;
            if let Ok(previous) = &mut rows {
                match decode(wire_index(start)?..wire_index(self.position())?, previous) {
                    Ok(row) => previous.push(row),
                    // A framing error anywhere in this table takes precedence.
                    Err(error) => rows = Err(error),
                }
            }
        }
        rows
    }

    pub(in crate::names) fn finish(self) -> Result<()> {
        if self.finished() {
            Ok(())
        } else {
            Err("trailing data in metadata section")
        }
    }

    pub(in crate::names) fn finished(&self) -> bool {
        self.bytes.is_empty()
    }

    pub(super) fn position(&self) -> usize {
        self.section_len - self.bytes.len()
    }
}

#[cfg(test)]
mod tests {
    use super::{Reader, Writer};

    #[test]
    fn short_fields_preserve_the_unread_suffix() {
        let mut reader = Reader::new(&[9, 1, 2, 3]);
        assert_eq!(reader.take(usize::MAX), Err("truncated metadata"));
        assert_eq!(reader.byte(), Ok(9));
        assert_eq!(reader.take(usize::MAX), Err("oversized metadata range"));
        assert_eq!(reader.word(), Err("truncated metadata"));
        assert_eq!(reader.wide(), Err("truncated metadata"));
        assert_eq!(reader.bits(), Err("truncated metadata"));
        assert_eq!(reader.remaining(), &[1, 2, 3]);
        assert_eq!(reader.fixed(), Ok([1, 2, 3]));
        assert_eq!(reader.byte(), Err("truncated metadata"));
        assert_eq!(reader.position(), 4);
    }

    #[test]
    fn compact_word_stops_at_the_fifth_byte() {
        let mut bytes = Writer::default();
        let values = [0, 127, 128, 1 << 14, 1 << 21, 1 << 28, u32::MAX];
        for value in values {
            bytes.compact_word(value);
        }
        let mut reader = Reader::new(&bytes.0);
        for value in values {
            assert_eq!(reader.compact_word(), Ok(value));
        }
        assert_eq!(reader.finish(), Ok(()));
        for last in [16, 128, 255] {
            let encoded = [128, 128, 128, 128, last, 37];
            let mut reader = Reader::new(&encoded);
            assert_eq!(reader.compact_word(), Err("oversized metadata integer"));
            assert_eq!(reader.byte(), Ok(37));
        }
        let mut short = Reader::new(&[128; 4]);
        assert_eq!(short.compact_word(), Err("truncated metadata"));
        assert_eq!(short.position(), 4);
    }

    #[test]
    fn row_ranges_are_section_relative_and_framing_errors_win() {
        let bytes = [7, 2, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 42, 11];
        let mut reader = Reader::new(&bytes);
        assert_eq!(reader.byte(), Ok(7));
        assert_eq!(reader.rows(), Ok(vec![9..9, 13..14]));
        assert_eq!(reader.remaining(), &[11]);
        let mut short = Reader::new(&bytes[1..13]);
        let decoded = short.decode_rows::<()>(|_, _| Err("invalid row"));
        assert_eq!(decoded, Err("truncated metadata"));
    }
}
