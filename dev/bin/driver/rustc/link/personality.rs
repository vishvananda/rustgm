//! Bind the pinned backend's unwind personality while copying its object.
//! The ELF writer emits a separate string per name in the symbol string
//! table. Both replacements fit in place, including the terminating NUL.
//! Leave other layouts to objcopy. Only the backend's own output enters here.

use std::io::{self, Write};

pub(super) const CPP: &str = "__gxx_personality_v0";
pub(super) const RUST: &str = "rust_eh_personality";

/// The COMDAT cell that holds the personality's address.
pub(super) fn cell(name: &str) -> String {
    format!("DW.{}.{name}", "ref")
}

fn named(bytes: &[u8], name: &str) -> bool {
    bytes.get(name.len()) == Some(&0) && bytes.starts_with(name.as_bytes())
}

type Section = [u8; 64];

fn word(record: &[u8], offset: usize) -> Option<usize> {
    Some(u32::from_le_bytes(*record.get(offset..)?.first_chunk()?) as usize)
}

fn address(record: &[u8], offset: usize) -> Option<usize> {
    usize::try_from(u64::from_le_bytes(*record.get(offset..)?.first_chunk()?)).ok()
}

fn contents<'a>(elf: &'a [u8], section: &Section) -> Option<&'a [u8]> {
    elf.get(address(section, 24)?..)?
        .get(..address(section, 32)?)
}

pub(super) struct Object<'a> {
    bytes: &'a [u8],
    offsets: [Option<usize>; 2],
}

impl<'a> Object<'a> {
    pub(super) fn plain(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            offsets: [None; 2],
        }
    }

    /// Locate only `st_name` references, never a matching literal in user data.
    /// Large units can use the extended section count and name table index.
    pub(super) fn bind(elf: &'a [u8]) -> Option<Self> {
        let header = elf.first_chunk::<64>()?;
        if &header[..7] != b"\x7fELF\x02\x01\x01"
            || header[16..20] != [1, 0, 62, 0] // ET_REL, EM_X86_64
            || header[58..60] != [64, 0]
        {
            return None;
        }
        let (sections, _) = elf.get(address(header, 40)?..)?.as_chunks::<64>();
        let count = match u16::from_le_bytes([header[60], header[61]]) {
            0 => address(sections.first()?, 32)?,
            count => usize::from(count),
        };
        let sections = sections.get(..count)?;
        let names = match u16::from_le_bytes([header[62], header[63]]) {
            0xffff => word(sections.first()?, 40)?,
            index => usize::from(index),
        };
        let table = sections.iter().rev().find(|s| word(*s, 4) == Some(2))?; // SHT_SYMTAB
        let link = word(table, 40)?;
        let strings = sections.get(link)?;
        if link == names || word(strings, 4)? != 3 || address(table, 56)? != 24 {
            return None;
        }
        let (symbols, tail) = contents(elf, table)?.as_chunks::<24>();
        if !tail.is_empty() {
            return None;
        }
        let start = address(strings, 24)?;
        let strings = contents(elf, strings)?;
        let cell = cell(CPP);
        let mut object = Self::plain(elf);
        for symbol in symbols {
            let index = word(symbol, 0)?;
            let name = strings.get(index..)?;
            // Suffix sharing would make an in-place edit ambiguous.
            if index > 0 && strings[index - 1] != 0 {
                return None;
            }
            let prefix = if named(name, CPP) {
                0
            } else if named(name, &cell) {
                cell.len() - CPP.len()
            } else {
                continue;
            };
            let offset = start + index + prefix;
            if object.offsets[usize::from(prefix != 0)]
                .replace(offset)
                .is_some()
            {
                return None;
            }
        }
        object.offsets.sort_unstable();
        Some(object)
    }

    pub(super) fn write(&self, mut out: impl Write) -> io::Result<()> {
        let mut cursor = 0;
        for offset in self.offsets.into_iter().flatten() {
            out.write_all(&self.bytes[cursor..offset])?;
            out.write_all(RUST.as_bytes())?;
            out.write_all(&[0])?;
            cursor = offset + CPP.len();
        }
        out.write_all(&self.bytes[cursor..])
    }
}

#[cfg(test)]
mod tests {
    use super::{CPP, Object, RUST, cell};

    const STRINGS: usize = 64 * 4 + 24 * 3;

    fn object(extended: bool) -> Result<Vec<u8>, std::num::TryFromIntError> {
        let mut elf = vec![0; STRINGS];
        elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        elf[16..20].copy_from_slice(&[1, 0, 62, 0]);
        elf[40] = 64;
        elf[58] = 64;
        if extended {
            elf[64 + 32] = 3;
            elf[62..64].fill(255);
        } else {
            elf[60] = 3;
        }
        let table = 128;
        elf[table + 4] = 2;
        elf[table + 24..table + 32].copy_from_slice(&256_u64.to_le_bytes());
        elf[table + 32] = 72;
        elf[table + 40] = 2;
        elf[table + 56] = 24;
        let names = 192;
        elf[names + 4] = 3;
        elf[names + 24..names + 32].copy_from_slice(&328_u64.to_le_bytes());
        let string_table = format!("\0{}\0{CPP}\0{CPP}_longer\0", cell(CPP));
        elf[names + 32] = u8::try_from(string_table.len())?;
        elf[256] = u8::try_from(cell(CPP).len() + 2)?;
        elf[256 + 24] = 1;
        elf[256 + 48] = u8::try_from(cell(CPP).len() + CPP.len() + 3)?;
        elf.extend_from_slice(string_table.as_bytes());
        elf.extend_from_slice(CPP.as_bytes());
        Ok(elf)
    }

    #[test]
    fn only_exact_symbol_names_change() -> Result<(), Box<dyn std::error::Error>> {
        for bytes in [object(false)?, object(true)?] {
            let mut out = Vec::new();
            Object::bind(&bytes)
                .ok_or("missing symbol table")?
                .write(&mut out)?;
            assert_eq!(&out[..STRINGS], &bytes[..STRINGS]);
            let expected = format!("\0{}\0\0{RUST}\0\0{CPP}_longer\0{CPP}", cell(RUST));
            assert_eq!(out.len(), bytes.len());
            assert_eq!(&out[STRINGS..], expected.as_bytes());
        }
        Ok(())
    }

    #[test]
    fn unsupported_layouts_use_the_external_rewriter() -> Result<(), std::num::TryFromIntError> {
        let mut bytes = object(true)?;
        for end in 0..STRINGS {
            assert!(Object::bind(&bytes[..end]).is_none());
        }
        bytes[256] = 2;
        assert!(Object::bind(&bytes).is_none());
        bytes[128 + 24..128 + 32].fill(255);
        assert!(Object::bind(&bytes).is_none());
        Ok(())
    }
}
