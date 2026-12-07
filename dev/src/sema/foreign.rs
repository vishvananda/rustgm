//! Canonical foreign records keep storage, bodies and const permissions separate.
mod handler_linkage;
mod prepared_functions;
use crate::support::hash::HashMap;
use crate::{
    resolve::model::DefId,
    support::linkage::{Linkage, Naming, SymbolNameId, SymbolNames},
    syntax::item::Safety,
    types::TypeId,
};
pub(crate) use prepared_functions::PreparedFunctions;

/// A source declaration's asserted foreign memory effect. No call permission.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MemoryEffect {
    Const,
    Pure,
}
impl MemoryEffect {
    pub(super) const fn feature(self) -> &'static str {
        match self {
            Self::Const => "ffi_const",
            Self::Pure => "ffi_pure",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Function {
    pub signature: TypeId,
    pub safety: Safety,
    pub naming: Naming,
    pub linkage: Linkage,
}
/// A foreign static whose source storage contains a weak symbol's address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WeakStatic {
    Data,
    Function(TypeId),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Global {
    pub ty: TypeId,
    pub mutable: bool,
    pub safety: Safety,
    pub naming: Naming,
    pub linkage: Linkage,
    pub weak: Option<WeakStatic>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item {
    Function(Function),
    Global(Global),
}
impl Item {
    fn descriptor(self) -> (Naming, Linkage) {
        match self {
            Self::Function(f) => (f.naming, f.linkage),
            Self::Global(g) => (g.naming, g.linkage),
        }
    }
}
#[derive(Default)]
pub struct Registry {
    names: SymbolNames,
    items: HashMap<DefId, Item>,
    export_names: HashMap<SymbolNameId, DefId>,
    native_links: Option<Box<crate::support::linker_libraries::Plan>>,
}
impl Registry {
    #[must_use]
    pub fn native_links(&self) -> Option<&crate::support::linker_libraries::Plan> {
        self.native_links.as_deref()
    }
    pub(crate) fn add_native_library(
        &mut self,
        library: crate::support::linker_libraries::Library,
    ) -> Result<(), &'static str> {
        self.native_links
            .get_or_insert_with(Box::default)
            .push(library)
    }
    #[must_use]
    pub fn names(&self) -> &SymbolNames {
        &self.names
    }
    pub fn names_mut(&mut self) -> &mut SymbolNames {
        &mut self.names
    }
    #[must_use]
    pub fn function(&self, definition: DefId) -> Option<Function> {
        match self.items.get(&definition)? {
            Item::Function(f) => Some(*f),
            Item::Global(_) => None,
        }
    }
    #[must_use]
    pub fn global(&self, definition: DefId) -> Option<Global> {
        match self.items.get(&definition)? {
            Item::Global(g) => Some(*g),
            Item::Function(_) => None,
        }
    }
    /// The definition that exports the exact symbol `name`, if any.
    pub(crate) fn exporter(&self, name: SymbolNameId) -> Option<DefId> {
        self.export_names.get(&name).copied()
    }
    #[must_use]
    pub fn imports_global(&self, definition: DefId) -> bool {
        self.global(definition)
            .is_some_and(|global| global.linkage == Linkage::Import)
    }
    pub(crate) fn all_exports(
        &self,
        exports_weak_storage: impl Fn(DefId) -> bool,
    ) -> (Vec<DefId>, Vec<DefId>, Vec<DefId>) {
        let (mut functions, mut globals, mut weak_storage) = (Vec::new(), Vec::new(), Vec::new());
        for (&id, &item) in &self.items {
            match item {
                Item::Function(function) if function.linkage == Linkage::Export => {
                    functions.push(id);
                }
                Item::Global(global) if global.linkage == Linkage::Export => {
                    globals.push(id);
                }
                Item::Global(global) if global.weak.is_some() && exports_weak_storage(id) => {
                    weak_storage.push(id);
                }
                _ => {}
            }
        }
        functions.sort_unstable_by_key(|id| id.0);
        globals.sort_unstable_by_key(|id| id.0);
        weak_storage.sort_unstable_by_key(|id| id.0);
        (functions, globals, weak_storage)
    }
    /// Canonical callable export roots in deterministic definition order.
    #[must_use]
    pub fn exports(&self) -> Vec<DefId> {
        self.export_roots(false)
    }
    /// Global export roots remain distinct from callable roots.
    #[must_use]
    pub fn global_exports(&self) -> Vec<DefId> {
        self.export_roots(true)
    }
    fn export_roots(&self, globals: bool) -> Vec<DefId> {
        let mut exports: Vec<_> = self
            .items
            .iter()
            .filter_map(|(&id, &item)| {
                let (_, linkage) = item.descriptor();
                (linkage == Linkage::Export && matches!(item, Item::Global(_)) == globals)
                    .then_some(id)
            })
            .collect();
        exports.sort_unstable_by_key(|id| id.0);
        exports
    }
    /// Register an import with an exact name in this registry's own pool.
    /// # Errors
    /// Rejects invalid symbol bytes, exhausted identities or conflicting declarations.
    pub fn import_function(
        &mut self,
        definition: DefId,
        signature: TypeId,
        safety: Safety,
        spelling: &str,
    ) -> Result<(), &'static str> {
        let naming = Naming::Exact(self.names.intern(spelling)?);
        self.insert_function(
            definition,
            Function {
                signature,
                safety,
                naming,
                linkage: Linkage::Import,
            },
        )
    }
    /// Insert a canonical function. Metadata reinterns exact bytes in this pool.
    /// # Errors
    /// Rejects absent exact names and conflicting declarations or definitions.
    pub fn insert_function(
        &mut self,
        definition: DefId,
        function: Function,
    ) -> Result<(), &'static str> {
        self.insert(definition, Item::Function(function))
    }
    /// Insert canonical storage without inventing an initializer for imports.
    /// # Errors
    /// Rejects absent exact names and conflicting declarations or definitions.
    pub fn insert_global(&mut self, definition: DefId, global: Global) -> Result<(), &'static str> {
        if global.weak.is_some()
            && (global.mutable
                || global.linkage != Linkage::Import
                || !matches!(global.naming, Naming::Exact(_)))
        {
            return Err("weak static requires an immutable exact foreign import");
        }
        self.insert(definition, Item::Global(global))
    }
    fn insert(&mut self, definition: DefId, item: Item) -> Result<(), &'static str> {
        let (naming, linkage) = item.descriptor();
        if let Naming::Exact(id) = naming
            && self.names.get(id).is_none()
        {
            return Err("missing foreign symbol spelling in its owning pool");
        }
        if let Some(previous) = self.items.get(&definition) {
            if previous != &item {
                return Err("conflicting foreign item identity");
            }
            return Ok(());
        }
        if linkage == Linkage::Export
            && let Naming::Exact(name) = naming
        {
            if self
                .export_names
                .get(&name)
                .is_some_and(|&owner| owner != definition)
            {
                return Err("multiple definitions export the same exact symbol");
            }
            self.export_names.insert(name, definition);
        }
        self.items.insert(definition, item);
        Ok(())
    }
}
