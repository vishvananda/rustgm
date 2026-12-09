//! Invalid future states select the installed source panic for that cause.
use crate::{
    body::ir::{
        Action, BinaryOperands, Block, BlockId, Body, CallerSite, LocalId, Rvalue, Statement,
        Terminator, Value, ValueId, ValueList, VariantId,
    },
    lex::token::Punctuation,
    resolve::model::DefId,
    sema::{
        compiler_items::{FutureGuard, FutureGuards},
        model::Declarations,
    },
    support::retained::Growth,
    types::{Kind, Primitive, Store, TypeId, instance::Instance},
};

pub(super) fn append(
    facts: &Declarations,
    body: &mut Body,
    state: ValueId,
    returned: ValueId,
    guards: FutureGuards,
) -> Result<(), &'static str> {
    append_with_ready(facts, body, state, returned, guards, None)
}

pub(super) fn append_with_ready(
    facts: &Declarations,
    body: &mut Body,
    state: ValueId,
    returned: ValueId,
    guards: FutureGuards,
    ready: Option<VariantId>,
) -> Result<(), &'static str> {
    let start = index(body.statements.len())?;
    if !guards.installed() && ready.is_none() {
        block(body, start, Terminator::Unreachable)?;
        return Ok(());
    }
    let values = guards.added_values() + 3 * usize::from(ready.is_some());
    let mut growth = Growth::vector::<Value>(body.values.len(), body.values.capacity(), values);
    growth.include(Growth::vector::<Statement>(
        body.statements.len(),
        body.statements.capacity(),
        values + usize::from(ready.is_some()),
    ));
    growth.include(Growth::vector::<Block>(
        body.blocks.len(),
        body.blocks.capacity(),
        3,
    ));
    facts.charge_caller_inputs(growth.work.saturating_add(32), growth.bytes)?;
    let invalid = index(body.blocks.len())?;
    let condition = evaluate(
        body,
        TypeId::primitive(Primitive::Bool),
        comparison(state, returned),
    )?;
    block(
        body,
        start,
        Terminator::Branch {
            condition,
            yes: BlockId(invalid + 1),
            no: BlockId(invalid + 2),
        },
    )?;
    if let Some(ready) = ready {
        append_ready(facts, body, ready)?;
    } else {
        trap(facts, body, guards.completed)?;
    }
    trap(facts, body, guards.poisoned)
}

fn append_ready(
    facts: &Declarations,
    body: &mut Body,
    ready: VariantId,
) -> Result<(), &'static str> {
    let start = index(body.statements.len())?;
    let arguments = index(body.arguments.len())?;
    let mut growth = Growth::vector::<ValueId>(body.arguments.len(), body.arguments.capacity(), 1);
    let exits = &body
        .storage
        .as_ref()
        .ok_or("compiler cleanup poll lost storage")?
        .exits;
    growth.include(Growth::vector::<crate::body::storage::Exit>(
        exits.len(),
        exits.capacity(),
        1,
    ));
    facts.charge_caller_inputs(growth.work, growth.bytes)?;
    let unit = evaluate(body, TypeId::UNIT, Rvalue::Unit)?;
    body.arguments.push(unit);
    let ready = evaluate(
        body,
        body.result,
        Rvalue::Aggregate {
            variant: Some(ready),
            fields: ValueList {
                start: arguments,
                end: arguments + 1,
            },
        },
    )?;
    crate::body::build::finish_factory_through(body, start, ready, Some(LocalId(1)))
}

pub(in crate::body) fn trap(
    facts: &Declarations,
    body: &mut Body,
    hook: Option<FutureGuard>,
) -> Result<(), &'static str> {
    let start = index(body.statements.len())?;
    if let Some(hook) = hook {
        let (definition, signature) = callable(&facts.types, hook.instance)?;
        let callee = evaluate(body, hook.instance.ty(), Rvalue::Function(definition))?;
        let end = index(body.arguments.len())?;
        let value = evaluate(
            body,
            TypeId::NEVER,
            Rvalue::Call {
                signature,
                callee,
                arguments: ValueList { start: end, end },
            },
        )?;
        if let Some(location) = hook.caller {
            body.append_caller_site(
                CallerSite {
                    owner: body.source,
                    value,
                    callable: hook.instance.ty(),
                    location,
                },
                facts,
            )?;
        }
    }
    block(body, start, Terminator::Unreachable)
}

pub(super) fn validate(
    types: &Store,
    body: &Body,
    invalid: u32,
    state: ValueId,
    returned: ValueId,
    guards: FutureGuards,
) -> Result<(), &'static str> {
    validate_with_ready(types, body, invalid, state, returned, guards, None)
}

