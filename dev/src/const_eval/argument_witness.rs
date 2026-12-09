//! Argument witnesses retain one exact typed reached direct or invoked call.
use super::{Frame, Machine, code::Code};
use crate::{
    body::ir::{Action, Rvalue, ValueId},
    sema::{compiler_items::const_payments::ResultProfile, model::Declarations, values::Reader},
    support::call_traits::CallTrait,
    types::{Kind, TypeId, instance::Instance},
};

pub(super) fn is_invoke(body: &Code, position: u32) -> bool {
    let Some(Action::Evaluate(id)) = body.statements.get(position as usize).map(|s| s.action)
    else {
        return false;
    };
    body.values
        .get(id.0 as usize)
        .is_some_and(|value| matches!(value.kind, Rvalue::Invoke { .. }))
}

pub(super) fn checked_call(
    facts: &Declarations,
    body: &Code,
    frame: &Frame,
    position: u32,
    target: Instance,
    contract: (crate::resolve::model::DefId, ResultProfile),
    charge: &mut impl FnMut(usize) -> Result<(), &'static str>,
) -> Result<Option<TypeId>, &'static str> {
    charge(16)?;
    let mut opening = None;
    let arguments = super::reached_layout::checked_call_arguments_with_signature(
        facts,
        body,
        frame,
        position,
        target,
        (contract.0, contract.1.ty()),
        |actual, public| {
            if crate::sema::compiler_items::opened_item_signature(facts, actual, public) {
                return true;
            }
            if shared_opening(&facts.types, actual, public) {
                opening = Some(actual);
            }
            opening.is_some()
        },
    )?;
    let arguments = body
        .arguments
        .get(arguments.start as usize..arguments.end as usize)
        .ok_or("paid call has invalid arguments")?;
    let Some(Kind::FunctionItem { signature, .. }) = facts.types.kind(target.ty()) else {
        return Err("paid call target is not an item");
    };
    let signature = opening.unwrap_or(signature);
    check_operands(
        facts,
        body,
        frame,
        (signature, opening.is_some()),
        arguments,
        charge,
    )?;
    Ok(opening)
}

fn shared_opening(types: &crate::types::Store, actual: TypeId, public: TypeId) -> bool {
    use crate::types::{RegionId, callable::Convention};
    let (
        Some(Kind::Function {
            bound_regions,
            parameters: formal,
            result: result_a,
            unsafe_: false,
            convention: Convention::RUST,
        }),
        Some(Kind::Function {
            bound_regions: 0,
            parameters: borrowed,
            result: result_b,
            unsafe_: false,
            convention: Convention::RUST,
        }),
    ) = (types.kind(public), types.kind(actual))
    else {
        return false;
    };
    if result_a != result_b
        || !crate::sema::compiler_items::const_payments::borrowed_callback(types, public)
    {
        return false;
    }
    let (Some(formal), Some(borrowed)) = (types.list(formal), types.list(borrowed)) else {
        return false;
    };
    if formal.len() != borrowed.len() {
        return false;
    }
    let mut opened = vec![None; bound_regions as usize];
    formal.iter().zip(borrowed).all(|(&expected, &actual)| {
        let (
            Some(Kind::Reference {
                mutable: false,
                region: slot,
                referent: a,
            }),
            Some(Kind::Reference {
                mutable: false,
                region,
                referent: b,
            }),
        ) = (types.kind(expected), types.kind(actual))
        else {
            return false;
        };
        let Some((0, slot)) = slot.bound_parts() else {
            return false;
        };
        if a != b || region == RegionId::ERASED || region.bound_parts().is_some() {
            return false;
        }
        opened
            .get_mut(usize::from(slot))
            .is_some_and(|seen| *seen.get_or_insert(region) == region)
    })
}

