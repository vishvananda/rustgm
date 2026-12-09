//! The typed depth-first execution order distinguishes repeated field paths.
use super::{Method, Place, Plan, Recipe, VariantFields, retain};
use crate::{
    sema::{members::VariantId, model::Declarations},
    support::hash::HashMap,
    types::{Kind, RegionId, TypeId, instance::Instance, substitute::Bound},
};

#[derive(Clone, Copy)]
pub(crate) enum Operation {
    Glue(TypeId),
    Method(Method),
    Choice(Choice),
}

#[derive(Clone, Copy)]
pub(crate) enum Choice {
    Begin,
    Case(VariantId),
    End,
}

enum Work<'a> {
    Root(TypeId),
    Field(Place, TypeId),
    EndField,
    ReleaseBox(Instance),
    Case(&'a VariantFields),
    EndChoice,
}

impl Plan {
    /// Expand the checked DAG only for actual operations. A parent's custom
    /// destructor precedes its declared fields; a synchronous subtree is one
    /// ordinary drop-glue operation rather than an independently walked tree.
    pub(crate) fn for_each_operation(
        &self,
        facts: &mut Declarations,
        mut visit: impl FnMut(
            &mut Declarations,
            &[(Place, TypeId)],
            Operation,
        ) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        facts.charge_caller_inputs(self.rows.len(), self.rows.len().saturating_mul(64))?;
        let mut by_type = HashMap::default();
        by_type.extend(self.rows.iter().map(|(ty, recipe)| (*ty, recipe)));
        let mut work = Vec::new();
        let mut path = Vec::new();
        retain(facts, &mut work, Work::Root(self.root))?;
        while let Some(step) = work.pop() {
            facts.charge_caller_inputs(1, 0)?;
            let ty = match step {
                Work::Root(ty) => ty,
                Work::Field(projection, ty) => {
                    retain(facts, &mut path, (projection, ty))?;
                    retain(facts, &mut work, Work::EndField)?;
                    ty
                }
                Work::EndField => {
                    path.pop().ok_or("unbalanced async cleanup field path")?;
                    continue;
                }
                Work::ReleaseBox(method) => {
                    visit(facts, &path, Operation::Method(Method::Synchronous(method)))?;
                    continue;
                }
                Work::Case(case) => {
                    visit(facts, &path, Operation::Choice(Choice::Case(case.variant)))?;
                    push_fields(facts, &mut work, &case.fields)?;
                    continue;
                }
                Work::EndChoice => {
                    visit(facts, &path, Operation::Choice(Choice::End))?;
                    continue;
                }
            };
            match by_type
                .get(&ty)
                .ok_or("async cleanup lost its actual field recipe")?
            {
                Recipe::Empty => {}
                Recipe::Synchronous(target) => visit(facts, &path, Operation::Glue(*target))?,
                Recipe::Product {
                    method,
                    release_box,
                    fields,
                } => {
                    if let Some(method) = *method {
                        visit(facts, &path, Operation::Method(method))?;
                    }
                    let leading_content = usize::from(
                        release_box.is_some()
                            && fields
                                .first()
                                .is_some_and(|(place, _)| matches!(place, Place::BoxContent)),
                    );
                    push_fields(facts, &mut work, &fields[leading_content..])?;
                    if let Some(release) = *release_box {
                        retain(facts, &mut work, Work::ReleaseBox(release))?;
                    }
                    if let &[(projection, child)] = &fields[..leading_content] {
                        retain(facts, &mut work, Work::Field(projection, child))?;
                    }
                }
                Recipe::Variants { method, cases } => {
                    if let Some(method) = *method {
                        visit(facts, &path, Operation::Method(method))?;
                    }
                    visit(facts, &path, Operation::Choice(Choice::Begin))?;
                    retain(facts, &mut work, Work::EndChoice)?;
                    for case in cases.iter().rev() {
                        retain(facts, &mut work, Work::Case(case))?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Each occupied field gets its own coordinate even if another field uses
    /// the same checked, already opened child constructor.
    pub(in crate::sema) fn child_storage(
        &self,
        facts: &mut Declarations,
        region: RegionId,
    ) -> Result<Vec<TypeId>, &'static str> {
        let mut storage = Vec::new();
        let mut opened = HashMap::default();
        self.for_each_operation(facts, |facts, _, op| {
            match op {
                Operation::Choice(_) => {}
                Operation::Glue(ty) => {
                    if facts.types.contains_parameters(ty) != Some(false) {
                        return Err("async cleanup retained open synchronous glue");
                    }
                }
                Operation::Method(Method::Synchronous(method)) => {
                    if !matches!(
                        facts.types.kind(method.ty()),
                        Some(Kind::FunctionItem { .. })
                    ) {
                        return Err("async cleanup lost its actual synchronous method");
                    }
                }
                Operation::Method(Method::Asynchronous(method)) => {
                    let ty = if let Some(&child) = opened.get(&method) {
                        child
                    } else {
                        let child = open_child(facts, method, region)?.future;
                        facts.charge_caller_inputs(1, 64)?;
                        opened.insert(method, child);
                        child
                    };
                    retain(facts, &mut storage, ty)?;
                }
            }
            Ok(())
        })?;
        Ok(storage)
    }
}

fn push_fields(
    facts: &Declarations,
    work: &mut Vec<Work<'_>>,
    fields: &[(Place, TypeId)],
) -> Result<(), &'static str> {
    for &(projection, child) in fields.iter().rev() {
        retain(facts, work, Work::Field(projection, child))?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) struct OpenedChild {
    pub signature: TypeId,
    pub reference: TypeId,
    pub pin: TypeId,
    pub opaque: TypeId,
    pub future: TypeId,
}

pub(crate) fn open_child(
    facts: &mut Declarations,
    method: Instance,
    region: RegionId,
) -> Result<OpenedChild, &'static str> {
    let Some(Kind::FunctionItem { signature, .. }) = facts.types.kind(method.ty()) else {
        return Err("generated cleanup requires its actual selected child");
    };
    let Some(Kind::Function {
        bound_regions: 1, ..
    }) = facts.types.kind(signature)
    else {
        return Err("generated cleanup child requires its own receiver binder");
    };
    let (types, payments) = facts.caller_input_store()?;
    let pay = |work, bytes| payments.charge(work, bytes);
    pay(1, size_of::<RegionId>())?;
    let signature = Bound::new(vec![region]).signature_charged(types, signature, 0, &pay)?;
    let Some(Kind::Function {
        parameters,
        result: opaque,
        ..
    }) = types.kind(signature)
    else {
        return Err("generated child lost its actual opened signature");
    };
    let Some(&[pin]) = types.list(parameters) else {
        return Err("generated child lost its actual Pin input");
    };
    let Some(Kind::Adt(_, arguments)) = types.kind(pin) else {
        return Err("generated child requires its actual nominal Pin");
    };
    let mut arguments = types
        .arguments(arguments)
        .ok_or("generated child lost its actual Pin argument")?;
    let (Some(crate::types::arguments::Argument::Type(reference)), None) =
        (arguments.next(), arguments.next())
    else {
        return Err("generated child changed its actual Pin arity");
    };
    if !matches!(types.kind(reference), Some(Kind::Reference { mutable: true, region: actual, .. })
        if actual == region)
    {
        return Err("generated child lost its actual opened unique borrow");
    }
    let Some(Kind::Opaque(identity, arguments)) = types.kind(opaque) else {
        return Err("generated child lost its actual opened opaque result");
    };
    let future = types.intern_observed::<true>(
        Kind::Future {
            identity,
            arguments,
        },
        &pay,
    )?;
    Ok(OpenedChild {
        signature,
        reference,
        pin,
        opaque,
        future,
    })
}
