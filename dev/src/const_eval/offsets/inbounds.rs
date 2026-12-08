//! The reached offset intrinsic checks both positions within the same allocation.
use super::{Constant, DefId, Failure, Instance, Kind, Machine, Primitive};
use crate::{
    const_eval::{Frame, code::Code, executed_calls::Answer, values::integer},
    sema::values::Reader,
    types::{TypeId, arguments::Argument, callable::Convention},
};

impl Machine<'_, '_> {
    pub(in crate::const_eval) fn source_inbounds_offset(
        &mut self,
        body: &Code,
        frame: &Frame,
        position: u32,
        target: Instance,
    ) -> Result<Option<Answer>, Failure> {
        let facts = self.evaluator.facts();
        let Some(catalog) = facts.source_bindings.as_deref() else {
            return Ok(None);
        };
        let Some(Kind::FunctionItem {
            item,
            signature,
            arguments,
        }) = facts.types.kind(target.ty())
        else {
            return Ok(None);
        };
        let definition = DefId(item.0);
        if !catalog
            .intrinsic_kind(definition)?
            .is_some_and(super::is_inbounds_offset)
        {
            return Ok(None);
        }
        let [pointer, count] = signature_inputs(facts, signature)?;
        let Some(Kind::Pointer { pointee, .. }) = facts.types.kind(pointer) else {
            return Err("source offset requires its thin raw pointer type".into());
        };
        if facts.types.is_sized(pointee) != Some(true)
            || !matches!(
                facts.types.kind(count),
                Some(Kind::Primitive(Primitive::Isize | Primitive::Usize))
            )
            || facts
                .types
                .arguments(arguments)
                .is_none_or(|types| !types.eq([Argument::Type(pointer), Argument::Type(count)]))
        {
            return Err("source offset changed its pointer or machine-word arguments".into());
        }
        let range = crate::const_eval::reached_layout::checked_call_arguments_with_signature(
            facts,
            body,
            frame,
            position,
            target,
            (definition, pointer),
            |actual, public| actual == signature && public == signature,
        )?;
        let Some(&[base, distance]) = body.arguments.get(range.start as usize..range.end as usize)
        else {
            return Err("source offset requires two evaluated inputs".into());
        };
        let value_types =
            [base, distance].map(|id| body.values.get(id.0 as usize).map(|value| value.ty));
        if value_types != [Some(pointer), Some(count)] {
            return Err("source offset changed its checked value types".into());
        }
        self.bodies.validate_entry(frame.body)?;
        self.charge(32)?;
        let address = Self::value(frame, base)?;
        let bits = u64::try_from(integer(Self::value(frame, distance)?)?)
            .map_err(|_| "source offset count exceeds the target word")?;
        let distance = if count == TypeId::primitive(Primitive::Isize) {
            i128::from(i64::from_ne_bytes(bits.to_ne_bytes()))
        } else {
            i128::from(bits)
        };
        let value = self.offset_in_allocation(address, distance, pointee)?;
        self.work.calls += 1;
        Ok(Some(Answer::Ready(value)))
    }

    fn offset_in_allocation(
        &mut self,
        address: Constant,
        distance: i128,
        pointee: TypeId,
    ) -> Result<Constant, Failure> {
        let limit = self.limits.steps.saturating_sub(self.work.steps);
        let (element, work) = self.evaluator.address_layout(pointee, limit)?;
        self.charge(work)?;
        let displacement = distance
            .checked_mul(i128::from(element.size))
            .and_then(|n| i64::try_from(n).ok())
            .ok_or("constant pointer offset exceeds isize")?;
        if displacement == 0 {
            return Ok(address);
        }
        let limit = self.limits.steps.saturating_sub(self.work.steps);
        let (position, work) = self.evaluator.word_address(address, limit)?;
        self.charge(work)?;
        self.memory.require_live(position.root())?;
        let root = Reader::new(self.evaluator.facts()).location(position.root())?;
        let limit = self.limits.steps.saturating_sub(self.work.steps);
        let (layout, work) = self.evaluator.address_layout(root.ty, limit)?;
        self.charge(work)?;
        let end = position
            .offset()
            .checked_add_signed(displacement)
            .filter(|&end| position.offset() <= layout.size && end <= layout.size)
            .ok_or(Failure::Fault("constant pointer offset is out of bounds"))?;
        self.reserve_cells(4)?;
        let limit = self.limits.steps.saturating_sub(self.work.steps);
        let (result, work) =
            self.evaluator
                .byte_word_projection(position.with_offset(end), pointee, limit)?;
        self.charge(work)?;
        Ok(result)
    }
}

fn signature_inputs(
    facts: &crate::sema::model::Declarations,
    signature: TypeId,
) -> Result<[TypeId; 2], Failure> {
    let Some(Kind::Function {
        parameters,
        result,
        bound_regions: 0,
        unsafe_: true,
        convention: Convention::RUST,
    }) = facts.types.kind(signature)
    else {
        return Err("source offset requires its unsafe Rust signature".into());
    };
    let Some(&[pointer, count]) = facts.types.list(parameters) else {
        return Err("source offset requires a pointer and a count".into());
    };
    if result != pointer {
        return Err("source offset changed its pointer type".into());
    }
    Ok([pointer, count])
}
