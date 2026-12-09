//! Whole owners are destroyed at their checked physical coordinate, never moved.
mod partial;
use super::{
    Action, Block, BlockId, Body, Kind, LocalId, Place, Projection, ProjectionId, ProjectionKind,
    Scalar, ScalarId, Store, Terminator, TypeId, Value, ValueId,
};
use crate::{
    body::coroutines::{AwaitPoint, CancellationOwner},
    sema::model::Declarations,
    support::hash::HashMap,
    types::destruction::NeedsDrop,
};

const FRAME: ProjectionId = ProjectionId(0);
const STATE: ProjectionId = ProjectionId(1);
const STATUS: ValueId = ValueId(0);
const POISONED: ValueId = ValueId(1);
const UNIT: ValueId = ValueId(2);

pub(in crate::body::coroutines) struct Plan {
    rows: Box<[Row]>,
    parts: Box<[Projection]>,
    unwinds: bool,
}

struct Row {
    state: u32,
    actions: Box<[Action]>,
}

impl Plan {
    pub(super) fn for_frame(
        facts: &Declarations,
        physical: TypeId,
        points: &[AwaitPoint],
        original: &Body,
        pinned: &[LocalId],
    ) -> Result<Option<Box<Self>>, &'static str> {
        if !facts.types.has_state_cleanup(physical) {
            return Ok(None);
        }
        let fields = storage(&facts.types, physical)?;
        facts.charge_caller_inputs(
            fields.len(),
            size_of::<Self>().saturating_add(fields.len().saturating_mul(64)),
        )?;
        let captures = crate::body::coroutines::framing::capture_types(&facts.types, physical)?;
        let mut needs = NeedsDrop::sparse_ordinary(
            facts
                .destructors
                .implementations()
                .iter()
                .map(|drop| drop.item),
        );
        let owned = |needs: &mut NeedsDrop, coordinate: u32| {
            let ty = *fields
                .get(coordinate as usize)
                .ok_or("cancellation lost its actual frame coordinate")?;
            needs.demand(&facts.types, &facts.aggregates, ty)
        };
        let mut partial = partial::Builder::new(facts, fields, original);
        let mut rows = Vec::new();
        let mut first = compact(captures.len())? + 1;
        let mut dormant = Vec::new();
        for field in 1..first {
            if owned(&mut needs, field)? {
                dormant.extend(whole(field));
            }
        }
        if !dormant.is_empty() {
            rows.push(Row {
                state: 0,
                actions: dormant.into_boxed_slice(),
            });
        }
        let mut by_place = HashMap::default();
        let pinned_start = compact(
            fields
                .len()
                .checked_sub(pinned.len())
                .ok_or("future cancellation lost its actual permanent slots")?,
        )?;
        for (index, point) in (3..).zip(points) {
            let row = suspension(
                &mut needs,
                &owned,
                &mut by_place,
                (first, pinned_start, pinned),
                point,
                &mut partial,
            )?;
            first += compact(point.movable_spill_values(pinned).count() + point.flag_count())? + 1;
            if !row.is_empty() {
                rows.push(Row {
                    state: index,
                    actions: row,
                });
            }
        }
        if first != pinned_start {
            return Err("future cancellation did not consume its actual suspension storage");
        }
        facts.charge_caller_inputs(needs.steps, 0)?;
        Ok((!rows.is_empty()).then(|| {
            Box::new(Self {
                rows: rows.into_boxed_slice(),
                parts: partial.finish(),
                unwinds: facts.panic_strategy
                    == crate::support::runtime_checks::PanicStrategy::Unwind,
            })
        }))
    }
}

