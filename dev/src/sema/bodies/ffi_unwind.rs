//! Diagnose FFI unwind edges using the checked caller body and callee type.
use super::{Checker, Constructor, Error, NodeId, TermId};
use crate::{
    resolve::lint_policy::Level,
    support::{diagnostics::WarningCode, runtime_checks::PanicStrategy},
    types::{Kind, callable::Abi},
};

impl Checker<'_> {
    pub(super) fn check_ffi_unwind_call(
        &mut self,
        node: NodeId,
        callee: TermId,
        signature: TermId,
    ) -> Result<(), Error> {
        if self.facts.panic_strategy == PanicStrategy::Abort || !self.state.in_function {
            return Ok(());
        }
        let key = self.key(node);
        if self.facts.safety_policies.ffi_unwind_calls(key) == Level::Allow {
            return Ok(());
        }
        let Some(Constructor::Function { convention, .. }) = self.head(node, signature)? else {
            return Ok(());
        };
        if !convention.abi.permits_foreign_unwind() || !self.propagates_foreign_unwind() {
            return Ok(());
        }
        let message = match self.direct_function(node, callee)? {
            Some(definition)
                if self
                    .report
                    .resolution
                    .foreign_owners
                    .contains_key(&definition) =>
            {
                "call to foreign function with FFI-unwind ABI"
            }
            Some(_) => return Ok(()),
            None => "call to function pointer with FFI-unwind ABI",
        };
        let offset = self
            .report
            .package
            .unit(key.file)
            .configured
            .ast
            .node(node)
            .span
            .start;
        self.facts.must_use_diagnostic(
            self.report,
            key,
            offset,
            0,
            WarningCode::FfiUnwindCalls,
            message.to_owned(),
        )
    }

    fn propagates_foreign_unwind(&self) -> bool {
        let function = self
            .state
            .environment_owner
            .and_then(|owner| self.facts.function_indices.get(&owner))
            .and_then(|&index| self.facts.functions.get(index))
            .filter(|function| function.body == Some(self.state.body));
        // Closures have their own Rust ABI even in a non-unwinding parent.
        !function.is_some_and(|function| {
            self.facts.stops_unwind(function.definition)
                || matches!(
                    self.facts.types.kind(function.signature),
                    Some(Kind::Function { convention, .. })
                        if matches!(convention.abi, Abi::C | Abi::Sysv64 | Abi::Unadjusted)
                )
        })
    }
}
