//! Async callable wrappers unpack the actual tuple and invoke the actual receiver.
use super::{
    ir::{
        Action, Body, BodyKey, BorrowKind, Local, LocalId, LocalKind, Owner, Place, Projection,
        ProjectionId, ProjectionKind, Rvalue, Statement, Terminator, Value, ValueId, ValueList,
    },
    regions::Contract,
};
use crate::{
    resolve::{expansion::Report, model::DefId, package::Error},
    sema::{
        lending_methods::{Method, Validated},
        members::Selection,
        model::Declarations,
    },
    support::call_traits::CallTrait,
    types::{
        Kind, RegionId, TypeId, callable::Convention, closure::CallKind, instance::Instance,
        substitute::Bound,
    },
};

#[cfg(test)]
#[path = "../../tests/invariants/entry_wrappers.rs"]
mod tests;

pub(crate) struct Permit {
    instance: Instance,
}
impl Permit {
    pub(crate) const fn instance(&self) -> Instance {
        self.instance
    }
}

/// Add destruction inputs only after the invocation and storage graph have
/// authenticated. In particular, a pending returned future owns a result
/// until its normal return transfer, even when the wrapper owns no locals.
pub(crate) fn record_factory_values(
    facts: &Declarations,
    body: &mut Body,
    permit: &Permit,
    query: &mut crate::types::destruction::NeedsDrop,
) -> Result<(), &'static str> {
    if body.instance != Some(permit.instance()) || body.owned.is_some() {
        return Err("async wrapper destruction belongs to another verified factory");
    }
    let births = body.values.len();
    facts.charge_caller_inputs(
        body.statements.len(),
        size_of::<super::drops::values::Facts>()
            + births.saturating_mul(2 * size_of::<super::ir::Temporary>())
            + 4 * size_of::<super::drops::values::Release>()
            + crate::support::retained::new_map::<ValueId, usize>(births),
    )?;
    super::build::factory_owned_values(facts, body, query)
}

struct Interface {
    input: Contract,
    parameters: [TypeId; 2],
    result: TypeId,
    invocation: Invocation,
    shared_reborrow: Option<SharedReborrow>,
}

#[derive(Clone, Copy)]
struct Invocation {
    signature: TypeId,
    constructor: Option<(DefId, TypeId)>,
}

#[derive(Clone, Copy)]
struct SharedReborrow {
    subject: TypeId,
    reference: TypeId,
    region: RegionId,
}

impl SharedReborrow {
    fn projection(self) -> Projection {
        Projection {
            base: Place::Local(LocalId(0)),
            kind: ProjectionKind::Dereference {
                region: self.region,
                mutable: true,
            },
            ty: self.subject,
        }
    }
}

fn interface(facts: &mut Declarations, source: &Validated) -> Result<Interface, &'static str> {
    let authored = matches!(facts.types.kind(source.subject), Some(Kind::Closure { identity, .. })
        if facts.declared_lending_result(identity).is_some());
    let Opened {
        roots: [subject, tuple, future],
        call_region,
        universals,
    } = open_ports(facts, source, authored)?;
    let result = if authored {
        facts.open_lending_result(subject, tuple, call_region)?
    } else {
        future
    };
    let receiver = receiver(facts, source.kind, subject, call_region)?;
    let shared_reborrow = shared_reborrow(facts, source.kind, subject, call_region, authored)?;
    let input_receiver = shared_reborrow.map_or(receiver, |reborrow| reborrow.reference);
    let invocation = invocation(facts, authored, subject, input_receiver, tuple, result)?;
    let (types, payments) = facts.caller_input_store()?;
    let pay = |work, bytes| payments.charge(work, bytes);
    let parameters = types.intern_list_observed::<true>(&[receiver, tuple], &pay)?;
    let signature = types.intern_observed::<true>(
        Kind::Function {
            parameters,
            result,
            bound_regions: universals,
            unsafe_: false,
            convention: Convention::RUST,
        },
        &pay,
    )?;
    let input = Contract {
        key: BodyKey::Declaration(source.definition),
        source: source.source.into(),
        signature: Some(signature),
        universals,
        parameters: Vec::new(),
        assumptions: Vec::new(),
        type_assumptions: Vec::new(),
        obligations: Vec::new(),
        proofs: Vec::new(),
        builtins: None,
        output: None,
        require_result_formation: false,
    };
    Ok(Interface {
        input,
        parameters: [receiver, tuple],
        result,
        invocation,
        shared_reborrow,
    })
}

