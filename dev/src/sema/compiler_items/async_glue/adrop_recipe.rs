//! Concrete products retain declaration-order child paths and selected destructors.
use super::{Cleanup, classify};
use crate::{
    resolve::{expansion::Report, package::Error},
    sema::{
        members::{FieldId, Selection},
        model::Declarations,
    },
    support::{hash::HashMap, retained::Growth},
    types::{
        Kind, RegionId, TypeId,
        aggregate::{FieldDestruction, Kind as Aggregate},
        instance::Instance,
        substitute::Bound,
    },
};

#[derive(Clone, Copy)]
pub(crate) enum Method {
    Synchronous(Instance),
    Asynchronous(Instance),
}

#[derive(Clone, Copy)]
struct Child {
    projection: Selection,
    ty: TypeId,
}

pub(crate) enum Recipe {
    Empty,
    Synchronous(TypeId),
    Product {
        method: Option<Method>,
        fields: Box<[(Selection, TypeId)]>,
    },
}

pub(crate) struct Plan {
    root: TypeId,
    rows: Vec<(TypeId, Recipe)>,
}

enum State {
    Active,
    Completed { asynchronous: bool, needed: bool },
}
enum Work {
    Enter(TypeId),
    Seal(TypeId, Option<Box<[Child]>>),
}

impl Plan {
    pub(crate) fn build(
        report: &Report,
        facts: &mut Declarations,
        target: TypeId,
    ) -> Result<Self, Error> {
        Self::with_selection(facts, target, |facts, ty| {
            super::source_async_drop_member(report, facts, ty)
        })
    }

    pub(in crate::sema) fn checked(
        facts: &mut Declarations,
        target: TypeId,
        operation: Option<crate::sema::compiler_items::async_cleanup::Operation>,
    ) -> Result<Self, Error> {
        Self::with_selection(facts, target, |facts, ty| {
            super::adrop_dispatch::selected_method(facts, ty, operation)
        })
    }

    fn with_selection(
        facts: &mut Declarations,
        target: TypeId,
        mut select: impl FnMut(&mut Declarations, TypeId) -> Result<Option<Instance>, Error>,
    ) -> Result<Self, Error> {
        let mut plan = Self {
            root: target,
            rows: Vec::new(),
        };
        let mut states = HashMap::default();
        let mut work = Vec::new();
        retain(facts, &mut work, Work::Enter(target)).map_err(Error::unlocated)?;
        while let Some(item) = work.pop() {
            match item {
                Work::Enter(ty) => match states.get(&ty) {
                    Some(State::Active) => {
                        return Err(Error::unlocated("recursive by-value async cleanup product"));
                    }
                    Some(State::Completed { .. }) => {}
                    None => {
                        let children = product(facts, ty).map_err(Error::unlocated)?;
                        let growth =
                            Growth::map::<TypeId, State>(states.len(), states.capacity(), 1);
                        facts
                            .charge_caller_inputs(growth.work + 1, growth.bytes)
                            .map_err(Error::unlocated)?;
                        states.insert(ty, State::Active);
                        let growth = Growth::vector::<Work>(
                            work.len(),
                            work.capacity(),
                            children.as_deref().map_or(1, |row| row.len() + 1),
                        );
                        facts
                            .charge_caller_inputs(growth.work, growth.bytes)
                            .map_err(Error::unlocated)?;
                        let start = work.len();
                        if let Some(children) = &children {
                            work.extend(children.iter().rev().map(|child| Work::Enter(child.ty)));
                        }
                        work.push(Work::Seal(ty, children));
                        work[start..].rotate_right(1);
                    }
                },
                Work::Seal(ty, children) => {
                    let recipe = seal(facts, &states, ty, children.as_deref(), &mut select)?;
                    let asynchronous = matches!(recipe, Recipe::Product { .. });
                    let needed = !matches!(recipe, Recipe::Empty);
                    states.insert(
                        ty,
                        State::Completed {
                            asynchronous,
                            needed,
                        },
                    );
                    retain(facts, &mut plan.rows, (ty, recipe)).map_err(Error::unlocated)?;
                }
            }
        }
        Ok(plan)
    }

    /// Lend only the exact checked recipe. Code generation still needs its
    /// complete frame, poll and cancellation permit.
    pub(crate) fn parts(&self) -> (TypeId, &[(TypeId, Recipe)]) {
        (self.root, &self.rows)
    }

    /// Native fields for the exact authored method futures, in source order.
    /// Each path gets its own coordinate even when the nominal recipe is shared.
    pub(in crate::sema) fn child_storage(
        &self,
        facts: &mut Declarations,
        region: RegionId,
    ) -> Result<Vec<TypeId>, &'static str> {
        facts.charge_caller_inputs(self.rows.len(), self.rows.len().saturating_mul(64))?;
        let mut by_type = HashMap::default();
        by_type.extend(self.rows.iter().map(|(ty, recipe)| (*ty, recipe)));
        let mut work = Vec::new();
        retain(facts, &mut work, self.root)?;
        let mut storage = Vec::new();
        let mut opened = HashMap::default();
        while let Some(ty) = work.pop() {
            facts.charge_caller_inputs(1, 0)?;
            let recipe = by_type
                .get(&ty)
                .ok_or("async cleanup lost its actual field recipe")?;
            if let Recipe::Product { method, fields } = recipe {
                if let Some(Method::Asynchronous(method)) = *method {
                    let ty = if let Some(&child) = opened.get(&method) {
                        child
                    } else {
                        let child = open_child(facts, method, region)?;
                        facts.charge_caller_inputs(1, 64)?;
                        opened.insert(method, child);
                        child
                    };
                    retain(facts, &mut storage, ty)?;
                }
                for &(_, child) in fields.iter().rev() {
                    retain(facts, &mut work, child)?;
                }
            }
        }
        Ok(storage)
    }
}

