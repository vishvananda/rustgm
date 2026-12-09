//! Only the reached, paid call of the actual helper can enter explicit cleanup.
mod drive;
mod plan;
pub(super) use drive::Cursor;
pub(crate) use plan::Plan;

use super::{Constant, Failure, Frame, Machine, ReturnTo, code::Code, ctglue};
use crate::{
    sema::{compiler_items::DropGlueSelection, model::Declarations, values::WritePermission},
    types::TypeId,
};

pub(super) fn site(
    facts: &Declarations,
    body: &Code,
    frame: &Frame,
    position: u32,
    selected: DropGlueSelection,
) -> Result<(), &'static str> {
    selected.check_const_input(&facts.types)?;
    let mut opened = None;
    let operands = super::reached_layout::checked_call_arguments_with_signature(
        facts,
        body,
        frame,
        position,
        selected.instance,
        (selected.definition, TypeId::UNIT),
        |actual, item| {
            opened = selected.const_input(&facts.types, actual, 0).ok();
            item == selected.signature
                && opened.is_some_and(|(_, region)| region != crate::types::RegionId::ERASED)
        },
    )?;
    let Some([argument]) = body
        .arguments
        .get(operands.start as usize..operands.end as usize)
    else {
        return Err("constant drop glue requires its evaluated receiver operand");
    };
    if body.values.get(argument.0 as usize).map(|value| value.ty) != opened.map(|(ty, _)| ty) {
        return Err("constant drop glue changed its evaluated receiver type");
    }
    let receiver = Machine::value(frame, *argument)
        .map_err(|_| "constant drop glue has no reached receiver value")?;
    if receiver.location().is_none()
        || !crate::sema::compiler_items::const_pointee_metadata(
            &facts.types,
            selected.element,
            receiver.metadata(),
        )
        || receiver.write_permission() != Some(WritePermission::Writable)
    {
        return Err("constant drop glue requires the original mutable storage and its metadata");
    }
    Ok(())
}

impl Machine<'_, '_> {
    pub(super) fn prepare_frame_cleanup(
        &mut self,
        index: usize,
        body: &Code,
        parent: Option<std::num::NonZeroU32>,
        slots: usize,
        (return_to, arguments): (ReturnTo, &[Constant]),
    ) -> Result<Option<Box<ctglue::Cursor>>, Failure> {
        let Some(plan) = self
            .bodies
            .explicit_drops
            .as_deref()
            .and_then(|plans| plans.get(&index))
            .cloned()
        else {
            return self.prepare_cleanup(body, parent, slots);
        };
        if slots != 0 || parent.is_some() || !matches!(return_to, ReturnTo::Value(_)) {
            return Err("explicit cleanup requires an ordinary reached result continuation".into());
        }
        plan.check_code(self.evaluator.facts(), body)?;
        self.retain_explicit_slots(size_of::<ctglue::Cursor>().div_ceil(size_of::<Constant>()))?;
        let cursor = self.start_explicit_drop(plan, arguments)?;
        Ok(Some(Box::new(ctglue::Cursor::explicit(
            self.work.calls,
            cursor,
        ))))
    }
}
