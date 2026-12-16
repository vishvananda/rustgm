//! Imports occupy a single stable interval between the built-in prefix and
//! local declarations. Imported headers have no syntax site or local module
//! access, and source-only passes can skip the whole interval.
use super::{Access, DefId, Definition, Kind, NameId, Namespace, ScopeId};

#[derive(Default)]
pub(super) struct Definitions {
    local: Vec<Definition>,
    first: usize,
    imported: Vec<Header>,
}

#[derive(Clone, Copy)]
pub(super) struct Header {
    pub(super) name: NameId,
    pub(super) scope: ScopeId,
    pub(super) members: Option<ScopeId>,
    pub(super) namespace: Namespace,
    pub(super) kind: Kind,
    pub(super) private: bool,
}

impl Header {
    fn definition(self) -> Definition {
        Definition {
            name: self.name,
            scope: self.scope,
            members: self.members,
            namespace: self.namespace,
            kind: self.kind,
            site: None,
            access: if self.private {
                Access::LIBRARY_PRIVATE
            } else {
                Access::PUBLIC
            },
        }
    }
}

impl Definitions {
    pub(super) fn len(&self) -> usize {
        self.local.len() + self.imported.len()
    }

    pub(super) fn push(&mut self, def: Definition) {
        self.local.push(def);
    }

    pub(super) fn reserve_imports(&mut self, count: usize) {
        self.first = self.local.len();
        self.imported.reserve_exact(count);
    }

    pub(super) fn import(&mut self, header: Header) -> DefId {
        debug_assert_eq!(self.first, self.local.len());
        let def = DefId::new(self.len());
        self.imported.push(header);
        def
    }

    pub(super) fn header(&mut self, def: DefId) -> &mut Header {
        &mut self.imported[def.index() - self.first]
    }

    pub(super) fn get(&self, index: usize) -> Option<Definition> {
        (index < self.len()).then(|| self.at(index))
    }

    #[inline]
    pub(super) fn at(&self, index: usize) -> Definition {
        if self.imported.is_empty() || index < self.first {
            return self.local[index];
        }
        if let Some(header) = self.imported.get(index - self.first) {
            return header.definition();
        }
        self.local[index - self.imported.len()]
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = Definition> + '_ {
        let (prefix, rest) = self.local.split_at(self.first);
        prefix
            .iter()
            .copied()
            .chain(self.imported.iter().copied().map(Header::definition))
            .chain(rest.iter().copied())
    }

    pub(super) fn locals(&self) -> impl Iterator<Item = (usize, &Definition)> + '_ {
        let (prefix, rest) = self.local.split_at(self.first);
        prefix
            .iter()
            .enumerate()
            .chain((self.first + self.imported.len()..).zip(rest))
    }
}
