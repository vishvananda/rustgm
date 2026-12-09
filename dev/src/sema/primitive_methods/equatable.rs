//! Source-free records use only the derive checked at their actual declaration.
use super::{Candidate, Context, Declarations, Descriptor, Operands, Operation, infer};
use crate::{
    support::comparisons::Comparison,
    types::{GenericArgs, ItemId, Kind, RegionId, TypeId, aggregate, infer::Constructor},
};

fn eligible(facts: &Declarations, item: ItemId, kind: Comparison) -> bool {
    facts.source_bindings.is_none()
        && facts.aggregates.get(item).is_some_and(|schema| {
            schema.kind == aggregate::Kind::Struct && schema.repr.packed.is_none()
        })
        && facts
            .equality_derives
            .get(&item)
            .is_some_and(|derived| match kind {
                Comparison::PartialEq => derived.partial_eq,
                Comparison::Eq => derived.eq,
                _ => false,
            })
}

pub(super) fn candidate(
    facts: &Declarations,
    context: &mut Context,
    left: infer::TermId,
    right: infer::TermId,
    kind: Comparison,
) -> Result<Option<Candidate>, infer::Error> {
    let head = context.head(&facts.types, left)?;
    let Some(item) = owner(facts, context, left, head)? else {
        return Ok(None);
    };
    if !eligible(facts, item, kind) {
        return Ok(None);
    }
    let right_head = context.head(&facts.types, right)?;
    Ok(Some(match right_head {
        Some(_) if owner(facts, context, right, right_head)? == Some(item) => {
            Candidate::Present(Descriptor {
                operation: Operation::DerivedEquality(kind),
                operands: Operands::Derived,
            })
        }
        None => Candidate::Deferred,
        _ => Candidate::Unrelated,
    }))
}

fn owner(
    facts: &Declarations,
    context: &mut Context,
    term: infer::TermId,
    head: Option<Constructor>,
) -> Result<Option<ItemId>, infer::Error> {
    Ok(match head {
        Some(Constructor::Adt(owner, GenericArgs::EMPTY)) => Some(owner),
        Some(Constructor::AdtArgs(owner, _))
            if context.item_arguments(&facts.types, term)?.is_empty() =>
        {
            Some(owner)
        }
        _ => None,
    })
}

pub(super) fn validate(
    facts: &Declarations,
    descriptor: Descriptor,
    kind: Comparison,
    [left, right]: [TypeId; 2],
    parameters: [TypeId; 2],
    bound_regions: u32,
) -> Result<(), &'static str> {
    if descriptor.operands != Operands::Derived {
        return Err("record equality lacks its derive operand class");
    }
    // The exact canonical Self argument already owns its checked definition.
    // Do not carry a duplicate owner in every hot primitive descriptor.
    let Some(Kind::Adt(owner, GenericArgs::EMPTY)) = facts.types.kind(left) else {
        return Err("record equality lacks its closed nominal owner");
    };
    if kind != Comparison::PartialEq
        || !eligible(facts, owner, kind)
        || bound_regions != 2
        || left != right
    {
        return Err("record equality differs from its validated derive");
    }
    for (parameter, slot) in parameters.into_iter().zip([0, 1]) {
        let expected = RegionId::bound(0, slot)?;
        if !matches!(facts.types.kind(parameter), Some(Kind::Reference { referent, region, mutable: false }) if referent == left && region == expected)
        {
            return Err("record equality requires its two independent shared borrows");
        }
    }
    Ok(())
}
