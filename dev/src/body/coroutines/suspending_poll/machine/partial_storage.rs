//! A verified snapshot of fixed vacancies survives the physical backing transfer.
use super::{Action, AwaitPoint, BlockId, Body, FrameVacancy, LocalId, ProjectionId, READY, Stage};
use crate::support::retained::Growth;

pub(super) fn growth(points: &[AwaitPoint]) -> (usize, Growth) {
    let mut holes = 0usize;
    let mut duties = Growth::default();
    let sites = points
        .iter()
        .filter(|point| !point.partial.is_empty())
        .count();
    duties.include(Growth::vector::<Site>(0, 0, sites));
    for point in points {
        duties.include(Growth::vector::<Saved>(0, 0, point.partial.len()));
        for part in &point.partial {
            holes = holes.saturating_add(part.holes.len());
            duties.include(Growth::vector::<FrameVacancy>(
                0,
                0,
                part.holes.len().saturating_mul(2),
            ));
        }
    }
    (holes, duties)
}

pub(super) fn holes(
    point: &AwaitPoint,
    body: &Body,
    local: LocalId,
    offset: u32,
) -> Result<Box<[FrameVacancy]>, &'static str> {
    let Ok(slot) = point
        .partial
        .binary_search_by_key(&local.0, |slot| slot.local.0)
    else {
        return Ok(Box::default());
    };
    point.partial[slot]
        .holes
        .iter()
        .map(|source| {
            let id = ProjectionId(
                source
                    .projection
                    .0
                    .checked_add(offset)
                    .ok_or("future vacancy coordinate overflow")?,
            );
            crate::body::coroutines::hole(body, id, LocalId(local.0 + 2))?;
            Ok(FrameVacancy {
                projection: id,
                maybe_initialized: source.maybe_initialized,
            })
        })
        .collect()
}

pub(in crate::body::coroutines::suspending_poll) struct Plan(Box<[Site]>);

struct Site {
    initial: BlockId,
    ready: BlockId,
    slots: Box<[Saved]>,
}

struct Saved {
    local: LocalId,
    field: ProjectionId,
    holes: Box<[FrameVacancy]>,
}

impl Plan {
    pub(super) fn new(stages: &[Stage]) -> Self {
        Self(
            stages
                .iter()
                .filter_map(|stage| {
                    let slots = stage
                        .saved
                        .iter()
                        .filter(|slot| !slot.holes.is_empty())
                        .map(|slot| Saved {
                            local: slot.source,
                            field: slot.projection,
                            holes: slot.holes.clone(),
                        })
                        .collect::<Box<[_]>>();
                    (!slots.is_empty()).then_some(Site {
                        initial: stage.evidence.entry,
                        ready: stage.evidence.phase(READY),
                        slots,
                    })
                })
                .collect(),
        )
    }

    pub(super) fn validate(&self, body: &Body) -> Result<(), &'static str> {
        let mut count = 0;
        for site in &self.0 {
            let initial = body
                .blocks
                .get(site.initial.0 as usize)
                .ok_or("missing partial-save block")?;
            let saved =
                body.statements(initial)
                    .iter()
                    .filter_map(|statement| match statement.action {
                        Action::FutureSave { projection, source } => Some((projection, source)),
                        _ => None,
                    });
            if !saved.eq(site.slots.iter().map(|slot| (slot.field, slot.local))) {
                return Err("generated frame changed an authored partial save");
            }
            count += site.slots.len() + site.restore(body)?;
        }
        let actual = body
            .statements
            .iter()
            .filter(|statement| {
                matches!(
                    statement.action,
                    Action::FutureSave { .. } | Action::FutureHole { .. }
                )
            })
            .count();
        if actual != count {
            return Err("generated frame added an unauthenticated partial transfer");
        }
        Ok(())
    }
}

impl Site {
    fn restore(&self, body: &Body) -> Result<usize, &'static str> {
        let ready = body
            .blocks
            .get(self.ready.0 as usize)
            .ok_or("missing partial-restore block")?;
        let mut statements = body.statements(ready).iter();
        let mut count = 0;
        for slot in &self.slots {
            if !statements.any(|statement| {
                statement.action
                    == Action::FutureTake {
                        projection: slot.field,
                        target: slot.local,
                    }
            }) {
                return Err("generated frame lost an authored partial restore");
            }
            for hole in &slot.holes {
                if statements.next().is_none_or(|statement| {
                    statement.action
                        != Action::FutureHole {
                            projection: hole.projection,
                            target: slot.local,
                            maybe_initialized: hole.maybe_initialized,
                        }
                }) {
                    return Err("generated frame changed an authored vacancy");
                }
                count += 1;
            }
        }
        Ok(count)
    }
}
