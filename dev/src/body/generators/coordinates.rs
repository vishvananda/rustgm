//! Save checked array indices, not machine addresses into a movable generator.
use super::{FixedRoot, fixed_projection_roots, frame_slot, number};
use crate::{
    body::{
        coroutines::YieldPoint,
        ir::{Body, Place, ProjectionId, ProjectionKind},
    },
    types::{Primitive, TypeId},
};

type IndexSlots = Vec<(ProjectionId, Place)>;

pub(crate) struct Inventory {
    pub(crate) fixed: Vec<Option<FixedRoot>>,
    roots: Vec<Option<FixedRoot>>,
    pub(crate) indexes: Vec<ProjectionId>,
}

impl Inventory {
    pub(crate) fn collect(body: &Body, points: &[YieldPoint]) -> Result<Self, &'static str> {
        let fixed = fixed_projection_roots(body)?;
        let mut inventory = Self {
            roots: Vec::new(),
            fixed,
            indexes: Vec::new(),
        };
        if points
            .iter()
            .flat_map(|point| &point.live_after)
            .all(|place| match *place {
                Place::Projection(id) => inventory
                    .fixed
                    .get(id.0 as usize)
                    .is_some_and(Option::is_some),
                Place::Local(_) | Place::Static(_) => true,
                Place::Temporary(_) => false,
            })
        {
            return Ok(inventory);
        }
        // All bases precede their users, including the fixed selectors
        // between dynamic indexes in a multidimensional array.
        inventory.roots.reserve(inventory.fixed.len());
        for projection in &body.projections {
            let root = relative(projection.kind)
                .then(|| inventory.root(projection.base))
                .flatten();
            inventory.roots.push(root);
        }
        inventory.collect_indexes(body, points)?;
        Ok(inventory)
    }

    pub(super) fn bind_indexes(
        &self,
        body: &mut Body,
        frame: Place,
        slots: &mut impl Iterator<Item = (usize, TypeId)>,
    ) -> Result<(u32, IndexSlots), &'static str> {
        let mut indexes = Vec::with_capacity(self.indexes.len());
        let base = number(body.projections.len().saturating_add(self.indexes.len()))?;
        for &id in &self.indexes {
            let field = frame_slot(
                body,
                frame,
                TypeId::primitive(Primitive::Usize),
                slots.next(),
            )?;
            let native =
                id.0.checked_add(base)
                    .ok_or("generator array coordinate capacity exceeded")?;
            indexes.push((ProjectionId(native), field));
        }
        Ok((base, indexes))
    }

    pub(crate) fn root(&self, place: Place) -> Option<FixedRoot> {
        match place {
            Place::Local(id) => Some(FixedRoot::Local(id)),
            Place::Static(id) => Some(FixedRoot::Static(id)),
            Place::Projection(id) => {
                let roots = if self.roots.is_empty() {
                    &self.fixed
                } else {
                    &self.roots
                };
                roots.get(id.0 as usize).copied().flatten()
            }
            Place::Temporary(_) => None,
        }
    }

    fn collect_indexes(&mut self, body: &Body, points: &[YieldPoint]) -> Result<(), &'static str> {
        if points.is_empty() {
            return Ok(());
        }
        let mut visited = vec![false; self.roots.len()];
        for &live in points.iter().flat_map(|point| &point.live_after) {
            if self.root(live).is_none() {
                return Err(
                    "generator cannot save this evaluated temporary or computed address across yield",
                );
            }
            let mut place = live;
            while let Place::Projection(id) = place {
                let index = id.0 as usize;
                if self.fixed[index].is_some() || std::mem::replace(&mut visited[index], true) {
                    break;
                }
                let projection = &body.projections[index];
                if dynamic(projection.kind) {
                    self.indexes.push(id);
                }
                place = projection.base;
            }
        }
        self.indexes.sort_unstable_by_key(|id| id.0);
        Ok(())
    }
}

pub(super) const fn dynamic(kind: ProjectionKind) -> bool {
    matches!(
        kind,
        ProjectionKind::Index { .. } | ProjectionKind::IndexParameter { .. }
    )
}

const fn relative(kind: ProjectionKind) -> bool {
    dynamic(kind)
        || matches!(
            kind,
            ProjectionKind::Field(_)
                | ProjectionKind::UnionField(_)
                | ProjectionKind::ConstantIndex(_)
                | ProjectionKind::Subarray { .. }
                | ProjectionKind::CaptureBoundary { .. }
        )
}

/// The native entry can rebuild these paths from actual frame cells. This
/// data is created only by generator lowering, never by authored metadata.
#[derive(Default)]
pub(crate) struct Replay {
    first: u32,
    roots: Vec<Option<Place>>,
    slots: IndexSlots,
}
impl Replay {
    pub(super) fn new(
        inventory: &Inventory,
        body: &Body,
        slots: IndexSlots,
        first: u32,
        relocate: impl Fn(Place) -> Result<Place, &'static str>,
    ) -> Result<Self, &'static str> {
        if slots.is_empty() {
            return Ok(Self::default());
        }
        let mut roots = Vec::with_capacity(body.projections.len());
        let mut checks = inventory.indexes.iter().peekable();
        for (i, projection) in body.projections.iter().enumerate() {
            let saved = checks.next_if(|id| id.0 as usize == i).is_some();
            let Some(root) = inventory.roots[i] else {
                roots.push(None);
                continue;
            };
            let base = match projection.base {
                Place::Projection(id) => roots.get(id.0 as usize).copied().flatten(),
                _ => None,
            };
            let native_root = if saved {
                let root = match root {
                    FixedRoot::Local(id) => Place::Local(id),
                    FixedRoot::Static(id) => Place::Static(id),
                };
                Some(relocate(root)?)
            } else if dynamic(projection.kind) {
                None
            } else {
                base
            };
            roots.push(native_root);
        }
        if checks.next().is_some() {
            return Err("generator replay lost its checked array coordinate");
        }
        Ok(Self {
            first,
            roots,
            slots,
        })
    }

    pub(crate) fn anchor(&self, id: ProjectionId) -> Option<Place> {
        self.roots
            .get(id.0.checked_sub(self.first)? as usize)
            .copied()
            .flatten()
    }

    pub(crate) fn slot(&self, id: ProjectionId) -> Option<Place> {
        self.slots
            .binary_search_by_key(&id.0, |(key, _)| key.0)
            .ok()
            .map(|index| self.slots[index].1)
    }

    pub(super) fn retained_bytes(&self) -> usize {
        crate::support::retained::vector(&self.roots)
            .saturating_add(crate::support::retained::vector(&self.slots))
    }
}
