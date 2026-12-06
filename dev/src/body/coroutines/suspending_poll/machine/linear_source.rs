//! Authored spans keep their original evaluation and scope order.
use super::{AwaitPoint, Body, Emit, Exit, Statement, Suspension, index};
use crate::body::{
    ir::{Action, Block, BlockId, LocalId, Place, Rvalue, Terminator, ValueId},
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
            let suspension = inventory.next(point.block, point.result, point.statement)?;
            if suspension.captures != captures || point.future != suspension.converted {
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

    pub(super) fn next(
        &mut self,
        block: BlockId,
        awaited: ValueId,
        at: u32,
    ) -> Result<Suspension, &'static str> {
        let site = if let Some(previous) = self.previous {
            self.after(previous, block, awaited, at)?
        } else {
            Suspension::checked(self.body, block, awaited)?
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
        block: BlockId,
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
        if block.0 < previous.source_block.0
            || self
                .body
                .blocks
                .get(block.0 as usize)
                .is_none_or(|source| !((source.start + 1)..source.end).contains(&at))
            || statements.get(method).map(|stmt| stmt.action) != Some(Action::Evaluate(poll))
            || statements.get(at as usize).map(|stmt| stmt.action)
                != Some(Action::Evaluate(awaited))
        {
            return Err("suspending poll lost its actual poll and await statements");
        }
        Ok(Suspension {
            source_block: block,
            source_blocks: previous.source_blocks,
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
    pub(super) prefix: Vec<Block>,
    pub(super) continuation: Block,
    pub(super) suffix: Vec<Block>,
    exits: Vec<Exit>,
    edges: Vec<Exit>,
    end: u32,
}

impl Original {
    pub(super) fn take(
        body: &mut Body,
        first: u32,
        awaited: BlockId,
    ) -> Result<Self, &'static str> {
        let end = index(body.statements.len())?;
        let exits = &mut body
            .storage
            .as_mut()
            .ok_or("suspending poll lost its actual scope exits")?
            .exits;
        let mut previous = first;
        let mut valid_edges = true;
        for exit in &*exits {
            if !matches!(exit.end, End::Scopes(_)) {
                return Err("suspending poll requires lexical source scope exits");
            }
            match exit.location {
                Location::At { block, before } => {
                    if previous > before
                        || body
                            .blocks
                            .get(block.0 as usize)
                            .is_none_or(|data| !(data.start..=data.end).contains(&before))
                    {
                        return Err("suspending poll changed the authored scope order");
                    }
                    previous = before;
                }
                Location::Edge { block, target } => {
                    valid_edges &= (block.0 as usize + 1) < body.blocks.len()
                        && (target.0 as usize) < body.blocks.len();
                }
            }
        }
        if !valid_edges {
            return Err("suspending poll changed an authored scope edge");
        }
        let (exits, mut edges): (Vec<_>, Vec<_>) = std::mem::take(exits)
            .into_iter()
            .partition(|exit| matches!(exit.location, Location::At { .. }));
        edges.sort_by_key(edge_from);
        let mut prefix = std::mem::take(&mut body.blocks);
        let suffix = prefix.split_off(awaited.0 as usize + 1);
        let continuation = prefix
            .pop()
            .ok_or("suspending poll lost its source await block")?;
        Ok(Self {
            statements: std::mem::take(&mut body.statements),
            prefix,
            continuation,
            suffix,
            exits,
            edges,
            end,
        })
    }

    pub(super) const fn end(&self) -> u32 {
        self.end
    }

    pub(super) fn block(&self, id: BlockId) -> Result<&Block, &'static str> {
        let index = id.0 as usize;
        let prefix = self.prefix.len();
        if index == prefix {
            return Ok(&self.continuation);
        }
        let block = if index < prefix {
            self.prefix.get(index)
        } else {
            self.suffix.get(index - prefix - 1)
        };
        block.ok_or("suspending poll lost an authored block")
    }

    pub(super) fn append(
        &self,
        emit: &mut Emit<'_>,
        original: BlockId,
        range: Range<u32>,
        offset: u32,
    ) -> Result<(), &'static str> {
        self.relocate(emit, original, range.clone())?;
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
        original: BlockId,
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
            let Location::At {
                block: source,
                before,
            } = exit.location
            else {
                return Err("suspending poll lost an authored scope exit");
            };
            if before >= range.end {
                break;
            }
            if source != original {
                continue;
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

    fn relocate_edges(
        &self,
        body: &mut Body,
        original: BlockId,
        targets: BlockMap,
    ) -> Result<(), &'static str> {
        let generated = BlockId(index(body.blocks.len())?);
        let exits = &mut body
            .storage
            .as_mut()
            .ok_or("suspending poll lost its authored edge exits")?
            .exits;
        let first = self
            .edges
            .partition_point(|exit| edge_from(exit) < original.0);
        for exit in self.edges[first..]
            .iter()
            .take_while(|exit| edge_from(exit) == original.0)
        {
            let Location::Edge { target, .. } = exit.location else {
                return Err("suspending poll lost its source edge");
            };
            exits.push(Exit {
                location: Location::Edge {
                    block: generated,
                    target: targets.target(target)?,
                },
                end: exit.end,
            });
        }
        Ok(())
    }

    pub(super) fn branch(
        &self,
        emit: &mut Emit<'_>,
        original: BlockId,
        block: &Block,
        targets: BlockMap,
    ) -> Result<(), &'static str> {
        self.relocate(emit, original, block.end..block.end + 1)?;
        self.relocate_edges(emit.body, original, targets)?;
        let generated = emit.body.blocks.len();
        emit.block(targets.terminator(block.terminator)?)?;
        emit.body.blocks[generated].source = block.source;
        Ok(())
    }
}

fn edge_from(exit: &Exit) -> u32 {
    if let Location::Edge { block, .. } = exit.location {
        block.0
    } else {
        u32::MAX
    }
}

#[derive(Clone, Copy)]
pub(super) struct BlockMap {
    pub(super) first: u32,
    pub(super) last: u32,
    pub(super) destination: u32,
}
impl BlockMap {
    fn target(self, id: BlockId) -> Result<BlockId, &'static str> {
        if !(self.first..=self.last).contains(&id.0) {
            return Err("suspending poll cannot cross an await through an ordinary branch");
        }
        Ok(BlockId(self.destination + (id.0 - self.first)))
    }

    pub(super) fn terminator(self, terminator: Terminator) -> Result<Terminator, &'static str> {
        Ok(match terminator {
            Terminator::Jump(block) => Terminator::Jump(self.target(block)?),
            Terminator::Branch { condition, yes, no } => Terminator::Branch {
                condition,
                yes: self.target(yes)?,
                no: self.target(no)?,
            },
            Terminator::FalseEdge { real, imaginary } => Terminator::FalseEdge {
                real: self.target(real)?,
                imaginary: self.target(imaginary)?,
            },
            _ => return Err("suspending poll requires an authored branch or jump"),
        })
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
