//! A single await polls its pinned child from either entry and resumes its authored CFG.
mod continuation;
use super::{AwaitPoint, Constructed, Permit, permit::Identity, resumption};
use crate::{
    body::{
        instantiate::Materialized,
        ir::{
            Action, BinaryOperands, Block, BlockId, Body, BorrowKind, Local, LocalId, LocalKind,
            Owner, Place, Projection, ProjectionId, ProjectionKind, Rvalue, ScalarId, Statement,
            Terminator, Value, ValueId, ValueList,
        },
        scopes,
    },
    lex::token::Punctuation,
    sema::{
        coroutine_methods::Entry,
        model::{Declarations, Scalar},
    },
    support::runtime_checks::PanicStrategy,
    types::{Kind, Primitive, Store, TypeId, arguments::Argument},
};

const PIN: LocalId = LocalId(0);
const CONTEXT: LocalId = LocalId(1);
const FRAME: ProjectionId = ProjectionId(1);
const STATE: ProjectionId = ProjectionId(2);
const BYTE: TypeId = TypeId::primitive(Primitive::U8);
const BOOL: TypeId = TypeId::primitive(Primitive::Bool);

#[derive(Clone, Copy)]
pub(super) struct Suspension {
    source_end: u32,
    captures: u32,
    live_locals: u32,
    converted: ValueId,
    method: ValueId,
    signature: TypeId,
    awaited: ValueId,
    completion: ValueId,
}
impl Suspension {
    fn checked(body: &Body, awaited: ValueId) -> Result<Self, &'static str> {
        let [block] = body.blocks.as_slice() else {
            return Err("suspending poll requires a straight-line await");
        };
        let Terminator::Return(completion) = block.terminator else {
            return Err("suspending poll requires its actual authored return");
        };
        let Some(Value {
            kind:
                Rvalue::Await {
                    future,
                    poll,
                    signature,
                    ..
                },
            ..
        }) = body.values.get(awaited.0 as usize)
        else {
            return Err("suspending poll requires its actual authored await");
        };
        let captures = index(
            body.locals
                .iter()
                .take_while(|local| matches!(local.kind, LocalKind::Parameter(_)))
                .count(),
        )?;
        if block.start != 0
            || block.end as usize != body.statements.len()
            || !body.projections.is_empty()
            || !body.temporaries.is_empty()
            || body.owned.is_some()
            || !body.guards.is_empty()
            || !body.guard_places.is_empty()
            || body.assembly.is_some()
            || body.locals[..captures as usize].iter().enumerate().any(|(index, local)|
                !matches!(local.kind, LocalKind::Parameter(ordinal) if ordinal as usize == index))
            || body.locals[captures as usize..].iter().any(|local| local.kind != LocalKind::Binding)
        {
            return Err("suspending poll requires cleanup-free local storage");
        }
        let (source_end, live_locals) = source_prefix(body, captures, *poll, awaited)?;
        Ok(Self {
            source_end,
            captures,
            live_locals,
            converted: *future,
            method: *poll,
            signature: *signature,
            awaited,
            completion,
        })
    }

    fn forwards(self, body: &Body) -> bool {
        self.awaited == self.completion
            && self.awaited.0 as usize + 1 == body.values.len()
            && body.statements[self.source_end as usize + 2..]
                .iter()
                .all(|statement| {
                    matches!(
                        statement.action,
                        Action::StorageDead(_) | Action::StorageEnd { .. }
                    )
                })
    }
}

