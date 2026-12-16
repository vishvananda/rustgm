use super::{Artifact, DefId, Graph, Kind, NameId, Reader, WireResult};

pub(in crate::names) const TAG: &[u8; 4] = b"PRM1";

pub(in crate::names) struct Entry {
    head: DefId,
    name: NameId,
    start: u32,
}

impl Entry {
    fn key(&self) -> (NameId, DefId) {
        (self.name, self.head)
    }
}

impl Artifact {
    pub(super) fn index_primitive_members(
        &self,
        graph: &Graph,
        row: &mut Reader<'_>,
    ) -> WireResult<Box<[Entry]>> {
        if row.finished() {
            return Ok(Box::default());
        }
        let count = primitive_count(row)?;
        let mut entries = Vec::with_capacity(count);
        for _ in 0..count {
            let start = self.payload_range(row.remaining())?.start;
            let head = graph
                .primitive_definition(u32::from(row.byte()?))
                .ok_or("invalid metadata primitive receiver")?;
            let member = self.read_local_ordinal(row)?;
            let definition = graph.def(member);
            match definition.kind {
                Kind::Const => {}
                Kind::Function => {
                    let owner = self.read_local_ordinal(row)?;
                    if graph.def(owner).kind != Kind::SelfType {
                        return Err("invalid metadata primitive method owner");
                    }
                    if row.boolean()?
                        && (row.word()? as usize >= self.types.len() || row.byte()? > 128)
                    {
                        return Err("invalid metadata primitive method receiver");
                    }
                }
                _ => return Err("invalid metadata primitive member kind"),
            }
            entries.push(Entry {
                head,
                name: definition.name,
                start,
            });
        }
        entries.sort_unstable_by_key(Entry::key);
        if entries
            .windows(2)
            .any(|pair| pair[0].key() == pair[1].key())
        {
            return Err("duplicate metadata primitive member");
        }
        Ok(entries.into_boxed_slice())
    }

    pub(in crate::names) fn read_local_ordinal(&self, row: &mut Reader<'_>) -> WireResult<DefId> {
        let ordinal = row.word()? as usize;
        if ordinal == 0 || ordinal >= self.definitions.len() {
            return Err("invalid metadata primitive member ordinal");
        }
        Ok(self.def(ordinal))
    }

    pub(in crate::names) fn primitive_member_row(&self, start: u32) -> Reader<'_> {
        Reader::new(&self.bytes[start as usize..self.definitions[0].end as usize])
    }

    pub(in crate::names) fn finish_source_root(
        &self,
        row: &mut Reader<'_>,
        graph: &Graph,
    ) -> WireResult<()> {
        if row.finished() {
            return Ok(());
        }
        if graph.source_inherent_root() == Some(self.def(0)) {
            // The selected provider's root was checked when building its index.
            row.take(row.remaining().len())?;
        } else {
            self.index_primitive_members(graph, row)?;
        }
        Ok(())
    }
}

fn primitive_count(row: &mut Reader<'_>) -> WireResult<usize> {
    if row.take(TAG.len())? != TAG {
        return Err("unknown metadata inherent member frame");
    }
    row.count(5)
}

impl Graph {
    pub(in crate::names) fn primitive_member(
        &self,
        head: DefId,
        name: NameId,
    ) -> Option<(DefId, u32)> {
        let source = self.source_inherent_members.as_deref()?;
        let index = source
            .primitives
            .binary_search_by_key(&(name, head), Entry::key)
            .ok()?;
        Some((source.root, source.primitives[index].start))
    }

    pub(in crate::names) fn imports_primitive_members(&self) -> bool {
        self.source_inherent_members
            .as_ref()
            .is_some_and(|source| !source.primitives.is_empty())
    }

    pub(in crate::names) fn has_primitive_member_name(&self, name: NameId) -> bool {
        self.source_inherent_members.as_ref().is_some_and(|source| {
            source
                .primitives
                .binary_search_by_key(&name, |entry| entry.name)
                .is_ok()
        })
    }
}
