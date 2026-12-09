//! The compiler helper's initial no-destruction recipe never uses its written CFG.
use crate::{
    body::{
        ir::{
            Action, Body, Local, LocalId, LocalKind, Owner, Rvalue, Statement, Terminator, Value,
            ValueId,
        },
        scopes, storage,
        templates::Template,
    },
    sema::{compiler_items::AsyncDropRecipe, model::Declarations, opaque::AuthoredBody},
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
            + size_of::<Value>()
            + 3 * size_of::<Statement>()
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
    body.values.push(Value {
        ty: TypeId::UNIT,
        kind: Rvalue::Unit,
    });
    body.statements
        .extend(initial().map(|action| Statement { source, action }));
    crate::body::build::finish_factory(&mut body, ValueId(0))?;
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

const fn initial() -> [Action; 2] {
    [
        Action::StorageLive(LocalId(0)),
        Action::Evaluate(ValueId(0)),
    ]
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
    let expected = initial()
        .into_iter()
        .chain([Action::StorageDead(LocalId(0))]);
    if !matches!(body.locals.as_slice(), [local] if local.ty == *parameter && local.kind == LocalKind::Parameter(0))
        || !matches!(
            body.values.as_slice(),
            [Value {
                ty: TypeId::UNIT,
                kind: Rvalue::Unit
            }]
        )
        || !body.arguments.is_empty()
        || !body.projections.is_empty()
        || !matches!(body.blocks.as_slice(), [block] if block.start == 0 && block.end == 3 && block.terminator == Terminator::Return(ValueId(0)))
        || !body
            .statements
            .iter()
            .map(|statement| statement.action)
            .eq(expected)
    {
        return Err("compiler async drop changed its generated no-destruction body");
    }
    Ok(())
}
