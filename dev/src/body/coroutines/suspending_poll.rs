//! A tail await forwards the child's Poll while keeping its pinned storage.
use super::{Constructed, Permit, permit::Identity, resumption};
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
pub(super) struct Tail {
    source_end: u32,
    captures: u32,
    converted: ValueId,
    method: ValueId,
    signature: TypeId,
}
impl Tail {
    fn checked(body: &Body) -> Result<Self, &'static str> {
        let [block] = body.blocks.as_slice() else {
            return Err("suspending poll requires a straight-line tail await");
        };
        let Terminator::Return(awaited) = block.terminator else {
            return Err("suspending poll requires the authored await as its result");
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
            return Err("suspending poll requires its actual tail await");
        };
        if block.start != 0
            || block.end as usize != body.statements.len()
            || awaited.0 as usize + 1 != body.values.len()
            || !body.projections.is_empty()
            || !body.temporaries.is_empty()
            || body.owned.is_some()
            || !body.guards.is_empty()
            || !body.guard_places.is_empty()
            || body.assembly.is_some()
            || body.locals.iter().enumerate().any(|(index, local)| {
                !matches!(local.kind, LocalKind::Parameter(ordinal) if ordinal as usize == index)
            })
        {
            return Err("suspending poll requires an unborrowed tail and cleanup-free captures");
        }
        let captures = index(body.locals.len())?;
        let source_end = source_prefix(body, captures, *poll, awaited)?;
        Ok(Self {
            source_end,
            captures,
            converted: *future,
            method: *poll,
            signature: *signature,
        })
    }
}

fn source_prefix(
    body: &Body,
    captures: u32,
    method: ValueId,
    awaited: ValueId,
) -> Result<u32, &'static str> {
    let statements = &body.statements;
    let end = statements
        .iter()
        .position(|stmt| matches!(stmt.action, Action::Evaluate(id) if id == method))
        .ok_or("tail await lost the selected poll value")?;
    let trailing = if captures == 0 { 2 } else { 3 };
    if end < captures as usize
        || statements.len() != end + trailing
        || !matches!(statements[end + 1].action, Action::Evaluate(id) if id == awaited)
        || statements[..captures as usize].iter().enumerate().any(|(index, stmt)|
            !matches!(stmt.action, Action::StorageLive(LocalId(id)) if id as usize == index))
        || statements[captures as usize..end].iter().any(|stmt| !matches!(stmt.action, Action::Evaluate(_)))
        || (captures != 0 && !matches!(statements[end + 2].action,
            Action::StorageDead(LocalId(0)) if captures == 1)
            && !matches!(statements[end + 2].action,
                Action::StorageEnd { first: LocalId(0), last: LocalId(last) } if last + 1 == captures))
    {
        return Err("tail poll changed the authored capture transfers or tail expression");
    }
    index(end)
}

pub(crate) fn build(
    facts: &mut Declarations,
    application: Materialized,
    entry: &Entry,
) -> Result<Constructed, &'static str> {
    entry.method.validate(facts)?;
    if facts.panic_strategy == PanicStrategy::Unwind {
        return Err("tail suspension requires generated unwind successors for this panic profile");
    }
    let (mut body, mut contract) = application.into_empty_async_parts()?;
    let mut tail = Tail::checked(&body)?;
    let future = entry.method.key().future;
    let (_, _, source) = super::creation::scalar_family(facts, future)?;
    let captures = super::framing::scalar_captures(&facts.types, future)?;
    if captures.len() != tail.captures as usize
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
        return Err("tail poll changed its checked constructor or output contract");
    }
    prepay(facts, &body, tail)?;
    resumption::frame(&facts.types, &mut body, entry, tail.captures)?;
    tail.signature = context_signature(facts, tail.signature, body.locals[CONTEXT.0 as usize].ty)?;
    body.owner = Owner::FutureEntry {
        key: entry.method.key(),
        signature: entry.public,
        execution: entry.execution,
    };
    body.instance = Some(entry.method.instance());
    body.result = entry.result;
    body.values.pop();
    generate(facts, &mut body, tail, entry)?;
    contract.key = body.key();
    contract.signature = Some(entry.execution);
    contract.universals = 3;
    let permit = Permit {
        identity: Identity::TailPoll {
            instance: entry.method.instance(),
            tail,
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

fn prepay(facts: &Declarations, body: &Body, tail: Tail) -> Result<(), &'static str> {
    use crate::support::retained::Growth;
    let captures = tail.captures as usize;
    let prefix = tail.source_end as usize - captures;
    let mut growth = Growth::default();
    growth.include(Growth::vector::<Local>(
        body.locals.len(),
        body.locals.capacity(),
        3,
    ));
    growth.include(Growth::vector::<Projection>(
        0,
        body.projections.capacity(),
        4 + captures,
    ));
    growth.include(Growth::vector::<Value>(
        body.values.len(),
        body.values.capacity(),
        15,
    ));
    growth.include(Growth::vector::<Statement>(
        body.statements.len(),
        body.statements.capacity(),
        32 + captures.saturating_mul(3),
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
        3,
    ));
    growth.include(Growth::vector::<Statement>(0, 0, prefix));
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
    tail: Tail,
    entry: &Entry,
) -> Result<(), &'static str> {
    let child = ProjectionId(index(body.projections.len())?);
    let field = Projection {
        base: Place::Projection(FRAME),
        kind: ProjectionKind::FutureField(tail.captures + 1),
        ty: body.values[tail.converted.0 as usize].ty,
    };
    super::framing::field(&facts.types, body, &field)?;
    body.projections.push(field);
    for ty in [body.locals[0].ty, entry.result] {
        facts.aggregates.prepare(&mut facts.types, ty)?;
    }
    let result = LocalId(index(body.locals.len())?);
    body.locals.push(Local {
        scope: scopes::Id(0),
        storage_parent: Some(CONTEXT),
        ty: entry.result,
        kind: LocalKind::Binding,
        definition: None,
        mutable: false,
        source: body.root_site(),
    });
    body.statements.truncate(tail.source_end as usize);
    let prefix = body.statements.split_off(tail.captures as usize);
    body.statements.clear();
    body.blocks.clear();
    body.storage
        .as_mut()
        .ok_or("tail poll lost its checked storage")?
        .exits
        .clear();
    let mut emit = Emit { body, start: 0 };
    let [state, dormant, running, returned, pending] = prelude(&mut emit)?;
    emit.statement(Action::Project(child));
    let first = emit.is(state, dormant)?;
    emit.block(Terminator::Branch {
        condition: first,
        yes: BlockId(1),
        no: BlockId(2),
    })?;
    initial(&mut emit, tail, prefix, child, running)?;
    let suspended = emit.is(state, pending)?;
    emit.block(Terminator::Branch {
        condition: suspended,
        yes: BlockId(3),
        no: BlockId(7),
    })?;
    emit.state(running);
    emit.block(Terminator::Jump(BlockId(4)))?;
    let polled = inner_poll(facts, &mut emit, tail, child, entry.result)?;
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
    for state in [returned, pending] {
        emit.state(state);
        let output = emit.value(entry.result, Rvalue::Read(Place::Local(result)))?;
        emit.finish(output)?;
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
    tail: Tail,
    prefix: Vec<Statement>,
    child: ProjectionId,
    running: ValueId,
) -> Result<(), &'static str> {
    emit.state(running);
    for i in 0..tail.captures {
        let target = LocalId(i + 2);
        let projection = ProjectionId(i + 3);
        emit.statement(Action::StorageLive(target));
        emit.statement(Action::Project(projection));
        emit.statement(Action::FutureTake { projection, target });
    }
    emit.body.statements.extend(prefix);
    emit.statement(Action::Store {
        place: Place::Projection(child),
        value: tail.converted,
    });
    if tail.captures != 0 {
        emit.statement(Action::end_storage(LocalId(2), LocalId(tail.captures + 1)));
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
    tail: Tail,
    child: ProjectionId,
    output: TypeId,
) -> Result<ValueId, &'static str> {
    let Some(Kind::Function {
        parameters,
        result,
        bound_regions: 0,
        ..
    }) = facts.types.kind(tail.signature)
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
        || result != output
    {
        return Err("child poll must use its actual frame, Context and tail output");
    }
    facts.aggregates.prepare(&mut facts.types, pin)?;
    emit.statement(Action::Evaluate(tail.method));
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
            signature: tail.signature,
            callee: tail.method,
            arguments,
        },
    )
}

