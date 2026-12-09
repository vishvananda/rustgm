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
        match self.block_declaration(module, node)? {
            ScopeDeclaration::AsyncBlock(definition) => Some(definition),
            _ => None,
        }
    }

    /// The deferred future of an authored async closure has a distinct
    /// declaration from both a plain closure and an authored async block.
    pub(crate) fn async_closure(&self, module: super::ModuleId, node: NodeId) -> Option<DefId> {
        match self.block_declaration(module, node)? {
            ScopeDeclaration::AsyncClosure(definition) => Some(definition),
            _ => None,
        }
    }

    pub(crate) fn generator_block(&self, module: super::ModuleId, node: NodeId) -> Option<DefId> {
        match self.block_declaration(module, node)? {
            ScopeDeclaration::GeneratorBlock(definition) => Some(definition),
            _ => None,
        }
    }

    fn block_declaration(&self, module: super::ModuleId, node: NodeId) -> Option<ScopeDeclaration> {
        let scope = *self.node_scopes.get(&(module, node))?;
        Some(self.scopes.get(scope.0 as usize)?.declaration)
    }
}

impl Resolver<'_> {
    /// Reserve a lexical owner for candidate syntax. Semantic attribute checking
    /// independently grants coroutine authority after name resolution.
    pub(in crate::resolve) fn note_coroutine_candidate(
        &mut self,
        (file, module): (FileId, super::ModuleId),
        owner: NodeId,
        mut target: NodeId,
    ) {
        let unit = self.package.unit(file);
        while let Kind::Attributed { value, .. } = unit.configured.ast.node(target).kind {
            target = value;
        }
        if let Kind::Statement { value, .. } = unit.configured.ast.node(target).kind {
            target = value;
        }
        if !matches!(unit.configured.ast.node(target).kind, Kind::Closure { .. }) {
            return;
        }
        let Some(index) = unit.owner_indices[owner.get() as usize] else {
            return;
        };
        let configured = &unit.configured.owners[index.get() as usize - 1];
        if configured.attributes.clone().any(|effect| {
            let row = &unit.configured.effects[effect];
            let forest = &unit.configured.ast.attributes[row.capture as usize].forest;
            row.attribute.effect == crate::expand::configured::Effect::Keep
                && row.attribute.attribute.name(forest, unit.source.text()) == Some("coroutine")
        }) {
            self.coroutine_candidates
                .get_or_insert_with(Box::default)
                .insert((module, target));
        }
    }

    pub(super) fn reserve_resumable_block(
        &mut self,
        context: super::Context,
        node: NodeId,
        scope: super::ScopeId,
        kind: DefKind,
    ) -> Result<(), Error> {
        let key = super::NodeKey {
            file: context.file,
            node,
        };
        let id = DefId(
            u32::try_from(self.facts.definitions.len())
                .map_err(|_| self.error(context, node, "too many definitions"))?,
        );
        let declaration = match kind {
            DefKind::AsyncBlock
                if matches!(
                    self.kind(context, node),
                    Kind::Closure {
                        asynchronous: true,
                        ..
                    }
                ) =>
            {
                ScopeDeclaration::AsyncClosure(id)
            }
            DefKind::AsyncBlock => ScopeDeclaration::AsyncBlock(id),
            DefKind::GeneratorBlock => ScopeDeclaration::GeneratorBlock(id),
            _ => return Err(self.error(context, node, "invalid resumable block owner")),
        };
        let definition = Definition {
            name: self
                .package
                .names
                .intern("_")
                .map_err(|message| self.error(context, node, message))?,
            namespace: Namespace::Value,
            kind,
            scope,
            node: Some(key),
            access: super::Access::Within(context.module),
            members: None,
        };
        self.facts.definitions.push(definition);
        self.facts.scopes[scope.0 as usize].declaration = declaration;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::{package::ModuleId, unit::FileId};

    #[test]
    fn deferred_async_closure_owner_is_not_an_async_block_or_plain_closure()
    -> Result<(), Box<dyn std::error::Error>> {
        let report = crate::test_source::resolve(
            "fn main() { let _ = async |n: u32| n; let _ = async { 3u32 }; let _ = |n: u32| n; }",
            true,
        )?;
        let scope = ModuleId(0);
        let ast = &report.package.unit(FileId(0)).configured.ast;
        let mut owned = None;
        let mut block = None;
        for node in 0..ast.nodes.len() {
            let node = NodeId::new(u32::try_from(node)?);
            match ast.node(node).kind {
                Kind::Closure {
                    asynchronous: true,
                    body,
                    ..
                } => {
                    let owner = report
                        .resolution
                        .async_closure(scope, node)
                        .ok_or("closure declaration")?;
                    let declaration = &report.resolution.definitions[owner.0 as usize];
                    assert_eq!(declaration.node.map(|key| key.node), Some(node));
                    assert_ne!(body, node);
                    assert!(report.resolution.async_block(scope, node).is_none());
                    owned = Some(owner);
                }
                Kind::Closure {
                    asynchronous: false,
                    ..
                } => {
                    assert!(report.resolution.async_closure(scope, node).is_none());
                }
                Kind::Block {
                    flavor: crate::syntax::ast::BlockFlavor::Async,
                    ..
                } => {
                    block = report.resolution.async_block(scope, node);
                    assert!(report.resolution.async_closure(scope, node).is_none());
                }
                _ => {}
            }
        }
        assert!(owned.is_some() && block.is_some() && owned != block);
        Ok(())
    }
}
