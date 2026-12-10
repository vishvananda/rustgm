//! Calls keep their own actual signature; source context is checked separately.
use super::{
    Body, Context, Declarations, Stage, g, instruction_rows::value as assembly, ir, place, s,
};
/// Every value form without a row under the stage's profile.
const WIDER: &str = "source rvalue requires a complete wider transport row";
pub(super) fn emit(
    stage: &mut Stage,
    facts: &mut Declarations,
    body: &Body,
    context: Context,
    raw: &mut s::Original,
    sites: &mut super::super::locations::Sites,
) -> Result<(), &'static str> {
    stage.reserve_vec_exact(&mut raw.arguments, body.arguments.len())?;
    for argument in &body.arguments {
        stage.charge(1)?;
        raw.arguments.push(argument.0);
    }
    stage.reserve_vec_exact(&mut raw.values, body.values.len())?;
    for (index, &value) in body.values.iter().enumerate() {
        stage.charge(1)?;
        stage.prepare_type_arena(facts, value.ty)?;
        let kind = match value.kind {
            ir::Rvalue::Await {
                future,
                poll,
                signature,
                ..
            } => {
                if !stage.generated_bodies() || !matches!(body.owner, ir::Owner::AsyncBody { .. }) {
                    return Err("await requires generated future body transport");
                }
                stage.prepare_type_arena(facts, signature)?;
                s::ValueKind::Await {
                    future: future.0,
                    poll: poll.0,
                    signature: stage.ty(facts, signature, context)?,
                }
            }
            ir::Rvalue::Yield { value } if stage.generated_bodies() => {
                s::ValueKind::Yield { item: value.0 }
            }
            ir::Rvalue::Generator { owner, inputs } if stage.generated_bodies() => {
                let body = facts
                    .generated_resumable(value.ty)
                    .filter(|body| body.owner == owner)
                    .ok_or("source generator construction lost its actual authored constructor")?;
                s::ValueKind::Resumable {
                    declaration: stage.declaration(body.owner)?,
                    captures: g::Range {
                        start: inputs.start,
                        end: inputs.end,
                    },
                }
            }
            ir::Rvalue::Yield { .. } | ir::Rvalue::Generator { .. } => {
                return Err("generator operations require generated body transport");
            }
            ir::Rvalue::Read(_)
            | ir::Rvalue::Borrow { .. }
            | ir::Rvalue::Address(_)
            | ir::Rvalue::Length(_)
            | ir::Rvalue::Validate(_)
            | ir::Rvalue::Constrain(_) => place_value(stage, value.kind)?,
            ir::Rvalue::IsVariant { .. }
            | ir::Rvalue::Unary { .. }
            | ir::Rvalue::Binary { .. }
            | ir::Rvalue::Cast { .. } => operator(stage, facts, body, index, value)?,
            ir::Rvalue::Function(_)
            | ir::Rvalue::Invoke { .. }
            | ir::Rvalue::Call { .. }
            | ir::Rvalue::Reify(_) => callable(stage, facts, (body, index, context), value)?,
            ir::Rvalue::Unsize {
                value: operand,
                conversion,
            } if stage.declaration_policies() => {
                unsize(stage, facts, context, index, operand, conversion)?
            }
            _ => item(stage, facts, body, context, raw, value)?,
        };
        let ty = if let ir::Rvalue::Constant(definition) = value.kind {
            stage.constant_value_type(facts, definition, value.ty, context)?
        } else {
            stage.ty(facts, value.ty, context)?
        };
        if requests_formation(stage, facts, value.ty, kind) {
            sites.function_formation(stage, body.source.root_body_site(), value.ty, ty)?;
        }
        raw.values.push(s::Value { ty, kind });
    }
    Ok(())
}
/// Reads, borrows and constraints of a place or an earlier value.
fn place_value(stage: &mut Stage, kind: ir::Rvalue) -> Result<s::ValueKind, &'static str> {
    let place_or_temp = |stage: &mut Stage, target: ir::Place| match target {
        ir::Place::Temporary(value) if stage.declaration_policies() => {
            Ok(s::Place::Temporary(value.0))
        }
        other => place(stage, other),
    };
    Ok(match kind {
        ir::Rvalue::Read(ir::Place::Temporary(value)) if stage.conversion_roles() => {
            s::ValueKind::Read(s::Place::Temporary(value.0))
        }
        ir::Rvalue::Read(target) => s::ValueKind::Read(place(stage, target)?),
        ir::Rvalue::Borrow {
            place: ir::Place::Temporary(value),
            kind: ir::BorrowKind::Immediate,
        } if stage.declaration_policies() => s::ValueKind::Borrow(s::Place::Temporary(value.0)),
        ir::Rvalue::Borrow {
            place: target,
            kind: ir::BorrowKind::Immediate,
        } => s::ValueKind::Borrow(place(stage, target)?),
        ir::Rvalue::Borrow {
            place: ir::Place::Temporary(value),
            kind: ir::BorrowKind::TwoPhase,
        } if stage.declaration_policies() => {
            s::ValueKind::TwoPhaseBorrow(s::Place::Temporary(value.0))
        }
        ir::Rvalue::Borrow {
            place: target,
            kind: ir::BorrowKind::TwoPhase,
        } if stage.body_nodes() => s::ValueKind::TwoPhaseBorrow(place(stage, target)?),
        ir::Rvalue::Borrow {
            place: target,
            kind: ir::BorrowKind::UniqueImmutable,
        } if stage.declaration_policies() => {
            s::ValueKind::UniqueBorrow(place_or_temp(stage, target)?)
        }
        ir::Rvalue::Address(target) if stage.declaration_policies() => {
            s::ValueKind::Address(place_or_temp(stage, target)?)
        }
        ir::Rvalue::Length(target) if stage.declaration_policies() => {
            s::ValueKind::Length(place_or_temp(stage, target)?)
        }
        ir::Rvalue::Validate(target) if stage.declaration_policies() => {
            s::ValueKind::Validate(place_or_temp(stage, target)?)
        }
        ir::Rvalue::Constrain(value) => s::ValueKind::Constrain(value.0),
        _ => return Err(WIDER),
    })
}
/// Primitive operators, primitive casts and enum variant operations. The
/// variant arm comes first: a fieldless enum's integer cast is a variant
/// operation under the body-node profile and a scalar cast otherwise.
fn operator(
    stage: &mut Stage,
    facts: &Declarations,
    body: &Body,
    index: usize,
    value: ir::Value,
) -> Result<s::ValueKind, &'static str> {
    match value.kind {
        ir::Rvalue::IsVariant { .. }
        | ir::Rvalue::Cast {
            kind: crate::sema::model::Cast::EnumToInteger,
            direct_variant: false,
            ..
        } if stage.body_nodes() => variant_operation(stage, value.kind),
        ir::Rvalue::Cast {
            kind: crate::sema::model::Cast::EnumToInteger,
            operand,
            direct_variant: true,
        } if stage.declaration_policies() => Ok(s::ValueKind::DirectEnumCast(operand.0)),
        ir::Rvalue::Unary { .. } if stage.declaration_policies() => {
            unary(facts, body, index, value)
        }
        ir::Rvalue::Binary { .. } if stage.body_nodes() => binary(stage, facts, body, index, value),
        ir::Rvalue::Binary { .. } => {
            Err("source Binary operations require the version-thirteen body IR profile")
        }
        ir::Rvalue::Cast {
            kind,
            operand,
            direct_variant: false,
        } if stage.conversion_roles() => cast(
            facts,
            body,
            index,
            value.ty,
            operand,
            kind,
            stage.declaration_policies(),
        ),
        _ => Err(WIDER),
    }
}
/// Function items, call operators, direct and pointer calls and reifications.
fn callable(
    stage: &mut Stage,
    facts: &mut Declarations,
    (body, index, context): (&Body, usize, Context),
    value: ir::Value,
) -> Result<s::ValueKind, &'static str> {
    match value.kind {
        ir::Rvalue::Function(definition) => function(stage, facts, value.ty, definition, context),
        ir::Rvalue::Invoke {
            kind,
            signature,
            arguments,
        } => invoke(
            stage,
            facts,
            (body, index, context),
            kind,
            signature,
            arguments,
        ),
        ir::Rvalue::Call { callee, .. } if stage.body_nodes() && pointer(facts, body, callee) => {
            pointer_call(stage, facts, context, index, value.kind)
        }
        ir::Rvalue::Call { .. } => call(stage, facts, context, index, value.kind),
        ir::Rvalue::Reify(operand) if stage.body_nodes() => reify(
            facts,
            body,
            index,
            value.ty,
            operand,
            stage.declaration_policies(),
        ),
        _ => Err(WIDER),
    }
}
/// Literals, constructors, constant reads and inline assembly.
fn item(
    stage: &mut Stage,
    facts: &Declarations,
    body: &Body,
    context: Context,
    raw: &mut s::Original,
    value: ir::Value,
) -> Result<s::ValueKind, &'static str> {
    match value.kind {
        ir::Rvalue::Unit => Ok(s::ValueKind::Unit),
        ir::Rvalue::Aggregate {
            variant: Some(variant),
            fields,
        } if stage.nominal_transport() => aggregate(stage, facts, value.ty, variant, fields),
        ir::Rvalue::Aggregate {
            variant: None,
            fields,
        } if stage.declaration_policies()
            && matches!(
                facts.types.kind(value.ty),
                Some(
                    crate::types::Kind::Tuple(_)
                        | crate::types::Kind::Array { .. }
                        | crate::types::Kind::ArrayTerm { .. }
                        | crate::types::Kind::Closure { .. }
                )
            ) =>
        {
            Ok(s::ValueKind::Aggregate {
                fields: g::Range {
                    start: fields.start,
                    end: fields.end,
                },
            })
        }
        ir::Rvalue::Scalar(id) if stage.feature_predicates() => {
            scalar(facts, body, value.ty, id, stage.declaration_policies())
        }
        ir::Rvalue::Text(text) if stage.body_nodes() => {
            text_literal(stage, facts, raw, value.ty, text)
        }
        ir::Rvalue::TextEquals {
            place: target,
            text,
        } if stage.declaration_policies() => {
            let require_utf8 = body.place_type(target)
                == Some(crate::types::TypeId::primitive(
                    crate::types::Primitive::Str,
                ));
            let ordinal = push_text(stage, facts, raw, text, require_utf8)?;
            let target = place(stage, target)?;
            Ok(s::ValueKind::TextEquals {
                place: target,
                text: ordinal,
            })
        }
        ir::Rvalue::Union {
            field: crate::sema::members::Selection::Nominal(field),
            value: operand,
        } if stage.declaration_policies() => {
            let identity = facts
                .members
                .identity(field)
                .ok_or("source union value lost its actual field identity")?;
            Ok(s::ValueKind::Union {
                owner: stage.declaration(identity.owner)?,
                ordinal: identity.field,
                value: operand.0,
            })
        }
        ir::Rvalue::Repeat {
            value: operand,
            mode,
        } if stage.declaration_policies() => Ok(s::ValueKind::Repeat {
            value: operand.0,
            constant: mode == ir::RepeatMode::Constant,
        }),
        ir::Rvalue::Assembly { .. } | ir::Rvalue::AssemblyOutput { .. } if stage.body_nodes() => {
            assembly(body, value)
        }
        ir::Rvalue::Constant(item) if stage.body_nodes() => stage.constant_read(item),
        ir::Rvalue::AssociatedConstant(instance) if stage.declaration_policies() => {
            associated_constant(stage, facts, instance, context)
        }
        ir::Rvalue::SourceAssociated(source) if stage.declaration_policies() => {
            associated_constant(stage, facts, source.input(facts)?, context)
        }
        ir::Rvalue::InlineConstant(origin) if stage.declaration_policies() => {
            let source = origin
                .source()
                .ok_or("source inline constant requires a local anonymous body")?;
            Ok(s::ValueKind::InlineConstant(stage.anonymous_body(source)?))
        }
        ir::Rvalue::InlineInstance(instance) if stage.declaration_policies() => {
            let source = instance
                .source_key()
                .ok_or("source inline instance requires a local anonymous body")?;
            Ok(s::ValueKind::InlineConstant(stage.anonymous_body(source)?))
        }
        ir::Rvalue::ConstArgument(term) if stage.declaration_policies() => {
            const_argument(stage, facts, term, context)
        }
        ir::Rvalue::InlineConstant(_) | ir::Rvalue::InlineInstance(_) => {
            Err("source anonymous body transport requires version fourteen")
        }
        _ => Err(WIDER),
    }
}
fn const_argument(
    stage: &mut Stage,
    facts: &Declarations,
    term: crate::types::arguments::ConstId,
    context: Context,
) -> Result<s::ValueKind, &'static str> {
    match stage.const_term(facts, term, context)? {
        s::ConstTerm::Parameter(slot) => Ok(s::ValueKind::ConstArgument(slot)),
        s::ConstTerm::Variant(value) => Ok(s::ValueKind::VariantAggregate {
            variant: value.declaration,
            fields: g::Range { start: 0, end: 0 },
        }),
        s::ConstTerm::Value(constant) => {
            if stage.rows.types.get(constant.ty.0 as usize)
                == Some(&s::Type::Scalar(crate::support::crates::Scalar::Unit))
            {
                Ok(s::ValueKind::Unit)
            } else {
                Ok(s::ValueKind::Scalar(constant.bits.to_le_bytes()))
            }
        }
    }
}
fn associated_constant(
    stage: &mut Stage,
    facts: &Declarations,
    instance: crate::sema::values::Instance,
    context: Context,
) -> Result<s::ValueKind, &'static str> {
    use crate::sema::associated::OwnerKind;
    let inherent = facts
        .associated
        .owner(instance.definition)
        .and_then(|owner| facts.associated.get(owner))
        .is_some_and(|owner| {
            matches!(
                owner.kind,
                OwnerKind::Impl {
                    trait_type: None,
                    ..
                }
            )
        });
    if instance.arguments == crate::types::GenericArgs::EMPTY
        && (crate::sema::values::Reader::new(facts)
            .associated(instance)
            .is_some()
            || (inherent && stage.has_constant_original(instance.definition)?))
    {
        return stage.constant_read(instance.definition);
    }
    if facts.associated.trait_owner(instance.definition).is_none()
        && !stage.has_constant_original(instance.definition)?
    {
        return Err("source associated constant requires its actual trait or inherent owner");
    }
    Ok(s::ValueKind::AssociatedConstant {
        declaration: stage.declaration(instance.definition)?,
        arguments: stage.arguments(facts, instance.arguments, context)?,
    })
}
/// Whether a value's consumer proves its formation again, in the original
/// predicate's short-circuit order.
fn requests_formation(
    stage: &Stage,
    facts: &Declarations,
    ty: crate::types::TypeId,
    kind: s::ValueKind,
) -> bool {
    stage.feature_predicates() && matches!(kind, s::ValueKind::Function(_))
        || requested_formation(stage, facts, ty)
        || parameter_reborrow(stage, facts, ty, kind)
        || parameter_pointer(facts, ty, kind)
}

