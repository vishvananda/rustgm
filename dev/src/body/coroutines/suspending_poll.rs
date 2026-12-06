//! An await polls its pinned child from either entry and resumes its authored CFG.
mod machine;
use super::{AwaitPoint, Constructed, Permit, permit::Identity, resumption};
use crate::{
    body::{
        instantiate::Materialized,
        ir::{
            Action, BinaryOperands, Block, BlockId, Body, BorrowKind, LocalId, LocalKind, Owner,
            Place, ProjectionId, Rvalue, ScalarId, Statement, Terminator, Value, ValueId,
            ValueList,
        },
        regions::Contract,
    },
    lex::token::Punctuation,
    resolve::unit::NodeKey,
    sema::{
        coroutine_methods::Entry,
        model::{Declarations, Scalar},
    },
    support::runtime_checks::PanicStrategy,
    types::{Kind, Primitive, TypeId, arguments::Argument},
};
pub(crate) use machine::build;
pub(super) use machine::{require_original, validate};

const PIN: LocalId = LocalId(0);
const CONTEXT: LocalId = LocalId(1);
const FRAME: ProjectionId = ProjectionId(1);
const STATE: ProjectionId = ProjectionId(2);
const BYTE: TypeId = TypeId::primitive(Primitive::U8);
const BOOL: TypeId = TypeId::primitive(Primitive::Bool);

#[derive(Clone, Copy)]
pub(super) struct Suspension {
    source_block: BlockId,
    source_blocks: u32,
    source_end: u32,
    captures: u32,
    live_locals: u32,
    converted: ValueId,
    method: ValueId,
    signature: TypeId,
    awaited: ValueId,
    completion: ValueId,
}

#[derive(Clone, Copy)]
pub(super) struct SiteEvidence {
    suspension: Suspension,
    source_first: BlockId,
    source_start: u32,
    entry: BlockId,
    entry_offset: u32,
    resumed_offset: u32,
    child: ProjectionId,
}
impl Suspension {
    fn checked(body: &Body, source_block: BlockId, awaited: ValueId) -> Result<Self, &'static str> {
        let block = body
            .blocks
            .get(source_block.0 as usize)
            .ok_or("suspending poll lost the source await block")?;
        let final_block = body
            .blocks
            .last()
            .ok_or("suspending poll lost its source exit")?;
        let Terminator::Return(completion) = final_block.terminator else {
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
        if body.blocks[0].start != 0
            || final_block.end as usize != body.statements.len()
            || !body.projections.is_empty()
            || !body.temporaries.is_empty()
            || body.owned.is_some()
            || !body.guards.is_empty()
            || !body.guard_places.is_empty()
            || body.assembly.is_some()
            || body.locals[..captures as usize].iter().enumerate().any(|(index, local)|
                !matches!(local.kind, LocalKind::Parameter(ordinal) if ordinal as usize == index))
            || body.locals[captures as usize..].iter().any(|local|
                !matches!(local.kind, LocalKind::Binding | LocalKind::Merge))
        {
            return Err("suspending poll requires cleanup-free local storage");
        }
        let (source_end, live_locals) = source_prefix(body, captures, *poll, awaited)?;
        if source_end < block.start || source_end + 1 >= block.end {
            return Err("suspending poll moved the selected call before its source await block");
        }
        Ok(Self {
            source_block,
            source_blocks: index(body.blocks.len())?,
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
    let live = advance_live(&statements[captures as usize..end], captures)?;
    Ok((index(end)?, live))
}

fn advance_live(statements: &[Statement], mut live: u32) -> Result<u32, &'static str> {
    for statement in statements {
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
    Ok(live)
}

fn checked_application(
    facts: &mut Declarations,
    application: Materialized,
    entry: &Entry,
) -> Result<(Body, Contract, NodeKey, u32), &'static str> {
    entry.method.validate(facts)?;
    if facts.panic_strategy == PanicStrategy::Unwind {
        return Err("suspension requires generated unwind successors for this panic profile");
    }
    let (body, contract) = application.into_empty_async_parts()?;
    let future = entry.method.key().future;
    let (_, _, source) = super::creation::scalar_family(facts, future)?;
    let captures = super::framing::scalar_captures(&facts.types, future)?;
    if captures.len() > body.locals.len()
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
    Ok((body, contract, source, index(captures.len())?))
}

fn entry_owner(body: &mut Body, entry: &Entry) {
    body.owner = Owner::FutureEntry {
        key: entry.method.key(),
        signature: entry.public,
        execution: entry.execution,
    };
    body.instance = Some(entry.method.instance());
    body.result = entry.result;
}

fn finish_poll(
    facts: &Declarations,
    body: Body,
    mut contract: Contract,
    entry: &Entry,
    source: NodeKey,
    identity: Identity,
) -> Result<Constructed, &'static str> {
    contract.key = body.key();
    contract.signature = Some(entry.execution);
    contract.universals = 3;
    let future = entry.method.key().future;
    let permit = Permit {
        identity,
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
        return Err("await lost its opened poll signature");
    };
    let Some(&[pin, written_context]) = facts.types.list(parameters) else {
        return Err("await poll requires Pin and Context");
    };
    // Use the await's short loan and the Context referent supplied by the caller.
    let (types, payments) = facts.caller_input_store()?;
    let pay = |work, bytes| payments.charge(work, bytes);
    let Some(Kind::Reference {
        mutable: true,
        region,
        ..
    }) = types.kind(written_context)
    else {
        return Err("await lost its short Context loan");
    };
    let Some(Kind::Reference {
        mutable: true,
        referent,
        ..
    }) = types.kind(context)
    else {
        return Err("poll entry lost the caller's Context reference");
    };
    let borrowed = types.intern_observed::<true>(
        Kind::Reference {
            region,
            mutable: true,
            referent,
        },
        &pay,
    )?;
    let parameters = types.intern_list_observed::<true>(&[pin, borrowed], &pay)?;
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
    context_place: ProjectionId,
) -> Result<ValueId, &'static str> {
    let Some(Kind::Function {
        parameters,
        result,
        bound_regions: 0,
        ..
    }) = facts.types.kind(suspension.signature)
    else {
        return Err("await lost its opened poll signature");
    };
    let Some(&[pin, context]) = facts.types.list(parameters) else {
        return Err("await poll requires Pin and Context");
    };
    let Some(Kind::Adt(_, arguments)) = facts.types.kind(pin) else {
        return Err("await poll receiver lost its Pin type");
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
    let place = Place::Projection(context_place);
    if !matches!(facts.types.kind(context), Some(Kind::Reference { mutable: true, referent, .. })
        if emit.body.place_type(place) == Some(referent))
    {
        return Err("child poll changed the referent of its Context loan");
    }
    let context = emit.value(
        context,
        Rvalue::Borrow {
            place,
            kind: BorrowKind::Immediate,
        },
    )?;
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

fn index(count: usize) -> Result<u32, &'static str> {
    u32::try_from(count).map_err(|_| "suspending poll exceeds body index limits")
}
