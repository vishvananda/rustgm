//! Vacant or conditional fields use exactly the original ownership snapshot.
use super::{
    Action, Body, Kind, NeedsDrop, Place, Projection, ProjectionId, ProjectionKind, TypeId, compact,
};
use crate::{
    body::{
        coroutines::{AwaitPoint, PartialStorage},
        ir::FrameVacancyKind,
    },
    sema::{
        members::{FieldId, Selection},
        model::Declarations,
    },
    support::hash::HashMap,
    types::aggregate,
};

pub(super) struct Builder<'a> {
    facts: &'a Declarations,
    frame: &'a [TypeId],
    original: &'a Body,
    projections: Vec<Projection>,
    flags: HashMap<ProjectionId, ProjectionId>,
}

impl<'a> Builder<'a> {
    pub(super) fn new(facts: &'a Declarations, frame: &'a [TypeId], original: &'a Body) -> Self {
        Self {
            facts,
            frame,
            original,
            projections: Vec::new(),
            flags: HashMap::default(),
        }
    }

    pub(super) fn occupancy(&mut self, point: &AwaitPoint, start: u32) -> Result<(), &'static str> {
        self.flags.clear();
        let mut next = start;
        self.facts.charge_caller_inputs(
            point.spill_count() + point.flag_count(),
            point
                .flag_count()
                .saturating_mul(4 * size_of::<ProjectionId>()),
        )?;
        for place in point.spill_values() {
            let Place::Local(local) = place else { continue };
            let Some(proof) = point.partial_local(local) else {
                continue;
            };
            for hole in &proof.holes {
                if hole.kind != FrameVacancyKind::MaybeShallow {
                    continue;
                }
                if self.frame.get(next as usize)
                    != Some(&TypeId::primitive(crate::types::Primitive::Bool))
                    || self
                        .flags
                        .insert(hole.projection, ProjectionId(next + 1))
                        .is_some()
                {
                    return Err("partial cancellation changed its actual flag coordinate");
                }
                next += 1;
            }
        }
        if (next - start) as usize != point.flag_count() {
            return Err("partial cancellation lost an original initialization bit");
        }
        Ok(())
    }

    pub(super) fn finish(self) -> Box<[Projection]> {
        self.projections.into_boxed_slice()
    }

    pub(super) fn append(
        &mut self,
        needs: &mut NeedsDrop,
        coordinate: u32,
        proof: &PartialStorage,
        out: &mut Vec<Action>,
    ) -> Result<(), &'static str> {
        let parent = ProjectionId(coordinate + 1);
        let ty = *self
            .frame
            .get(coordinate as usize)
            .ok_or("partial cancellation lost its actual frame field")?;
        let (types, first) = product(self.facts, ty)?;
        let growth = types
            .len()
            .saturating_add(proof.holes.len().saturating_mul(2));
        self.facts.charge_caller_inputs(
            growth,
            growth.saturating_mul(size_of::<Projection>() + 2 * size_of::<Action>()),
        )?;
        let mut vacant = vacancies(self.original, proof)?;
        let mut projected = false;
        for (ordinal, &field) in (0..).zip(types) {
            let selection = first.map_or(Selection::Tuple(ordinal), |first| {
                Selection::Nominal(FieldId(first + ordinal))
            });
            let vacancy = vacant.remove(&selection);
            if matches!(vacancy, Some((FrameVacancyKind::Vacant, _)))
                || !needs.demand(&self.facts.types, &self.facts.aggregates, field)?
            {
                continue;
            }
            if !projected {
                out.push(Action::Project(parent));
                projected = true;
            }
            let id = ProjectionId(compact(self.frame.len() + 1 + self.projections.len())?);
            self.projections.push(Projection {
                base: Place::Projection(parent),
                kind: ProjectionKind::Field(selection),
                ty: field,
            });
            out.push(Action::Project(id));
            if let Some((FrameVacancyKind::MaybeShallow, original)) = vacancy {
                let flag = *self
                    .flags
                    .get(&original)
                    .ok_or("partial cancellation lost its actual persisted flag")?;
                out.extend([
                    Action::Project(flag),
                    Action::FutureDropIf {
                        projection: id,
                        flag,
                    },
                ]);
            } else {
                out.push(Action::FutureDrop(id));
            }
        }
        if !vacant.is_empty() {
            return Err("partial cancellation changed its checked vacant fields");
        }
        Ok(())
    }
}

fn product(facts: &Declarations, ty: TypeId) -> Result<(&[TypeId], Option<u32>), &'static str> {
    let (fields, first) = match facts.types.kind(ty) {
        Some(Kind::Tuple(fields)) => (fields, None),
        Some(Kind::Adt(item, _)) if facts.destructors.item(item).is_none() => {
            let shape = facts.aggregates.shape(&facts.types, ty)?;
            let [variant] = facts.members.variants(item) else {
                return Err("partial cancellation requires one checked product variant");
            };
            if shape.definition.kind != aggregate::Kind::Struct {
                return Err("partial cancellation requires a fixed product");
            }
            let fields = shape
                .variant(0)
                .ok_or("partial cancellation lost its actual product shape")?
                .fields;
            (
                fields,
                Some(facts.members.variants[variant.0 as usize].start),
            )
        }
        _ => return Err("partial cancellation cannot skip a custom destructor"),
    };
    Ok((
        facts
            .types
            .list(fields)
            .ok_or("partial cancellation lost its actual product fields")?,
        first,
    ))
}

fn vacancies(
    original: &Body,
    proof: &PartialStorage,
) -> Result<HashMap<Selection, (FrameVacancyKind, ProjectionId)>, &'static str> {
    let mut vacant = HashMap::default();
    for hole in &*proof.holes {
        let Some(Projection {
            base: Place::Local(root),
            kind: ProjectionKind::Field(field),
            ..
        }) = original.projections.get(hole.projection.0 as usize)
        else {
            return Err("partial cancellation requires a fixed authored field");
        };
        if *root != proof.local
            || vacant
                .insert(*field, (hole.kind, hole.projection))
                .is_some()
        {
            return Err("partial cancellation requires its exact distinct vacant fields");
        }
    }
    Ok(vacant)
}

pub(super) fn validate(
    parts: &[Projection],
    body: &Body,
    first: usize,
) -> Result<(), &'static str> {
    if parts.iter().zip(&body.projections[first..]).any(|(expected, actual)| {
        expected.base != actual.base
            || expected.ty != actual.ty
            || !matches!((expected.kind, actual.kind), (ProjectionKind::Field(a), ProjectionKind::Field(b)) if a == b)
    }) {
        return Err("future cancellation changed its checked partial field coordinates");
    }
    Ok(())
}