/// A direct call keeps its own actual signature and argument range.
fn call(
    stage: &mut Stage,
    facts: &mut Declarations,
    context: Context,
    index: usize,
    kind: ir::Rvalue,
) -> Result<s::ValueKind, &'static str> {
    let ir::Rvalue::Call {
        signature,
        callee,
        arguments,
    } = kind
    else {
        return Err("source call changed its actual form");
    };
    Ok(s::ValueKind::Call {
        signature: stage.call_signature(
            facts,
            signature,
            context,
            u32::try_from(index).map_err(|_| "source call value overflow")?,
        )?,
        callee: callee.0,
        arguments: g::Range {
            start: arguments.start,
            end: arguments.end,
        },
    })
}
/// Whether a call's callee is a fn-pointer value rather than a function item.
fn pointer(facts: &Declarations, body: &Body, callee: ir::ValueId) -> bool {
    body.values.get(callee.0 as usize).is_some_and(|callee| {
        matches!(
            facts.types.kind(callee.ty),
            Some(crate::types::Kind::Function { .. })
        )
    })
}
/// Version thirteen: a call through a fn pointer keeps its actual signature
/// and argument range. Its lexical safety joins with its evaluation's request
/// ports; until then it holds the safe context.
fn pointer_call(
    stage: &mut Stage,
    facts: &mut Declarations,
    context: Context,
    index: usize,
    kind: ir::Rvalue,
) -> Result<s::ValueKind, &'static str> {
    let s::ValueKind::Call {
        signature,
        callee,
        arguments,
    } = call(stage, facts, context, index, kind)?
    else {
        return Err("source call changed its actual form");
    };
    Ok(s::ValueKind::PointerCall {
        signature,
        callee,
        arguments,
        safety: s::CallSafety::Safe,
    })
}
/// A call operator keeps its call trait and caller-side signature; a closure
/// call entry would need its closure transport.
fn invoke(
    stage: &mut Stage,
    facts: &mut Declarations,
    (body, index, context): (&Body, usize, Context),
    kind: crate::support::call_traits::CallTrait,
    signature: crate::types::TypeId,
    arguments: ir::ValueList,
) -> Result<s::ValueKind, &'static str> {
    if !stage.body_nodes() {
        return Err("source call operators require the version-thirteen body IR profile");
    }
    let value = ir::ValueId(u32::try_from(index).map_err(|_| "source call value overflow")?);
    if !stage.declaration_policies()
        && body
            .closure_calls
            .as_deref()
            .is_some_and(|entries| entries.get(value).is_some())
    {
        return Err("source closure call entries require their closure transport");
    }
    Ok(s::ValueKind::Invoke {
        kind,
        signature: stage.ty(facts, signature, context)?,
        arguments: g::Range {
            start: arguments.start,
            end: arguments.end,
        },
    })
}

