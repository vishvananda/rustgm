use super::{
    Arc, DefId, Graph, ItemRef, Kind, MetadataInputs, Range, Reader, WireResult, Writer, types,
};
use crate::names::metadata::wire_index;

// Outer type constructors are stable across consumers. Related types
// within a bucket still use the existing application matcher.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(in crate::names) enum ImplHead<I = DefId> {
    Blanket,
    Nominal(I),
    Primitive(u8),
    Never,
    Reference(bool),
    Pointer(bool),
    Array,
    Slice,
    Tuple,
    Callable,
    Object,
}

impl<I> ImplHead<I> {
    pub(in crate::names) fn map<J>(self, nominal: impl FnOnce(I) -> J) -> ImplHead<J> {
        match self {
            Self::Blanket => ImplHead::Blanket,
            Self::Nominal(item) => ImplHead::Nominal(nominal(item)),
            Self::Primitive(index) => ImplHead::Primitive(index),
            Self::Never => ImplHead::Never,
            Self::Reference(mutable) => ImplHead::Reference(mutable),
            Self::Pointer(mutable) => ImplHead::Pointer(mutable),
            Self::Array => ImplHead::Array,
            Self::Slice => ImplHead::Slice,
            Self::Tuple => ImplHead::Tuple,
            Self::Callable => ImplHead::Callable,
            Self::Object => ImplHead::Object,
        }
    }
}

impl ImplHead<ItemRef> {
    pub(in crate::names) fn write(self, out: &mut Writer) {
        match self {
            Self::Blanket => out.byte(0),
            Self::Nominal(def) => {
                out.byte(1);
                def.write(out);
            }
            Self::Primitive(primitive) => {
                out.byte(2);
                out.byte(primitive);
            }
            Self::Never => out.byte(3),
            Self::Reference(mutable) => {
                out.byte(4);
                out.byte(mutable.into());
            }
            Self::Pointer(mutable) => {
                out.byte(5);
                out.byte(mutable.into());
            }
            Self::Array => out.byte(6),
            Self::Slice => out.byte(7),
            Self::Tuple => out.byte(8),
            Self::Callable => out.byte(9),
            Self::Object => out.byte(10),
        }
    }

    fn read(row: &mut Reader<'_>) -> WireResult<Self> {
        Ok(match row.byte()? {
            0 => Self::Blanket,
            1 => Self::Nominal(ItemRef::read(row)?),
            2 => {
                let primitive = row.byte()?;
                if primitive as usize >= types::METADATA_PRIMITIVES {
                    return Err("metadata impl primitive index out of bounds");
                }
                Self::Primitive(primitive)
            }
            3 => Self::Never,
            4 => Self::Reference(row.boolean()?),
            5 => Self::Pointer(row.boolean()?),
            6 => Self::Array,
            7 => Self::Slice,
            8 => Self::Tuple,
            9 => Self::Callable,
            10 => Self::Object,
            _ => return Err("invalid metadata impl head"),
        })
    }
}

pub(in crate::names) struct ImplRow {
    pub(in crate::names) definition: DefId,
    pub(in crate::names) head: ImplHead,
    pub(in crate::names) owner: DefId,
    pub(in crate::names) krate: u32,
    pub(in crate::names) bytes: Range<u32>,
}

impl MetadataInputs {
    pub(super) fn index_implementations(&mut self, graph: &Graph) -> WireResult<()> {
        let mut rows = Vec::new();
        for krate in 0..self.artifacts.len() {
            let artifact = &self.artifacts[krate];
            let mut owners = vec![false; artifact.definitions.len()];
            let mut previous = None;
            let indexed = artifact.spellings.is_some();
            for range in &artifact.implementations {
                let mut row = artifact.row(range);
                let item = ItemRef::read(&mut row)?;
                let definition = self.reference(graph, artifact, item)?;
                if graph.def(definition).kind != Kind::Trait
                    && graph.auto_marker(definition).is_none()
                {
                    return Err("invalid metadata impl trait");
                }
                let key = ImplHead::read(&mut row)?;
                if indexed
                    && previous
                        .replace((item, key))
                        .is_some_and(|last| last >= (item, key))
                {
                    return Err("invalid metadata impl bucket order");
                }
                let nominal = if let ImplHead::Nominal(item) = key {
                    let def = self.reference(graph, artifact, item)?;
                    if !matches!(graph.def(def).kind, Kind::Struct | Kind::Enum) {
                        return Err("invalid metadata impl nominal head");
                    }
                    Some(def)
                } else {
                    None
                };
                let head = key.map(|_| nominal.unwrap());
                let count = if indexed { row.compact_count(2)? } else { 1 };
                if count == 0 {
                    return Err("empty metadata impl bucket");
                }
                let mut last = 0u32;
                for _ in 0..count {
                    let ordinal = if indexed {
                        let delta = row.compact_word()?;
                        if delta == 0 {
                            return Err("invalid metadata impl owner order");
                        }
                        last = last
                            .checked_add(delta)
                            .ok_or("metadata impl owner index out of bounds")?;
                        last
                    } else {
                        row.word()?
                    };
                    let seen = owners
                        .get_mut(ordinal as usize)
                        .ok_or("metadata impl owner index out of bounds")?;
                    let owner = artifact.def(ordinal as usize);
                    if graph.def(owner).kind != Kind::SelfType || std::mem::replace(seen, true) {
                        return Err("invalid or duplicate metadata impl owner");
                    }
                    let length = if indexed {
                        row.compact_word()? as usize
                    } else {
                        row.remaining().len()
                    };
                    let start = range.start + wire_index(row.position())?;
                    row.take(length)?;
                    rows.push(ImplRow {
                        definition,
                        head,
                        owner,
                        krate: wire_index(krate)?,
                        bytes: start..start + wire_index(length)?,
                    });
                }
                row.finish()?;
            }
            if let Some(data) = Arc::get_mut(&mut self.artifacts[krate].data) {
                data.implementations = Vec::new();
            }
        }
        // Dependency rebasing can change the order of foreign traits and
        // nominal heads. A standalone source provider is already ordered.
        let key = |row: &ImplRow| (row.definition, row.head, row.owner);
        if !rows.is_sorted_by_key(key) {
            rows.sort_unstable_by_key(key);
        }
        self.implementations = rows;
        Ok(())
    }

    pub(in crate::names) fn implementations(&self) -> &[ImplRow] {
        &self.implementations
    }

    pub(in crate::names) fn impl_candidates(
        &self,
        definition: DefId,
        subject: Option<ImplHead>,
    ) -> [&[ImplRow]; 2] {
        let rows = &self.implementations;
        let first = rows.partition_point(|row| row.definition < definition);
        let rows = &rows[first..];
        let end = rows.partition_point(|row| row.definition == definition);
        let rows = &rows[..end];
        let Some(head) = subject else {
            return [rows, &[]];
        };
        let blanket = rows.partition_point(|row| row.head == ImplHead::Blanket);
        if head == ImplHead::Blanket {
            return [&rows[..blanket], &[]];
        }
        let first = rows.partition_point(|row| row.head < head);
        let end = rows.partition_point(|row| row.head <= head);
        [&rows[..blanket], &rows[first..end]]
    }
}
