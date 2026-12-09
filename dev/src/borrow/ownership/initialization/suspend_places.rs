//! Fixed moved fields are recoverable without reading the whole stored value.
use super::{Facts, Point, Status};
use crate::{
    body::{
        coroutines::{FrameVacancy, PartialAwait, PartialStorage},
        ir::{LocalId, Owner, Place, ProjectionId, ProjectionKind, Rvalue},
    },
    borrow::ownership::{Path, PathId, Paths, Root, paths::Access},
    support::hash::{HashMap, HashSet},
};

struct Candidate {
    local: LocalId,
    paths: Vec<PathId>,
}

#[derive(Default)]
pub(super) struct Candidates {
    locals: Vec<Candidate>,
    places: HashMap<PathId, ProjectionId>,
}

impl Candidates {
    pub(super) fn new(facts: &Facts<'_>) -> Self {
        let body = facts.body();
        let paths = &facts.ownership.paths;
        let mut moved = HashSet::default();
        if !matches!(body.owner, Owner::AsyncBody { .. })
            || !body
                .values
                .iter()
                .any(|value| matches!(value.kind, Rvalue::Await { .. }))
        {
            return Self::default();
        }
        for (value, usage) in body.values.iter().zip(&facts.ownership.uses) {
            if usage.moves()
                && let Rvalue::Read(Place::Projection(id)) = value.kind
                && let Some(path) = fixed_path(paths, id)
                && let Root::Local(local) = paths.entries[path.0 as usize].root
            {
                moved.insert(local);
            }
        }
        if moved.is_empty() {
            return Self::default();
        }
        let mut blocks: HashMap<LocalId, Vec<PathId>> = HashMap::default();
        for (id, path) in (0..).zip(&paths.entries) {
            if path.parent.is_some()
                && let Root::Local(local) = path.root
                && moved.contains(&local)
            {
                blocks.entry(local).or_default().push(PathId(id));
            }
        }
        let mut locals = Vec::with_capacity(blocks.len());
        for (local, mut members) in blocks {
            members.sort_unstable_by_key(|path| paths.entries[path.0 as usize].start);
            locals.push(Candidate {
                local,
                paths: members,
            });
        }
        locals.sort_unstable_by_key(|candidate| candidate.local.0);
        let mut places = HashMap::default();
        for (id, projection) in (0..).zip(&body.projections) {
            if matches!(
                projection.kind,
                ProjectionKind::Field(_) | ProjectionKind::ConstantIndex(_)
            ) && let Some(path) = fixed_path(paths, ProjectionId(id))
                && let Root::Local(local) = paths.entries[path.0 as usize].root
                && moved.contains(&local)
            {
                places.entry(path).or_insert(ProjectionId(id));
            }
        }
        Self { locals, places }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.locals.is_empty()
    }

    pub(super) fn at_await(
        &self,
        paths: &Paths,
        point: &mut Point<'_>,
        statement: u32,
    ) -> Result<Option<PartialAwait>, &'static str> {
        let mut storage = Vec::new();
        for candidate in &self.locals {
            let root = &paths.entries[candidate.local.0 as usize];
            if point.status(root)? == Status::Conditional
                && point.bit(root.start)? == Status::Always
                && let Some(holes) = self.holes(paths, point, candidate, root)?
            {
                storage.push(PartialStorage {
                    local: candidate.local,
                    holes,
                });
            }
        }
        Ok((!storage.is_empty()).then(|| PartialAwait {
            statement,
            storage: storage.into_boxed_slice(),
        }))
    }

    fn holes(
        &self,
        paths: &Paths,
        point: &mut Point<'_>,
        candidate: &Candidate,
        root: &Path,
    ) -> Result<Option<Box<[FrameVacancy]>>, &'static str> {
        let mut holes = Vec::new();
        let mut skipped = root.start + 1;
        for id in &candidate.paths {
            let path = &paths.entries[id.0 as usize];
            if path.start < skipped || path.start == path.end {
                continue;
            }
            match point.status(path)? {
                Status::Always => skipped = path.end,
                Status::Never => {
                    let Some(&place) = self.places.get(id) else {
                        return Ok(None);
                    };
                    holes.push(FrameVacancy {
                        projection: place,
                        maybe_initialized: false,
                    });
                    skipped = path.end;
                }
                Status::Conditional if point.bit(path.start)? == Status::Always => {}
                Status::Conditional if path.end == path.start + 1 => {
                    let Some(&projection) = self.places.get(id) else {
                        return Ok(None);
                    };
                    holes.push(FrameVacancy {
                        projection,
                        maybe_initialized: true,
                    });
                }
                Status::Conditional => return Ok(None),
            }
        }
        Ok((!holes.is_empty()).then(|| holes.into_boxed_slice()))
    }
}

fn fixed_path(paths: &Paths, id: ProjectionId) -> Option<PathId> {
    let place = paths.projections.get(id.0 as usize)?;
    if place.access != Access::Owned || place.union || place.indexed || place.empty {
        return None;
    }
    let path = place.path?;
    paths.entries[path.0 as usize].parent?;
    Some(path)
}