/// Version thirteen: a function item reified to a fn pointer keeps its
/// preceding Function value; every consumer re-proves the item's applied
/// signature against the pointer. A constructor needs no shim: each consumer
/// defines its own constructor instance. Version fourteen also transports
/// non-capturing closure reification; tracked items keep their fence.
fn reify(
    facts: &Declarations,
    body: &Body,
    before: usize,
    result: crate::types::TypeId,
    operand: ir::ValueId,
    declaration_policies: bool,
) -> Result<s::ValueKind, &'static str> {
    use crate::types::Kind;
    if operand.0 as usize >= before {
        return Err("source reification changed its actual preceding operand");
    }
    let input = body
        .values
        .get(operand.0 as usize)
        .ok_or("source reification lost its actual operand")?;
    if let Some(Kind::Closure { environment, .. }) = facts.types.kind(input.ty) {
        if !declaration_policies {
            return Err("source closure reification requires its closure transport");
        }
        if environment != crate::types::TypeId::UNIT {
            return Err("source closure reification requires a non-capturing closure");
        }
        if !matches!(facts.types.kind(result), Some(Kind::Function { .. })) {
            return Err("source reification result is not a function pointer");
        }
        return Ok(s::ValueKind::Reify(operand.0));
    }
    let (ir::Rvalue::Function(definition), Some(Kind::FunctionItem { item, .. })) =
        (input.kind, facts.types.kind(input.ty))
    else {
        return Err("source reification requires its actual function-item value");
    };
    if item.0 != definition.0 {
        return Err("source reification changed its actual declaration");
    }
    if facts.recorded_caller_tracking(definition)? {
        return Err("source tracked function reification requires its caller-location ABI");
    }
    if !matches!(facts.types.kind(result), Some(Kind::Function { .. })) {
        return Err("source reification result is not a function pointer");
    }
    Ok(s::ValueKind::Reify(operand.0))
}