impl Plan {
    pub(super) fn generate(
        &self,
        facts: &Declarations,
        body: &mut Body,
        physical: TypeId,
        state: TypeId,
    ) -> Result<(), &'static str> {
        let fields = storage(&facts.types, physical)?;
        let rows = compact(self.rows.len())?;
        let steps = 10
            + fields.len()
            + 8 * rows as usize
            + self.rows.iter().map(|row| row.actions.len()).sum::<usize>();
        facts.charge_caller_inputs(
            steps,
            steps.saturating_mul(size_of::<Block>() + size_of::<Value>()),
        )?;
        for (coordinate, &ty) in (1..).zip(&fields[1..]) {
            body.projections.push(Projection {
                base: Place::Projection(FRAME),
                kind: ProjectionKind::FutureField(coordinate),
                ty,
            });
        }
        body.projections.extend_from_slice(&self.parts);
        body.scalars.push(Scalar::Integer(1));
        body.values.extend(open_values(state));
        append(body, initial_actions(), Terminator::Jump(BlockId(1)))?;
        for (index, row) in (0..).zip(&self.rows) {
            body.scalars.push(Scalar::Integer(u128::from(row.state)));
            body.values.extend(Row::values(index, state));
            append(body, Row::test(index), branch(index, rows))?;
        }
        for row in &self.rows {
            let start = compact(body.statements.len())?;
            append(body, row.dispose(), self.outcome(row, rows, start)?)?;
        }
        let end = compact(body.statements.len())?;
        crate::body::build::finish_factory_block(body, end, UNIT)?;
        if self.unwinds {
            append(body, [Action::StorageDead(LocalId(0))], Terminator::Resume)?;
        }
        Ok(())
    }

    pub(super) fn validate(
        &self,
        types: &Store,
        body: &Body,
        physical: TypeId,
        state: TypeId,
    ) -> Result<(), &'static str> {
        let fields = storage(types, physical)?;
        let rows = compact(self.rows.len())?;
        if rows == 0
            || body.blocks.len() != (done(rows).0 + 1 + u32::from(self.unwinds)) as usize
            || body.projections.len() != fields.len() + self.parts.len() + 1
            || body.scalars.len() != rows as usize + 1
            || body.values.len() != 3 + (rows as usize * 2)
            || body.scalars[0] != Scalar::Integer(1)
            || !same_values(&body.values[..3], open_values(state))
        {
            return Err("future cancellation changed its actual dispatch inventory");
        }
        for (coordinate, (projection, ty)) in
            (1..).zip(body.projections[2..].iter().zip(&fields[1..]))
        {
            if projection.ty != *ty
                || projection.base != Place::Projection(FRAME)
                || !matches!(projection.kind, ProjectionKind::FutureField(actual) if actual == coordinate)
            {
                return Err("future cancellation changed its actual physical coordinate");
            }
        }
        partial::validate(&self.parts, body, fields.len() + 1)?;
        self.require_dispatch(body, state, rows)?;
        require_return(body, done(rows))
    }

    fn outcome(&self, row: &Row, rows: u32, start: u32) -> Result<Terminator, &'static str> {
        let normal = done(rows);
        if !self.unwinds {
            return Ok(Terminator::Jump(normal));
        }
        let first = row
            .actions
            .iter()
            .position(|action| {
                matches!(action, Action::FutureDrop(_) | Action::FutureDropIf { .. })
            })
            .ok_or("future unwind row has no occupied field")?;
        Ok(Terminator::UnwindCleanup {
            normal,
            cleanup: BlockId(normal.0 + 1),
            before: start + 1 + compact(first)?,
        })
    }

    fn require_dispatch(&self, body: &Body, state: TypeId, rows: u32) -> Result<(), &'static str> {
        let mut before = 0;
        require_block(
            body,
            BlockId(0),
            &mut before,
            initial_actions(),
            Terminator::Jump(BlockId(1)),
        )?;
        for (index, row) in (0..).zip(&self.rows) {
            let value = 3 + index as usize * 2;
            if body.scalars[index as usize + 1] != Scalar::Integer(u128::from(row.state))
                || !same_values(&body.values[value..value + 2], Row::values(index, state))
            {
                return Err("future cancellation changed its actual state test");
            }
            require_block(
                body,
                BlockId(index + 1),
                &mut before,
                Row::test(index),
                branch(index, rows),
            )?;
        }
        for (index, row) in (0..).zip(&self.rows) {
            let outcome = self.outcome(row, rows, before)?;
            require_block(
                body,
                BlockId(index + rows + 1),
                &mut before,
                row.dispose(),
                outcome,
            )?;
        }
        require_block(
            body,
            done(rows),
            &mut before,
            [Action::StorageDead(LocalId(0))],
            Terminator::Return(UNIT),
        )?;
        if self.unwinds {
            require_block(
                body,
                BlockId(done(rows).0 + 1),
                &mut before,
                [Action::StorageDead(LocalId(0))],
                Terminator::Resume,
            )?;
        }
        if before as usize != body.statements.len() {
            return Err("future cancellation has unrelated statements");
        }
        Ok(())
    }
}

