//! Compiler async cleanup uses the actual native fallback, never its written CFG.
use crate::{
    body::{
        ir::{
            Action, Body, Local, LocalId, LocalKind, Owner, Rvalue, Statement, Terminator, Value,
            ValueId, ValueList,
        },
        scopes, storage,
        templates::Template,
    },
    sema::{
        compiler_items::{AsyncDropRecipe, AsyncDropSyncFallback},
        model::Declarations,
        opaque::AuthoredBody,
    },
    types::{Kind, TypeId, destruction::NeedsDrop, parameters::environment::Environment},
};
use std::sync::Arc;

pub(crate) fn template(
    facts: &Declarations,
    recipe: &AsyncDropRecipe<'_>,
    environment: Arc<Environment>,
) -> Result<Template, &'static str> {
    let family = facts
        .authored_async_family(recipe.function.definition)?
        .ok_or("compiler async drop lost its generated future shape")?;
    if family.identity != recipe.opaque || family.origin.source() != Some(recipe.body) {
        return Err("compiler async drop changed its actual operation owner");
    }
    let [parameter] = recipe.parameters else {
        return Err("compiler async drop requires its one exclusive capture");
    };
    let mut body = Body::original(
        Owner::AsyncBody {
            identity: family.identity,
            future: family.future,
            signature: family.signature,
        },
        family.origin,
        TypeId::UNIT,
    );
    let source = body.root_site();
    facts.charge_caller_inputs(
        8,
        size_of::<Body>()
            + size_of::<Local>()
            + 3 * size_of::<Value>()
            + 5 * size_of::<Statement>()
            + size_of::<ValueId>()
            + size_of::<storage::Exit>()
            + size_of::<storage::Scope>(),
    )?;
    body.locals.push(Local {
        scope: scopes::Id(0),
        storage_parent: None,
        ty: *parameter,
        kind: LocalKind::Parameter(0),
        definition: None,
        mutable: false,
        source,
    });
    body.storage = Some(storage::Facts::entry(source));
    let sync = synchronous(facts);
    let result = if let Some(selected) = sync {
        body.values.extend(sync_values(selected, *parameter));
        body.arguments.push(ValueId(0));
        ValueId(2)
    } else {
        body.values.push(Value {
            ty: TypeId::UNIT,
            kind: Rvalue::Unit,
        });
        ValueId(0)
    };
    body.statements
        .extend(initial(result).map(|action| Statement { source, action }));
    crate::body::build::finish_factory(&mut body, result)?;
    validate(facts, &body, &family)?;

    let mut needs = NeedsDrop::in_environment(
        facts
            .destructors
            .implementations()
            .iter()
            .map(|method| method.item),
        Arc::clone(&environment),
    );
    let destruction = crate::body::drops::requirements(facts, &body, &mut needs)?;
    Ok(Template {
        body,
        destruction,
        environment,
    })
}

fn synchronous(facts: &Declarations) -> Option<AsyncDropSyncFallback> {
    facts.source_bindings.as_deref()?.async_drop_sync()
}

fn initial(result: ValueId) -> impl Iterator<Item = Action> {
    std::iter::once(Action::StorageLive(LocalId(0)))
        .chain((0..=result.0).map(|index| Action::Evaluate(ValueId(index))))
}

fn sync_values(selected: AsyncDropSyncFallback, parameter: TypeId) -> [Value; 3] {
    [
        Value {
            ty: parameter,
            kind: Rvalue::Read(crate::body::ir::Place::Local(LocalId(0))),
        },
        Value {
            ty: selected.callable,
            kind: Rvalue::Function(selected.member),
        },
        Value {
            ty: TypeId::UNIT,
            kind: Rvalue::Call {
                signature: selected.signature,
                callee: ValueId(1),
                arguments: ValueList { start: 0, end: 1 },
            },
        },
    ]
}

fn checked_operation(
    sync: Option<AsyncDropSyncFallback>,
    body: &Body,
    parameter: TypeId,
) -> Result<ValueId, &'static str> {
    match (sync, body.values.as_slice(), body.arguments.as_slice()) {
        (
            None,
            [
                Value {
                    ty: TypeId::UNIT,
                    kind: Rvalue::Unit,
                },
            ],
            [],
        ) => Ok(ValueId(0)),
        (
            Some(selected),
            [
                Value {
                    ty: input,
                    kind: Rvalue::Read(crate::body::ir::Place::Local(LocalId(0))),
                },
                Value {
                    ty: callable,
                    kind: Rvalue::Function(definition),
                },
                Value {
                    ty: TypeId::UNIT,
                    kind:
                        Rvalue::Call {
                            signature,
                            callee: ValueId(1),
                            arguments: ValueList { start: 0, end: 1 },
                        },
                },
            ],
            [ValueId(0)],
        ) if *input == parameter
            && *callable == selected.callable
            && *definition == selected.member
            && *signature == selected.signature =>
        {
            Ok(ValueId(2))
        }
        _ => Err("compiler async drop changed its selected cleanup operation or actual operand"),
    }
}

pub(super) fn validate(
    facts: &Declarations,
    body: &Body,
    family: &AuthoredBody,
) -> Result<(), &'static str> {
    let Some(Kind::Function { parameters, .. }) = facts.types.kind(family.signature) else {
        return Err("compiler async drop lost its actual deferred signature");
    };
    let [parameter] = facts
        .types
        .list(parameters)
        .ok_or("missing compiler async drop input types")?
    else {
        return Err("compiler async drop changed its capture arity");
    };
    let result = checked_operation(synchronous(facts), body, *parameter)?;
    let expected = initial(result).chain([Action::StorageDead(LocalId(0))]);
    if !matches!(body.locals.as_slice(), [local] if local.ty == *parameter && local.kind == LocalKind::Parameter(0))
        || !body.projections.is_empty()
        || !matches!(body.blocks.as_slice(), [block] if block.start == 0 && block.end == result.0 + 3 && block.terminator == Terminator::Return(result))
        || !body
            .statements
            .iter()
            .map(|statement| statement.action)
            .eq(expected)
    {
        return Err("compiler async drop changed its exact generated frame operations");
    }
    Ok(())
}
