//! Authored spans occupy one block and keep their original evaluation and scope order.
use super::{AwaitPoint, Body, Emit, Exit, Statement, Suspension, index};
use crate::body::{
    ir::{Action, BlockId, LocalId, Place, Rvalue, ValueId},
    storage::{End, Location},
};
use std::ops::Range;

pub(super) fn sites(
    body: &Body,
    points: &[AwaitPoint],
    captures: u32,
) -> Result<Vec<Suspension>, &'static str> {
    let mut inventory = Inventory::new(body);
    points
        .iter()
        .map(|point| {
            let suspension = inventory.next(point.result, point.statement)?;
            if suspension.captures != captures
                || point.block != BlockId(0)
                || point.future != suspension.converted
            {
                return Err("suspending poll lost its ordered checked await sites");
            }
            Ok(suspension)
        })
        .collect()
}

pub(super) struct Inventory<'a> {
    body: &'a Body,
    previous: Option<Suspension>,
}
impl<'a> Inventory<'a> {
    pub(super) const fn new(body: &'a Body) -> Self {
        Self {
            body,
            previous: None,
        }
    }

    pub(super) fn next(&mut self, awaited: ValueId, at: u32) -> Result<Suspension, &'static str> {
        let site = if let Some(previous) = self.previous {
            self.after(previous, awaited, at)?
        } else {
            Suspension::checked(self.body, awaited)?
        };
        if site.source_end + 1 != at {
            return Err("suspending poll lost its checked await coordinate");
        }
        self.previous = Some(site);
        Ok(site)
    }

    fn after(
        &self,
        previous: Suspension,
        awaited: ValueId,
        at: u32,
    ) -> Result<Suspension, &'static str> {
        let Some(Rvalue::Await {
            future,
            poll,
            signature,
            ..
        }) = self
            .body
            .values
            .get(awaited.0 as usize)
            .map(|value| value.kind)
        else {
            return Err("suspending poll lost its actual await");
        };
        let start = previous.source_end as usize + 2;
        let method = at
            .checked_sub(1)
            .ok_or("suspending poll lost its actual poll site")? as usize;
        let statements = &self.body.statements;
        let span = statements
            .get(start..method)
            .ok_or("suspending poll changed its ordered source spans")?;
        if statements.get(method).map(|stmt| stmt.action) != Some(Action::Evaluate(poll))
            || statements.get(at as usize).map(|stmt| stmt.action)
                != Some(Action::Evaluate(awaited))
        {
            return Err("suspending poll lost its actual poll and await statements");
        }
        Ok(Suspension {
            source_end: index(method)?,
            captures: previous.captures,
            live_locals: super::super::advance_live(span, previous.live_locals)?,
            converted: future,
            method: poll,
            signature,
            awaited,
            completion: previous.completion,
        })
    }
}

pub(super) struct Original {
    pub(super) statements: Vec<Statement>,
    exits: Vec<Exit>,
    end: u32,
}

impl Original {
    pub(super) fn take(body: &mut Body, first: u32) -> Result<Self, &'static str> {
        let end = index(body.statements.len())?;
        let exits = &mut body
            .storage
            .as_mut()
            .ok_or("suspending poll lost its actual scope exits")?
            .exits;
        let mut previous = first;
        for exit in &*exits {
            let Location::At {
                block: BlockId(0),
                before,
            } = exit.location
            else {
                return Err("suspending poll requires straight-line source scope exits");
            };
            if !matches!(exit.end, End::Scopes(_)) || !(previous..=end).contains(&before) {
                return Err("suspending poll changed the authored scope order");
            }
            previous = before;
        }
        body.blocks.clear();
        Ok(Self {
            statements: std::mem::take(&mut body.statements),
            exits: std::mem::take(exits),
            end,
        })
    }

    pub(super) const fn end(&self) -> u32 {
        self.end
    }

    pub(super) fn append(
        &self,
        emit: &mut Emit<'_>,
        range: Range<u32>,
        offset: u32,
    ) -> Result<(), &'static str> {
        self.relocate(emit, range.clone())?;
        for &source in &self.statements[range.start as usize..range.end as usize] {
            if let Action::Evaluate(id) = source.action {
                super::super::super::framing::offset_value_locals(
                    &mut emit.body.values[id.0 as usize].kind,
                    offset - 2,
                );
            }
            emit.body.statements.push(Statement {
                source: source.source,
                action: shift_action(source.action, offset)?,
            });
        }
        Ok(())
    }

    pub(super) fn relocate(
        &self,
        emit: &mut Emit<'_>,
        range: Range<u32>,
    ) -> Result<(), &'static str> {
        let destination = index(emit.body.statements.len())?;
        let block = BlockId(index(emit.body.blocks.len())?);
        let exits = &mut emit
            .body
            .storage
            .as_mut()
            .ok_or("suspending poll lost its actual scope exits")?
            .exits;
        let index = self.exits.partition_point(
            |exit| matches!(exit.location, Location::At { before, .. } if before < range.start),
        );
        for exit in &self.exits[index..] {
            let Location::At { before, .. } = exit.location else {
                return Err("suspending poll lost an authored scope exit");
            };
            if before >= range.end {
                break;
            }
            exits.push(Exit {
                location: Location::At {
                    block,
                    before: destination + before - range.start,
                },
                end: exit.end,
            });
        }
        Ok(())
    }
}

fn shift_local(local: LocalId, offset: u32) -> LocalId {
    LocalId(local.0 + offset)
}

pub(super) fn shift_action(action: Action, offset: u32) -> Result<Action, &'static str> {
    Ok(match action {
        Action::StorageLive(local) => Action::StorageLive(shift_local(local, offset)),
        Action::StorageDead(local) => Action::StorageDead(shift_local(local, offset)),
        Action::StorageEnd { first, last } => {
            Action::end_storage(shift_local(first, offset), shift_local(last, offset))
        }
        Action::Store {
            place: Place::Local(local),
            value,
        } => Action::Store {
            place: Place::Local(shift_local(local, offset)),
            value,
        },
        Action::Evaluate(_) => action,
        _ => return Err("suspending poll requires a straight-line local operation"),
    })
}

pub(super) fn require_retained(
    body: &Body,
    start: usize,
    source: &[Statement],
    offset: u32,
) -> Result<(), &'static str> {
    let retained = body
        .statements
        .get(start..start + source.len())
        .ok_or("suspending poll lost its checked source expressions")?;
    for (source, actual) in source.iter().zip(retained) {
        if source.source != actual.source || shift_action(source.action, offset)? != actual.action {
            return Err("suspending poll changed the source's execution order");
        }
    }
    Ok(())
}
