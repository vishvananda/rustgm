//! Trace the typed move responsible for a failed initialization read.
use super::{
    BodyFacts, Error, Path, PathId, Root,
    initialization::Maybe,
    state::{Mutations, State},
};
use crate::{
    body::ir::{Action, Body, ProofSite},
    borrow::order::{Order, successors},
    types::{Kind, Store},
};

pub(super) struct InspectionError {
    pub message: &'static str,
    pub unavailable: Option<PathId>,
}

impl From<&'static str> for InspectionError {
    fn from(message: &'static str) -> Self {
        Self {
            message,
            unavailable: None,
        }
    }
}

impl InspectionError {
    pub(super) const fn unavailable(path: PathId, message: &'static str) -> Self {
        Self {
            message,
            unavailable: Some(path),
        }
    }

    #[cold]
    pub(super) fn report<I: Maybe>(
        self,
        node: ProofSite,
        location: (usize, u32),
        body: &Body,
        types: &Store,
        facts: &BodyFacts,
        state: &State<I>,
    ) -> Error {
        let moved = self.unavailable.and_then(|id| {
            let path = &facts.paths.entries[id.0 as usize];
            let Root::Local(local) = path.root else {
                return None;
            };
            let root = &facts.paths.entries[local.0 as usize];
            if !matches!(types.kind(root.ty), Some(Kind::Adt(..))) || !state.was_written(root.start)
            {
                return None;
            }
            let bit = state.first_missing(path)?;
            reached_move(body, facts, location, bit).then_some(root.ty)
        });
        Error {
            node,
            message: self.message,
            moved,
        }
    }
}

/// Track the last effect on a missing initialization bit using the same
/// action transfers as the proof. Only consumption is a move.
struct LastEffect {
    bit: u32,
    move_action: bool,
    moved: Option<bool>,
}

impl Mutations for LastEffect {
    fn fill(&mut self, path: &Path, initialized: bool) -> Result<(), &'static str> {
        if (path.start..path.end).contains(&self.bit) {
            self.moved = Some(!initialized && self.move_action);
        }
        Ok(())
    }

    fn conditional_shallow(
        &mut self,
        path: &Path,
        _: Option<crate::body::ir::ProjectionId>,
    ) -> Result<(), &'static str> {
        if path.start == self.bit && path.start < path.end {
            self.moved = Some(false);
        }
        Ok(())
    }

    fn written(&mut self, _: u32, _: bool) {}
}

fn last_effect(body: &Body, facts: &BodyFacts, actions: (u32, u32), bit: u32) -> Option<bool> {
    for statement in body.statements[actions.0 as usize..actions.1 as usize]
        .iter()
        .rev()
    {
        let mut effect = LastEffect {
            bit,
            move_action: matches!(statement.action, Action::Evaluate(_)),
            moved: None,
        };
        facts.transfer(body, &mut effect, statement.action).ok()?;
        if effect.moved.is_some() {
            return effect.moved;
        }
    }
    None
}

fn reached_move(body: &Body, facts: &BodyFacts, location: (usize, u32), bit: u32) -> bool {
    let (block, before) = location;
    if let Some(moved) = last_effect(body, facts, (body.blocks[block].start, before), bit) {
        return moved;
    }
    if body.blocks.len() > 1_000_000 {
        return false;
    }
    let Some(order) = Order::new(body) else {
        return false;
    };
    let mut predecessors = vec![Vec::new(); body.blocks.len()];
    for source in order.blocks {
        for target in successors(body.blocks[source].terminator)
            .into_iter()
            .flatten()
        {
            predecessors[target.0 as usize].push(source);
        }
    }
    let mut examined = vec![false; body.blocks.len()];
    let mut pending = std::mem::take(&mut predecessors[block]);
    while let Some(block) = pending.pop() {
        if std::mem::replace(&mut examined[block], true) {
            continue;
        }
        let row = &body.blocks[block];
        match last_effect(body, facts, (row.start, row.end), bit) {
            Some(true) => return true,
            Some(false) => {}
            None => pending.extend(predecessors[block].iter().copied()),
        }
    }
    false
}