struct Opened {
    roots: [TypeId; 3],
    call_region: Option<RegionId>,
    universals: u32,
}

fn open_ports(
    facts: &mut Declarations,
    source: &Validated,
    authored: bool,
) -> Result<Opened, &'static str> {
    let (types, payments) = facts.caller_input_store()?;
    let pay = |work, bytes| payments.charge(work, bytes);
    // The authored result is only opened after the fresh call receiver has
    // been selected. Ordinary returned futures remain independent of it.
    let mut regions = Bound::universals_charged(0, &pay)?;
    let mut roots = [source.subject, source.tuple, source.future];
    let ports = if authored { 2 } else { 3 };
    for ty in &mut roots[..ports] {
        *ty = regions.apply_charged(types, *ty, &pay)?;
    }
    let universals =
        u32::try_from(regions.universal_count()).map_err(|_| "too many async wrapper lifetimes")?;
    if source.kind == CallTrait::FnOnce {
        return Ok(Opened {
            roots,
            call_region: None,
            universals,
        });
    }
    let region = RegionId::bound(
        0,
        u16::try_from(universals).map_err(|_| "too many async receiver lifetimes")?,
    )?;
    Ok(Opened {
        roots,
        call_region: Some(region),
        universals: universals + 1,
    })
}

fn receiver(
    facts: &mut Declarations,
    kind: CallTrait,
    subject: TypeId,
    region: Option<RegionId>,
) -> Result<TypeId, &'static str> {
    let Some(region) = region else {
        return Ok(subject);
    };
    let (types, payments) = facts.caller_input_store()?;
    types.intern_observed::<true>(
        Kind::Reference {
            region,
            mutable: kind == CallTrait::FnMut,
            referent: subject,
        },
        &|work, bytes| payments.charge(work, bytes),
    )
}

fn shared_reborrow(
    facts: &mut Declarations,
    kind: CallTrait,
    subject: TypeId,
    region: Option<RegionId>,
    authored: bool,
) -> Result<Option<SharedReborrow>, &'static str> {
    if !authored || kind != CallTrait::FnMut {
        return Ok(None);
    }
    let Some(Kind::Closure { identity, .. }) = facts.types.kind(subject) else {
        return Err("authored async reborrow lost its closure type");
    };
    if facts.types.closure_kind(identity) != Some(CallKind::Shared) {
        return Ok(None);
    }
    let region = region.ok_or("shared async reborrow requires the actual call lifetime")?;
    let reference = receiver(facts, CallTrait::Fn, subject, Some(region))?;
    Ok(Some(SharedReborrow {
        subject,
        reference,
        region,
    }))
}

fn invocation(
    facts: &mut Declarations,
    authored: bool,
    subject: TypeId,
    receiver: TypeId,
    tuple: TypeId,
    result: TypeId,
) -> Result<Invocation, &'static str> {
    if authored {
        let (definition, item, signature) =
            facts.select_lending_constructor(subject, receiver, tuple, result)?;
        return Ok(Invocation {
            signature,
            constructor: Some((definition, item)),
        });
    }
    let (types, payments) = facts.caller_input_store()?;
    let Some(Kind::Tuple(parameters)) = types.kind(tuple) else {
        return Err("async wrapper lost its tuple input");
    };
    let signature = types.intern_observed::<true>(
        Kind::Function {
            parameters,
            result,
            bound_regions: 0,
            unsafe_: false,
            convention: Convention::RUST,
        },
        &|work, bytes| payments.charge(work, bytes),
    )?;
    Ok(Invocation {
        signature,
        constructor: None,
    })
}

