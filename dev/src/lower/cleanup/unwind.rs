//! Continue the remaining drop glue after a destructor unwinds.
use super::{Builder, Context, Operand, SlotId, Type, glue};
use crate::{
    lowir::{
        program::{BlockId, Literal, SignatureId, Terminator, Value},
        vocabulary::Predicate,
    },
    support::bindings::LangItem,
};

pub(in crate::lower) struct Unwind {
    propagate: bool,
    pending: SlotId,
    landings: Vec<(BlockId, BlockId, BlockId)>,
}
impl Unwind {
    pub(super) fn needed(recipe: &glue::Recipe) -> bool {
        let custom = u32::from(recipe.method.is_some());
        match recipe.kind {
            glue::Shape::Fields(fields) => fields.end - fields.start + custom > 1,
            glue::Shape::Variants(variants) => variants.start != variants.end,
            glue::Shape::Boxed { fields, .. } => custom != 0 || fields.start != fields.end,
            glue::Shape::Array { length, .. } => length > 1,
            glue::Shape::Slice { .. } => true,
            glue::Shape::Dynamic => false,
        }
    }

    pub(in crate::lower) fn new(
        builder: &mut Builder,
        propagate: bool,
    ) -> Result<Self, &'static str> {
        let pending = builder.slot(Type::Ptr)?;
        let clear = builder.literal(Type::Ptr, Literal::Null)?;
        builder.store(clear, Operand::Slot(pending))?;
        Ok(Self {
            propagate,
            pending,
            landings: Vec::new(),
        })
    }

    pub(super) fn call(
        &mut self,
        builder: &mut Builder,
        signature: SignatureId,
        callee: Operand,
        arguments: &[Value],
    ) -> Result<(), &'static str> {
        let ordinary = builder.block()?;
        let cleaning = builder.block()?;
        let landing = builder.block()?;
        let next = builder.block()?;
        let terminate = builder.block()?;
        let pending = builder.load(Type::Ptr, Operand::Slot(self.pending))?;
        let null = builder.literal(Type::Ptr, Literal::Null)?;
        let unwinding = builder.compare(Predicate::Ne, pending, null)?;
        builder.terminate(Terminator::Branch {
            condition: unwinding.operand,
            yes: cleaning,
            no: ordinary,
        })?;
        for (block, target, cleanup) in [
            (ordinary, landing, self.propagate),
            (cleaning, terminate, false),
        ] {
            builder.enter(block)?;
            builder.begin_exception_region(target, cleanup)?;
            builder.call(signature, Type::Void, callee, arguments)?;
            builder.end_exception_region()?;
            builder.terminate(Terminator::Jump(next))?;
        }
        self.landings.push((landing, next, terminate));
        builder.enter(next)
    }

    pub(in crate::lower) fn finish(
        self,
        context: &mut Context<'_>,
        builder: &mut Builder,
        exceptional: Option<(BlockId, SlotId)>,
    ) -> Result<(), &'static str> {
        if self.landings.is_empty() {
            return Ok(());
        }
        let returned = builder.block()?;
        let resume = builder.block()?;
        let pending = builder.load(Type::Ptr, Operand::Slot(self.pending))?;
        let null = builder.literal(Type::Ptr, Literal::Null)?;
        let unwinding = builder.compare(Predicate::Ne, pending, null)?;
        builder.terminate(Terminator::Branch {
            condition: unwinding.operand,
            yes: resume,
            no: returned,
        })?;
        builder.enter(resume)?;
        let finish = if let Some((target, exception)) = exceptional {
            builder.store(pending, Operand::Slot(exception))?;
            Terminator::Jump(target)
        } else {
            context.resume_exception(builder, pending)?
        };
        builder.terminate(finish)?;
        let abort = builder.block()?;
        for (landing, next, terminate) in self.landings {
            builder.enter(landing)?;
            let exception = capture_exception(builder, self.propagate)?;
            builder.store(exception, Operand::Slot(self.pending))?;
            builder.terminate(Terminator::Jump(next))?;
            builder.enter(terminate)?;
            capture_exception(builder, false)?;
            builder.terminate(Terminator::Jump(abort))?;
        }
        builder.enter(abort)?;
        let stop = context.terminate_unwinding(builder, LangItem::PanicInCleanup, None)?;
        builder.terminate(stop)?;
        builder.enter(returned)
    }
}

/// Save the raw Itanium exception before leaving the backend's landing region.
/// The cleanup can then share its remaining operations with an ordinary path.
pub(in crate::lower) fn capture_exception(
    builder: &mut Builder,
    cleanup: bool,
) -> Result<Value, &'static str> {
    if !cleanup {
        builder.catch_all()?;
    }
    let exception = builder.exception_pointer()?;
    if cleanup {
        builder.end_exception_region()?;
    }
    Ok(exception)
}
