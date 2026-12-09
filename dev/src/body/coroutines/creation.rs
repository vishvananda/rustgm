//! Construction initializes owned input storage; authored statements stay deferred.
use super::Permit;
use crate::{
    body::{
        ir::{
            Action, BlockId, Body, BodyOrigin, Local, LocalId, LocalKind, Owner, Place, Rvalue,
            ScalarId, Statement, Terminator, Value, ValueId, ValueList,
        },
        regions::Contract,
        scopes::{Id, Lifetime},
        storage::{End, Location, Range},
    },
    resolve::model::DefId,
    sema::model::{Declarations, Scalar},
    types::{Kind, TypeId, instance::Instance},
};

pub(crate) struct Constructed {
    pub body: Body,
    pub contract: Contract,
    pub permit: Permit,
}

pub(crate) fn constructor(
    facts: &mut Declarations,
    instance: Instance,
    future: TypeId,
) -> Result<Constructed, &'static str> {
    let (definition, public, source) = inputs(facts, instance, future)?;
    let (physical, universals) = super::framing::open_execution_frame(facts, future, 0)?;
    let parameters = super::framing::capture_list(&facts.types, physical)?;
    let captures = capture_arity(
        facts
            .types
            .list(parameters)
            .ok_or("future lost its checked inputs")?
            .len(),
    )?;
    let execution = execution_signature(facts, public, physical, parameters, universals)?;
    facts.charge_caller_inputs(
        8 + 6 * captures as usize,
        size_of::<Constructed>()
            + size_of::<crate::body::storage::Facts>()
            + size_of::<crate::body::storage::Scope>()
            + size_of::<crate::body::storage::Exit>()
            + 4 * (size_of::<Value>()
                + size_of::<Statement>()
                + size_of::<Scalar>()
                + size_of::<ValueId>()
                + size_of::<crate::body::ir::Block>())
            + 2 * captures as usize
                * (size_of::<Local>()
                    + size_of::<Value>()
                    + 2 * size_of::<Statement>()
                    + size_of::<ValueId>()),
    )?;
    let mut body = Body::original(
        Owner::Function {
            definition,
            signature: public,
            execution: Some(execution),
        },
        source,
        physical,
    );
    body.instance = Some(instance);
    let contract = super::entry_contract(&body, execution, universals);
    body.storage = Some(crate::body::storage::Facts::entry(body.root_site()));
    body.scalars.push(Scalar::Integer(0));
    body.values.push(Value {
        ty: facts.types.future_state_type(physical)?,
        kind: Rvalue::Scalar(ScalarId(0)),
    });
    body.arguments.push(ValueId(0));
    statement(&mut body, Action::Evaluate(ValueId(0)));
    for (index, &ty) in super::framing::capture_types(&facts.types, physical)?
        .iter()
        .enumerate()
    {
        let index = u32::try_from(index).map_err(|_| "too many captured inputs")?;
        capture(&mut body, index, ty);
    }
    let result = ValueId(captures + 1);
    body.values.push(Value {
        ty: physical,
        kind: Rvalue::Aggregate {
            variant: None,
            fields: ValueList {
                start: 0,
                end: result.0,
            },
        },
    });
    statement(&mut body, Action::Evaluate(result));
    crate::body::build::finish_factory(&mut body, result)?;
    owned_return(facts, &mut body)?;
    let permit = Permit {
        identity: super::permit::Identity::Constructor {
            instance,
            frame: physical,
        },
        future,
        public,
        execution,
        source,
        arena: facts.types.future_proof_arena(future)?,
    };
    validate(facts, &permit, &body, &contract)?;
    Ok(Constructed {
        body,
        contract,
        permit,
    })
}

fn execution_signature(
    facts: &mut Declarations,
    public: TypeId,
    physical: TypeId,
    parameters: crate::types::ListId,
    universals: u32,
) -> Result<TypeId, &'static str> {
    let Some(Kind::Function {
        unsafe_,
        convention,
        ..
    }) = facts.types.kind(public)
    else {
        return Err("future construction lost its actual public signature");
    };
    let (types, payments) = facts.caller_input_store()?;
    types.intern_observed::<true>(
        Kind::Function {
            parameters,
            result: physical,
            unsafe_,
            convention,
            bound_regions: universals,
        },
        &|work, bytes| payments.charge(work, bytes),
    )
}

fn capture_arity(count: usize) -> Result<u32, &'static str> {
    u32::try_from(count)
        .ok()
        .filter(|&count| count <= (u32::MAX - 3) / 2)
        .ok_or("too many captured inputs")
}

