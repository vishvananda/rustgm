//! An exceptional edge exits the same lexical scopes as a return with no value.
use super::{Builder, Error, NodeId, Rvalue, ScopeRange, Terminator, Type, ValueId};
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
                    Abi::CUnwind => true,
                    Abi::Rust | Abi::RustCall => self.unwinds(),
                    Abi::C | Abi::Unadjusted => false,
                })
            }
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
        let cleanup = if let Some(block) = self.resume {
            block
        } else {
            let block = self.new_block(node)?;
            self.resume = Some(block);
            block
        };
        let normal = self.new_block(node)?;
        let inner = self.node_scope(node)?;
        self.exit_on_edge(node, cleanup, ScopeRange { inner, outer: None })?;
        self.terminate(node, Terminator::Unwind { normal, cleanup });
        self.switch(node, normal)
    }
}
