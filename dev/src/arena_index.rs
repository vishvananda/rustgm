//! Hash index over keys already owned by an arena. Buckets store only a short
//! hash tag and the arena handle. The owner supplies equality and rehashing.

use std::mem;
use std::num::NonZeroU32;

// Compact, infallible arenas have a hard capacity like Vec. Check the limit
// before narrowing, including in optimized builds. Fallible producers (such
// as metadata readers) use output_index and report an error to the caller.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the assertion bounds the offset in this const constructor"
)]
pub(crate) const fn offset(index: usize) -> u32 {
    assert!(index <= u32::MAX as usize, "compact arena offset exhausted");
    index as u32
}

/// A one-based handle to the entry at a zero-based position.
pub(crate) const fn slot(index: usize) -> NonZeroU32 {
    advance(NonZeroU32::MIN, offset(index))
}

/// Move an existing one-based handle into a concatenated arena.
pub(crate) const fn advance(base: NonZeroU32, count: u32) -> NonZeroU32 {
    assert!(
        count <= u32::MAX - base.get(),
        "compact arena handle exhausted"
    );
    base.saturating_add(count)
}

const WIDTH: usize = 8;
const LOW_BITS: u64 = 0x7f7f_7f7f_7f7f_7f7f;
const HIGH_BITS: u64 = 0x8080_8080_8080_8080;
const DELETED: u8 = 1;

struct Group<T> {
    tags: u64,
    entries: [T; WIDTH],
}

impl<T: Copy> Group<T> {
    // Empty lanes are never observed. A valid handle copied from the caller
    // keeps the table compact without uninitialized storage or a Default bound.
    fn empty(fill: T) -> Self {
        Self {
            tags: 0,
            entries: [fill; WIDTH],
        }
    }

    // Report exact byte equality. Masking the high bits before adding 127
    // ensures the addition cannot carry across byte boundaries.
    #[inline]
    fn matching(&self, tag: u8) -> u64 {
        let difference = self.tags ^ (u64::from(tag) * 0x0101_0101_0101_0101);
        !(difference | ((difference & LOW_BITS) + LOW_BITS)) & HIGH_BITS
    }

    #[inline]
    fn search(&self, tag: u8, equal: &mut impl FnMut(&T) -> bool) -> Option<usize> {
        let mut matches = self.matching(tag);
        while matches != 0 {
            let lane = matches.trailing_zeros() as usize / 8;
            if equal(&self.entries[lane]) {
                return Some(lane);
            }
            matches &= matches - 1;
        }
        None
    }

    #[inline]
    fn set_tag(&mut self, lane: usize, tag: u8) {
        let shift = lane * 8;
        self.tags = (self.tags & !(0xff << shift)) | (u64::from(tag) << shift);
    }
}

pub(crate) struct ArenaIndex<T> {
    groups: Box<[Group<T>]>,
    len: usize,
    used: usize,
}

impl<T> Default for ArenaIndex<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> ArenaIndex<T> {
    pub(crate) fn new() -> Self {
        Self {
            groups: Vec::new().into_boxed_slice(),
            len: 0,
            used: 0,
        }
    }
}

impl<T: Copy> ArenaIndex<T> {
    #[inline]
    fn tag(hash: u64) -> u8 {
        (hash >> 57) as u8 | 0x80
    }

    #[inline]
    #[expect(
        clippy::cast_possible_truncation,
        reason = "only the low bits selected by a usize bucket mask participate in probing"
    )]
    fn bucket(hash: u64, mask: usize) -> usize {
        hash as usize & mask
    }

    #[inline]
    fn locate(&self, hash: u64, mut equal: impl FnMut(&T) -> bool) -> Option<(usize, usize)> {
        if self.len == 0 {
            return None;
        }
        let mask = self.groups.len() - 1;
        let mut index = Self::bucket(hash, mask);
        let mut stride = 0;
        let tag = Self::tag(hash);
        loop {
            let group = &self.groups[index];
            if let Some(lane) = group.search(tag, &mut equal) {
                return Some((index, lane));
            }
            if group.matching(0) != 0 {
                return None;
            }
            stride += 1;
            index = (index + stride) & mask;
        }
    }

    #[inline]
    pub(crate) fn find(&self, hash: u64, equal: impl FnMut(&T) -> bool) -> Option<&T> {
        let (group, lane) = self.locate(hash, equal)?;
        Some(&self.groups[group].entries[lane])
    }

    pub(crate) fn remove(&mut self, hash: u64, equal: impl FnMut(&T) -> bool) -> bool {
        let Some((group, lane)) = self.locate(hash, equal) else {
            return false;
        };
        let group = &mut self.groups[group];
        // A group with a never-used lane already terminates unsuccessful
        // probes. Otherwise preserve the search path until the next rebuild.
        if group.matching(0) == 0 {
            group.set_tag(lane, DELETED);
        } else {
            group.set_tag(lane, 0);
            self.used -= 1;
        }
        self.len -= 1;
        true
    }

    pub(crate) fn clear(&mut self) {
        for group in &mut self.groups {
            group.tags = 0;
        }
        self.len = 0;
        self.used = 0;
    }

    #[inline]
    pub(crate) fn insert_unique(&mut self, hash: u64, entry: T, rehash: impl FnMut(&T) -> u64) {
        if self.used >= self.groups.len() * 7 {
            self.rebuild(entry, rehash);
        }
        self.insert(hash, entry);
    }

    #[inline]
    fn insert(&mut self, hash: u64, entry: T) {
        let mask = self.groups.len() - 1;
        let mut index = Self::bucket(hash, mask);
        let mut stride = 0;
        loop {
            let group = &mut self.groups[index];
            let available = !group.tags & HIGH_BITS;
            if available != 0 {
                let lane = available.trailing_zeros() as usize / 8;
                self.used += usize::from(group.tags & (0xff << (lane * 8)) == 0);
                group.entries[lane] = entry;
                group.set_tag(lane, Self::tag(hash));
                self.len += 1;
                return;
            }
            stride += 1;
            index = (index + stride) & mask;
        }
    }

    #[cold]
    fn rebuild(&mut self, fill: T, rehash: impl FnMut(&T) -> u64) {
        let current = self.groups.len();
        let capacity = if current == 0 {
            1
        } else if self.len <= current * 6 {
            current
        } else {
            // The allocation already holds at least eight tag bytes per group.
            // Its byte size bounds twice the group count.
            current * 2
        };
        self.rehash(capacity, fill, rehash);
    }

    pub(crate) fn reserve(&mut self, additional: usize, fill: T, rehash: impl FnMut(&T) -> u64) {
        if self.used + additional > self.groups.len() * 7 {
            let groups = (self.len + additional).div_ceil(7).next_power_of_two();
            self.rehash(groups, fill, rehash);
        }
    }

    fn rehash(&mut self, capacity: usize, fill: T, mut rehash: impl FnMut(&T) -> u64) {
        let mut groups = Vec::new();
        groups.resize_with(capacity, || Group::empty(fill));
        let old = mem::replace(&mut self.groups, groups.into_boxed_slice());
        self.len = 0;
        self.used = 0;
        for group in &old {
            let mut occupied = group.tags & HIGH_BITS;
            while occupied != 0 {
                let lane = occupied.trailing_zeros() as usize / 8;
                let entry = group.entries[lane];
                self.insert(rehash(&entry), entry);
                occupied &= occupied - 1;
            }
        }
    }
}
