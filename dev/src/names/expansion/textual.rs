use super::ExpandResult;
use super::history::History;
use super::{HashMap, MacroId, NameId};
use crate::source::Missing;

#[derive(Clone, Copy, Default)]
pub(super) struct Snapshot {
    scope: u32,
    at: u32,
}

struct Region {
    parent: Snapshot,
    imported: Option<Box<MacroUse>>,
    block: bool,
    temporary: bool,
}

#[derive(Default)]
struct MacroUse {
    names: Vec<NameId>,
    exit: Option<u32>,
}

pub(super) struct Textual {
    head: u32,
    time: u32,
    scopes: Vec<Region>,
    bindings: HashMap<(u32, NameId), History<MacroId>>,
}

impl Default for Textual {
    fn default() -> Self {
        Self {
            head: 0,
            time: 0,
            bindings: HashMap::default(),
            scopes: vec![Region {
                parent: Snapshot::default(),
                imported: None,
                block: false,
                temporary: false,
            }],
        }
    }
}

impl Textual {
    pub(super) fn snapshot(&self) -> Snapshot {
        Snapshot {
            scope: self.head,
            at: self.time,
        }
    }

    pub(super) fn invocation(&mut self) -> Snapshot {
        self.time += 1;
        self.snapshot()
    }

    pub(super) fn reachable_scopes(&self) -> impl Iterator<Item = u32> + '_ {
        std::iter::successors(Some(self.head), |&scope| {
            (scope != 0).then_some(self.scopes[scope as usize].parent.scope)
        })
    }

    pub(super) fn enter(&mut self, block: bool, imported: bool) -> ExpandResult<()> {
        self.push(
            Snapshot {
                scope: self.head,
                at: u32::MAX,
            },
            block,
            imported,
        )?;
        Ok(())
    }

    pub(super) fn enter_at(&mut self, parent: Snapshot) -> ExpandResult<u32> {
        let block = self.scopes[parent.scope as usize].block;
        let previous = self.push(parent, block, false)?;
        self.scopes[self.head as usize].temporary = true;
        Ok(previous)
    }

    fn push(&mut self, parent: Snapshot, block: bool, imported: bool) -> ExpandResult<u32> {
        let previous = self.head;
        self.head = u32::try_from(self.scopes.len())?;
        self.scopes.push(Region {
            parent,
            imported: imported.then(Box::default),
            block,
            temporary: false,
        });
        Ok(previous)
    }

    pub(super) fn local_scopes(&self) -> impl Iterator<Item = u32> + '_ {
        self.local_scopes_at(self.snapshot())
    }

    pub(super) fn local_scopes_at(&self, snapshot: Snapshot) -> impl Iterator<Item = u32> + '_ {
        std::iter::successors(Some(snapshot.scope), |&scope| {
            let region = &self.scopes[scope as usize];
            region.block.then_some(region.parent.scope)
        })
        .filter(|&scope| {
            let region = &self.scopes[scope as usize];
            region.block && !region.temporary
        })
    }

    pub(super) fn restore(&mut self, head: u32) {
        self.head = head;
    }

    pub(super) fn exit(&mut self, mut wake: impl FnMut(u32, NameId)) -> ExpandResult<()> {
        let scope = self.head;
        let region = &mut self.scopes[self.head as usize];
        self.head = region.parent.scope;
        if let Some(imports) = &mut region.imported {
            self.time += 1;
            imports.exit = Some(self.time);
            for name in std::mem::take(&mut imports.names) {
                let selected = self
                    .bindings
                    .get(&(scope, name))
                    .and_then(|history| history.at(u32::MAX))
                    .ok_or(Missing("imported textual macro binding"))?;
                self.bind(self.head, self.time, name, selected, &mut wake)?;
            }
        }
        Ok(())
    }

    pub(super) fn insert(
        &mut self,
        name: NameId,
        id: MacroId,
        mut wake: impl FnMut(u32, NameId),
    ) -> ExpandResult<()> {
        self.time += 1;
        self.bind(self.head, self.time, name, id, &mut wake)
    }

    fn bind(
        &mut self,
        mut scope: u32,
        mut at: u32,
        name: NameId,
        mut selected: MacroId,
        wake: &mut impl FnMut(u32, NameId),
    ) -> ExpandResult<()> {
        use std::collections::hash_map::Entry;
        loop {
            let region = &mut self.scopes[scope as usize];
            let history = match self.bindings.entry((scope, name)) {
                Entry::Occupied(entry) => {
                    let history = entry.into_mut();
                    history.insert(at, selected);
                    history
                }
                Entry::Vacant(entry) => {
                    if let Some(import) = &mut region.imported
                        && import.exit.is_none()
                    {
                        import.names.push(name);
                    }
                    entry.insert(History::First(at, selected))
                }
            };
            wake(scope, name);
            if region.temporary {
                let mut original = region.parent;
                while self.scopes[original.scope as usize].temporary {
                    let parent = self.scopes[original.scope as usize].parent;
                    original = Snapshot {
                        scope: parent.scope,
                        at: original.at.min(parent.at),
                    };
                }
                scope = original.scope;
                at = original.at;
            } else if let Some(exit) = region.imported.as_ref().and_then(|import| import.exit) {
                // A deferred definition escapes at the module's lexical exit.
                selected = history
                    .at(u32::MAX)
                    .ok_or(Missing("deferred textual macro binding"))?;
                scope = region.parent.scope;
                at = exit;
            } else {
                return Ok(());
            }
        }
    }

    pub(super) fn get(&self, name: NameId) -> Option<MacroId> {
        self.find(self.snapshot(), name, |_| true).map(|(id, _)| id)
    }

    pub(super) fn find(
        &self,
        mut snapshot: Snapshot,
        name: NameId,
        mut matches: impl FnMut(MacroId) -> bool,
    ) -> Option<(MacroId, u32)> {
        loop {
            if let Some(id) = self
                .bindings
                .get(&(snapshot.scope, name))
                .and_then(|history| history.find(snapshot.at, &mut matches))
            {
                return Some((id, snapshot.scope));
            }
            if snapshot.scope == 0 {
                return None;
            }
            let parent = self.scopes[snapshot.scope as usize].parent;
            snapshot = Snapshot {
                scope: parent.scope,
                at: snapshot.at.min(parent.at),
            };
        }
    }
}
