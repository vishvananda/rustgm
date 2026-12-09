//! Concrete products retain declaration-order child paths and selected destructors.
pub(super) mod dropee_order;
use super::{Cleanup, classify};
use crate::{
    resolve::package::Error,
    sema::{
        members::{FieldId, Selection},
        model::Declarations,
    },
    support::{hash::HashMap, retained::Growth},
    types::{
        Kind, TypeId,
        aggregate::{FieldDestruction, Kind as Aggregate},
        instance::Instance,
    },
};
pub(crate) use dropee_order::{OpenedChild, Operation, open_child};

#[derive(Clone, Copy)]
pub(crate) enum Method {
    Synchronous(Instance),
    Asynchronous(Instance),
}

/// A field or an element genuinely owned by the exact dropee layout.
#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub(crate) enum Place {
    Field(Selection),
    Element(u64),
    BoxContent,
}

#[derive(Clone, Copy)]
struct Child {
    projection: Place,
    ty: TypeId,
}

enum Children {
    Fields {
        entries: Box<[Child]>,
        owned_box: bool,
    },
    Array {
        element: TypeId,
        length: u64,
    },
}

impl Children {
    fn types(&self) -> impl DoubleEndedIterator<Item = TypeId> + '_ {
        let (fields, array) = match self {
            Self::Fields { entries, .. } => (entries.as_ref(), None),
            Self::Array { element, length } => (&[][..], (*length != 0).then_some(*element)),
        };
        // An array checks its element recipe once before selecting any sites.
        fields.iter().map(|field| field.ty).chain(array)
    }

    fn sites(&self) -> impl Iterator<Item = Child> + '_ {
        let (fields, array) = match self {
            Self::Fields { entries, .. } => (entries.as_ref(), None),
            Self::Array { element, length } => (&[][..], Some((*element, *length))),
        };
        fields
            .iter()
            .copied()
            .chain(array.into_iter().flat_map(|(element, length)| {
                (0..length).map(move |index| Child {
                    projection: Place::Element(index),
                    ty: element,
                })
            }))
    }

    fn site_count(&self) -> Result<usize, &'static str> {
        match self {
            Self::Fields { entries, .. } => Ok(entries.len()),
            Self::Array { length, .. } => {
                usize::try_from(*length).map_err(|_| "async array length exceeds host size")
            }
        }
    }
}

pub(crate) enum Recipe {
    Empty,
    Synchronous(TypeId),
    Product {
        method: Option<Method>,
        /// The actual Box storage destructor runs after the pointee but
        /// before any cleanup of the allocator's owned storage.
        release_box: Option<Instance>,
        fields: Box<[(Place, TypeId)]>,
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
    Seal(TypeId, Option<Children>),
}

impl Plan {
    #[cfg(test)]
    pub(crate) fn build(
        report: &crate::resolve::expansion::Report,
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
                            children
                                .as_ref()
                                .map_or(1, |row| row.types().size_hint().0 + 1),
                        );
                        facts
                            .charge_caller_inputs(growth.work, growth.bytes)
                            .map_err(Error::unlocated)?;
                        let start = work.len();
                        if let Some(children) = &children {
                            work.extend(children.types().rev().map(Work::Enter));
                        }
                        work.push(Work::Seal(ty, children));
                        work[start..].rotate_right(1);
                    }
                },
                Work::Seal(ty, children) => {
                    let recipe = seal(facts, &states, ty, children.as_ref(), &mut select)?;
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
}

fn seal(
    facts: &mut Declarations,
    states: &HashMap<TypeId, State>,
    ty: TypeId,
    children: Option<&Children>,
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
    for child in children.types() {
        let Some(State::Completed {
            asynchronous,
            needed: child_needed,
        }) = states.get(&child)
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
    let (method, release_box) = if matches!(
        children,
        Children::Fields {
            owned_box: true,
            ..
        }
    ) {
        let Some(Method::Synchronous(release)) = method else {
            return Err(Error::unlocated(
                "async Box cleanup lost its actual storage destructor",
            ));
        };
        (None, Some(release))
    } else {
        (method, None)
    };
    let sites = children.site_count().map_err(Error::unlocated)?;
    facts
        .charge_caller_inputs(sites, sites.saturating_mul(size_of::<(Place, TypeId)>()))
        .map_err(Error::unlocated)?;
    Ok(Recipe::Product {
        method,
        release_box,
        fields: children
            .sites()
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

fn product(facts: &mut Declarations, ty: TypeId) -> Result<Option<Children>, &'static str> {
    let content = facts.aggregates.box_content(&facts.types, ty)?;
    if content.is_some() && classify(facts, ty)? != Cleanup::Asynchronous {
        return Ok(None);
    }
    let (fields, first) = match facts.types.kind(ty) {
        Some(Kind::Tuple(fields)) => (fields, None),
        Some(Kind::Array { element, length }) => {
            return Ok(Some(Children::Array { element, length }));
        }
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
    let sites = fields.len().saturating_add(usize::from(content.is_some()));
    facts.charge_caller_inputs(sites, sites.saturating_mul(size_of::<Child>()))?;
    let entries = content
        .into_iter()
        .map(|ty| Child {
            projection: Place::BoxContent,
            ty,
        })
        .chain((0..).zip(fields).map(|(ordinal, &ty)| Child {
            projection: Place::Field(first.map_or(Selection::Tuple(ordinal), |first| {
                Selection::Nominal(FieldId(first + ordinal))
            })),
            ty,
        }))
        .collect();
    Ok(Some(Children::Fields {
        entries,
        owned_box: content.is_some(),
    }))
}

fn retain<T>(facts: &Declarations, values: &mut Vec<T>, value: T) -> Result<(), &'static str> {
    let growth = Growth::vector::<T>(values.len(), values.capacity(), 1);
    facts.charge_caller_inputs(growth.work, growth.bytes)?;
    values.push(value);
    Ok(())
}
