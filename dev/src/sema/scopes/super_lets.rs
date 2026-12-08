//! The binding remains lexical, but its storage follows the outer temporary.
use super::{Context, Error, Lifetime, NodeId, Walker, Work};

impl Walker<'_> {
    pub(super) fn super_let(
        &mut self,
        node: NodeId,
        pattern: NodeId,
        initializer: Option<NodeId>,
        otherwise: Option<NodeId>,
        context: Context,
    ) -> Result<(), Error> {
        let block = self.facts.scopes[context.block.0 as usize].source;
        let Some(outer) = self.facts.node(block) else {
            return Err(self.error(node, "super let lacks an enclosing block endpoint"));
        };
        let Lifetime::Scope(scope) = outer.temporary else {
            return Err(self.error(node, "super let lacks a local storage endpoint"));
        };
        self.facts.scratch.super_blocks.entry(block).or_insert(None);
        if let Some(initializer) = initializer {
            self.facts
                .scratch
                .super_initializers
                .push((block, initializer));
            self.push(Work::Expression(
                initializer,
                Context {
                    temporary: outer.temporary,
                    ..context
                },
            ))?;
        }
        if let Some(otherwise) = otherwise {
            self.push(Work::Expression(otherwise, context))?;
        }
        self.push(Work::SuperPattern(pattern, scope, block))
    }

    pub(super) fn extend_super_lets(&mut self, static_root: Option<NodeId>) -> Result<(), Error> {
        if let Some(node) = static_root {
            self.push(Work::ExtendExpression(node, Lifetime::Static))?;
            self.drain_super_extensions()?;
        }
        for index in 0..self.facts.scratch.super_initializers.len() {
            let (block, initializer) = self.facts.scratch.super_initializers[index];
            if let Some(Some(lifetime)) = self.facts.scratch.super_blocks.get(&block).copied() {
                self.push(Work::ExtendExpression(initializer, lifetime))?;
                self.drain_super_extensions()?;
            }
        }
        let scratch = &mut self.facts.scratch;
        for (&definition, block) in &scratch.super_bindings {
            if let Some(Some(Lifetime::Scope(scope))) = scratch.super_blocks.get(block) {
                scratch.bindings.insert(definition, *scope);
            }
        }
        Ok(())
    }

    fn drain_super_extensions(&mut self) -> Result<(), Error> {
        while let Some(work) = self.facts.scratch.pending.pop() {
            self.visit(work)?;
        }
        Ok(())
    }
}
