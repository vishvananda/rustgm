//! A verified snapshot of fixed vacancies survives the physical backing transfer.
use super::{Action, AwaitPoint, BlockId, Body, LocalId, ProjectionId, READY, Stage};
use crate::{body::coroutines::FrameVacancy, support::retained::Growth};

#[derive(Clone, Copy)]
pub(super) struct SavedHole {
    pub vacancy: FrameVacancy,
    pub flag: Option<crate::body::ir::FrameFlagSlot>,
}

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
            duties.include(Growth::vector::<SavedHole>(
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
) -> Result<Box<[SavedHole]>, &'static str> {
    let Some(slot) = point.partial_local(local) else {
        return Ok(Box::default());
    };
    slot.holes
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
            Ok(SavedHole {
                vacancy: FrameVacancy {
                    projection: id,
                    kind: source.kind,
                },
                flag: None,
            })
        })
        .collect()
}

pub(in crate::body::coroutines::suspending_poll) struct Plan(Box<[Site]>);

struct Site {
    initial: BlockId,
    ready: BlockId,
    unwind: Option<BlockId>,
    slots: Box<[Saved]>,
}

struct Saved {
    local: LocalId,
    field: ProjectionId,
    holes: Box<[SavedHole]>,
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
                        unwind: stage.evidence.exceptional(),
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
            count += site.save(body.statements(initial))? + site.restore(body, site.ready)?;
            if let Some(block) = site.unwind {
                count += site.restore(body, block)?;
            }
        }
        let actual = body
            .statements
            .iter()
            .filter(|statement| {
                matches!(
                    statement.action,
                    Action::FutureSave { .. }
                        | Action::FutureHole { .. }
                        | Action::FutureFlag { .. }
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
    fn save(&self, statements: &[crate::body::ir::Statement]) -> Result<usize, &'static str> {
        let mut actual = statements.iter().map(|stmt| stmt.action).filter(|action| {
            matches!(
                action,
                Action::FutureSave { .. } | Action::FutureFlag { .. }
            )
        });
        let mut count = 0;
        for slot in &self.slots {
            for hole in &slot.holes {
                if let Some(flag) = hole.flag {
                    if actual.next()
                        != Some(Action::FutureFlag {
                            projection: hole.vacancy.projection,
                            flag: flag.projection(),
                        })
                    {
                        return Err("generated frame changed an authored initialization flag save");
                    }
                    count += 1;
                }
            }
            if actual.next()
                != Some(Action::FutureSave {
                    projection: slot.field,
                    source: slot.local,
                })
            {
                return Err("generated frame changed an authored partial save");
            }
            count += 1;
        }
        if actual.next().is_some() {
            return Err("generated frame added a partial save");
        }
        Ok(count)
    }

    fn restore(&self, body: &Body, block: BlockId) -> Result<usize, &'static str> {
        let ready = body
            .blocks
            .get(block.0 as usize)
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
                            projection: hole.vacancy.projection,
                            target: slot.local,
                            kind: hole.vacancy.kind,
                            flag: hole.flag,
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