pub(super) fn validate_with_ready(
    types: &Store,
    body: &Body,
    invalid: u32,
    state: ValueId,
    returned: ValueId,
    guards: FutureGuards,
    ready: Option<VariantId>,
) -> Result<(), &'static str> {
    let blocks = body
        .blocks
        .get(invalid as usize..)
        .ok_or("future lost its invalid-state edge")?;
    let before = body
        .blocks
        .get(invalid.saturating_sub(1) as usize)
        .ok_or("future lost its poll entry")?
        .end;
    if blocks.first().is_none_or(|block| block.start != before)
        || blocks
            .last()
            .is_none_or(|block| block.end as usize != body.statements.len())
        || blocks.windows(2).any(|pair| pair[0].end != pair[1].start)
        || blocks.iter().any(|block| {
            block.start > block.end
                || block.end as usize > body.statements.len()
                || block.source != body.root_site()
        })
    {
        return Err("future changed its invalid-state block ranges");
    }
    if !guards.installed() && ready.is_none() {
        return match blocks {
            [fallback]
                if matches!(fallback.terminator, Terminator::Unreachable)
                    && fallback.start == fallback.end =>
            {
                Ok(())
            }
            _ => Err("future changed its default invalid-state edge"),
        };
    }
    let [dispatch, completed, poisoned] = blocks else {
        return Err("future lost its two installed invalid-state edges");
    };
    let Terminator::Branch { condition, yes, no } = dispatch.terminator else {
        return Err("future lost its invalid-state test");
    };
    let checked = body.values.get(condition.0 as usize).is_some_and(|value| {
        value.ty == TypeId::primitive(Primitive::Bool)
            && matches!(value.kind, Rvalue::Binary {
                operands: BinaryOperands::Neither, operator: Punctuation::EqualEqual,
                left, right
            } if left == state && right == returned)
    });
    if yes != BlockId(invalid + 1)
        || no != BlockId(invalid + 2)
        || !checked
        || !matches!(body.statements(dispatch), [stmt] if stmt.action == Action::Evaluate(condition))
    {
        return Err("future changed its completed or poisoned dispatch");
    }
    if let Some(ready) = ready {
        validate_ready(body, completed, ready)?;
    } else {
        validate_call(types, body, completed, guards.completed)?;
    }
    validate_call(types, body, poisoned, guards.poisoned)
}

fn validate_ready(body: &Body, completed: &Block, ready: VariantId) -> Result<(), &'static str> {
    let ([active, result, storage], Terminator::Return(output)) =
        (body.statements(completed), completed.terminator)
    else {
        return Err("completed compiler cleanup did not return Ready");
    };
    let Action::Evaluate(unit) = active.action else {
        return Err("completed compiler cleanup lost its unit payload");
    };
    if !matches!(
        body.values.get(unit.0 as usize),
        Some(Value {
            ty: TypeId::UNIT,
            kind: Rvalue::Unit
        })
    ) || result.action != Action::Evaluate(output)
        || storage.action != Action::end_storage(LocalId(0), LocalId(1))
        || !matches!(body.values.get(output.0 as usize), Some(Value {
            ty, kind: Rvalue::Aggregate { variant: Some(actual), fields },
        }) if *ty == body.result && *actual == ready &&
            body.arguments.get(fields.start as usize..fields.end as usize) == Some(&[unit]))
    {
        return Err("completed compiler cleanup changed its exact Ready(()) path");
    }
    Ok(())
}

fn validate_call(
    types: &Store,
    body: &Body,
    block: &Block,
    hook: Option<FutureGuard>,
) -> Result<(), &'static str> {
    if !matches!(block.terminator, Terminator::Unreachable) {
        return Err("future panic hook changed its diverging edge");
    }
    let statements = body.statements(block);
    let Some(hook) = hook else {
        return if statements.is_empty() {
            Ok(())
        } else {
            Err("future installed a different panic hook")
        };
    };
    let (definition, signature) = callable(types, hook.instance)?;
    let [callee, call] = statements else {
        return Err("future invalid state lost its installed panic call");
    };
    let (Action::Evaluate(callee), Action::Evaluate(call)) = (callee.action, call.action) else {
        return Err("future invalid state changed its installed panic call");
    };
    if !matches!(body.values.get(callee.0 as usize), Some(Value { ty, kind: Rvalue::Function(actual) })
        if *ty == hook.instance.ty() && *actual == definition)
        || !matches!(body.values.get(call.0 as usize), Some(Value { ty: TypeId::NEVER, kind: Rvalue::Call {
            signature: actual, callee: operand, arguments
        }}) if *actual == signature && *operand == callee && arguments.start == arguments.end
            && arguments.end as usize <= body.arguments.len())
        || body.caller_site(call)?
            != hook.caller.map(|location| CallerSite {
                owner: body.source,
                value: call,
                callable: hook.instance.ty(),
                location,
            })
    {
        return Err("future selected the wrong installed panic hook or its caller");
    }
    Ok(())
}

fn callable(types: &Store, hook: Instance) -> Result<(DefId, TypeId), &'static str> {
    let Some(Kind::FunctionItem {
        item, signature, ..
    }) = types.kind(hook.ty())
    else {
        return Err("future panic hook lost its actual function item");
    };
    Ok((DefId(item.0), signature))
}

fn comparison(state: ValueId, returned: ValueId) -> Rvalue {
    Rvalue::Binary {
        operands: BinaryOperands::Neither,
        operator: Punctuation::EqualEqual,
        left: state,
        right: returned,
    }
}

fn evaluate(body: &mut Body, ty: TypeId, kind: Rvalue) -> Result<ValueId, &'static str> {
    let value = ValueId(index(body.values.len())?);
    body.values.push(Value { ty, kind });
    body.statements.push(Statement {
        action: Action::Evaluate(value),
        source: body.root_site(),
    });
    Ok(value)
}

fn block(body: &mut Body, start: u32, terminator: Terminator) -> Result<(), &'static str> {
    let end = index(body.statements.len())?;
    body.blocks.push(Block {
        start,
        end,
        source: body.root_site(),
        terminator,
    });
    Ok(())
}

fn index(count: usize) -> Result<u32, &'static str> {
    u32::try_from(count).map_err(|_| "future panic dispatch exceeds body index limits")
}