fn initial_actions() -> [Action; 6] {
    [
        Action::StorageLive(LocalId(0)),
        Action::Project(FRAME),
        Action::Project(STATE),
        Action::Evaluate(STATUS),
        Action::Evaluate(POISONED),
        Action::Evaluate(UNIT),
    ]
}

fn open_values(state: TypeId) -> [Value; 3] {
    use crate::body::ir::Rvalue;
    [
        Value {
            ty: state,
            kind: Rvalue::Read(Place::Projection(STATE)),
        },
        Value {
            ty: state,
            kind: Rvalue::Scalar(ScalarId(0)),
        },
        Value {
            ty: TypeId::UNIT,
            kind: Rvalue::Unit,
        },
    ]
}

impl Row {
    fn values(index: u32, state: TypeId) -> [Value; 2] {
        use crate::body::ir::Rvalue;
        [
            Value {
                ty: state,
                kind: Rvalue::Scalar(ScalarId(index + 1)),
            },
            Value {
                ty: super::boolean(),
                kind: super::compare(super::Punctuation::EqualEqual, ValueId(3 + index * 2)),
            },
        ]
    }

    fn test(index: u32) -> [Action; 2] {
        [
            Action::Evaluate(ValueId(3 + index * 2)),
            Action::Evaluate(ValueId(4 + index * 2)),
        ]
    }

    fn dispose(&self) -> impl Iterator<Item = Action> + '_ {
        std::iter::once(Action::Store {
            place: Place::Projection(STATE),
            value: POISONED,
        })
        .chain(self.actions.iter().copied())
    }
}

fn whole(field: u32) -> [Action; 2] {
    let projection = ProjectionId(field + 1);
    [Action::Project(projection), Action::FutureDrop(projection)]
}

const fn done(rows: u32) -> BlockId {
    BlockId(rows * 2 + 1)
}

fn branch(index: u32, rows: u32) -> Terminator {
    Terminator::Branch {
        condition: ValueId(index * 2 + 4),
        yes: BlockId(rows + 1 + index),
        no: if index + 1 < rows {
            BlockId(index + 2)
        } else {
            done(rows)
        },
    }
}

fn append(
    body: &mut Body,
    actions: impl IntoIterator<Item = Action>,
    terminator: Terminator,
) -> Result<(), &'static str> {
    let start = compact(body.statements.len())?;
    for action in actions {
        super::statement(body, action);
    }
    body.blocks.push(Block {
        start,
        end: compact(body.statements.len())?,
        source: body.root_site(),
        terminator,
    });
    Ok(())
}

fn same_values(actual: &[Value], expected: impl IntoIterator<Item = Value>) -> bool {
    use crate::body::ir::{BinaryOperands, Rvalue};
    actual.iter().zip(expected).all(|(actual, expected)| {
        actual.ty == expected.ty
            && match (actual.kind, expected.kind) {
                (Rvalue::Unit, Rvalue::Unit) => true,
                (Rvalue::Read(a), Rvalue::Read(b)) => a == b,
                (Rvalue::Scalar(a), Rvalue::Scalar(b)) => a == b,
                (
                    Rvalue::Binary {
                        operands: BinaryOperands::Neither,
                        operator,
                        left,
                        right,
                    },
                    Rvalue::Binary {
                        operator: required,
                        left: a,
                        right: b,
                        ..
                    },
                ) => operator == required && left == a && right == b,
                _ => false,
            }
    })
}

