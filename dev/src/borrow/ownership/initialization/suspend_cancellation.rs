//! Capture original owner order and initialization after an await consumes its operand.
use super::{Facts, Point, Status};
use crate::{
    body::{
        coroutines::{CancellationAwait, CancellationOwner},
        drops::Requirements,
        ir::{Owner, Place},
    },
    borrow::ownership::{PathId, Paths, Root},
};

pub(super) struct Cancellation {
    paths: Vec<PathId>,
    remaining: usize,
    rows: Vec<CancellationAwait>,
}

impl Cancellation {
    pub(super) fn new(facts: &Facts<'_>, requirements: &Requirements) -> Self {
        let paths = &facts.ownership.paths;
        let candidates = if matches!(facts.body().owner, Owner::AsyncBody { .. }) {
            facts
                .owners
                .inner_first()
                .filter(|id| match paths.entries[id.0 as usize].root {
                    Root::Local(id) => requirements.locals[id.0 as usize],
                    Root::Temporary(id) => requirements.values[id.0 as usize],
                })
                .collect()
        } else {
            Vec::new()
        };
        Self {
            paths: candidates,
            remaining: 8 * 1024 * 1024,
            rows: Vec::new(),
        }
    }

    pub(super) fn at_await(
        &mut self,
        paths: &Paths,
        point: &mut Point<'_>,
        statement: u32,
    ) -> Result<(), &'static str> {
        let mut owners = Vec::new();
        for &id in &self.paths {
            let path = &paths.entries[id.0 as usize];
            let status = point.status(path)?;
            if status != Status::Never {
                self.remaining = self
                    .remaining
                    .checked_sub(size_of::<CancellationOwner>())
                    .ok_or("suspension cancellation ownership exceeds 8 MiB")?;
                let place = match path.root {
                    Root::Local(id) => Place::Local(id),
                    Root::Temporary(id) => Place::Temporary(id),
                };
                owners.push(if status == Status::Always {
                    CancellationOwner::Whole(place)
                } else {
                    CancellationOwner::Conditional(place)
                });
            }
        }
        if !owners.is_empty() {
            self.remaining = self
                .remaining
                .checked_sub(size_of::<CancellationAwait>())
                .ok_or("suspension cancellation ownership exceeds 8 MiB")?;
            self.rows.push(CancellationAwait {
                statement,
                owners: owners.into_boxed_slice(),
            });
        }
        Ok(())
    }

    pub(super) fn complete(mut self) -> Box<[CancellationAwait]> {
        self.rows.sort_unstable_by_key(|row| row.statement);
        self.rows.into_boxed_slice()
    }
}