pub(crate) fn build(
    report: &Report,
    facts: &mut Declarations,
    selected: Method,
) -> Result<(Body, Contract), Error> {
    let source = selected
        .validate(facts)
        .map_err(|message| Error::at(crate::resolve::unit::FileId(0), 0, message))?;
    let error = |message| report.body_error(source.source, message);
    let interface = interface(facts, &source).map_err(error)?;
    for ty in [
        source.subject,
        source.tuple,
        source.future,
        interface.parameters[0],
        interface.parameters[1],
        interface.result,
    ] {
        facts
            .aggregates
            .prepare(&mut facts.types, ty)
            .map_err(error)?;
    }
    let mut body = Body::new(
        Owner::Function {
            definition: source.definition,
            signature: source.signature,
            execution: interface
                .input
                .signature
                .filter(|&ty| ty != source.signature),
        },
        source.source,
        interface.result,
    );
    body.instance = Some(selected.instance());
    let Some(Kind::Tuple(fields)) = facts.types.kind(interface.parameters[1]) else {
        return Err(error("async wrapper lost its checked tuple input"));
    };
    let fields = facts
        .types
        .list(fields)
        .ok_or_else(|| error("async wrapper has invalid tuple fields"))?;
    reserve(facts, &mut body, fields.len(), &interface).map_err(error)?;
    body.storage = Some(super::storage::Facts::new(super::scopes::Facts::synthetic(
        source.source.node,
    )));
    parameters(&mut body, interface.parameters);
    let result = operation(&mut body, fields, &interface, source.kind).map_err(error)?;
    super::build::finish_factory(&mut body, result).map_err(error)?;
    Ok((body, interface.input))
}

fn parameters(body: &mut Body, parameters: [TypeId; 2]) {
    for (ordinal, ty) in [0_u32, 1].into_iter().zip(parameters) {
        body.locals.push(Local {
            scope: super::scopes::Id(0),
            storage_parent: ordinal.checked_sub(1).map(LocalId),
            ty,
            kind: LocalKind::Parameter(ordinal),
            definition: None,
            mutable: false,
            source: body.root_site(),
        });
        statement(body, Action::StorageLive(LocalId(ordinal)));
    }
}

fn operation(
    body: &mut Body,
    fields: &[TypeId],
    interface: &Interface,
    kind: CallTrait,
) -> Result<ValueId, &'static str> {
    let prefix = if let Some(reborrow) = interface.shared_reborrow {
        body.projections.push(reborrow.projection());
        statement(body, Action::Project(ProjectionId(0)));
        evaluate(
            body,
            reborrow.reference,
            Rvalue::Borrow {
                place: Place::Projection(ProjectionId(0)),
                kind: BorrowKind::Immediate,
            },
        )?;
        1
    } else {
        evaluate(
            body,
            interface.parameters[0],
            Rvalue::Read(Place::Local(LocalId(0))),
        )?;
        0
    };
    body.arguments.push(ValueId(0));
    for (index, &ty) in fields.iter().enumerate() {
        let ordinal = u32::try_from(index).map_err(|_| "async tuple ordinal overflow")?;
        body.projections.push(Projection {
            base: Place::Local(LocalId(1)),
            kind: ProjectionKind::Field(Selection::Tuple(ordinal)),
            ty,
        });
        let projection = ProjectionId(ordinal + prefix);
        statement(body, Action::Project(projection));
        let value = evaluate(body, ty, Rvalue::Read(Place::Projection(projection)))?;
        body.arguments.push(value);
    }
    let count =
        u32::try_from(body.arguments.len()).map_err(|_| "too many async invocation inputs")?;
    let call = interface.invocation;
    let arguments = ValueList {
        start: 0,
        end: count,
    };
    let operation = if let Some((definition, item)) = call.constructor {
        let callee = evaluate(body, item, Rvalue::Function(definition))?;
        Rvalue::Call {
            signature: call.signature,
            callee,
            arguments,
        }
    } else {
        Rvalue::Invoke {
            kind,
            signature: call.signature,
            arguments,
        }
    };
    evaluate(body, interface.result, operation)
}

