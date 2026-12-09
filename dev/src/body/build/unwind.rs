//! An exceptional edge exits the same lexical scopes as a return with no value.
use super::{
    BlockId, Builder, Error, NodeId, Place, Rvalue, ScopeRange, Terminator, Type, ValueId, scopes,
};
use crate::{
    support::runtime_checks::PanicStrategy,
    syntax::ast::Unary,
    types::{
        Primitive,
        callable::Abi,
        numeric_guards::{ArithmeticCheck, negation},
    },
};

impl Builder<'_> {
    pub(super) fn unwinds(&self) -> bool {
        self.facts.panic_strategy == PanicStrategy::Unwind
    }

    pub(super) fn evaluation_can_unwind(
        &self,
        node: NodeId,
        action: Rvalue,
    ) -> Result<bool, Error> {
        match action {
            Rvalue::Call { signature, .. } | Rvalue::Invoke { signature, .. } => {
                let Some(Type::Function { convention, .. }) = self.facts.types.kind(signature)
                else {
                    return Err(self.error(node, "call lacks its checked unwind convention"));
                };
                Ok(match convention.abi {
                    Abi::CUnwind | Abi::Sysv64Unwind => true,
                    Abi::Rust | Abi::RustCall => self.unwinds(),
                    Abi::C | Abi::Sysv64 | Abi::Unadjusted => false,
                    Abi::Custom => {
                        return Err(self.error(node, "the custom ABI cannot be called from Rust"));
                    }
                })
            }
            Rvalue::Await { .. } => Ok(self.unwinds()),
            Rvalue::Binary { operator, left, .. } if self.unwinds() => Ok(self
                .primitive(left)
                .and_then(|primitive| ArithmeticCheck::binary(operator, primitive))
                .is_some()),
            Rvalue::Unary {
                operator: Unary::Negate,
                operand,
                literal,
            } if self.unwinds() => Ok(self
                .primitive(operand)
                .and_then(|primitive| negation(primitive, literal))
                .is_some()),
            _ => Ok(false),
        }
    }

    fn primitive(&self, value: ValueId) -> Option<Primitive> {
        match self.facts.types.kind(self.body.values[value.0 as usize].ty) {
            Some(Type::Primitive(primitive)) => Some(primitive),
            _ => None,
        }
    }

    pub(super) fn unwind_after(&mut self, node: NodeId) -> Result<(), Error> {
        let cleanup = self.resume_block(node)?;
        let normal = self.new_block(node)?;
        let inner = self.node_scope(node)?;
        self.exit_on_edge(node, cleanup, ScopeRange { inner, outer: None })?;
        self.terminate(node, Terminator::Unwind { normal, cleanup });
        self.switch(node, normal)
    }

    pub(super) fn unwind_after_cleanup(
        &mut self,
        node: NodeId,
        before: u32,
        outer: Option<scopes::Id>,
        result: Option<Place>,
    ) -> Result<(), Error> {
        let cleanup = self.resume_block(node)?;
        let normal = self.new_block(node)?;
        if let Some(place) = result {
            self.interrupt_result(node, cleanup, place)?;
        }
        if let Some(inner) = outer {
            self.exit_on_edge(node, cleanup, ScopeRange { inner, outer: None })?;
        }
        self.terminate(
            node,
            Terminator::UnwindCleanup {
                normal,
                cleanup,
                before,
            },
        );
        self.switch(node, normal)
    }

    pub(super) fn assign_with_cleanup(
        &mut self,
        node: NodeId,
        place: Place,
        value: ValueId,
    ) -> Result<(), Error> {
        self.store(node, place, value)?;
        if self.unwinds() && self.needs_drop(node, self.body.values[value.0 as usize].ty)? {
            let before = self.index(node, self.body.statements.len() - 1)?;
            let outer = Some(self.node_scope(node)?);
            self.unwind_after_cleanup(node, before, outer, None)?;
        }
        Ok(())
    }

    pub(super) fn branch_after_cleanup(
        &mut self,
        node: NodeId,
        condition: ValueId,
        yes: BlockId,
        no: BlockId,
        failure: Option<ScopeRange>,
    ) -> Result<(), Error> {
        if let Some(scopes) = failure {
            if self.exiting_drops(scopes) {
                let exit = self.new_block(node)?;
                self.terminate(
                    node,
                    Terminator::Branch {
                        condition,
                        yes,
                        no: exit,
                    },
                );
                self.switch(node, exit)?;
                self.exit_scopes(node, scopes)?;
                self.terminate(node, Terminator::Jump(no));
                return Ok(());
            }
            self.exit_on_edge(node, no, scopes)?;
        }
        self.terminate(node, Terminator::Branch { condition, yes, no });
        Ok(())
    }

    pub(super) fn mark_drop_scope(&mut self, scope: scopes::Id) {
        if self.drop_scopes.is_empty() {
            self.drop_scopes
                .resize(self.scope_plan.scopes().len(), false);
        }
        self.drop_scopes[scope.0 as usize] = true;
    }

    pub(super) fn exiting_drops(&self, range: ScopeRange) -> bool {
        if self.drop_scopes.is_empty() {
            return false;
        }
        let mut scope = Some(range.inner);
        while let Some(id) = scope.filter(|scope| Some(*scope) != range.outer) {
            if self.drop_scopes[id.0 as usize] {
                return true;
            }
            scope = self.scope_plan.scopes()[id.0 as usize].parent;
        }
        false
    }

    fn resume_block(&mut self, node: NodeId) -> Result<BlockId, Error> {
        let cleanup = if let Some(block) = self.resume {
            block
        } else {
            let block = self.new_block(node)?;
            self.resume = Some(block);
            block
        };
        Ok(cleanup)
    }
}
