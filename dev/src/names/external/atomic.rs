use super::{DefId, Graph, Kind, Namespace, Resolver, ScopeId, Site, VariantHeader};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::names) enum AtomicOp {
    Load,
    Store,
    Swap,
    FetchAdd,
    CompareExchange,
    CompareExchangeWeak,
    FetchSub,
    FetchAnd,
    FetchOr,
    FetchXor,
    FetchNand,
    FetchMin,
    FetchMax,
}

impl AtomicOp {
    pub(in crate::names) const LOWIR_ORDER: [u8; 5] = [0, 3, 2, 4, 5];

    const ALL: [Self; 13] = [
        Self::Load,
        Self::Store,
        Self::Swap,
        Self::FetchAdd,
        Self::CompareExchange,
        Self::CompareExchangeWeak,
        Self::FetchSub,
        Self::FetchAnd,
        Self::FetchOr,
        Self::FetchXor,
        Self::FetchNand,
        Self::FetchMin,
        Self::FetchMax,
    ];

    pub(in crate::names) fn name(self) -> &'static str {
        match self {
            Self::Load => "load",
            Self::Store => "store",
            Self::Swap => "swap",
            Self::FetchAdd => "fetch_add",
            Self::CompareExchange => "compare_exchange",
            Self::CompareExchangeWeak => "compare_exchange_weak",
            Self::FetchSub => "fetch_sub",
            Self::FetchAnd => "fetch_and",
            Self::FetchOr => "fetch_or",
            Self::FetchXor => "fetch_xor",
            Self::FetchNand => "fetch_nand",
            Self::FetchMin => "fetch_min",
            Self::FetchMax => "fetch_max",
        }
    }

    pub(in crate::names) fn valid_order(self, ordering: usize, failure: bool) -> bool {
        if failure || self == Self::Load {
            matches!(ordering, 0 | 2 | 4)
        } else if self == Self::Store {
            matches!(ordering, 0 | 1 | 4)
        } else {
            ordering < 5
        }
    }

    pub(in crate::names) fn exchange(self) -> bool {
        matches!(self, Self::CompareExchange | Self::CompareExchangeWeak)
    }
}

pub(in crate::names) struct AtomicOrdering {
    pub(in crate::names) module: ScopeId,
    pub(in crate::names) definition: DefId,
    pub(in crate::names) variants: [VariantHeader; 5],
    pub(in crate::names) source: Site,
}

pub(in crate::names) struct AtomicHeader {
    pub(in crate::names) storage: DefId,
    pub(in crate::names) new: DefId,
    pub(in crate::names) new_ordinal: usize,
    pub(in crate::names) methods: [(DefId, AtomicOp); 13],
    pub(in crate::names) result: DefId,
    pub(in crate::names) source: Site,
}

impl Resolver {
    pub(in crate::names) fn declare_atomic_builtins(&mut self, source: Site, storage: bool) {
        self.atomic_module(source, storage);
    }

    pub(in crate::names) fn declare_result_builtin(&mut self, source: Site) {
        let library = self.init_library();
        let result = self.result_header(library);
        self.graph
            .external_result
            .get_or_insert_with(|| Box::new((result, source)));
    }

    pub(super) fn atomic_module(&mut self, source: Site, storage: bool) {
        use Namespace::{Type, Value};

        if self.graph.atomic.is_some() || !storage && self.graph.atomic_ordering.is_some() {
            return;
        }

        let library = self.init_library();
        let module = if let Some(ordering) = &self.graph.atomic_ordering {
            ordering.module
        } else {
            let sync = self.synthetic_scope();
            let atomic = self.synthetic_scope();
            self.synthetic(library, Type, Kind::Module, "sync", Some(sync));
            self.synthetic(sync, Type, Kind::Module, "atomic", Some(atomic));
            atomic
        };
        let storage = storage.then(|| {
            let members = self.synthetic_scope();
            let storage = self.synthetic(module, Type, Kind::Struct, "AtomicU32", Some(members));
            let new = self.synthetic(members, Value, Kind::Function, "new", None);
            (members, storage, new, self.prelude_declaration_number(new))
        });
        if self.graph.atomic_ordering.is_none() {
            let members = self.synthetic_scope();
            let definition = self.synthetic(module, Type, Kind::Enum, "Ordering", Some(members));
            let variants = ["Relaxed", "Release", "Acquire", "AcqRel", "SeqCst"]
                .map(|name| self.synthetic_variant(members, name));
            self.graph.atomic_ordering = Some(Box::new(AtomicOrdering {
                module,
                definition,
                variants,
                source,
            }));
        }
        if let Some((members, storage, new, new_ordinal)) = storage {
            let result = self.result_header(library);
            self.graph
                .external_result
                .get_or_insert_with(|| Box::new((result, source)));
            let methods = AtomicOp::ALL.map(|op| {
                (
                    self.synthetic(members, Value, Kind::Function, op.name(), None),
                    op,
                )
            });
            self.graph.atomic = Some(Box::new(AtomicHeader {
                storage,
                new,
                new_ordinal,
                methods,
                source,
                result: result.definition,
            }));
        }
    }
}