fn reserve(
    facts: &Declarations,
    body: &mut Body,
    fields: usize,
    interface: &Interface,
) -> Result<(), &'static str> {
    if fields > 100_000 {
        return Err("async wrapper tuple exceeds its work budget");
    }
    let extra = usize::from(interface.invocation.constructor.is_some());
    let prefix = usize::from(interface.shared_reborrow.is_some());
    let projections = fields + prefix;
    let values = fields.saturating_add(2 + extra);
    let statements = fields.saturating_mul(2).saturating_add(5 + extra + prefix);
    let bytes = size_of::<Body>()
        + size_of::<Contract>()
        + 2 * size_of::<Local>()
        + projections * size_of::<Projection>()
        + values * size_of::<Value>()
        + statements * size_of::<Statement>()
        + (fields + 1) * size_of::<ValueId>()
        + size_of::<super::ir::Block>()
        + size_of::<super::storage::Scope>()
        + size_of::<super::storage::Exit>();
    facts.charge_caller_inputs(statements, bytes)?;
    body.locals.reserve_exact(2);
    body.projections.reserve_exact(projections);
    body.values.reserve_exact(values);
    body.statements.reserve_exact(statements);
    body.arguments.reserve_exact(fields + 1);
    body.blocks.reserve_exact(1);
    Ok(())
}

fn statement(body: &mut Body, action: Action) {
    body.statements.push(Statement {
        source: body.root_site(),
        action,
    });
}
fn evaluate(body: &mut Body, ty: TypeId, kind: Rvalue) -> Result<ValueId, &'static str> {
    // The complete body was bounded before allocating any graph records.
    let value =
        ValueId(u32::try_from(body.values.len()).map_err(|_| "too many async wrapper values")?);
    body.values.push(Value { ty, kind });
    statement(body, Action::Evaluate(value));
    Ok(value)
}

pub(crate) fn validate(
    facts: &mut Declarations,
    selected: Method,
    body: &Body,
    input: &Contract,
) -> Result<Permit, &'static str> {
    let source = selected.validate(facts)?;
    let expected = interface(facts, &source)?;
    if body.instance != Some(selected.instance())
        || body.source != source.source.into()
        || body.key() != BodyKey::Declaration(source.definition)
        || body.result != expected.result
        || !matches!(body.owner, Owner::Function { definition, signature, execution }
            if definition == source.definition && signature == source.signature
                && execution == expected.input.signature.filter(|&ty| ty != source.signature))
        || input.key != expected.input.key
        || input.source != expected.input.source
        || input.signature != expected.input.signature
        || input.universals != expected.input.universals
        || !input.parameters.is_empty()
        || !input.assumptions.is_empty()
        || !input.type_assumptions.is_empty()
        || !input.obligations.is_empty()
        || !input.proofs.is_empty()
        || input.builtins.is_some()
        || input.output.is_some()
        || input.require_result_formation
    {
        return Err("async wrapper differs from its actual independent method contract");
    }
    validate_graph(facts, body, &expected, source.kind)?;
    Ok(Permit {
        instance: selected.instance(),
    })
}

