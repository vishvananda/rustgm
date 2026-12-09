//! Lower exceptional successors from the same checked cleanup edges as normal exits.
use super::super::cleanup::unwind::capture_exception;
use super::{Context, Lower, ir};
use crate::{
    body::storage::Location,
    lowir::{
        builder::Builder,
        program::{BlockId, Operand, SlotId, Terminator, Value},
        vocabulary::Type,
    },
    resolve::model::DefId,
    support::{bindings::LangItem, runtime_checks::PanicStrategy},
    types::{Kind, callable::Abi},
};

impl Lower<'_, '_, '_> {
    pub(super) fn may_propagate_unwind(&self) -> bool {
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
                    if matches!(convention.abi, Abi::Rust | Abi::RustCall)
                        || convention.abi.permits_foreign_unwind()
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
        let landing = self.builder.block()?;
        self.unwind_landings.push((landing, target));
        self.builder
            .begin_exception_region(landing, self.may_propagate_unwind())?;
        Ok(true)
    }

    pub(super) fn finish_unwind_landings(&mut self) -> Result<(), &'static str> {
        let propagate = self.may_propagate_unwind();
        for (landing, cleanup) in self.unwind_landings.drain(..) {
            self.builder.enter(landing)?;
            let exception = capture_exception(&mut self.builder, propagate)?;
            if propagate {
                let slot = self
                    .exception
                    .ok_or("native unwind lost its exception slot")?;
                self.builder.store(exception, Operand::Slot(slot))?;
            }
            self.builder.terminate(Terminator::Jump(cleanup))?;
        }
        Ok(())
    }

    pub(super) fn exception_slot(&mut self) -> Result<SlotId, &'static str> {
        if let Some(slot) = self.exception {
            return Ok(slot);
        }
        let slot = self.builder.slot(Type::Ptr)?;
        self.exception = Some(slot);
        Ok(slot)
    }

    pub(super) fn resume_unwind(&mut self) -> Result<Terminator, &'static str> {
        if self.may_propagate_unwind() {
            let slot = self.exception_slot()?;
            let exception = self.builder.load(Type::Ptr, Operand::Slot(slot))?;
            return self.context.resume_exception(&mut self.builder, exception);
        }
        self.abort_unwind(LangItem::PanicCannotUnwind)
    }

    fn abort_unwind(&mut self, cause: LangItem) -> Result<Terminator, &'static str> {
        let owner = match self.body.owner {
            ir::Owner::Function { definition, .. } => Some(definition),
            _ => None,
        };
        self.context
            .terminate_unwinding(&mut self.builder, cause, owner)
    }

    pub(super) fn abort_cleanup_panic(&mut self, landing: BlockId) -> Result<(), &'static str> {
        self.builder.enter(landing)?;
        self.builder.catch_all()?;
        self.builder.exception_pointer()?;
        let terminator = self.abort_unwind(LangItem::PanicInCleanup)?;
        self.builder.terminate(terminator)
    }
}

impl Context<'_> {
    pub(in crate::lower) fn resume_exception(
        &mut self,
        builder: &mut Builder,
        exception: Value,
    ) -> Result<Terminator, &'static str> {
        let symbol = self.unwind_resume()?;
        let signature = self.output.symbols[symbol.0 as usize].signature;
        builder.call(signature, Type::Void, Operand::Symbol(symbol), &[exception])?;
        Ok(Terminator::Unreachable)
    }

    pub(in crate::lower) fn terminate_unwinding(
        &mut self,
        builder: &mut Builder,
        cause: LangItem,
        owner: Option<DefId>,
    ) -> Result<Terminator, &'static str> {
        let symbol = if let Some(route) = self.constants.arithmetic_guard(cause) {
            let current = matches!(self.types.kind(route.instance.ty()),
                Some(Kind::FunctionItem { item, .. }) if owner == Some(DefId(item.0)));
            if current {
                self.abort()?
            } else {
                self.demand(route.instance)?
            }
        } else {
            if self.ledger.panic_strategy == PanicStrategy::Unwind {
                self.constants.require_source_assertion(cause)?;
            }
            self.abort()?
        };
        let signature = self.output.symbols[symbol.0 as usize].signature;
        builder.call(signature, Type::Void, Operand::Symbol(symbol), &[])?;
        Ok(Terminator::Unreachable)
    }
}
