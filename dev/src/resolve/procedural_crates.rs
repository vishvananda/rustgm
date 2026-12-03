//! A procedural-macro crate named by its interface: an extern crate root
//! whose only members are its entries, in the macro namespace.
//!
//! rustc gives such a crate no other items: its functions are not callable
//! from the target, and the target sees exactly the table's macros.
use super::{
    model::{Access, Binding, DefId, DefKind, Definition, Namespace, Origin},
    package::{Error, ModuleId},
};
use crate::expand::procedural::Interface;
use crate::support::source::FileId;

impl super::index::Resolver<'_> {
    /// Bind `alias` in the extern prelude to a new crate root, and each entry
    /// at that root. Returns the entries' definitions in table order. In a
    /// whole-graph session the alias belongs to the final guest's prelude.
    pub(crate) fn procedural_crate(
        &mut self,
        alias: &str,
        interface: &Interface,
    ) -> Result<Vec<DefId>, Error> {
        let error = |message: &'static str| Error::at(FileId(0), 0, message);
        let scope = self.new_scope(None, ModuleId(0), true)?;
        let name = self
            .package
            .names
            .intern(&interface.crate_name)
            .map_err(|message| Error::at(FileId(0), 0, message))?;
        let root = self.push_definition(Definition {
            name,
            namespace: Namespace::Type,
            kind: DefKind::Module,
            scope,
            node: None,
            access: Access::Public,
            members: Some(scope),
        })?;
        let mut entries = Vec::with_capacity(interface.entries.len());
        for entry in &interface.entries {
            let name = self
                .package
                .names
                .intern(&entry.name)
                .map_err(|message| Error::at(FileId(0), 0, message))?;
            let definition = self.push_definition(Definition {
                name,
                namespace: Namespace::Macro,
                kind: DefKind::Macro,
                scope,
                node: None,
                access: Access::Public,
                members: None,
            })?;
            let previous = self
                .facts
                .bindings
                .insert(scope, name, Namespace::Macro, public(definition))
                .map_err(error)?;
            if previous.is_some() {
                return Err(error("procedural-macro crate exports one name twice"));
            }
            entries.push(definition);
        }
        let alias = self
            .package
            .names
            .intern(alias)
            .map_err(|message| Error::at(FileId(0), 0, message))?;
        if self
            .facts
            .procedural_roots
            .iter()
            .any(|&(name, _)| name == alias)
        {
            return Err(error("two procedural-macro crates share one alias"));
        }
        // A whole-graph session's final guest is the crate the macros serve;
        // its extern prelude is built when it is entered.
        if self.package.has_guests() {
            self.facts.procedural_roots.push((alias, root));
            return Ok(entries);
        }
        let external = if let Some(scope) = self.facts.extern_scope {
            scope
        } else {
            let scope = self.new_scope(None, ModuleId(0), true)?;
            self.facts.extern_scope = Some(scope);
            scope
        };
        let previous = self
            .facts
            .bindings
            .insert(external, alias, Namespace::Type, public(root))
            .map_err(error)?;
        if previous.is_some() {
            return Err(error("procedural-macro crate alias names another crate"));
        }
        Ok(entries)
    }
    fn push_definition(&mut self, definition: Definition) -> Result<DefId, Error> {
        let id = DefId(
            u32::try_from(self.facts.definitions.len())
                .map_err(|_| Error::at(FileId(0), 0, "too many procedural definitions"))?,
        );
        self.facts.definitions.push(definition);
        Ok(id)
    }
}

const fn public(target: DefId) -> Binding {
    Binding {
        target,
        access: Access::Public,
        origin: Origin::Direct,
        ambiguous: false,
    }
}