fn source_prefix(
    body: &Body,
    captures: u32,
    method: ValueId,
    awaited: ValueId,
) -> Result<(u32, u32), &'static str> {
    let statements = &body.statements;
    let end = statements
        .iter()
        .position(|stmt| matches!(stmt.action, Action::Evaluate(id) if id == method))
        .ok_or("await lost the selected poll value")?;
    if end < captures as usize
        || !matches!(statements.get(end + 1).map(|stmt| stmt.action), Some(Action::Evaluate(id)) if id == awaited)
        || statements[..captures as usize].iter().enumerate().any(|(index, stmt)|
            !matches!(stmt.action, Action::StorageLive(LocalId(id)) if id as usize == index))
    {
        return Err("suspending poll changed the authored capture transfers or await expression");
    }
    let mut live = captures;
    for statement in &statements[captures as usize..end] {
        match statement.action {
            Action::StorageLive(LocalId(local)) if local == live => live += 1,
            Action::Store {
                place: Place::Local(LocalId(local)),
                ..
            } if local < live => {}
            Action::Evaluate(_) => {}
            _ => return Err("suspending poll requires a contiguous live stack before await"),
        }
    }
    Ok((index(end)?, live))
}

pub(crate) fn build(
    facts: &mut Declarations,
    application: Materialized,
    entry: &Entry,
    point: &AwaitPoint,
) -> Result<Constructed, &'static str> {
    entry.method.validate(facts)?;
    if facts.panic_strategy == PanicStrategy::Unwind {
        return Err("suspension requires generated unwind successors for this panic profile");
    }
    let (mut body, mut contract) = application.into_empty_async_parts()?;
    let mut suspension = Suspension::checked(&body, point.result)?;
    if point.block != BlockId(0)
        || point.statement != suspension.source_end + 1
        || point.future != suspension.converted
    {
        return Err("suspending poll changed its checked suspension point");
    }
    let future = entry.method.key().future;
    let (_, _, source) = super::creation::scalar_family(facts, future)?;
    let captures = super::framing::scalar_captures(&facts.types, future)?;
    if captures.len() != suspension.captures as usize
        || captures
            .iter()
            .zip(&body.locals)
            .any(|(ty, local)| *ty != local.ty)
        || !facts.types.has_suspension_frame(future)
        || !matches!(body.owner, Owner::AsyncApplication { future: actual, .. } if actual == future)
        || body.source != source.into()
        || contract.key != body.key()
        || contract.source != body.source
        || contract.universals != 0
        || !contract.parameters.is_empty()
        || !contract.assumptions.is_empty()
        || !contract.type_assumptions.is_empty()
        || contract.output.is_some()
    {
        return Err("suspending poll changed its checked constructor or output contract");
    }
    prepay(facts, &body, suspension, point.live_after.len())?;
    let forwards = suspension.forwards(&body) && point.live_after.is_empty();
    resumption::frame(&facts.types, &mut body, entry, suspension.captures)?;
    suspension.signature = context_signature(
        facts,
        suspension.signature,
        body.locals[CONTEXT.0 as usize].ty,
    )?;
    body.owner = Owner::FutureEntry {
        key: entry.method.key(),
        signature: entry.public,
        execution: entry.execution,
    };
    body.instance = Some(entry.method.instance());
    body.result = entry.result;
    if forwards {
        body.values.pop();
    }
    generate(
        facts,
        &mut body,
        suspension,
        entry,
        &point.live_after,
        forwards,
    )?;
    contract.key = body.key();
    contract.signature = Some(entry.execution);
    contract.universals = 3;
    let permit = Permit {
        identity: Identity::SuspendingPoll {
            instance: entry.method.instance(),
            suspension,
        },
        future,
        public: entry.public,
        execution: entry.execution,
        source,
        arena: facts.types.future_proof_arena(future)?,
    };
    permit.require_current(&facts.types, &body)?;
    Ok(Constructed {
        body,
        contract,
        permit,
    })
}

