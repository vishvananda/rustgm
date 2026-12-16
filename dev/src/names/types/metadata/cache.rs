//! A client may touch only a handful of rows in a large dependency.
//! Type slots are local to the artifact. The declaration bitmap uses the
//! graph's disjoint imported `DefId` ranges.
use super::{DefId, TypeId};

const PAGE: usize = 128;

#[derive(Default)]
pub(super) struct TypeCache {
    pages: Vec<Option<Box<[Option<TypeId>; PAGE]>>>,
}

impl TypeCache {
    pub(super) fn get(&self, index: u32) -> Option<TypeId> {
        let index = index as usize;
        self.pages.get(index / PAGE)?.as_ref()?[index % PAGE]
    }

    pub(super) fn insert(&mut self, index: u32, ty: TypeId) {
        let index = index as usize;
        let page = index / PAGE;
        if page >= self.pages.len() {
            self.pages.resize_with(page + 1, || None);
        }
        self.pages[page].get_or_insert_with(|| Box::new([None; PAGE]))[index % PAGE] = Some(ty);
    }
}

#[derive(Default)]
pub(super) struct Demanded {
    pages: Vec<Option<Box<[u64; 16]>>>,
}

impl Demanded {
    pub(super) fn contains(&self, def: DefId) -> bool {
        let index = def.index();
        let Some(Some(bits)) = self.pages.get(index / 1024) else {
            return false;
        };
        let mask = 1_u64 << (index % 64);
        bits[index / 64 % 16] & mask != 0
    }

    pub(super) fn insert(&mut self, def: DefId) -> bool {
        let index = def.index();
        let page = index / 1024;
        if page >= self.pages.len() {
            self.pages.resize_with(page + 1, || None);
        }
        let bits = self.pages[page].get_or_insert_with(Box::default);
        let word = &mut bits[index / 64 % 16];
        let bit = 1 << (index % 64);
        let new = *word & bit == 0;
        *word |= bit;
        new
    }
}