fn validate_graph(
    facts: &Declarations,
    body: &Body,
    expected: &Interface,
    kind: CallTrait,
) -> Result<(), &'static str> {
    let Some(Kind::Tuple(parameters)) = facts.types.kind(expected.parameters[1]) else {
        return Err("async wrapper lost its checked tuple");
    };
    let fields = facts
        .types
        .list(parameters)
        .ok_or("invalid async wrapper field list")?;
    let count = fields.len();
    let extra = usize::from(expected.invocation.constructor.is_some());
    let prefix = usize::from(expected.shared_reborrow.is_some());
    if body.locals.len() != 2
        || body.projections.len() != count + prefix
        || body.values.len() != count + 2 + extra
        || body.arguments.len() != count + 1
        || body.statements.len() != 2 * count + 5 + extra + prefix
        || body.blocks.len() != 1
        || !body.scalars.is_empty()
        || !body.temporaries.is_empty()
        || !body.guards.is_empty()
        || !body.guard_places.is_empty()
        || body.assembly.is_some()
        || body.static_types.is_some()
        || body.static_permissions.is_some()
        || body.const_context
        || body.owned.is_some()
        || body.promotions.is_some()
        || body.resolved_callables.is_some()
        || body.closure_calls.is_some()
    {
        return Err("async wrapper changed its exact tuple invocation graph");
    }
    validate_parameters(body, expected)?;
    validate_fields(body, fields, prefix)?;
    validate_result(body, expected, kind, count)?;
    if body
        .statements
        .iter()
        .any(|statement| statement.source != body.root_site())
    {
        return Err("async wrapper changed its actual operation source");
    }
    validate_storage(body, 4 + 2 * count + extra + prefix)
}

fn validate_parameters(body: &Body, expected: &Interface) -> Result<(), &'static str> {
    for (index, local) in body.locals.iter().enumerate() {
        let ordinal = u32::try_from(index).map_err(|_| "async local ordinal overflow")?;
        if local.ty != expected.parameters[index]
            || local.kind != LocalKind::Parameter(ordinal)
            || local.scope != super::scopes::Id(0)
            || local.storage_parent != ordinal.checked_sub(1).map(LocalId)
            || local.definition.is_some()
            || local.mutable
            || local.source != body.root_site()
        {
            return Err("async wrapper changed its parameter storage");
        }
    }
    let (read, at) = if let Some(reborrow) = expected.shared_reborrow {
        let projection = body.projections[0];
        let required = reborrow.projection();
        (
            projection.base == required.base
                && projection.ty == required.ty
                && matches!(projection.kind, ProjectionKind::Dereference { region, mutable: true } if region == reborrow.region)
                && body.statements[2].action == Action::Project(ProjectionId(0))
                && matches!(body.values[0], Value {ty, kind: Rvalue::Borrow {place: Place::Projection(ProjectionId(0)), kind: BorrowKind::Immediate}} if ty == reborrow.reference),
            3,
        )
    } else {
        (
            matches!(body.values[0], Value { ty, kind: Rvalue::Read(Place::Local(LocalId(0))) } if ty == expected.parameters[0]),
            2,
        )
    };
    if !read
        || !matches!(body.statements[0].action, Action::StorageLive(LocalId(0)))
        || !matches!(body.statements[1].action, Action::StorageLive(LocalId(1)))
        || body.statements[at].action != Action::Evaluate(ValueId(0))
    {
        return Err("async wrapper must evaluate its real receiver exactly once");
    }
    Ok(())
}

fn validate_fields(body: &Body, fields: &[TypeId], prefix: usize) -> Result<(), &'static str> {
    for (index, &ty) in fields.iter().enumerate() {
        let ordinal = u32::try_from(index).map_err(|_| "async field ordinal overflow")?;
        let slot = index + prefix;
        let path = ProjectionId(u32::try_from(slot).map_err(|_| "async field ordinal overflow")?);
        let projection = body.projections[slot];
        if projection.base != Place::Local(LocalId(1))
            || projection.ty != ty
            || !matches!(projection.kind, ProjectionKind::Field(Selection::Tuple(field)) if field == ordinal)
            || !matches!(body.values[index + 1], Value { ty: actual, kind: Rvalue::Read(Place::Projection(field)) } if actual == ty && field == path)
            || !matches!(body.statements[3 + 2 * index + prefix].action, Action::Project(field) if field == path)
            || !matches!(body.statements[4 + 2 * index + prefix].action, Action::Evaluate(value) if value == ValueId(ordinal + 1))
        {
            return Err("async wrapper changed a projected argument or its evaluation order");
        }
    }
    for (index, &value) in body.arguments.iter().enumerate() {
        if usize::try_from(value.0).map_err(|_| "async argument ordinal overflow")? != index {
            return Err("async wrapper changed its invocation arguments");
        }
    }
    Ok(())
}