fn prepay(
    facts: &Declarations,
    body: &Body,
    suspension: Suspension,
    saved: usize,
) -> Result<(), &'static str> {
    use crate::support::retained::Growth;
    let captures = suspension.captures as usize;
    let live = suspension.live_locals as usize;
    let mut growth = Growth::default();
    growth.include(Growth::vector::<Local>(
        body.locals.len(),
        body.locals.capacity(),
        3 + live,
    ));
    growth.include(Growth::vector::<Projection>(
        0,
        body.projections.capacity(),
        5 + captures + saved,
    ));
    growth.include(Growth::vector::<Value>(
        body.values.len(),
        body.values.capacity(),
        16 + saved,
    ));
    growth.include(Growth::vector::<Statement>(
        body.statements.len(),
        body.statements.capacity(),
        36 + captures.saturating_mul(3) + saved.saturating_mul(4) + live,
    ));
    growth.include(Growth::vector::<Block>(1, body.blocks.capacity(), 7));
    growth.include(Growth::vector::<Scalar>(
        body.scalars.len(),
        body.scalars.capacity(),
        4,
    ));
    growth.include(Growth::vector::<ValueId>(
        body.arguments.len(),
        body.arguments.capacity(),
        4,
    ));
    growth.include(Growth::vector::<Statement>(0, 0, body.statements.len()));
    growth.include(Growth::vector::<continuation::Slot>(0, 0, saved));
    let exits = body
        .storage
        .as_ref()
        .map_or(0, |storage| storage.exits.len());
    growth.include(Growth::vector::<crate::body::storage::Exit>(
        0,
        0,
        exits + 2,
    ));
    facts.charge_caller_inputs(
        growth
            .work
            .saturating_add(
                body.values
                    .len()
                    .saturating_add(body.statements.len())
                    .saturating_mul(3),
            )
            .saturating_add(512),
        size_of::<Constructed>().saturating_add(growth.bytes),
    )
}

struct Emit<'a> {
    body: &'a mut Body,
    start: u32,
}
impl Emit<'_> {
    fn statement(&mut self, action: Action) {
        self.body.statements.push(Statement {
            source: self.body.root_site(),
            action,
        });
    }
    fn value(&mut self, ty: TypeId, kind: Rvalue) -> Result<ValueId, &'static str> {
        let id = ValueId(index(self.body.values.len())?);
        self.body.values.push(Value { ty, kind });
        self.statement(Action::Evaluate(id));
        Ok(id)
    }
    fn number(&mut self, value: u128) -> Result<ValueId, &'static str> {
        let id = ScalarId(index(self.body.scalars.len())?);
        self.body.scalars.push(Scalar::Integer(value));
        self.value(BYTE, Rvalue::Scalar(id))
    }
    fn state(&mut self, state: ValueId) {
        self.statement(Action::Store {
            place: Place::Projection(STATE),
            value: state,
        });
    }
    fn is(&mut self, existing: ValueId, expected: ValueId) -> Result<ValueId, &'static str> {
        self.value(
            BOOL,
            Rvalue::Binary {
                operands: BinaryOperands::Neither,
                operator: Punctuation::EqualEqual,
                left: existing,
                right: expected,
            },
        )
    }
    fn block(&mut self, terminator: Terminator) -> Result<(), &'static str> {
        let end = index(self.body.statements.len())?;
        self.body.blocks.push(Block {
            start: self.start,
            end,
            terminator,
            source: self.body.root_site(),
        });
        self.start = end;
        Ok(())
    }
    fn arguments(&mut self, values: &[ValueId]) -> Result<ValueList, &'static str> {
        let start = index(self.body.arguments.len())?;
        self.body.arguments.extend_from_slice(values);
        Ok(ValueList {
            start,
            end: index(self.body.arguments.len())?,
        })
    }
    fn finish(&mut self, value: ValueId) -> Result<(), &'static str> {
        crate::body::build::finish_factory_block(self.body, self.start, value)?;
        self.start = index(self.body.statements.len())?;
        Ok(())
    }
}