fn cast(
    facts: &Declarations,
    body: &Body,
    before: usize,
    result: crate::types::TypeId,
    operand: ir::ValueId,
    kind: crate::sema::model::Cast,
    declaration_policies: bool,
) -> Result<s::ValueKind, &'static str> {
    use crate::sema::model::Cast;
    if operand.0 as usize >= before {
        return Err("source cast changed its actual preceding operand");
    }
    let input = body
        .values
        .get(operand.0 as usize)
        .ok_or("source cast lost its actual operand")?;
    if declaration_policies {
        match kind {
            Cast::Pointer => {
                if widened_pointer_cast(&facts.types, input.ty, result) {
                    return Ok(s::ValueKind::PointerCast(operand.0));
                }
            }
            Cast::PointerThin => {
                return Ok(s::ValueKind::AddressCast {
                    kind: s::AddressCast::PointerThin,
                    operand: operand.0,
                });
            }
            Cast::PointerToInteger => {
                return Ok(s::ValueKind::AddressCast {
                    kind: s::AddressCast::PointerToInteger,
                    operand: operand.0,
                });
            }
            Cast::IntegerToPointer => {
                return Ok(s::ValueKind::AddressCast {
                    kind: s::AddressCast::IntegerToPointer,
                    operand: operand.0,
                });
            }
            Cast::FunctionPointer => {
                reify(facts, body, before, result, operand, declaration_policies)?;
                return Ok(s::ValueKind::AddressCast {
                    kind: s::AddressCast::FunctionPointer,
                    operand: operand.0,
                });
            }
            _ => {}
        }
    }
    let from = crate::sema::crates::source_scalar_type(facts, input.ty, declaration_policies)
        .map_err(|_| "source cast operand requires a closed primitive type")?;
    let to = crate::sema::crates::source_scalar_type(facts, result, declaration_policies)
        .map_err(|_| "source cast result requires a closed primitive type")?;
    if crate::sema::crates::source_scalar_cast(from, to) != Some(kind) {
        return Err("source scalar cast changed its actual primitive conversion");
    }
    Ok(s::ValueKind::ScalarCast(operand.0))
}

