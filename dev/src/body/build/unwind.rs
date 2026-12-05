//! A call finishes its result only on the normal edge. The exceptional edge
//! leaves the same lexical scopes as a return with no returned value.
use super::{Builder, Error, NodeId, Rvalue, ScopeRange, Terminator, Type};
use crate::{support::runtime_checks::PanicStrategy, types::callable::Abi};

impl Builder<'_> {
    pub(super) fn unwind_after_call(&mut self, node: NodeId, action: Rvalue) -> Result<(), Error> {
        let (Rvalue::Call { signature, .. } | Rvalue::Invoke { signature, .. }) = action else {
            return Ok(());
        };
        let Some(Type::Function { convention, .. }) = self.facts.types.kind(signature) else {
            return Err(self.error(node, "call lacks its checked unwind convention"));
        };
        let may_unwind = match convention.abi {
            Abi::CUnwind => true,
            Abi::Rust | Abi::RustCall => self.facts.panic_strategy == PanicStrategy::Unwind,
            Abi::C | Abi::Unadjusted => false,
        };
        if !may_unwind {
            return Ok(());
        }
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