fn validate_result(
    body: &Body,
    expected: &Interface,
    kind: CallTrait,
    count: usize,
) -> Result<(), &'static str> {
    let extra = usize::from(expected.invocation.constructor.is_some());
    let result = u32::try_from(count + 1 + extra).map_err(|_| "async result ordinal overflow")?;
    let after = 3 + 2 * count + extra + usize::from(expected.shared_reborrow.is_some());
    if !selected_result(body, expected, kind, result, after)?
        || !matches!(body.statements[after].action, Action::Evaluate(value) if value == ValueId(result))
        || !matches!(
            body.statements[after + 1].action,
            Action::StorageEnd {
                first: LocalId(0),
                last: LocalId(1)
            }
        )
        || body.blocks[0].start != 0
        || usize::try_from(body.blocks[0].end).ok() != Some(body.statements.len())
        || body.blocks[0].source != body.root_site()
        || !matches!(body.blocks[0].terminator, Terminator::Return(value) if value == ValueId(result))
    {
        return Err("async wrapper must return its real invocation result");
    }
    Ok(())
}

fn selected_result(
    body: &Body,
    expected: &Interface,
    kind: CallTrait,
    result: u32,
    after: usize,
) -> Result<bool, &'static str> {
    let Value {
        ty,
        kind: operation,
    } = body.values[result as usize];
    if ty != expected.result {
        return Ok(false);
    }
    let last = u32::try_from(body.arguments.len()).map_err(|_| "async argument index overflow")?;
    let signature = expected.invocation.signature;
    let correct = |arguments: ValueList| arguments.start == 0 && arguments.end == last;
    if let Some((definition, item)) = expected.invocation.constructor {
        let callee = ValueId(result - 1);
        return Ok(
            matches!(operation, Rvalue::Call {signature: actual, callee: value, arguments}
                if actual == signature && value == callee && correct(arguments))
                && matches!(body.values[callee.0 as usize], Value { ty, kind: Rvalue::Function(actual) }
                if ty == item && actual == definition)
                && body.statements[after - 1].action == Action::Evaluate(callee),
        );
    }
    Ok(
        matches!(operation, Rvalue::Invoke {kind: actual, signature: called, arguments}
        if actual == kind && called == signature && correct(arguments)),
    )
}

fn validate_storage(body: &Body, before: usize) -> Result<(), &'static str> {
    let storage = body
        .storage
        .as_ref()
        .ok_or("async wrapper lost its parameter storage")?;
    let [scope] = storage.scopes.as_slice() else {
        return Err("async wrapper changed its storage scopes");
    };
    let [exit] = storage.exits.as_slice() else {
        return Err("async wrapper changed its storage exits");
    };
    let before = u32::try_from(before).map_err(|_| "async storage location overflow")?;
    if scope.parent.is_some()
        || scope.source != body.root_site()
        || scope.kind != super::scopes::Kind::Body
        || storage.scope_work != 1
        || !matches!(exit.location, super::storage::Location::At { block: super::ir::BlockId(0), before: actual } if actual == before)
        || exit.end
            != super::storage::End::Scopes(super::storage::Range {
                inner: super::scopes::Id(0),
                outer: None,
            })
    {
        return Err("async wrapper must end exactly its actual parameter scope");
    }
    Ok(())
}