fn widened_pointer_cast(
    types: &crate::types::Store,
    from: crate::types::TypeId,
    to: crate::types::TypeId,
) -> bool {
    use crate::types::Kind;
    if crate::sema::crates::transportable_pointer_cast(types, from, to) {
        return true;
    }
    let from_kind = match types.kind(from) {
        Some(Kind::Pattern { base, .. }) => types.kind(base),
        kind => kind,
    };
    match (from_kind, types.kind(to)) {
        (Some(Kind::Pointer { .. } | Kind::Function { .. }), Some(Kind::Pointer { .. })) => true,
        (Some(Kind::Reference { mutable: a, .. }), Some(Kind::Reference { mutable: b, .. })) => {
            from == to && a == b
        }
        _ => false,
    }
}

fn unary(
    facts: &Declarations,
    body: &Body,
    before: usize,
    value: ir::Value,
) -> Result<s::ValueKind, &'static str> {
    let ir::Rvalue::Unary {
        operator,
        operand,
        literal,
    } = value.kind
    else {
        return Err("source unary request changed its actual operation");
    };
    if operand.0 as usize >= before {
        return Err("source unary operation changed its actual preceding operand");
    }
    let input = body
        .values
        .get(operand.0 as usize)
        .ok_or("source unary operation lost its actual operand")?;
    if input.ty != value.ty {
        return Err("source unary operation changed its primitive result type");
    }
    let operator = match operator {
        crate::syntax::ast::Unary::Negate => s::UnaryOperator::Negate,
        crate::syntax::ast::Unary::Not => s::UnaryOperator::Not,
        _ => return Err("source unary operation requires negate or not"),
    };
    let wide_float = matches!(
        facts.types.kind(value.ty),
        Some(crate::types::Kind::Primitive(
            crate::types::Primitive::F16 | crate::types::Primitive::F128
        ))
    );
    if !wide_float {
        crate::sema::crates::export_scalar(facts, value.ty)
            .map_err(|_| "source unary operand requires a closed primitive type")?;
    }
    Ok(s::ValueKind::Unary {
        operator,
        operand: operand.0,
        literal,
    })
}

