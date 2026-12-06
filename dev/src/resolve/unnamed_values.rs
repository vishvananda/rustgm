//! Unnamed source owners keep declaration identity without a lookup binding.
use super::{DefId, DefKind, Definition, Error, FileId, Namespace, Resolver};
use crate::{
    resolve::model::{Resolution, ScopeDeclaration},
    syntax::{
        ast::{Kind, NodeId},
        item::ItemKind,
    },
};

impl Resolution {
    pub(crate) fn async_block(&self, module: super::ModuleId, node: NodeId) -> Option<DefId> {
        let scope = *self.node_scopes.get(&(module, node))?;
        match self.scopes.get(scope.0 as usize)?.declaration {
            ScopeDeclaration::AsyncBlock(definition) => Some(definition),
            _ => None,
        }
    }
}

impl Resolver<'_> {
    pub(super) fn reserve_async_block(
        &mut self,
        context: super::Context,
        node: crate::syntax::ast::NodeId,
        scope: super::ScopeId,
    ) -> Result<(), Error> {
        let key = super::NodeKey {
            file: context.file,
            node,
        };
        let definition = Definition {
            name: self
                .package
                .names
                .intern("_")
                .map_err(|message| self.error(context, node, message))?,
            namespace: Namespace::Value,
            kind: DefKind::AsyncBlock,
            scope,
            node: Some(key),
            access: super::Access::Within(context.module),
            members: None,
        };
        let id = DefId(
            u32::try_from(self.facts.definitions.len())
                .map_err(|_| self.error(context, node, "too many definitions"))?,
        );
        self.facts.definitions.push(definition);
        self.facts.scopes[scope.0 as usize].declaration = ScopeDeclaration::AsyncBlock(id);
        Ok(())
    }

    pub(in crate::resolve) fn unnamed_constant(
        &self,
        definition: &Definition,
    ) -> Result<bool, Error> {
        if definition.kind != DefKind::Const
            || definition.namespace != Namespace::Value
            || self.package.names.get(definition.name) != "_"
        {
            return Ok(false);
        }
        let invalid = || Error::at(FileId(0), 0, "unnamed constant lost its actual source item");
        let key = definition.node.ok_or_else(invalid)?;
        let scope = self
            .facts
            .scopes
            .get(definition.scope.0 as usize)
            .ok_or_else(invalid)?;
        let unit = self
            .package
            .units
            .get(key.file.0 as usize)
            .ok_or_else(invalid)?;
        let Kind::Item(index) = unit
            .configured
            .ast
            .nodes
            .get(key.node.get() as usize)
            .ok_or_else(invalid)?
            .kind
        else {
            return Err(invalid());
        };
        let item = unit
            .configured
            .ast
            .items
            .get(index as usize)
            .ok_or_else(invalid)?;
        if scope.associated
            || !matches!(item.kind, ItemKind::Const { .. })
            || item
                .name
                .is_none_or(|name| unit.spelling(name).ok() != Some("_"))
            || unit.configured.active.get(key.node.get() as usize) != Some(&true)
        {
            return Err(invalid());
        }
        Ok(true)
    }

    pub(super) fn retain_unnamed_constant(
        &mut self,
        definition: Definition,
    ) -> Result<DefId, Error> {
        if !self.unnamed_constant(&definition)? {
            return Err(Error::at(
                FileId(0),
                0,
                "unnameable declaration is not a free constant",
            ));
        }
        let id = DefId(
            u32::try_from(self.facts.definitions.len())
                .map_err(|_| Error::at(FileId(0), 0, "too many definitions"))?,
        );
        self.facts.definitions.push(definition);
        Ok(id)
    }
}
