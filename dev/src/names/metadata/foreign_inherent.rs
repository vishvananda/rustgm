use super::{
    Access, Artifact, DefId, Exports, Graph, ItemRef, Kind, MetadataInputs, NameId,
    PRIMITIVE_BINDINGS, Reader, WireResult, Writer, item_kind,
};
use crate::names::metadata::wire_index;

pub(in crate::names) const TAG: &[u8; 4] = b"FIM1";

#[derive(Clone, Copy)]
pub(in crate::names) struct Entry {
    pub(in crate::names) head: DefId,
    name: NameId,
    pub(in crate::names) krate: u32,
    pub(in crate::names) member: DefId,
    pub(in crate::names) start: u32,
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<Entry>() == 20);

impl Exports {
    pub(in crate::names) fn write_foreign_inherent_head(
        &mut self,
        graph: &Graph,
        head: DefId,
        out: &mut Writer,
    ) -> WireResult<()> {
        let item = if graph.def(head).kind == Kind::Primitive {
            let ordinal = (0..wire_index(super::super::types::METADATA_PRIMITIVES)?)
                .find(|&ordinal| graph.primitive_definition(ordinal) == Some(head))
                .ok_or("unknown primitive inherent head")?;
            ItemRef {
                krate: PRIMITIVE_BINDINGS,
                ordinal,
            }
        } else {
            self.reference(graph, head)
        };
        item.write(out);
        Ok(())
    }
}

impl Artifact {
    fn foreign_inherent_frame(&self) -> WireResult<Option<Reader<'_>>> {
        let mut row = self.row(&self.definitions[0]);
        if item_kind(row.byte()?)?.0 != Kind::Module {
            return Err("invalid metadata crate root");
        }
        self.name(&mut row)?;
        if !row.remaining().starts_with(TAG) {
            return Ok(None);
        }
        row.take(TAG.len())?;
        Ok(Some(row))
    }

    pub(in crate::names) fn has_foreign_inherent_frame(&self) -> WireResult<bool> {
        Ok(self.foreign_inherent_frame()?.is_some())
    }

    pub(in crate::names) fn finish_foreign_inherent_root(row: &mut Reader<'_>) -> WireResult<()> {
        if row.remaining().starts_with(TAG) {
            // The name graph already indexed and validated these rows.
            row.take(row.remaining().len())?;
        }
        Ok(())
    }
}

impl Entry {
    fn key(&self) -> (NameId, DefId) {
        (self.name, self.head)
    }
}

impl Graph {
    pub(super) fn index_foreign_inherent_members(
        &mut self,
        inputs: &MetadataInputs,
    ) -> WireResult<()> {
        let mut entries = Vec::new();
        for (krate, artifact) in inputs.artifacts().iter().enumerate() {
            if artifact.is_source_provider() {
                continue;
            }
            let Some(mut row) = artifact.foreign_inherent_frame()? else {
                continue;
            };
            self.ensure_primitives();
            let count = row.count(17)?;
            for _ in 0..count {
                let head = ItemRef::read(&mut row)?;
                let head = if head.krate == PRIMITIVE_BINDINGS {
                    self.primitive_definition(head.ordinal)
                        .ok_or("invalid foreign primitive receiver")?
                } else {
                    if head.krate == 0 {
                        return Err("foreign metadata receiver must be imported");
                    }
                    inputs.reference(self, artifact, head)?
                };
                let start = artifact.payload_range(row.remaining())?.start;
                let owner = artifact.read_local_ordinal(&mut row)?;
                let member = artifact.read_local_ordinal(&mut row)?;
                let definition = self.def(member);
                if self.def(owner).kind != Kind::SelfType
                    || definition.kind != Kind::Function
                    || definition.access != Access::PUBLIC
                {
                    return Err("invalid foreign inherent metadata member");
                }
                if row.boolean()?
                    && (row.word()? as usize >= artifact.types.len() || row.word()? > 128)
                {
                    return Err("invalid foreign inherent metadata receiver");
                }
                entries.push(Entry {
                    head,
                    name: definition.name,
                    krate: wire_index(krate)?,
                    member,
                    start,
                });
            }
            row.finish()?;
        }
        if !entries.is_empty() {
            entries.sort_unstable_by_key(|entry| (entry.key(), entry.krate, entry.member));
            self.foreign_inherent_members = Some(entries.into_boxed_slice());
        }
        Ok(())
    }

    pub(in crate::names) fn foreign_inherent_members(&self) -> &[Entry] {
        self.foreign_inherent_members.as_deref().unwrap_or(&[])
    }

    pub(in crate::names) fn foreign_inherent_candidates(
        &self,
        head: DefId,
        name: NameId,
    ) -> &[Entry] {
        let entries = self.foreign_inherent_members();
        let first = entries.partition_point(|entry| entry.key() < (name, head));
        let entries = &entries[first..];
        &entries[..entries.partition_point(|entry| entry.key() == (name, head))]
    }

    pub(in crate::names) fn has_foreign_primitive_name(&self, name: NameId) -> bool {
        let entries = self.foreign_inherent_members();
        let first = entries.partition_point(|entry| entry.name < name);
        entries[first..]
            .iter()
            .take_while(|entry| entry.name == name)
            .any(|entry| self.def(entry.head).kind == Kind::Primitive)
    }
}