fn function(
    stage: &mut Stage,
    facts: &mut Declarations,
    ty: crate::types::TypeId,
    definition: crate::resolve::model::DefId,
    context: Context,
) -> Result<s::ValueKind, &'static str> {
    use crate::support::bindings::SourceIntrinsic;
    let Some(crate::types::Kind::FunctionItem {
        item, arguments, ..
    }) = facts.types.kind(ty)
    else {
        return Err("source function value has no actual function-item application");
    };
    if item.0 != definition.0 {
        return Err("source function value changed its actual declaration");
    }
    if !stage.declaration_policies()
        && facts
            .source_bindings
            .as_deref()
            .map(|c| c.intrinsic_kind(definition))
            .transpose()?
            .flatten()
            .is_some_and(|kind| {
                matches!(
                    kind,
                    SourceIntrinsic::UbChecks
                        | SourceIntrinsic::ArithOffset
                        | SourceIntrinsic::UncheckedSub
                        | SourceIntrinsic::SubWithOverflow
                        | SourceIntrinsic::ColdPath
                )
            })
    {
        return Err("source intrinsic transport requires an explicit body policy profile");
    }
    Ok(s::ValueKind::Function(
        stage.function_application(facts, item, arguments, context)?,
    ))
}

/// Use the ordinary checked operator over the two actual preceding primitives.
fn binary(
    stage: &Stage,
    facts: &Declarations,
    body: &Body,
    before: usize,
    value: ir::Value,
) -> Result<s::ValueKind, &'static str> {
    use crate::lex::token::Punctuation as P;
    let ir::Rvalue::Binary {
        operands,
        operator,
        left,
        right,
    } = value.kind
    else {
        return Err("source binary request changed its actual operation");
    };
    let operator = match operator {
        P::EqualEqual => s::BinaryOperator::Equal,
        P::BangEqual => s::BinaryOperator::NotEqual,
        P::Less => s::BinaryOperator::Less,
        P::LessEqual => s::BinaryOperator::LessEqual,
        P::Greater => s::BinaryOperator::Greater,
        P::GreaterEqual => s::BinaryOperator::GreaterEqual,
        P::And => s::BinaryOperator::BitAnd,
        P::Or => s::BinaryOperator::BitOr,
        P::Caret => s::BinaryOperator::BitXor,
        P::Plus => s::BinaryOperator::Add,
        P::Minus => s::BinaryOperator::Sub,
        P::Star => s::BinaryOperator::Mul,
        P::Slash if stage.declaration_policies() => s::BinaryOperator::Div,
        P::Percent if stage.declaration_policies() => s::BinaryOperator::Rem,
        P::ShiftLeft if stage.declaration_policies() => s::BinaryOperator::Shl,
        P::ShiftRight if stage.declaration_policies() => s::BinaryOperator::Shr,
        _ => return Err("source checked division or shift requires a wider transport row"),
    };
    let wide_float = |ty| {
        matches!(
            facts.types.kind(ty),
            Some(crate::types::Kind::Primitive(
                crate::types::Primitive::F16 | crate::types::Primitive::F128
            ))
        )
    };
    for operand_id in [left, right] {
        if operand_id.0 as usize >= before {
            return Err("source binary operation changed its actual preceding operand");
        }
        body.values
            .get(operand_id.0 as usize)
            .ok_or("source binary operation lost its actual operand")?;
    }
    let pointer_cmp = stage.declaration_policies()
        && operator.comparison()
        && matches!(
            facts.types.kind(body.values[left.0 as usize].ty),
            Some(crate::types::Kind::Pointer { .. })
        );
    if !pointer_cmp {
        for operand_id in [left, right] {
            let input = body.values[operand_id.0 as usize];
            if !wide_float(input.ty) {
                crate::sema::crates::export_scalar(facts, input.ty)
                    .map_err(|_| "source binary operand requires a closed primitive type")?;
            }
        }
    }
    if !operator.shift() && body.values[left.0 as usize].ty != body.values[right.0 as usize].ty {
        return Err("source binary operation changed its shared operand type");
    }
    if pointer_cmp {
        if value.ty != crate::types::TypeId::primitive(crate::types::Primitive::Bool) {
            return Err("source binary result requires a closed primitive type");
        }
    } else if !wide_float(value.ty) {
        crate::sema::crates::export_scalar(facts, value.ty)
            .map_err(|_| "source binary result requires a closed primitive type")?;
    }
    let operands = match operands {
        ir::BinaryOperands::NotRequired => s::OperandForm::NotRequired,
        ir::BinaryOperands::Neither => s::OperandForm::Neither,
        ir::BinaryOperands::Left => s::OperandForm::Left,
        ir::BinaryOperands::Right => s::OperandForm::Right,
        ir::BinaryOperands::Both => s::OperandForm::Both,
    };
    Ok(s::ValueKind::Binary {
        operator,
        operands,
        left: left.0,
        right: right.0,
    })
}