pub(super) fn require_original(
    tail: Tail,
    original: &Body,
    generated: &Body,
) -> Result<(), &'static str> {
    let actual = Tail::checked(original)?;
    if (
        actual.source_end,
        actual.captures,
        actual.converted,
        actual.method,
    ) != (tail.source_end, tail.captures, tail.converted, tail.method)
    {
        return Err("tail poll differs from the checked source suspension");
    }
    let captures = tail.captures as usize;
    let original = &original.statements[captures..tail.source_end as usize];
    let initial = generated
        .blocks
        .get(1)
        .ok_or("tail poll lost its first entry")?;
    let start = initial.start as usize + 1 + captures * 3;
    let retained = generated
        .statements
        .get(start..start + original.len())
        .ok_or("tail poll lost its checked source expressions")?;
    if !original.iter().zip(retained).all(|(source, generated)| {
        source.source == generated.source
            && matches!((source.action, generated.action), (Action::Evaluate(source), Action::Evaluate(actual)) if source == actual)
    }) {
        return Err("tail poll changed the source's conversion and argument order");
    }
    Ok(())
}

pub(super) fn validate(
    types: &Store,
    body: &Body,
    permit: &Permit,
    tail: Tail,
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
        .last()
        .ok_or("tail poll lost its stored child")?;
    if body.source != permit.source.into()
        || body.instance != permit.instance()
        || body.const_context
        || !types.has_suspension_frame(permit.future)
        || !matches!(body.owner, Owner::FutureEntry { key, signature, execution } if Some(key) == permit.entry() && signature == permit.public && execution == permit.execution)
        || super::framing::field(types, body, child)? != tail.captures + 1
        || !matches!(start.terminator, Terminator::Branch { yes: BlockId(1), no: BlockId(2), .. })
        || !matches!(suspended.terminator, Terminator::Branch { yes: BlockId(3), no: BlockId(7), .. })
        || !matches!(initial.terminator, Terminator::Jump(BlockId(4)))
        || !matches!(resumed.terminator, Terminator::Jump(BlockId(4)))
        || !matches!(call.terminator, Terminator::Branch { yes: BlockId(5), no: BlockId(6), .. })
        || !matches!(trap.terminator, Terminator::Unreachable)
        || !matches!(ready.terminator, Terminator::Return(_))
        || !matches!(pending.terminator, Terminator::Return(_))
        || !body.statements(call).iter().any(|statement| matches!(statement.action, Action::Evaluate(id)
            if matches!(body.values.get(id.0 as usize).map(|value| value.kind), Some(Rvalue::Call { callee, signature, .. }) if callee == tail.method && signature == tail.signature)))
    {
        return Err("tail poll changed its actual call, frame or instance");
    }
    Ok(())
}

fn index(count: usize) -> Result<u32, &'static str> {
    u32::try_from(count).map_err(|_| "suspending poll exceeds body index limits")
}
