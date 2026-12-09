//! A checked record derive compares its real fields in declaration order.
use super::{
    Body, Declarations, Kind, LocalId, Place, Projection, ProjectionId, ProjectionKind, Rvalue,
    TypeId, Validated, ValueId, dereference, statement, value,
};
use crate::{
    body::ir::{Action, ScalarId},
    sema::{
        members::{FieldId, Selection},
        model::Scalar,
    },
    support::comparisons::Method,
};

fn boolean(body: &mut Body, value_: bool) -> Result<ValueId, &'static str> {
    let id = ScalarId(
        u32::try_from(body.scalars.len()).map_err(|_| "too many record comparison values")?,
    );
    body.scalars.push(Scalar::Boolean(value_));
    value(body, body.result, Rvalue::Scalar(id))
}

fn field(
    body: &mut Body,
    base: Place,
    field: FieldId,
    ty: TypeId,
) -> Result<(Place, TypeId), &'static str> {
    let id = ProjectionId(
        u32::try_from(body.projections.len()).map_err(|_| "too many record comparison places")?,
    );
    body.projections.push(Projection {
        base,
        kind: ProjectionKind::Field(Selection::Nominal(field)),
        ty,
    });
    statement(body, Action::Project(id));
    Ok((Place::Projection(id), ty))
}

pub(super) fn operation(
    body: &mut Body,
    facts: &mut Declarations,
    source: &Validated,
    parameters: [TypeId; 2],
    subject: TypeId,
) -> Result<(), &'static str> {
    let Some(Kind::Adt(owner, _)) = facts.types.kind(subject) else {
        return Err("record equality lacks its type");
    };
    if source.comparison != Some(Method::Eq) {
        return Err("record equality factory requires its primary eq member");
    }
    let [variant] = facts.members.variants(owner) else {
        return Err("record equality lacks its sole variant");
    };
    let members = &facts.members.variants[variant.0 as usize];
    let schema = facts
        .aggregates
        .get(owner)
        .ok_or("record equality lacks its field schema")?;
    let [variant] = facts.aggregates.variants(schema) else {
        return Err("record equality lacks its layout variant");
    };
    let types = facts
        .types
        .list(variant.fields)
        .ok_or("record equality lacks its fields")?
        .to_vec();
    let count = members.end - members.start;
    if count as usize != types.len() {
        return Err("record equality fields differ from declaration");
    }
    let first = members.start;
    let left = dereference(body, Place::Local(LocalId(0)), parameters[0], &facts.types)?;
    let right = dereference(body, Place::Local(LocalId(1)), parameters[1], &facts.types)?;
    let mut start = 0;
    for (index, ty) in (0..count).zip(types) {
        let member = FieldId(first + index);
        let left = field(body, left, member, ty)?;
        let right = field(body, right, member, ty)?;
        let eq = super::sequences::compare_members(
            body,
            facts,
            source.definition,
            source.result,
            [left, right],
        )?;
        start = super::ordering::branch(body, start, eq, index + 1, count + 1)?;
    }
    let yes = boolean(body, true)?;
    crate::body::build::finish_factory_block(body, start, yes)?;
    if count != 0 {
        let start = u32::try_from(body.statements.len())
            .map_err(|_| "too many record comparison statements")?;
        let no = boolean(body, false)?;
        crate::body::build::finish_factory_block(body, start, no)?;
    }
    Ok(())
}

/// Independent validation uses the same ordinary two-borrow signature, not
/// assumptions from any lexical source body or another selected record.
pub(super) fn validate_contract(
    facts: &mut Declarations,
    source: &Validated,
    input: &super::Contract,
    parameters: &[TypeId],
) -> Result<(), &'static str> {
    let (expected, right) = super::contract(facts, source, super::Form::Comparison)?;
    if parameters != [source.receiver, right]
        || input.signature != expected.signature
        || input.universals != expected.universals
        || !input.assumptions.is_empty()
        || !input.type_assumptions.is_empty()
        || input.builtins.is_some()
        || input.output.is_some()
    {
        return Err("derived equality contract differs from its exact checked record");
    }
    Ok(())
}
