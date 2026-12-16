use std::collections::BTreeMap;
use std::ops::Range;

use super::{TypeId, Value};

pub(in crate::names::types) const MAX_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Clone, Default)]
pub(in crate::names::types) struct Image {
    bytes: Vec<u8>,
    initialized: Vec<u64>,
    provenance: BTreeMap<usize, Fragment>,
    pub(super) shared: bool,
}

#[derive(Clone, Copy)]
struct Fragment {
    pointer: Value,
    ty: TypeId,
    first: u8,
    length: u8,
    width: u8,
}

impl Image {
    pub(super) fn new(size: usize) -> Self {
        Self {
            bytes: vec![0; size],
            initialized: vec![0; size.div_ceil(64)],
            provenance: BTreeMap::new(),
            shared: false,
        }
    }

    pub(super) fn storage_bytes(&self) -> usize {
        self.bytes.capacity()
            + self.initialized.capacity() * size_of::<u64>()
            + self.provenance.len() * (size_of::<(usize, Fragment)>() + size_of::<usize>())
    }

    fn set_mask(&mut self, range: Range<usize>, set: bool) {
        for (word, mask) in Self::initialization_masks(range) {
            if set {
                self.initialized[word] |= mask;
            } else {
                self.initialized[word] &= !mask;
            }
        }
    }

    fn initialization_masks(range: Range<usize>) -> impl Iterator<Item = (usize, u64)> {
        (range.start / 64..range.end.div_ceil(64)).filter_map(move |word| {
            let start = range.start.saturating_sub(word * 64);
            let end = (range.end - word * 64).min(64);
            (start < end).then(|| (word, (u64::MAX << start) & (u64::MAX >> (64 - end))))
        })
    }

