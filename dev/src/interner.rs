use std::collections::hash_map::RandomState;
use std::fmt;
use std::hash::BuildHasher;
use std::num::NonZeroU32;
use std::ops::Range;

use crate::arena_index::ArenaIndex;
use unicode_normalization::{IsNormalized, UnicodeNormalization, is_nfc_quick};

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct NameId(NonZeroU32);

impl NameId {
    fn new(index: usize) -> Self {
        Self(crate::arena_index::slot(index))
    }

    pub(crate) fn index(self) -> usize {
        (self.0.get() - 1) as usize
    }
}

impl fmt::Display for NameId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.index().fmt(f)
    }
}

#[derive(Default)]
pub(crate) struct Names {
    bytes: String,
    ranges: Vec<Range<u32>>,
    index: ArenaIndex<NameId>,
    hash: RandomState,
    normalized: String,
    presentation: Option<Box<Presentation>>,
}

struct Presentation {
    names: Vec<NameId>,
    indices: Vec<Option<NonZeroU32>>,
}

impl Names {
    pub(crate) fn reserve(&mut self, count: usize) {
        self.ranges.reserve(count);
        self.index.reserve(count, NameId::new(0), |id| {
            let range = &self.ranges[id.index()];
            self.hash
                .hash_one(&self.bytes[range.start as usize..range.end as usize])
        });
    }

    pub(crate) fn intern(&mut self, spelling: &str) -> NameId {
        let id = self.intern_id(spelling);
        if let Some(presentation) = &mut self.presentation {
            presentation.publish(id);
        }
        id
    }

    pub(crate) fn intern_provisional(&mut self, spelling: &str) -> NameId {
        let previous = self.ranges.len();
        let id = self.intern_id(spelling);
        if id.index() == previous && self.presentation.is_none() {
            self.presentation = Some(Box::new(Presentation {
                names: (0..previous).map(NameId::new).collect(),
                indices: (0..previous)
                    .map(|index| Some(crate::arena_index::slot(index)))
                    .collect(),
            }));
        }
        id
    }

    pub(crate) fn publish_remaining(&mut self) {
        if let Some(presentation) = &mut self.presentation {
            for index in 0..self.ranges.len() {
                presentation.publish(NameId::new(index));
            }
        }
    }

    pub(crate) fn presented_index(&self, id: NameId) -> Result<usize, crate::source::Missing> {
        let Some(presentation) = &self.presentation else {
            return Ok(id.index());
        };
        let index = presentation
            .indices
            .get(id.index())
            .copied()
            .flatten()
            .ok_or(crate::source::Missing("published name"))?;
        Ok(index.get() as usize - 1)
    }

    pub(crate) fn presented(&self) -> impl Iterator<Item = (usize, &str)> {
        (0..self.ranges.len()).map(|index| {
            let id = self.presentation.as_ref().map_or_else(
                || NameId::new(index),
                |presentation| presentation.names[index],
            );
            (index, self.get(id))
        })
    }

    fn intern_id(&mut self, spelling: &str) -> NameId {
        let normalized = normalize(spelling, &mut self.normalized);
        let hash = self.hash.hash_one(normalized);
        if let Some(&id) = self.index.find(hash, |id| {
            let range = &self.ranges[id.index()];
            self.bytes[range.start as usize..range.end as usize] == *normalized
        }) {
            return id;
        }
        let id = NameId::new(self.ranges.len());
        let start = self.bytes.len();
        self.bytes.push_str(normalized);
        self.ranges
            .push(crate::arena_index::offset(start)..crate::arena_index::offset(self.bytes.len()));
        let bytes = &self.bytes;
        let ranges = &self.ranges;
        self.index.insert_unique(hash, id, |id| {
            let range = &ranges[id.index()];
            self.hash
                .hash_one(&bytes[range.start as usize..range.end as usize])
        });
        id
    }

    pub(crate) fn find_spelling(&mut self, spelling: &str) -> Option<NameId> {
        let word = normalize(spelling, &mut self.normalized);
        self.index
            .find(self.hash.hash_one(word), |id| {
                let range = &self.ranges[id.index()];
                self.bytes[range.start as usize..range.end as usize] == *word
            })
            .copied()
    }

    pub(crate) fn find(&self, word: &str) -> Option<NameId> {
        self.index
            .find(self.hash.hash_one(word), |id| self.get(*id) == word)
            .copied()
    }

    pub(crate) fn get(&self, id: NameId) -> &str {
        let range = &self.ranges[id.index()];
        &self.bytes[range.start as usize..range.end as usize]
    }
}

impl Presentation {
    fn publish(&mut self, id: NameId) {
        if self.indices.len() <= id.index() {
            self.indices.resize(id.index() + 1, None);
        }
        let slot = &mut self.indices[id.index()];
        if slot.is_none() {
            *slot = Some(crate::arena_index::slot(self.names.len()));
            self.names.push(id);
        }
    }
}

pub(crate) fn normalize<'a>(spelling: &'a str, scratch: &'a mut String) -> &'a str {
    let word = spelling.strip_prefix('\'').unwrap_or(spelling);
    let word = word.strip_prefix("r#").unwrap_or(word);
    if word.is_ascii() || is_nfc_quick(word.chars()) == IsNormalized::Yes {
        word
    } else {
        scratch.clear();
        scratch.extend(word.nfc());
        scratch
    }
}