fn capture(body: &mut Body, index: u32, ty: TypeId) {
    let local = LocalId(index);
    body.locals.push(Local {
        scope: Id(0),
        storage_parent: index.checked_sub(1).map(LocalId),
        ty,
        kind: LocalKind::Parameter(index),
        definition: None,
        mutable: false,
        source: body.root_site(),
    });
    statement(body, Action::StorageLive(local));
    let value = ValueId(index + 1);
    body.values.push(Value {
        ty,
        kind: Rvalue::Read(Place::Local(local)),
    });
    body.arguments.push(value);
    statement(body, Action::Evaluate(value));
}

fn statement(body: &mut Body, action: Action) {
    body.statements.push(Statement {
        source: body.root_site(),
        action,
    });
}

pub(super) fn require_body(
    types: &crate::types::Store,
    body: &Body,
    permit: &Permit,
) -> Result<(), &'static str> {
    let super::permit::Identity::Constructor { frame, .. } = permit.identity else {
        return Err("future construction lost its actual execution frame");
    };
    let captures = super::framing::capture_types(types, frame)?;
    let count = capture_arity(captures.len())?;
    let result = ValueId(count + 1);
    let before = count * 2 + 2;
    let end = before + u32::from(count != 0);
    let site = body.root_site();
    let location = Location::At {
        block: BlockId(0),
        before,
    };
    let storage = body
        .storage
        .as_ref()
        .ok_or("future construction lost its actual storage scope")?;
    let owned = body
        .owned
        .as_deref()
        .ok_or("future construction lost its actual owned return")?;
    if !matches!(types.kind(permit.execution), Some(Kind::Function { parameters, result, .. }) if result == frame && types.list(parameters) == Some(captures))
        || body.assembly.is_some()
        || body.locals.len() != captures.len()
        || !body.projections.is_empty()
        || !body.temporaries.is_empty()
        || !body.guards.is_empty()
        || !body.guard_places.is_empty()
        || body.scalars != [Scalar::Integer(0)]
        || body.values.len() != count as usize + 2
        || body.arguments.len() != result.0 as usize
        || !(0..result.0)
            .zip(&body.arguments)
            .all(|(expected, actual)| *actual == ValueId(expected))
        || body.statements.len() != end as usize
        || body
            .statements
            .iter()
            .any(|statement| statement.source != site)
        || !matches!(body.blocks.as_slice(), [block] if block.start == 0 && block.end == end
            && matches!(block.terminator, Terminator::Return(actual) if actual == result))
        || !matches!(storage.scopes.as_slice(), [scope] if scope.parent.is_none()
            && scope.kind == crate::body::scopes::Kind::Body && scope.source == site)
        || !matches!(storage.exits.as_slice(), [exit] if exit.location == location
            && exit.end == End::Scopes(Range { inner: Id(0), outer: None }))
        || !capture_births(&owned.created, result, before, site)
        || !matches!(owned.returned.as_slice(), [value] if value.value == result
            && value.location == location && value.exits_before == 0)
    {
        return Err(
            "future construction differs from its exact dormant storage and return contract",
        );
    }
    require_values(
        body,
        captures,
        result,
        before,
        types.future_state_type(frame)?,
    )
}

fn capture_births(
    births: &[crate::body::ir::Temporary],
    result: ValueId,
    before: u32,
    site: crate::body::ir::BodySite,
) -> bool {
    let Some((returned, captures)) = births.split_last() else {
        return false;
    };
    // The actual destruction classification checks which capture types
    // need a birth. This authenticates each recorded move and its position.
    let mut previous = 0;
    for birth in captures {
        let slot = birth.value.0;
        if slot <= previous || slot >= result.0 || birth.before != slot * 2 + 1 {
            return false;
        }
        previous = slot;
    }
    returned.value == result
        && returned.before == before
        && births.iter().all(|birth| {
            birth.lifetime == Lifetime::Scope(Id(0))
                && birth.block == BlockId(0)
                && birth.source == site
                && birth.exits_before == 0
        })
}

