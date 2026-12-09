//! A definitely vacant product field is skipped without reading its storage.
use super::{
    Action, Body, Kind, NeedsDrop, Place, Projection, ProjectionId, ProjectionKind, TypeId, compact,
};
use crate::{
    body::{coroutines::PartialStorage, ir::FrameVacancyKind},
    sema::{
        members::{FieldId, Selection},
        model::Declarations,
    },
    support::hash::HashSet,
    types::aggregate,
};

pub(super) struct Builder<'a> {
    facts: &'a Declarations,
    frame: &'a [TypeId],
    original: &'a Body,
    projections: Vec<Projection>,
}

impl<'a> Builder<'a> {
    pub(super) fn new(facts: &'a Declarations, frame: &'a [TypeId], original: &'a Body) -> Self {
        Self {
            facts,
            frame,
            original,
            projections: Vec::new(),
        }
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
            if vacant.remove(&selection)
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
            out.extend([Action::Project(id), Action::FutureDrop(id)]);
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

fn vacancies(original: &Body, proof: &PartialStorage) -> Result<HashSet<Selection>, &'static str> {
    let mut vacant = HashSet::default();
    for hole in &*proof.holes {
        let Some(Projection {
            base: Place::Local(root),
            kind: ProjectionKind::Field(field),
            ..
        }) = original.projections.get(hole.projection.0 as usize)
        else {
            return Err("partial cancellation requires a fixed authored field");
        };
        if *root != proof.local || hole.kind != FrameVacancyKind::Vacant || !vacant.insert(*field) {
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