pub(super) fn checked_invoke(
    facts: &Declarations,
    body: &Code,
    frame: &Frame,
    position: u32,
    target: Instance,
    contract: (crate::resolve::model::DefId, ResultProfile),
    charge: &mut impl FnMut(usize) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    charge(16)?;
    let block = body
        .blocks
        .get(frame.block.0 as usize)
        .ok_or("paid invoke has no block")?;
    if !body.const_context || position < block.start || position >= block.end {
        return Err("paid invoke is outside its checked const block");
    }
    let Some(Action::Evaluate(id)) = body.statements.get(position as usize).map(|s| s.action)
    else {
        return Err("paid invoke requires its evaluated statement");
    };
    let value = body
        .values
        .get(id.0 as usize)
        .ok_or("paid invoke lost its evaluated value")?;
    let Rvalue::Invoke {
        kind,
        signature,
        arguments,
    } = value.kind
    else {
        return Err("paid invoke changed its actual Invoke operation");
    };
    let Some(Kind::FunctionItem {
        item,
        signature: item_signature,
        ..
    }) = facts.types.kind(target.ty())
    else {
        return Err("paid invoke target is not a function item");
    };
    if item.0 != contract.0.0
        || !crate::sema::compiler_items::opened_item_signature(facts, signature, item_signature)
        || value.ty != contract.1.ty()
    {
        return Err("paid invoke changed its target, signature, or result type");
    }
    let Some([receiver, operands @ ..]) = body
        .arguments
        .get(arguments.start as usize..arguments.end as usize)
    else {
        return Err("paid invoke lost its receiver operand");
    };
    let receiver_ty = body
        .values
        .get(receiver.0 as usize)
        .ok_or("paid invoke receiver is absent")?
        .ty;
    let subject = if kind == CallTrait::FnOnce {
        receiver_ty
    } else {
        let Some(Kind::Reference {
            mutable, referent, ..
        }) = facts.types.kind(receiver_ty)
        else {
            return Err("paid invoke requires its actual borrowed receiver");
        };
        if mutable != (kind == CallTrait::FnMut) {
            return Err("paid invoke changed its receiver borrow capability");
        }
        referent
    };
    if subject != target.ty() || Machine::value(frame, *receiver).is_err() {
        return Err("paid invoke receiver differs from its checked function item");
    }
    check_operands(
        facts,
        body,
        frame,
        (item_signature, false),
        operands,
        charge,
    )
}

fn check_operands(
    facts: &Declarations,
    body: &Code,
    frame: &Frame,
    (signature, opened): (TypeId, bool),
    arguments: &[ValueId],
    charge: &mut impl FnMut(usize) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let Some(Kind::Function { parameters, .. }) = facts.types.kind(signature) else {
        return Err("paid call has no signature");
    };
    let parameters = facts
        .types
        .list(parameters)
        .ok_or("paid call has invalid parameters")?;
    if parameters.len() != arguments.len() {
        return Err("paid call changed its checked arity");
    }
    for (&parameter, &value) in parameters.iter().zip(arguments) {
        charge(4)?;
        check_operand(facts, body, frame, parameter, value, opened)?;
    }
    Ok(())
}

fn check_operand(
    facts: &Declarations,
    body: &Code,
    frame: &Frame,
    parameter: TypeId,
    value: ValueId,
    opened: bool,
) -> Result<(), &'static str> {
    if body
        .values
        .get(value.0 as usize)
        .is_none_or(|v| v.ty != parameter)
    {
        return Err("paid call argument differs from its complete signature");
    }
    let value = Machine::value(frame, value).map_err(|_| "paid call argument was not evaluated")?;
    let physical = Reader::new(facts).storage_type(parameter)?;
    match facts.types.kind(physical) {
        Some(Kind::FunctionItem { .. })
            if value.as_function() == Some(Instance::new(&facts.types, physical)?) => {}
        Some(Kind::Primitive(_)) => {
            // Reuse the actual primitive codec's kind and width validity;
            // callback inputs need not equal each other or the result type.
            Reader::new(facts)
                .encode_primitive(physical, value)
                .map_err(|_| "paid call scalar differs from its declared primitive type")?;
        }
        Some(Kind::Adt(..) | Kind::Closure { .. }) => {
            Reader::new(facts)
                .view(value)
                .map_err(|_| "paid call aggregate value is malformed")?;
        }
        Some(Kind::Reference {
            mutable: false,
            referent,
            ..
        }) if opened
            && crate::sema::compiler_items::const_pointee_metadata(
                &facts.types,
                referent,
                value.metadata(),
            )
            && matches!(
                Reader::new(facts).view(value)?,
                crate::sema::values::View::Reference(_)
                    | crate::sema::values::View::BytePointer { .. }
                    | crate::sema::values::View::Address { .. }
            ) => {}
        Some(Kind::Pointer { pointee, .. })
            if crate::sema::compiler_items::const_pointee_metadata(
                &facts.types,
                pointee,
                value.metadata(),
            ) && matches!(
                Reader::new(facts).view(value)?,
                crate::sema::values::View::Reference(_)
                    | crate::sema::values::View::Address { .. }
                    | crate::sema::values::View::BytePointer { .. }
            ) => {}
        _ => return Err("paid call value differs from its declared closed argument profile"),
    }
    Ok(())
}
