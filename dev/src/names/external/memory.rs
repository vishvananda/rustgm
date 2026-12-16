use super::{DefId, Graph, Kind, Namespace, Resolver, ScopeId, Site};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::names) enum MemoryOp {
    Read,
    Write,
    ReadUnaligned,
    WriteUnaligned,
    ReadVolatile,
    WriteVolatile,
    WriteNontemporal,
    CopyNonoverlapping,
    Copy,
    WriteBytes,
    SwapNonoverlapping,
}

impl MemoryOp {
    const ALL: [Self; 9] = [
        Self::ReadVolatile,
        Self::WriteVolatile,
        Self::Read,
        Self::Write,
        Self::ReadUnaligned,
        Self::WriteUnaligned,
        Self::CopyNonoverlapping,
        Self::Copy,
        Self::WriteBytes,
    ];

    pub(in crate::names) fn name(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::ReadUnaligned => "read_unaligned",
            Self::WriteUnaligned => "write_unaligned",
            Self::ReadVolatile => "read_volatile",
            Self::WriteVolatile => "write_volatile",
            Self::CopyNonoverlapping => "copy_nonoverlapping",
            Self::Copy => "copy",
            Self::WriteBytes => "write_bytes",
            Self::WriteNontemporal => "nontemporal_store",
            Self::SwapNonoverlapping => "typed_swap_nonoverlapping",
        }
    }

    pub(in crate::names) fn volatile(self) -> bool {
        matches!(self, Self::ReadVolatile | Self::WriteVolatile)
    }

    pub(in crate::names) fn runtime_only(self) -> bool {
        self.volatile() || self == Self::WriteNontemporal
    }
}

pub(in crate::names) struct MemoryHeader {
    pub(in crate::names) declarations: [(DefId, DefId, MemoryOp); 9],
    pub(in crate::names) source: Site,
    members: ScopeId,
    source_visible: bool,
}

impl Resolver {
    pub(in crate::names) fn declare_memory_builtins(&mut self, source: Site) {
        if self.graph.memory.is_none() {
            let members = self.synthetic_scope();
            self.define_memory(members, source, false);
        }
    }

    pub(super) fn memory_module(&mut self, library: ScopeId, source: Site) {
        use Namespace::Type;
        if let Some(header) = &mut self.graph.memory {
            if !header.source_visible {
                header.source_visible = true;
                header.source = source;
                let members = header.members;
                self.synthetic(library, Type, Kind::Module, "ptr", Some(members));
            }
            return;
        }
        let members = self.synthetic_scope();
        self.synthetic(library, Type, Kind::Module, "ptr", Some(members));
        self.define_memory(members, source, true);
    }

    fn define_memory(&mut self, members: ScopeId, source: Site, source_visible: bool) {
        use Namespace::{Type, Value};
        let declarations = MemoryOp::ALL.map(|operation| {
            let parameters = self.synthetic_scope();
            let def = self.synthetic(members, Value, Kind::Function, operation.name(), None);
            let element = self.synthetic(parameters, Type, Kind::Generic, "T", None);
            (def, element, operation)
        });
        self.graph.memory = Some(Box::new(MemoryHeader {
            declarations,
            source,
            members,
            source_visible,
        }));
    }
}

impl Graph {
    pub(in crate::names) fn has_source_memory(&self) -> bool {
        self.memory
            .as_ref()
            .is_some_and(|header| header.source_visible)
    }

    pub(in crate::names) fn memory_op(&self, def: DefId) -> Option<MemoryOp> {
        self.builtin_memory_op(def)
            .or_else(|| self.source_intrinsic(def)?.memory())
    }

    fn builtin_memory_op(&self, def: DefId) -> Option<MemoryOp> {
        let header = self.memory.as_ref()?;
        let first = header.declarations[0].0.index();
        let entry = header
            .declarations
            .get(def.index().checked_sub(first)? / 2)?;
        (entry.0 == def).then_some(entry.2)
    }

    pub(in crate::names) fn memory_builtin_ordinal(&self, def: DefId) -> Option<u32> {
        let header = self.memory.as_ref()?;
        let ordinal = def.index().checked_sub(header.declarations[0].0.index())?;
        (ordinal < header.declarations.len() * 2).then_some(u32::try_from(ordinal).ok()?)
    }

    pub(in crate::names) fn memory_builtin_definition(&self, ordinal: u32) -> Option<DefId> {
        let (function, parameter, _) = *self
            .memory
            .as_ref()?
            .declarations
            .get(ordinal as usize / 2)?;
        Some(if ordinal.is_multiple_of(2) {
            function
        } else {
            parameter
        })
    }
}