fn generate(
    facts: &mut Declarations,
    body: &mut Body,
    suspension: Suspension,
    entry: &Entry,
    saved: &[Place],
    forwards: bool,
) -> Result<(), &'static str> {
    let child = ProjectionId(index(body.projections.len())?);
    let field = Projection {
        base: Place::Projection(FRAME),
        kind: ProjectionKind::FutureField(suspension.captures + 1),
        ty: body.values[suspension.converted.0 as usize].ty,
    };
    super::framing::field(&facts.types, body, &field)?;
    body.projections.push(field);
    let Some(Kind::Function {
        result: poll_type, ..
    }) = facts.types.kind(suspension.signature)
    else {
        return Err("suspending poll lost its actual child signature");
    };
    for ty in [body.locals[0].ty, entry.result, poll_type] {
        facts.aggregates.prepare(&mut facts.types, ty)?;
    }
    let (prefix, continuation) =
        continuation::split(&facts.types, body, suspension, saved, forwards)?;
    let result = LocalId(index(body.locals.len())?);
    body.locals.push(Local {
        scope: scopes::Id(0),
        storage_parent: Some(CONTEXT),
        ty: poll_type,
        kind: LocalKind::Binding,
        definition: None,
        mutable: false,
        source: body.root_site(),
    });
    let mut emit = Emit { body, start: 0 };
    let [state, dormant, running, returned, pending] = prelude(&mut emit)?;
    emit.statement(Action::Project(child));
    if let Some(continuation) = &continuation {
        continuation.project(&mut emit);
    }
    let first = emit.is(state, dormant)?;
    emit.block(Terminator::Branch {
        condition: first,
        yes: BlockId(1),
        no: BlockId(2),
    })?;
    initial(
        &mut emit,
        suspension,
        prefix,
        child,
        running,
        continuation.as_ref(),
    )?;
    let suspended = emit.is(state, pending)?;
    emit.block(Terminator::Branch {
        condition: suspended,
        yes: BlockId(3),
        no: BlockId(7),
    })?;
    emit.state(running);
    emit.block(Terminator::Jump(BlockId(4)))?;
    let polled = inner_poll(facts, &mut emit, suspension, child)?;
    emit.statement(Action::StorageLive(result));
    emit.statement(Action::Store {
        place: Place::Local(result),
        value: polled,
    });
    let ready = emit.value(
        BOOL,
        Rvalue::IsVariant {
            place: Place::Local(result),
            variant: entry.ready,
        },
    )?;
    emit.block(Terminator::Branch {
        condition: ready,
        yes: BlockId(5),
        no: BlockId(6),
    })?;
    if let Some(continuation) = continuation {
        continuation.resume(facts, &mut emit, suspension, result, entry, returned)?;
        emit.state(pending);
        let fields = emit.arguments(&[])?;
        let output = emit.value(
            entry.result,
            Rvalue::Aggregate {
                variant: Some(entry.pending),
                fields,
            },
        )?;
        emit.finish(output)?;
    } else {
        if poll_type != entry.result {
            return Err("tail await changed the poll result");
        }
        for state in [returned, pending] {
            emit.state(state);
            let output = emit.value(entry.result, Rvalue::Read(Place::Local(result)))?;
            emit.finish(output)?;
        }
    }
    crate::sema::values::Reader::new(facts).require_source_future_assertion()?;
    emit.block(Terminator::Unreachable)
}

fn prelude(emit: &mut Emit<'_>) -> Result<[ValueId; 5], &'static str> {
    emit.statement(Action::StorageLive(PIN));
    emit.statement(Action::StorageLive(CONTEXT));
    for projection in [ProjectionId(0), FRAME, STATE] {
        emit.statement(Action::Project(projection));
    }
    Ok([
        emit.value(BYTE, Rvalue::Read(Place::Projection(STATE)))?,
        emit.number(0)?,
        emit.number(1)?,
        emit.number(2)?,
        emit.number(3)?,
    ])
}

fn initial(
    emit: &mut Emit<'_>,
    suspension: Suspension,
    prefix: Vec<Statement>,
    child: ProjectionId,
    running: ValueId,
    continuation: Option<&continuation::Continuation>,
) -> Result<(), &'static str> {
    emit.state(running);
    for i in 0..suspension.captures {
        let target = LocalId(i + 2);
        let projection = ProjectionId(i + 3);
        emit.statement(Action::StorageLive(target));
        emit.statement(Action::Project(projection));
        emit.statement(Action::FutureTake { projection, target });
    }
    let prefix_at = index(emit.body.statements.len())?;
    for mut statement in prefix {
        statement.action = continuation::shift_action(statement.action, 2)?;
        emit.body.statements.push(statement);
    }
    emit.statement(Action::Store {
        place: Place::Projection(child),
        value: suspension.converted,
    });
    if let Some(continuation) = continuation {
        continuation.save(emit, suspension, prefix_at)?;
    }
    if suspension.live_locals != 0 {
        emit.statement(Action::end_storage(
            LocalId(2),
            LocalId(suspension.live_locals + 1),
        ));
    }
    emit.block(Terminator::Jump(BlockId(4)))
}