/// Version thirteen: a closed nominal owns no local formation obligation, so
/// the encoder requests one each consumer re-proves.
pub(super) fn requested_formation(
    stage: &Stage,
    facts: &Declarations,
    ty: crate::types::TypeId,
) -> bool {
    if stage.declaration_policies() {
        return facts.types.is_well_formed(ty) == Some(false)
            || facts.types.contains_nominals(ty) == Some(true)
            || facts.types.contains_projections(ty) == Some(true)
            || facts.types.contains_parameters(ty) == Some(true)
            || facts.types.contains_opaques(ty) == Some(true)
            || facts.types.contains_anonymous_callables(ty) == Some(true)
            || facts.types.contains_regions(ty) == Some(true);
    }
    stage.body_nodes() && facts.types.contains_nominals(ty) == Some(true)
}
/// Version thirteen: reborrowing a reference to a type parameter has no
/// checked formation fact of its own, so the original requests one. The
/// consumer proves it again; the request carries no outlives claim.
fn parameter_reborrow(
    stage: &Stage,
    facts: &Declarations,
    ty: crate::types::TypeId,
    kind: s::ValueKind,
) -> bool {
    stage.body_nodes()
        && matches!(
            kind,
            s::ValueKind::Borrow(_)
                | s::ValueKind::TwoPhaseBorrow(_)
                | s::ValueKind::UniqueBorrow(_)
        )
        && matches!(
            facts.types.kind(ty),
            Some(crate::types::Kind::Reference { referent, .. })
                if matches!(facts.types.kind(referent), Some(crate::types::Kind::Parameter(_)))
        )
}
/// Version thirteen: a fn pointer over a type parameter is formed only
/// conditionally, so a reification to one requests its formation. The
/// consumer proves it again.
fn parameter_pointer(facts: &Declarations, ty: crate::types::TypeId, kind: s::ValueKind) -> bool {
    matches!(
        kind,
        s::ValueKind::Reify(_)
            | s::ValueKind::AddressCast {
                kind: s::AddressCast::FunctionPointer,
                ..
            }
    ) && facts.types.contains_parameters(ty) == Some(true)
}
/// Version thirteen admits `&'static str` literals; version fourteen also
/// transports `&'static [u8; N]`, `&'static [u8]` and `&'static CStr` literals.
fn text_literal(
    stage: &mut Stage,
    facts: &Declarations,
    raw: &mut s::Original,
    ty: crate::types::TypeId,
    text: crate::sema::text::Id,
) -> Result<s::ValueKind, &'static str> {
    let Some(crate::types::Kind::Reference {
        mutable: false,
        region: crate::types::RegionId::STATIC,
        referent,
    }) = facts.types.kind(ty)
    else {
        return Err("source text literal is not a shared static str reference");
    };
    let require_utf8 = if referent == crate::types::TypeId::primitive(crate::types::Primitive::Str)
    {
        true
    } else if stage.declaration_policies() {
        let bytes = facts.texts.get(text)?;
        match facts.types.kind(referent) {
            Some(crate::types::Kind::Slice(element))
                if element == crate::types::TypeId::primitive(crate::types::Primitive::U8) => {}
            Some(crate::types::Kind::Array { element, length })
                if element == crate::types::TypeId::primitive(crate::types::Primitive::U8) =>
            {
                if u64::try_from(bytes.len()).ok() != Some(length) {
                    return Err("source byte string literal length differs from its array type");
                }
            }
            _ => {
                if crate::sema::compiler_items::c_strings::literal_profile(facts, ty)?.is_none() {
                    return Err("source text literal is not a shared static str reference");
                }
                if bytes.last() != Some(&0) || bytes[..bytes.len() - 1].contains(&0) {
                    return Err("source CStr literal requires a single trailing NUL byte");
                }
            }
        }
        false
    } else {
        return Err("source text literal is not a shared static str reference");
    };
    Ok(s::ValueKind::Text(push_text(
        stage,
        facts,
        raw,
        text,
        require_utf8,
    )?))
}
fn push_text(
    stage: &mut Stage,
    facts: &Declarations,
    raw: &mut s::Original,
    text: crate::sema::text::Id,
    require_utf8: bool,
) -> Result<u32, &'static str> {
    let bytes = facts.texts.get(text)?;
    stage.charge(bytes.len().saturating_add(1))?;
    stage.reserve(bytes.len().saturating_add(4 * size_of::<Box<[u8]>>()))?;
    if require_utf8 && std::str::from_utf8(bytes).is_err() {
        return Err("source text literal is not UTF-8");
    }
    let texts = raw.texts.get_or_insert_with(Box::default);
    let ordinal = u32::try_from(texts.rows.len()).map_err(|_| "source text column overflow")?;
    texts.rows.push(Box::from(bytes));
    Ok(ordinal)
}
fn unsize(
    stage: &mut Stage,
    facts: &mut Declarations,
    context: Context,
    before: usize,
    operand: ir::ValueId,
    conversion: crate::types::unsizing::Conversion<crate::types::TypeId>,
) -> Result<s::ValueKind, &'static str> {
    use crate::types::unsizing::Conversion;
    if operand.0 as usize >= before {
        return Err("source unsizing changed its actual preceding operand");
    }
    let conversion = match conversion {
        Conversion::Slice(array) => {
            stage.prepare_type_arena(facts, array)?;
            s::UnsizeConversion::Slice(stage.ty(facts, array, context)?)
        }
        Conversion::Object { concrete, target } => {
            stage.prepare_type_arena(facts, concrete)?;
            stage.prepare_type_arena(facts, target)?;
            s::UnsizeConversion::Object {
                concrete: stage.ty(facts, concrete, context)?,
                target: stage.ty(facts, target, context)?,
            }
        }
        Conversion::Upcast { source, target } => {
            stage.prepare_type_arena(facts, source)?;
            stage.prepare_type_arena(facts, target)?;
            s::UnsizeConversion::Upcast {
                source: stage.ty(facts, source, context)?,
                target: stage.ty(facts, target, context)?,
            }
        }
        Conversion::Nominal { source, target } => {
            stage.prepare_type_arena(facts, source)?;
            stage.prepare_type_arena(facts, target)?;
            s::UnsizeConversion::Nominal {
                source: stage.ty(facts, source, context)?,
                target: stage.ty(facts, target, context)?,
            }
        }
        Conversion::Bound { source, target } => {
            stage.prepare_type_arena(facts, source)?;
            stage.prepare_type_arena(facts, target)?;
            s::UnsizeConversion::Bound {
                source: stage.ty(facts, source, context)?,
                target: stage.ty(facts, target, context)?,
            }
        }
    };
    Ok(s::ValueKind::Unsize {
        value: operand.0,
        conversion,
    })
}
/// A constructor test or a fieldless enum's integer conversion.
fn variant_operation(stage: &mut Stage, kind: ir::Rvalue) -> Result<s::ValueKind, &'static str> {
    Ok(match kind {
        ir::Rvalue::IsVariant {
            place: target,
            variant,
        } => s::ValueKind::IsVariant {
            place: match target {
                ir::Place::Temporary(value) if stage.declaration_policies() => {
                    s::Place::Temporary(value.0)
                }
                _ => place(stage, target)?,
            },
            variant: stage.variant(variant)?,
        },
        ir::Rvalue::Cast { operand, .. } => s::ValueKind::EnumCast(operand.0),
        _ => return Err("source enum operation changed its actual form"),
    })
}
fn aggregate(
    stage: &mut Stage,
    facts: &Declarations,
    ty: crate::types::TypeId,
    variant: crate::sema::members::VariantId,
    fields: ir::ValueList,
) -> Result<s::ValueKind, &'static str> {
    let Some(crate::types::Kind::Adt(owner, _)) = facts.types.kind(ty) else {
        return Err("source aggregate value lacks its actual nominal type");
    };
    let fields = g::Range {
        start: fields.start,
        end: fields.end,
    };
    let enumerated = facts
        .aggregates
        .get(owner)
        .is_some_and(|shape| shape.kind == crate::types::aggregate::Kind::Enum);
    if enumerated && stage.body_nodes() && facts.members.variants(owner).contains(&variant) {
        return Ok(s::ValueKind::VariantAggregate {
            variant: stage.variant(variant)?,
            fields,
        });
    }
    if enumerated || facts.members.variants(owner) != [variant] {
        return Err("source aggregate changed its actual nominal constructor field group");
    }
    Ok(s::ValueKind::Aggregate { fields })
}

fn scalar(
    facts: &Declarations,
    body: &Body,
    result: crate::types::TypeId,
    id: ir::ScalarId,
    wide: bool,
) -> Result<s::ValueKind, &'static str> {
    let scalar = body
        .scalars
        .get(id.0 as usize)
        .copied()
        .ok_or("source scalar value has no actual body scalar slot")?;
    let value = crate::sema::crates::export_source_scalar_value(facts, result, scalar, wide)?;
    Ok(s::ValueKind::Scalar(value.bits().to_le_bytes()))
}
