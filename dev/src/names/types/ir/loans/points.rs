use super::Check;
use crate::names::types::ir::table_index;
use std::{cmp::Ordering, ops::Range};

use super::super::flow::{Predecessors, Traversal};
use super::provenance::Location;
use super::{Block, BlockId, Terminator};

#[derive(Default)]
pub(super) struct Points {
    starts: Vec<u32>,
    pub(super) order: Vec<BlockId>,
    pub(super) reached: Vec<bool>,
    traversal: Traversal,
    predecessors: Predecessors,
    straight_line: Vec<(BlockId, u32)>,
}

impl Points {
    pub(super) fn build(&mut self, blocks: &[Block]) -> Check<()> {
        self.starts.clear();
        let mut next = 0;
        self.starts.push(next);
        for block in blocks {
            next = table_index(next as usize + block.statements.len() + 1)?;
            self.starts.push(next);
        }
        self.order.clear();
        self.traversal.order(blocks, &mut self.order, true);
        self.reached.clear();
        self.reached.resize(blocks.len(), false);
        for &block in &self.order {
            self.reached[block.index()] = true;
        }
        self.predecessors.collect(blocks, true);
        self.straight_line.clear();
        if self.order.iter().any(|&id| {
            matches!(
                blocks[id.index()].terminator,
                Terminator::Invoke(..) | Terminator::CheckBounds(..) | Terminator::DropScope(..)
            )
        }) {
            self.straight_line
                .extend((0..blocks.len()).map(|index| (BlockId::new(index), 0)));
            for &id in &self.order {
                let normal = match blocks[id.index()].terminator {
                    Terminator::Invoke(_, normal, _)
                    | Terminator::CheckBounds(_, normal, _)
                    | Terminator::DropScope(normal, _) => normal,
                    // A replacement enters a separate drop scope after
                    // evaluating its destination. The jump into that scope
                    // preserves the reaching definition of the reference.
                    Terminator::Jump(start)
                        if matches!(
                            blocks[start.index()].terminator,
                            Terminator::DropScope(..)
                        ) =>
                    {
                        start
                    }
                    _ => continue,
                };
                // No alternate path may enter the continuation.
                if self.predecessors.get(normal) == [id] && normal.index() != 0 {
                    let (head, rank) = self.straight_line[id.index()];
                    self.straight_line[normal.index()] = (head, rank + 1);
                }
            }
        }
        Ok(())
    }

    pub(super) fn straight_line_head(&self, block: BlockId) -> BlockId {
        self.straight_line
            .get(block.index())
            .map_or(block, |&(head, _)| head)
    }

    pub(super) fn straight_line_order(&self, left: Location, right: Location) -> Option<Ordering> {
        if left.block == right.block {
            return Some(left.point.cmp(&right.point));
        }
        let &(left_head, left_rank) = self.straight_line.get(left.block.index())?;
        let &(right_head, right_rank) = self.straight_line.get(right.block.index())?;
        (left_head == right_head).then(|| left_rank.cmp(&right_rank))
    }

    pub(super) fn len(&self) -> u32 {
        self.starts.last().copied().unwrap_or_default()
    }

    pub(super) fn block(&self, block: BlockId) -> Range<u32> {
        self.starts[block.index()]..self.starts[block.index() + 1]
    }

    pub(super) fn before(
        &self,
        point: u32,
        block: BlockId,
    ) -> impl Iterator<Item = (u32, BlockId)> + '_ {
        let start = self.block(block).start;
        let previous = (point > start).then(|| (point - 1, block));
        previous.into_iter().chain(
            self.predecessors
                .get(block)
                .iter()
                .copied()
                .filter(move |&block| previous.is_none() && self.reached[block.index()])
                .map(|block| (self.block(block).end - 1, block)),
        )
    }
}