fn context_signature(
    facts: &mut Declarations,
    original: TypeId,
    context: TypeId,
) -> Result<TypeId, &'static str> {
    let Some(Kind::Function {
        parameters,
        result,
        unsafe_: false,
        convention: crate::types::callable::Convention::RUST,
        bound_regions: 0,
    }) = facts.types.kind(original)
    else {
        return Err("tail await lost its opened poll signature");
    };
    let Some(&[pin, _]) = facts.types.list(parameters) else {
        return Err("tail await poll requires Pin and Context");
    };
    // Keep the await's child loan. The caller supplies Context in the generated
    // entry's independent universal frame, so use that reference in the call opening.
    let (types, payments) = facts.caller_input_store()?;
    let pay = |work, bytes| payments.charge(work, bytes);
    let parameters = types.intern_list_observed::<true>(&[pin, context], &pay)?;
    types.intern_observed::<true>(
        Kind::Function {
            parameters,
            result,
            unsafe_: false,
            convention: crate::types::callable::Convention::RUST,
            bound_regions: 0,
        },
        &pay,
    )
}

fn inner_poll(
    facts: &mut Declarations,
    emit: &mut Emit<'_>,
    suspension: Suspension,
    child: ProjectionId,
) -> Result<ValueId, &'static str> {
    let Some(Kind::Function {
        parameters,
        result,
        bound_regions: 0,
        ..
    }) = facts.types.kind(suspension.signature)
    else {
        return Err("tail await lost its opened poll signature");
    };
    let Some(&[pin, context]) = facts.types.list(parameters) else {
        return Err("tail await poll requires Pin and Context");
    };
    let Some(Kind::Adt(_, arguments)) = facts.types.kind(pin) else {
        return Err("tail await poll receiver lost its Pin type");
    };
    let mut arguments = facts
        .types
        .arguments(arguments)
        .ok_or("invalid child Pin arguments")?;
    let Some(Argument::Type(reference)) = arguments.next() else {
        return Err("child Pin requires a mutable reference");
    };
    let expected = emit.body.projections[child.0 as usize].ty;
    if arguments.next().is_some()
        || !matches!(facts.types.kind(reference), Some(Kind::Reference { mutable: true, referent, .. }) if referent == expected)
        || context != emit.body.locals[CONTEXT.0 as usize].ty
    {
        return Err("child poll must use its actual frame and Context");
    }
    facts.aggregates.prepare(&mut facts.types, pin)?;
    emit.statement(Action::Evaluate(suspension.method));
    let borrowed = emit.value(
        reference,
        Rvalue::Borrow {
            place: Place::Projection(child),
            kind: BorrowKind::Immediate,
        },
    )?;
    let fields = emit.arguments(&[borrowed])?;
    let receiver = emit.value(
        pin,
        Rvalue::Aggregate {
            variant: None,
            fields,
        },
    )?;
    let context = emit.value(context, Rvalue::Read(Place::Local(CONTEXT)))?;
    let arguments = emit.arguments(&[receiver, context])?;
    emit.value(
        result,
        Rvalue::Call {
            signature: suspension.signature,
            callee: suspension.method,
            arguments,
        },
    )
}

