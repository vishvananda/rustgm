//! An await polls its pinned child from either entry and resumes its authored CFG.
pub(super) mod compiled_drop;
mod machine;
use super::{AwaitPoint, Constructed, Permit, permit::Identity, resumption};
use crate::{
    body::{
        instantiate::Materialized,
        ir::{
            Action, BinaryOperands, Block, BlockId, Body, BodyOrigin, BorrowKind, LocalId, Owner,
            Place, ProjectionId, Rvalue, ScalarId, Statement, Terminator, Value, ValueId,
            ValueList, VariantId,
        },
        regions::Contract,
    },
    lex::token::Punctuation,
    sema::{
        coroutine_methods::Entry,
        model::{Declarations, Scalar},
    },
    types::{Kind, Primitive, TypeId, arguments::Argument},
};
pub(crate) use machine::{build, suspended_borrow_roots};
pub(super) use machine::{require_original, validate};

const PIN: LocalId = LocalId(0);
const CONTEXT: LocalId = LocalId(1);
const FRAME: ProjectionId = ProjectionId(1);
const STATE: ProjectionId = ProjectionId(2);
const BOOL: TypeId = TypeId::primitive(Primitive::Bool);

#[derive(Clone, Copy)]
pub(super) struct Suspension {
    source_block: BlockId,
    source_end: u32,
    storage: Option<(LocalId, LocalId)>,
    cleanup: Option<BlockId>,
    converted: ValueId,
    method: ValueId,
    signature: TypeId,
    ready: VariantId,
    awaited: ValueId,
}

#[derive(Clone, Copy)]
pub(super) struct SiteEvidence {
    suspension: Suspension,
    source_start: u32,
    entry: BlockId,
    child: ProjectionId,
    spill_end: u32,
    cleanup_child: bool,
    owned_result: bool,
}

pub(super) struct GraphEvidence {
    sites: Box<[SiteEvidence]>,
    partial: machine::PartialPlan,
    blocks: u32,
    captures: u32,
    frame: TypeId,
    repeat_ready: Option<VariantId>,
    pub(super) pinned: Box<[super::PinnedLocal]>,
}

impl GraphEvidence {
    pub(super) fn initializes_slot(
        &self,
        body: &Body,
        place: Place,
        location: crate::body::storage::Location,
    ) -> bool {
        let (Place::Projection(field), crate::body::storage::Location::At { block, before }) =
            (place, location)
        else {
            return false;
        };
        // Each initial path writes its own disjoint range of vacant fields.
        // A resumed path skips these writes and polls the existing child.
        let end = self.sites.partition_point(|site| site.child.0 <= field.0);
        let Some(site) = end.checked_sub(1).and_then(|index| self.sites.get(index)) else {
            return false;
        };
        if block != site.entry || field.0 >= site.spill_end {
            return false;
        }
        let Some(Action::Store {
            place: target,
            value,
        }) = body.statements.get(before as usize).map(|stmt| stmt.action)
        else {
            return false;
        };
        target == place
            && if field == site.child {
                value == site.suspension.converted
            } else {
                before.checked_sub(1).is_some_and(|previous| {
                    body.statements[previous as usize].action == Action::Evaluate(value)
                        && body.values.get(value.0 as usize).is_some_and(|value| {
                            matches!(value.kind, Rvalue::Read(Place::Local(_)))
                        })
                })
            }
    }
}

fn checked_application(
    facts: &mut Declarations,
    application: Materialized,
    entry: &Entry,
) -> Result<(Body, Contract, BodyOrigin, u32), &'static str> {
    entry.method.validate(facts)?;
    let future = entry.method.key().future;
    let lexical = facts.types.admits_stack_cleanup(future);
    let (body, mut contract) = application.into_async_parts(lexical)?;
    let (_, source) = facts.checked_future_origin(future)?;
    let captures = super::framing::capture_types(&facts.types, entry.frame)?;
    if captures.len() > body.locals.len()
        || captures
            .iter()
            .zip(&body.locals)
            .any(|(ty, local)| *ty != local.ty)
        || !matches!(body.owner, Owner::AsyncApplication { future: actual, .. } if actual == future)
        || body.source != source
        || contract.key != body.key()
        || contract.source != body.source
        || !contract.parameters.is_empty()
        || contract.universals.checked_add(3) != Some(entry.universals)
        || contract.output.is_some()
    {
        return Err("suspending poll changed its checked constructor or output contract");
    }
    let count = index(captures.len())?;
    // Pin<Frame> is the poll ABI, not the authored input signature. The
    // initialized capture prefix still has the formation premises of those
    // already checked parameters, in this exact execution region namespace.
    crate::body::regions::retain_input_formation(
        facts,
        body.locals
            .iter()
            .take(count as usize)
            .map(|local| local.ty),
        &mut contract,
    )?;
    Ok((body, contract, source, count))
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
    source: BodyOrigin,
    identity: Identity,
) -> Result<Constructed, &'static str> {
    contract.key = body.key();
    contract.signature = Some(entry.execution);
    contract.universals = entry.universals;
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
    owned_result: bool,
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
        self.value(
            self.body.projections[STATE.0 as usize].ty,
            Rvalue::Scalar(id),
        )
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
        emit.value(
            emit.body.projections[STATE.0 as usize].ty,
            Rvalue::Read(Place::Projection(STATE)),
        )?,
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
    emit.statement(Action::Evaluate(suspension.method));
    poll_call(
        facts,
        emit,
        suspension.method,
        suspension.signature,
        child,
        context_place,
    )
}

fn poll_call(
    facts: &mut Declarations,
    emit: &mut Emit<'_>,
    callee: ValueId,
    signature: TypeId,
    child: ProjectionId,
    context_place: ProjectionId,
) -> Result<ValueId, &'static str> {
    let Some(Kind::Function {
        parameters,
        result,
        bound_regions: 0,
        ..
    }) = facts.types.kind(signature)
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
            signature,
            callee,
            arguments,
        },
    )
}

fn index(count: usize) -> Result<u32, &'static str> {
    u32::try_from(count).map_err(|_| "suspending poll exceeds body index limits")
}