fn require_block(
    body: &Body,
    id: BlockId,
    before: &mut u32,
    actions: impl IntoIterator<Item = Action>,
    terminator: Terminator,
) -> Result<(), &'static str> {
    let block = &body.blocks[id.0 as usize];
    if block.start != *before
        || block.terminator != terminator
        || block.source != body.root_site()
        || !body
            .statements
            .get(block.start as usize..block.end as usize)
            .is_some_and(|actual| {
                actual.iter().all(|stmt| stmt.source == body.root_site())
                    && actual.iter().map(|stmt| stmt.action).eq(actions)
            })
    {
        return Err("future cancellation changed its actual state cleanup actions");
    }
    *before = block.end;
    Ok(())
}

fn require_return(body: &Body, last: BlockId) -> Result<(), &'static str> {
    use crate::body::{scopes, storage};
    let storage = body
        .storage
        .as_ref()
        .ok_or("future cancellation lost its endpoints")?;
    if !matches!(storage.scopes.as_slice(), [scope]
        if scope.parent.is_none() && scope.kind == scopes::Kind::Body && scope.source == body.root_site())
        || !matches!(storage.exits.as_slice(), [exit]
            if exit.location == storage::Location::At { block: last, before: body.blocks[last.0 as usize].start }
            && exit.end == storage::End::Scopes(storage::Range { inner: scopes::Id(0), outer: None }))
    {
        return Err("future cancellation changed its actual cleanup endpoints");
    }
    Ok(())
}

fn suspension(
    needs: &mut NeedsDrop,
    owned: &impl Fn(&mut NeedsDrop, u32) -> Result<bool, &'static str>,
    by_place: &mut HashMap<Place, u32>,
    (child, pinned_start, pinned): (u32, u32, &[LocalId]),
    point: &AwaitPoint,
    partial: &mut partial::Builder<'_>,
) -> Result<Box<[Action]>, &'static str> {
    partial.occupancy(
        point,
        child + compact(point.movable_spill_values(pinned).count())? + 1,
    )?;
    by_place.clear();
    by_place.extend(
        (child + 1..)
            .zip(point.movable_spill_values(pinned))
            .map(|(i, place)| (place, i)),
    );
    let mut actions = Vec::new();
    if owned(needs, child)? {
        actions.extend(whole(child));
    }
    for owner in &point.cancellation {
        let coordinate = match owner.place() {
            Place::Local(local) => pinned
                .binary_search_by_key(&local.0, |root| root.0)
                .ok()
                .map(|index| compact(index).map(|offset| pinned_start + offset))
                .transpose()?,
            _ => None,
        }
        .or_else(|| by_place.get(&owner.place()).copied())
        .ok_or("future cancellation lost a checked owner")?;
        if owned(needs, coordinate)? {
            match *owner {
                CancellationOwner::Whole(_) => actions.extend(whole(coordinate)),
                CancellationOwner::Conditional(Place::Local(local)) => {
                    let proof = point.partial_local(local).ok_or(
                        "future cancellation requires actual persisted initialization flags",
                    )?;
                    partial.append(needs, coordinate, proof, &mut actions)?;
                }
                CancellationOwner::Conditional(_) => {
                    return Err("unsupported conditional cancellation owner");
                }
            }
        }
    }
    Ok(actions.into_boxed_slice())
}

fn storage(types: &Store, physical: TypeId) -> Result<&[TypeId], &'static str> {
    let Some(Kind::Future {
        identity,
        arguments,
    }) = types.kind(physical)
    else {
        return Err("future cancellation requires its actual execution frame");
    };
    types
        .list(types.future_storage(identity, arguments)?)
        .ok_or("future cancellation lost its physical fields")
}

fn compact(index: usize) -> Result<u32, &'static str> {
    u32::try_from(index)
        .ok()
        .filter(|&index| index <= u32::MAX / 16)
        .ok_or("future cancellation exceeds its frame index space")
}
