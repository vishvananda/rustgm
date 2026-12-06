//! Storage with an ordinary use after an authored suspension.
use super::{Flow, State, mark};
use crate::body::ir::{
    Action, BlockId, Body, LocalId, Owner, Place, ProjectionId, ProjectionKind, Rvalue, ValueId,
};

pub use crate::body::coroutines::AwaitPoint as Await;

pub(in crate::borrow) fn awaits(
    body: &Body,
    remaining: &mut usize,
) -> Result<Box<[Await]>, &'static str> {
    collect(
        body,
        remaining,
        |value| match value {
            Rvalue::Await { future, .. } => Some(future),
            _ => None,
        },
        |block, statement, result, future, live_after| Await {
            block,
            statement,
            result,
            future,
            live_after,
        },
    )
}

/// A reachable generator suspension and the storage used after resumption.
pub struct YieldPoint {
    pub block: BlockId,
    pub statement: u32,
    pub result: ValueId,
    pub item: ValueId,
    pub live_after: Box<[Place]>,
}

/// Find reachable yields in an authored generator's typed control flow.
///
/// The yield result comes from the resume entry, so it needs no saved slot.
///
/// # Errors
/// Rejects another kind of body, malformed storage indices and excessive work.
pub fn yields(body: &Body, remaining: &mut usize) -> Result<Box<[YieldPoint]>, &'static str> {
    if !matches!(body.owner, Owner::GeneratorBody { .. }) {
        return Err("yield liveness requires its actual authored generator body");
    }
    collect(
        body,
        remaining,
        |value| match value {
            Rvalue::Yield { value } => Some(value),
            _ => None,
        },
        |block, statement, result, item, live_after| YieldPoint {
            block,
            statement,
            result,
            item,
            live_after,
        },
    )
}

fn collect<Point>(
    body: &Body,
    remaining: &mut usize,
    operand: impl Fn(Rvalue) -> Option<ValueId>,
    point: impl Fn(BlockId, u32, ValueId, ValueId, Box<[Place]>) -> Point,
) -> Result<Box<[Point]>, &'static str> {
    charge(remaining, body.values.len())?;
    if !body
        .values
        .iter()
        .any(|value| operand(value.kind).is_some())
    {
        return Ok(Box::default());
    }
    let mut flow = Flow::<true>::with_entities(body, |_| Ok(true))?;
    let (incoming, mut live) = flow.solve()?;
    let mut points = Vec::new();
    for (block, data) in body.blocks.iter().enumerate().rev() {
        if !flow.result.reachable[block] {
            continue;
        }
        flow.exit(block, &incoming, &mut live)?;
        for statement in (data.start..data.end).rev() {
            let action = body.statements[statement as usize].action;
            if let Action::Evaluate(result) = action
                && let Some(operand) = operand(body.values[result.0 as usize].kind)
            {
                let mut saved = Vec::new();
                for (word, mut bits) in live.active() {
                    let count = bits.count_ones() as usize;
                    flow.charge(count)?;
                    charge(remaining, count.saturating_mul(size_of::<Place>()))?;
                    while bits != 0 {
                        let index = word * 64 + bits.trailing_zeros() as usize;
                        bits &= bits - 1;
                        let place = source_place(body, index)?;
                        if place != Place::Temporary(result) {
                            saved.push(place);
                        }
                    }
                }
                points.push(point(
                    BlockId(id(block)?),
                    statement,
                    result,
                    operand,
                    saved.into_boxed_slice(),
                ));
            }
            flow.action(action, &mut live)?;
        }
    }
    charge(remaining, flow.result.steps)?;
    points.reverse();
    Ok(points.into_boxed_slice())
}

fn charge(remaining: &mut usize, steps: usize) -> Result<(), &'static str> {
    *remaining = remaining
        .checked_sub(steps)
        .ok_or("suspension liveness batch work budget exceeded")?;
    Ok(())
}

fn id(index: usize) -> Result<u32, &'static str> {
    u32::try_from(index).map_err(|_| "suspension liveness index exceeds body limits")
}

fn source_place(body: &Body, index: usize) -> Result<Place, &'static str> {
    let Some(index) = index.checked_sub(body.locals.len()) else {
        return Ok(Place::Local(LocalId(id(index)?)));
    };
    let Some(index) = index.checked_sub(body.values.len()) else {
        return Ok(Place::Temporary(ValueId(id(index)?)));
    };
    Ok(Place::Projection(ProjectionId(id(index)?)))
}

impl<const SUSPEND: bool> Flow<'_, SUSPEND> {
    pub(super) fn project(
        &self,
        id: ProjectionId,
        live: &mut impl State,
    ) -> Result<(), &'static str> {
        mark(self.place(Place::Projection(id))?, live, false)?;
        let projection = &self.body.projections[id.0 as usize];
        self.use_place(projection.base, live)?;
        if let ProjectionKind::Index { index, .. }
        | ProjectionKind::IndexParameter { index, .. }
        | ProjectionKind::SliceIndex { index } = projection.kind
        {
            self.use_value(index, live)?;
        }
        Ok(())
    }
}