    pub(super) fn initialized_bytes(&self, range: Range<usize>) -> Result<&[u8], &'static str> {
        if range.is_empty() {
            return Ok(&[]);
        }
        let bytes = self
            .bytes
            .get(range.clone())
            .ok_or("constant byte comparison exceeds allocation bounds")?;
        if self.fragments(range.clone()).next().is_some() {
            return Err("constant byte comparison encounters pointer provenance");
        }
        if !Self::initialization_masks(range)
            .all(|(word, mask)| self.initialized[word] & mask == mask)
        {
            return Err("constant byte comparison reads uninitialized bytes");
        }
        Ok(bytes)
    }

    pub(super) fn write_contents(&self, writer: &mut impl std::io::Write) -> std::io::Result<()> {
        write!(writer, "image size={} bytes=", self.len())?;
        for (index, byte) in self.bytes.iter().enumerate() {
            if self.initialized(index) {
                write!(writer, "{byte:02x}")?;
            } else {
                writer.write_all(b"??")?;
            }
        }
        writer.write_all(b" initialized=")?;
        for word in &self.initialized {
            write!(writer, "{word:016x}")?;
        }
        Ok(())
    }

    fn initialized(&self, index: usize) -> bool {
        self.initialized[index / 64] & (1 << (index % 64)) != 0
    }

    fn fragments(&self, range: Range<usize>) -> impl Iterator<Item = (usize, Fragment)> + '_ {
        let leading = self
            .provenance
            .range(..range.start)
            .next_back()
            .filter(|&(&start, part)| start + usize::from(part.length) > range.start);
        leading
            .into_iter()
            .chain(self.provenance.range(range))
            .map(|(&offset, &part)| (offset, part))
    }

    fn erase_provenance(&mut self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        loop {
            let overlapping = self.fragments(range.clone()).next();
            let Some((start, part)) = overlapping else {
                break;
            };
            self.provenance.remove(&start);
            if start < range.start {
                self.provenance.insert(
                    start,
                    Fragment {
                        length: (range.start - start) as u8,
                        ..part
                    },
                );
            }
            let end = start + usize::from(part.length);
            if end > range.end {
                self.provenance.insert(
                    range.end,
                    Fragment {
                        length: (end - range.end) as u8,
                        first: part.first + (range.end - start) as u8,
                        ..part
                    },
                );
            }
        }
    }

    pub(super) fn fill(&mut self, start: usize, size: usize, byte: u8) {
        let range = start..start + size;
        self.erase_provenance(range.clone());
        self.bytes[range.clone()].fill(byte);
        self.set_mask(range, true);
    }

    pub(super) fn clear(&mut self, start: usize, size: usize) {
        let range = start..start + size;
        self.erase_provenance(range.clone());
        self.set_mask(range, false);
    }

    pub(super) fn write_scalar(&mut self, start: usize, size: usize, bits: u128) {
        self.bytes[start..start + size].copy_from_slice(&bits.to_le_bytes()[..size]);
        self.set_mask(start..start + size, true);
    }

    pub(super) fn write_bytes(&mut self, start: usize, bytes: &[u8]) {
        let range = start..start + bytes.len();
        self.erase_provenance(range.clone());
        self.bytes[range.clone()].copy_from_slice(bytes);
        self.set_mask(range, true);
    }

    pub(in crate::names::types) fn write_pointer(
        &mut self,
        start: usize,
        size: usize,
        pointer: Value,
        ty: TypeId,
    ) {
        self.bytes[start..start + size].fill(0);
        self.provenance.insert(
            start,
            Fragment {
                pointer,
                ty,
                first: 0,
                length: size as u8,
                width: size as u8,
            },
        );
        self.set_mask(start..start + size, true);
    }

    pub(in crate::names::types) fn len(&self) -> usize {
        self.bytes.len()
    }

    pub(in crate::names::types) fn initialized_words(&self) -> &[u64] {
        &self.initialized
    }

    pub(in crate::names::types) fn materialize_bytes(&self, range: Range<usize>) -> Box<[u8]> {
        let mut bytes = Box::<[u8]>::from(&self.bytes[range.clone()]);
        for (word, _) in Self::initialization_masks(range.clone()) {
            let lo = range.start.max(word * 64);
            let hi = range.end.min((word + 1) * 64);
            match self.initialized[word] {
                u64::MAX => {}
                0 => bytes[lo - range.start..hi - range.start].fill(0),
                bits => {
                    for index in lo..hi {
                        if bits & (1 << (index % 64)) == 0 {
                            bytes[index - range.start] = 0;
                        }
                    }
                }
            }
        }
        bytes
    }

    pub(in crate::names::types) fn restore(bytes: &[u8], initialized: &[u64]) -> Self {
        debug_assert_eq!(bytes.len().div_ceil(64), initialized.len());
        Self {
            bytes: bytes.into(),
            initialized: initialized.into(),
            ..Self::default()
        }
    }

    // Called after validating that each retained relocation is whole.
    pub(in crate::names::types) fn relocations(
        &self,
    ) -> impl Iterator<Item = (usize, usize, TypeId, Value)> + '_ {
        self.provenance.iter().filter_map(|(&offset, part)| {
            (part.first == 0).then_some((offset, usize::from(part.width), part.ty, part.pointer))
        })
    }

    pub(super) fn copy_from(&mut self, target: usize, source: &Self, start: usize, size: usize) {
        self.clear(target, size);
        self.bytes[target..target + size].copy_from_slice(&source.bytes[start..start + size]);
        let mut offset = 0;
        while offset < size {
            let to = target + offset;
            let from = start + offset;
            let shift = to % 64;
            let count = (64 - shift).min(size - offset);
            let mut bits = source.initialized[from / 64] >> (from % 64);
            if from % 64 + count > 64 {
                bits |= source.initialized[from / 64 + 1] << (64 - from % 64);
            }
            let mask = u64::MAX >> (64 - count);
            self.initialized[to / 64] |= (bits & mask) << shift;
            offset += count;
        }
        for (offset, part) in source.fragments(start..start + size) {
            let lo = offset.max(start);
            let hi = (offset + usize::from(part.length)).min(start + size);
            self.provenance.insert(
                target + lo - start,
                Fragment {
                    first: part.first + (lo - offset) as u8,
                    length: (hi - lo) as u8,
                    ..part
                },
            );
        }
    }

    pub(super) fn swap_regions(
        &mut self,
        mut other: Option<&mut Self>,
        (left, right): (usize, usize),
        size: usize,
    ) {
        const CHUNK: usize = 4096;
        let mut left_bytes = Self::new(size.min(CHUNK));
        // Two views of the same image require snapshotting both ranges before either write.
        let mut right_bytes = None;
        for offset in (0..size).step_by(CHUNK) {
            let count = (size - offset).min(CHUNK);
            let a = left + offset;
            let b = right + offset;
            left_bytes.copy_from(0, self, a, count);
            if let Some(other) = other.as_deref_mut() {
                self.copy_from(a, other, b, count);
                other.copy_from(b, &left_bytes, 0, count);
            } else {
                let scratch = right_bytes.get_or_insert_with(|| Self::new(size.min(CHUNK)));
                scratch.copy_from(0, self, b, count);
                self.copy_from(a, scratch, 0, count);
                self.copy_from(b, &left_bytes, 0, count);
            }
        }
    }

    pub(super) fn scalar(&self, start: usize, size: usize) -> Result<u128, &'static str> {
        if self.fragments(start..start + size).next().is_some() {
            return Err("constant image contains pointer provenance in a scalar");
        }
        if !(start..start + size).all(|index| self.initialized(index)) {
            return Err("constant union scalar read uses uninitialized bytes");
        }
        let mut bits = [0; 16];
        bits[..size].copy_from_slice(&self.bytes[start..start + size]);
        Ok(u128::from_le_bytes(bits))
    }

    pub(super) fn pointer(
        &self,
        start: usize,
        size: usize,
        same: impl Fn(Value, Value) -> bool,
    ) -> Result<Option<Value>, &'static str> {
        let mut fragments = self.fragments(start..start + size);
        let Some((offset, first)) = fragments.next() else {
            return Ok(None);
        };
        let error = "constant image contains partial or misordered pointer provenance";
        if offset != start || first.first != 0 || usize::from(first.width) != size {
            return Err(error);
        }
        let mut count = usize::from(first.length);
        for (offset, part) in fragments {
            if offset != start + count
                || usize::from(part.first) != count
                || part.width != first.width
                || !same(part.pointer, first.pointer)
            {
                return Err(error);
            }
            count += usize::from(part.length);
        }
        if count != size {
            return Err(error);
        }
        Ok(Some(first.pointer))
    }

    pub(super) fn validate_provenance(
        &self,
        start: usize,
        size: usize,
        same: impl Fn(Value, Value) -> bool,
    ) -> Result<(), &'static str> {
        if size == 0 {
            return Ok(());
        }
        let end = start + size;
        let mut next = start;
        for (offset, part) in self.fragments(start..end) {
            let width = usize::from(part.width);
            if offset < start || (offset >= next && width > end - offset) {
                return Err("constant image contains partial or misordered pointer provenance");
            }
            if offset >= next {
                self.pointer(offset, width, &same)?;
                next = offset + width;
            }
        }
        Ok(())
    }
}