fn require_values(
    body: &Body,
    captures: &[TypeId],
    result: ValueId,
    before: u32,
    state: TypeId,
) -> Result<(), &'static str> {
    let initial = body.values[0];
    let aggregate = body.values[result.0 as usize];
    if initial.ty != state
        || !matches!(initial.kind, Rvalue::Scalar(ScalarId(0)))
        || aggregate.ty != body.result
        || !matches!(aggregate.kind, Rvalue::Aggregate { variant: None, fields } if fields.start == 0 && fields.end == result.0)
        || !matches!(body.statements[0].action, Action::Evaluate(ValueId(0)))
        || !matches!(body.statements[before as usize - 1].action, Action::Evaluate(id) if id == result)
    {
        return Err("future construction changed its actual state or aggregate");
    }
    for (index, (&ty, local)) in (0_u32..).zip(captures.iter().zip(&body.locals)) {
        let ordinal = LocalId(index);
        let value = ValueId(index + 1);
        let live = index as usize * 2 + 1;
        if local.kind != LocalKind::Parameter(index)
            || local.scope != Id(0)
            || local.storage_parent != index.checked_sub(1).map(LocalId)
            || local.ty != ty
            || local.definition.is_some()
            || local.mutable
            || local.source != body.root_site()
            || body.values[value.0 as usize].ty != ty
            || !matches!(body.values[value.0 as usize].kind, Rvalue::Read(Place::Local(actual)) if actual == ordinal)
            || !matches!(body.statements[live].action, Action::StorageLive(actual) if actual == ordinal)
            || !matches!(body.statements[live + 1].action, Action::Evaluate(actual) if actual == value)
        {
            return Err("future constructor changed its actual owned input transfer");
        }
    }
    let last = result.0 - 1;
    if let Some(statement) = body.statements.get(before as usize) {
        let valid = match statement.action {
            Action::StorageDead(LocalId(0)) => last == 1,
            Action::StorageEnd {
                first: LocalId(0),
                last: LocalId(end),
            } => last > 1 && end == last - 1,
            _ => false,
        };
        if !valid {
            return Err("future construction changed its actual input storage suffix");
        }
    }
    Ok(())
}

fn owned_return(facts: &Declarations, body: &mut Body) -> Result<(), &'static str> {
    let births = body.locals.len().saturating_add(1);
    facts.charge_caller_inputs(
        births.saturating_add(3),
        size_of::<crate::body::drops::values::Facts>()
            + births.saturating_mul(2 * size_of::<crate::body::ir::Temporary>())
            + 4 * size_of::<crate::body::drops::values::Release>()
            + crate::support::retained::new_map::<ValueId, usize>(births),
    )?;
    let mut needed = crate::types::destruction::NeedsDrop::new(
        facts.destructors.implementations().iter().map(|d| d.item),
    );
    crate::body::build::factory_owned_values(facts, body, &mut needed)?;
    Ok(())
}

fn inputs(
    facts: &Declarations,
    instance: Instance,
    future: TypeId,
) -> Result<(DefId, TypeId, BodyOrigin), &'static str> {
    let (definition, source) = facts.checked_future_origin(future)?;
    let Some(Kind::FunctionItem {
        item,
        signature,
        arguments,
    }) = facts.types.kind(instance.ty())
    else {
        return Err("future constructor requires its actual function item");
    };
    let Some(Kind::Future {
        identity,
        arguments: captures,
    }) = facts.types.kind(future)
    else {
        return Err("future constructor lost its actual application");
    };
    let Some((_, formal, _, _)) = facts.types.authored_future_template(identity)? else {
        return Err("future constructor lost its defining callable signature");
    };
    let Some(Kind::Function {
        parameters,
        result,
        unsafe_,
        convention,
        bound_regions,
    }) = facts.types.kind(signature)
    else {
        return Err("future constructor binder transport is not implemented");
    };
    if !matches!(facts.types.kind(formal), Some(Kind::Function { unsafe_: required, convention: declared, .. })
        if unsafe_ == required && convention == declared)
    {
        return Err("future constructor changed its defining safety or convention");
    }
    if item.0 != definition.0
        || (bound_regions == 0 && arguments != captures)
        || (bound_regions != 0
            && !crate::sema::coroutine_methods::constructor_signature(
                facts, instance, formal, signature,
            )?)
        || facts.types.contains_parameters(instance.ty()) != Some(false)
        || facts.types.contains_projections(instance.ty()) != Some(false)
        || facts.types.storage_head(result)? != future
        || facts.types.list(parameters)
            != Some(super::framing::capture_types(&facts.types, future)?)
    {
        return Err("future constructor differs from its actual full public item and captures");
    }
    Ok((definition, signature, source))
}

pub(super) fn validate(
    facts: &Declarations,
    permit: &Permit,
    body: &Body,
    contract: &Contract,
) -> Result<(), &'static str> {
    permit.require_current(&facts.types, body)?;
    let (_, public, source) = inputs(
        facts,
        permit
            .instance()
            .ok_or("future constructor lost its actual function item")?,
        permit.future,
    )?;
    if public != permit.public
        || source != permit.source
        || contract.key != body.key()
        || contract.source != body.source
        || contract.signature != Some(permit.execution)
        || !matches!(facts.types.kind(permit.execution), Some(Kind::Function { bound_regions, .. }) if bound_regions == contract.universals)
        || !contract.parameters.is_empty()
    {
        return Err("future constructor differs from its actual dormant construction contract");
    }
    Ok(())
}