fn open_child(
    facts: &mut Declarations,
    method: Instance,
    region: RegionId,
) -> Result<TypeId, &'static str> {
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
    let Some(Kind::Function { result, .. }) = types.kind(signature) else {
        return Err("generated child lost its actual opened signature");
    };
    let Some(Kind::Opaque(identity, arguments)) = types.kind(result) else {
        return Err("generated child lost its actual opened opaque result");
    };
    types.intern_observed::<true>(
        Kind::Future {
            identity,
            arguments,
        },
        &pay,
    )
}

fn seal(
    facts: &mut Declarations,
    states: &HashMap<TypeId, State>,
    ty: TypeId,
    children: Option<&[Child]>,
    select: &mut impl FnMut(&mut Declarations, TypeId) -> Result<Option<Instance>, Error>,
) -> Result<Recipe, Error> {
    let Some(children) = children else {
        return match classify(facts, ty).map_err(Error::unlocated)? {
            Cleanup::None => Ok(Recipe::Empty),
            Cleanup::Synchronous => Ok(Recipe::Synchronous(ty)),
            Cleanup::Asynchronous => Err(Error::unlocated(
                "async cleanup requires an executable non-product recipe",
            )),
        };
    };
    let [mut nested, mut needed] = [false; 2];
    for child in children {
        let Some(State::Completed {
            asynchronous,
            needed: child_needed,
        }) = states.get(&child.ty)
        else {
            return Err(Error::unlocated(
                "async cleanup product lost a completed child shape",
            ));
        };
        nested |= *asynchronous;
        needed |= *child_needed;
    }
    let direct = select(facts, ty)?;
    if direct.is_none() && !nested {
        let custom = matches!(facts.types.kind(ty), Some(Kind::Adt(item,_)) if facts.destructors.item(item).is_some());
        return Ok(if needed || custom {
            Recipe::Synchronous(ty)
        } else {
            Recipe::Empty
        });
    }
    let method = if let Some(direct) = direct {
        Some(Method::Asynchronous(direct))
    } else {
        crate::sema::destructors::select(facts, ty)
            .map_err(Error::unlocated)?
            .map(Method::Synchronous)
    };
    facts
        .charge_caller_inputs(
            children.len(),
            children.len() * size_of::<(Selection, TypeId)>(),
        )
        .map_err(Error::unlocated)?;
    Ok(Recipe::Product {
        method,
        fields: children
            .iter()
            .filter(|child| {
                matches!(
                    states.get(&child.ty),
                    Some(State::Completed { needed: true, .. })
                )
            })
            .map(|child| (child.projection, child.ty))
            .collect(),
    })
}

fn product(facts: &mut Declarations, ty: TypeId) -> Result<Option<Box<[Child]>>, &'static str> {
    if facts.aggregates.box_content(&facts.types, ty)?.is_some() {
        return Ok(None);
    }
    let (fields, first) = match facts.types.kind(ty) {
        Some(Kind::Tuple(fields)) => (fields, None),
        Some(Kind::Adt(item, _))
            if facts.aggregates.destruction(item) == Some(FieldDestruction::Fields) =>
        {
            facts.aggregates.prepare(&mut facts.types, ty)?;
            let shape = facts.aggregates.shape(&facts.types, ty)?;
            if shape.definition.kind != Aggregate::Struct {
                return Ok(None);
            }
            let [variant] = facts.members.variants(item) else {
                return Err("async cleanup struct lost its actual declaration fields");
            };
            let fields = shape
                .variant(0)
                .ok_or("async cleanup struct lost its actual layout fields")?
                .fields;
            (
                fields,
                Some(facts.members.variants[variant.0 as usize].start),
            )
        }
        _ => return Ok(None),
    };
    let fields = facts
        .types
        .list(fields)
        .ok_or("async cleanup lost its owning product fields")?;
    facts.charge_caller_inputs(fields.len(), fields.len() * size_of::<Child>())?;
    Ok(Some(
        (0..)
            .zip(fields)
            .map(|(ordinal, &ty)| Child {
                projection: first.map_or(Selection::Tuple(ordinal), |first| {
                    Selection::Nominal(FieldId(first + ordinal))
                }),
                ty,
            })
            .collect(),
    ))
}

fn retain<T>(facts: &Declarations, values: &mut Vec<T>, value: T) -> Result<(), &'static str> {
    let growth = Growth::vector::<T>(values.len(), values.capacity(), 1);
    facts.charge_caller_inputs(growth.work, growth.bytes)?;
    values.push(value);
    Ok(())
}