impl Graph {
    pub(in crate::names) const ATOMIC_ORDERING_LEN: u32 = 11;
    const ATOMIC_METHOD_BASE: u32 = Self::ATOMIC_ORDERING_LEN + 2;

    pub(in crate::names) fn atomic_constructor(&self, def: DefId) -> Option<DefId> {
        self.atomic
            .as_deref()
            .filter(|atomic| def == atomic.new)
            .map(|atomic| atomic.storage)
    }

    pub(in crate::names) fn atomic_op(&self, def: DefId) -> Option<AtomicOp> {
        let methods = &self.atomic.as_ref()?.methods;
        let entry = methods.get(def.index().checked_sub(methods[0].0.index())?)?;
        debug_assert_eq!(entry.0, def);
        Some(entry.1)
    }

    pub(in crate::names) fn atomic_builtin_ordinal(&self, def: DefId) -> Option<u32> {
        let ordering = self.atomic_ordering.as_deref()?;
        if let Some(index) = def.index().checked_sub(ordering.definition.index())
            && index < Self::ATOMIC_ORDERING_LEN as usize
        {
            return u32::try_from(index).ok();
        }
        let atomic = self.atomic.as_deref()?;
        if def == atomic.storage || def == atomic.new {
            return Some(Self::ATOMIC_ORDERING_LEN + u32::from(def == atomic.new));
        }
        let index = def.index().checked_sub(atomic.methods[0].0.index())?;
        (index < atomic.methods.len()).then_some(())?;
        Self::ATOMIC_METHOD_BASE.checked_add(u32::try_from(index).ok()?)
    }

    pub(in crate::names) fn atomic_builtin_definition(&self, ordinal: u32) -> Option<DefId> {
        let ordering = self.atomic_ordering.as_deref()?;
        if ordinal == 0 {
            return Some(ordering.definition);
        }
        if ordinal < Self::ATOMIC_ORDERING_LEN {
            let variant = ordering.variants[((ordinal - 1) / 2) as usize];
            return Some(if ordinal % 2 == 1 {
                variant.value
            } else {
                variant.type_
            });
        }
        let atomic = self.atomic.as_deref()?;
        if ordinal < Self::ATOMIC_METHOD_BASE {
            return Some(if ordinal == Self::ATOMIC_ORDERING_LEN {
                atomic.storage
            } else {
                atomic.new
            });
        }
        atomic
            .methods
            .get((ordinal - Self::ATOMIC_METHOD_BASE) as usize)
            .map(|&(def, _)| def)
    }

    pub(in crate::names) fn result_builtin_ordinal(&self, def: DefId) -> Option<u32> {
        let (result, _) = self.external_result.as_deref()?;
        let index = def.index().checked_sub(result.definition.index())?;
        u32::try_from(index).ok().filter(|&ordinal| ordinal < 7)
    }

    pub(in crate::names) fn result_builtin_definition(&self, ordinal: u32) -> Option<DefId> {
        let (result, _) = self.external_result.as_deref()?;
        match ordinal {
            0 => Some(result.definition),
            1..=2 => Some(result.parameters[(ordinal - 1) as usize]),
            3..=6 => {
                let variant = result.variants[((ordinal - 3) / 2) as usize];
                Some(if ordinal % 2 == 1 {
                    variant.value
                } else {
                    variant.type_
                })
            }
            _ => None,
        }
    }
}