pub(super) fn require_original(
    suspension: Suspension,
    original: &Body,
    generated: &Body,
) -> Result<(), &'static str> {
    let actual = Suspension::checked(original, suspension.awaited)?;
    if (
        actual.source_end,
        actual.captures,
        actual.live_locals,
        actual.converted,
        actual.method,
        actual.completion,
    ) != (
        suspension.source_end,
        suspension.captures,
        suspension.live_locals,
        suspension.converted,
        suspension.method,
        suspension.completion,
    ) {
        return Err("generated poll differs from the checked source suspension");
    }
    let captures = suspension.captures as usize;
    let prefix = &original.statements[captures..suspension.source_end as usize];
    let initial = generated
        .blocks
        .get(1)
        .ok_or("suspending poll lost its first entry")?;
    let start = initial.start as usize + 1 + captures * 3;
    require_retained(generated, start, prefix, 2)?;
    let resume = generated
        .blocks
        .get(5)
        .ok_or("suspending poll lost its Ready branch")?;
    let restored = generated
        .statements(resume)
        .iter()
        .position(|stmt| stmt.action == Action::Evaluate(suspension.awaited));
    if let Some(offset) = restored {
        let suffix = &original.statements[suspension.source_end as usize + 1..];
        require_retained(
            generated,
            resume.start as usize + offset,
            suffix,
            suspension.live_locals + 2,
        )?;
    } else if !actual.forwards(original) {
        return Err("suspending poll lost its authored continuation");
    }
    Ok(())
}

fn require_retained(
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
        if source.source != actual.source
            || continuation::shift_action(source.action, offset)? != actual.action
        {
            return Err("suspending poll changed the source's execution order");
        }
    }
    Ok(())
}

pub(super) fn validate(
    types: &Store,
    body: &Body,
    permit: &Permit,
    suspension: Suspension,
) -> Result<(), &'static str> {
    let [
        start,
        initial,
        suspended,
        resumed,
        call,
        ready,
        pending,
        trap,
    ] = body.blocks.as_slice()
    else {
        return Err("tail poll lost its actual suspension edges");
    };
    let child = body
        .projections
        .get(suspension.captures as usize + 3)
        .ok_or("tail poll lost its stored child")?;
    if body.source != permit.source.into()
        || body.instance != permit.instance()
        || body.const_context
        || !types.has_suspension_frame(permit.future)
        || !matches!(body.owner, Owner::FutureEntry { key, signature, execution } if Some(key) == permit.entry() && signature == permit.public && execution == permit.execution)
        || super::framing::field(types, body, child)? != suspension.captures + 1
        || !matches!(start.terminator, Terminator::Branch { yes: BlockId(1), no: BlockId(2), .. })
        || !matches!(suspended.terminator, Terminator::Branch { yes: BlockId(3), no: BlockId(7), .. })
        || !matches!(initial.terminator, Terminator::Jump(BlockId(4)))
        || !matches!(resumed.terminator, Terminator::Jump(BlockId(4)))
        || !matches!(call.terminator, Terminator::Branch { yes: BlockId(5), no: BlockId(6), .. })
        || !matches!(trap.terminator, Terminator::Unreachable)
        || !matches!(ready.terminator, Terminator::Return(_))
        || !matches!(pending.terminator, Terminator::Return(_))
        || !body.statements(call).iter().any(|statement| matches!(statement.action, Action::Evaluate(id)
            if matches!(body.values.get(id.0 as usize).map(|value| value.kind), Some(Rvalue::Call { callee, signature, .. }) if callee == suspension.method && signature == suspension.signature)))
    {
        return Err("tail poll changed its actual call, frame or instance");
    }
    Ok(())
}

fn index(count: usize) -> Result<u32, &'static str> {
    u32::try_from(count).map_err(|_| "suspending poll exceeds body index limits")
}
