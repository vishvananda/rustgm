//! Lower exceptional successors from the same checked cleanup edges as normal exits.
use super::{Lower, ir};
use crate::{
    body::storage::Location,
    lowir::{
        program::{BlockId, Operand, Terminator},
        vocabulary::Type,
    },
    support::{bindings::LangItem, runtime_checks::PanicStrategy},
    types::{Kind, callable::Abi},
};

impl Lower<'_, '_, '_> {
    fn may_propagate_unwind(&self) -> bool {
        if self.context.ledger.panic_strategy == PanicStrategy::Abort {
            return false;
        }
        if let ir::Owner::Function { definition, .. } = self.body.owner
            && self.context.ledger.stops_unwind(definition)
        {
            return false;
        }
        self.body.owner.signatures().is_none_or(|(signature, _)| {
            matches!(
                self.context.types.kind(signature),
                Some(Kind::Function { convention, .. })
                    if matches!(convention.abi, Abi::Rust | Abi::RustCall | Abi::CUnwind)
            )
        })
    }

    pub(super) fn begin_unwind(
        &mut self,
        action: ir::Action,
        location: Location,
    ) -> Result<bool, &'static str> {
        let Location::At { block, before } = location else {
            return Ok(false);
        };
        let index = block.0 as usize;
        let source = &self.body.blocks[index];
        let ir::Terminator::Unwind { cleanup, .. } = source.terminator else {
            return Ok(false);
        };
        if before.checked_add(1) != Some(source.end) {
            return Ok(false);
        }
        if !matches!(action, ir::Action::Evaluate(_) | ir::Action::Project(_)) {
            return Err("LowIR unwind edge does not follow its checked operation");
        }
        let target = self.target(index, cleanup)?;
        if self.may_propagate_unwind() {
            self.builder.begin_exception_region(target, true)
        } else {
            let landing = self.builder.block()?;
            self.unwind_landings.push((landing, target));
            self.builder.begin_exception_region(landing, false)
        }?;
        Ok(true)
    }

    pub(super) fn finish_unwind_landings(&mut self) -> Result<(), &'static str> {
        for (landing, cleanup) in self.unwind_landings.drain(..) {
            self.builder.enter(landing)?;
            self.builder.catch_all()?;
            self.builder.exception_pointer()?;
            self.builder.terminate(Terminator::Jump(cleanup))?;
        }
        Ok(())
    }

    pub(super) fn resume_unwind(&mut self) -> Result<Terminator, &'static str> {
        if self.may_propagate_unwind() {
            return Ok(Terminator::Resume);
        }
        self.abort_unwind(LangItem::PanicCannotUnwind)
    }

    fn abort_unwind(&mut self, cause: LangItem) -> Result<Terminator, &'static str> {
        let route = self.context.constants.arithmetic_guard(cause);
        let symbol = if let Some(route) = route {
            let current = matches!(self.body.owner, ir::Owner::Function { definition, .. }
                if matches!(self.context.types.kind(route.instance.ty()),
                    Some(Kind::FunctionItem { item, .. }) if item.0 == definition.0));
            if current {
                self.context.abort()?
            } else {
                self.context.demand(route.instance)?
            }
        } else {
            if self.context.ledger.panic_strategy == PanicStrategy::Unwind {
                self.context.constants.require_source_assertion(cause)?;
            }
            self.context.abort()?
        };
        let signature = self.context.output.symbols[symbol.0 as usize].signature;
        self.builder
            .call(signature, Type::Void, Operand::Symbol(symbol), &[])?;
        Ok(Terminator::Unreachable)
    }

    pub(super) fn abort_cleanup_panic(&mut self, landing: BlockId) -> Result<(), &'static str> {
        self.builder.enter(landing)?;
        self.builder.catch_all()?;
        self.builder.exception_pointer()?;
        let terminator = self.abort_unwind(LangItem::PanicInCleanup)?;
        self.builder.terminate(terminator)
    }
}
