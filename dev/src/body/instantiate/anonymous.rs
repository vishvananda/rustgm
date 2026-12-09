//! Anonymous bodies substitute exact enclosing bindings without acquiring callable identity.
use super::{
    Context as ProofContext, Declarations, Inputs, Materialized, Premises, contracts, inputs,
};
use crate::{
    body::{
        ir::{Body, BodyKey, Owner, Rvalue},
        regions::Contract,
        templates::Template,
    },
    resolve::model::DefId,
    sema::inline_constants::{Context, InlineInstance},
    types::instance::Instance,
};

#[derive(Clone, Copy)]
pub(super) enum Selection {
    Callable(Instance),
    AsyncBody {
        future: crate::types::TypeId,
        signature: crate::types::TypeId,
    },
    Resumable(crate::sema::nested_outputs::ResumableBody),
    Anonymous(InlineInstance),
    Initializer(crate::sema::values::Instance),
    SourceInitializer(crate::sema::values::execution::SourceComputation),
}
impl Selection {
    pub(super) fn owner(
        self,
        facts: &Declarations,
        source: &Body,
    ) -> Result<(Owner, DefId, Option<Instance>), &'static str> {
        match self {
            Self::Resumable(selected) => {
                let original = crate::body::generators::original(facts, source)?;
                if selected.owner != original.owner || selected.origin != original.origin {
                    return Err("resumption selected a different checked body");
                }
                Ok((
                    Owner::GeneratorBody {
                        definition: selected.owner,
                        generator: selected.result,
                        signature: selected.signature,
                    },
                    selected.owner,
                    None,
                ))
            }
            Self::AsyncBody { future, signature } => {
                let definition = crate::body::coroutines::original(facts, source)?;
                let Some(crate::types::Kind::Future { identity, .. }) = facts.types.kind(future)
                else {
                    return Err("async application lost its actual future identity");
                };
                if facts.checked_future_definition(future)? != definition {
                    return Err("async application selects another actual authored body");
                }
                Ok((
                    Owner::AsyncApplication {
                        identity,
                        future,
                        signature,
                    },
                    definition,
                    None,
                ))
            }
            Self::Callable(instance) => {
                let (owner, definition) = inputs::owner(facts, source, instance)?;
                Ok((owner, definition, Some(instance)))
            }
            Self::SourceInitializer(witness) => {
                let (instance, original) = witness.identity(facts)?;
                if crate::body::ir::BodyOrigin::from(original) != source.source {
                    return Err("source initializer selects another anonymous operand owner");
                }
                Self::Initializer(instance).owner(facts, source)
            }
            Self::Initializer(instance) => {
                let original = initializer_origin(facts, instance.definition, source.source)?;
                if source.instance.is_some()
                    || source.source != original
                    || !matches!(source.owner, Owner::Initializer { definition, kind: crate::sema::model::InitializerKind::Const } if definition==instance.definition)
                {
                    return Err("selected initializer selects another original body");
                }
                Ok((
                    Owner::InitializerInstance {
                        instance,
                        kind: crate::sema::model::InitializerKind::Const,
                    },
                    instance.definition,
                    None,
                ))
            }
            Self::Anonymous(instance) => {
                let selected =
                    InlineInstance::select_origin(facts, source.source, instance.enclosing())?;
                if selected != instance
                    || source.instance.is_some()
                    || !matches!(source.owner, Owner::AnonymousConstant)
                {
                    return Err("anonymous instance selects another original body");
                }
                let definition = facts
                    .inline_constants
                    .as_deref()
                    .and_then(|r| r.get_origin(source.source))
                    .and_then(|b| b.declaration)
                    .ok_or("anonymous template has no declaration")?;
                Ok((Owner::AnonymousInstance(instance), definition, None))
            }
        }
    }
    pub(super) fn caller(
        self,
        facts: &Declarations,
    ) -> Result<crate::sema::values::execution::CallerInstance, &'static str> {
        use crate::sema::values::execution::CallerInstance;
        Ok(match self {
            Self::Callable(instance) => CallerInstance::Callable(instance),
            Self::AsyncBody { future, .. } => CallerInstance::AsyncBody(future),
            Self::Resumable(_) => CallerInstance::Original,
            Self::Anonymous(instance) => CallerInstance::Inline(instance),
            Self::Initializer(instance) => CallerInstance::Initializer(instance),
            Self::SourceInitializer(witness) => {
                CallerInstance::Initializer(witness.identity(facts)?.0)
            }
        })
    }
    fn context(self) -> Result<Context, &'static str> {
        Ok(match self {
            Self::AsyncBody { .. } => {
                return Err("async inline operands require their actual captured source context");
            }
            Self::Resumable(_) => {
                return Err("generator inline operands require their captured source context");
            }
            Self::Callable(instance) => Context::Callable(instance),
            Self::Anonymous(instance) => instance.enclosing(),
            Self::Initializer(instance) => Context::Initializer(instance),
            Self::SourceInitializer(witness) => Context::SourceInitializer(witness),
        })
    }
}
pub(super) fn operands(
    facts: &Declarations,
    body: &mut Body,
    selection: Selection,
) -> Result<(), &'static str> {
    if facts.inline_constants.is_none() {
        return Ok(());
    }
    for value in &mut body.values {
        if let Rvalue::InlineInstance(instance) = value.kind {
            let selected = instance.select_in(facts, selection.context()?)?;
            if selected != instance {
                return Err("copied inline operand belongs to another enclosing context");
            }
        }
        if let Rvalue::InlineConstant(origin) = value.kind {
            let row = facts
                .inline_constants
                .as_deref()
                .and_then(|r| r.get_origin(origin))
                .ok_or("inline operand lost its typed owner")?;
            if row.evaluation == crate::sema::inline_constants::Evaluation::DeferredTemplate {
                value.kind = Rvalue::InlineInstance(InlineInstance::select_origin(
                    facts,
                    origin,
                    selection.context()?,
                )?);
            }
        }
    }
    Ok(())
}
pub(crate) fn with_contract(
    facts: &mut Declarations,
    template: &Template,
    instance: InlineInstance,
    original: &Contract,
) -> Result<Materialized, &'static str> {
    let origin = instance
        .origin(facts)
        .ok_or("anonymous instance lost its retained typed template")?;
    if original.key != template.body.key() || original.source != origin || original.output.is_some()
    {
        return Err("anonymous specialized output interface is not implemented");
    }
    let mut inputs = anonymous_inputs(facts, instance, original)?;
    let (substitution, contract) = contracts::specialize(
        facts,
        (original, &[]),
        &mut inputs,
        super::Premises::Required,
    )?;
    materialize_anonymous(facts, template, instance, substitution, contract)
}

pub(crate) fn with_result(
    facts: &mut Declarations,
    template: &Template,
    instance: InlineInstance,
    requested: crate::types::TypeId,
    original: &Contract,
) -> Result<super::initializers::SourceMaterialized, &'static str> {
    if original.output.is_none()
        && facts.types.needs_region_context(template.body.result) == Some(false)
    {
        return with_contract(facts, template, instance, original)
            .map(super::initializers::SourceMaterialized::plain);
    }
    let origin = instance
        .origin(facts)
        .ok_or("anonymous instance lost its retained typed template")?;
    if original.key != template.body.key() || original.source != origin {
        return Err("anonymous result selects another original contract");
    }
    let mut inputs = anonymous_inputs(facts, instance, original)?;
    let (substitution, contract, imported) =
        contracts::source_result(facts, original, &mut inputs, requested)?;
    finish_result(
        facts,
        template,
        ImportedResult {
            instance,
            requested,
            original,
            imported,
        },
        substitution,
        contract,
    )
}
pub(crate) fn conditional_result(
    facts: &mut Declarations,
    template: &Template,
    port: &crate::body::conditional_inputs::Port,
    original: &Contract,
) -> Result<super::initializers::SourceMaterialized, &'static str> {
    let instance = port.instance;
    let requested = port.result;
    let origin = instance
        .origin(facts)
        .ok_or("conditional child lost its retained typed template")?;
    if original.key != template.body.key()
        || original.source != origin
        || !original
            .output
            .as_ref()
            .is_some_and(|link| std::sync::Arc::ptr_eq(link, &port.link))
        || !matches!(instance.enclosing(), Context::Callable(_))
    {
        return Err("conditional child transport selects another original interface");
    }
    // This is the actual original declaration body, not an invocation of the
    // closure's public signature. Its exact parent supplied all bridge slots;
    // no receiver or guessed inherited prefix is introduced into this child.
    let mut inputs = Inputs {
        caller: crate::sema::values::execution::CallerInstance::Inline(instance),
        instance: None,
        bindings: Vec::new(),
        captures: Vec::new(),
        comparison: None,
        connections: Some(crate::body::invocation_entries::SourceBindings {
            original: original.universals,
            slots: port.slots.clone(),
            equalities: Vec::new(),
            proof: None,
        }),
    };
    let (substitution, contract, imported) =
        contracts::conditional_result(facts, original, &mut inputs, requested)?;
    finish_result(
        facts,
        template,
        ImportedResult {
            instance,
            requested,
            original,
            imported,
        },
        substitution,
        contract,
    )
}
#[derive(Clone, Copy)]
struct ImportedResult<'a> {
    instance: InlineInstance,
    requested: crate::types::TypeId,
    original: &'a Contract,
    imported: crate::types::TypeId,
}
fn initializer_origin(
    facts: &Declarations,
    definition: DefId,
    source: crate::body::ir::BodyOrigin,
) -> Result<crate::body::ir::BodyOrigin, &'static str> {
    if source.source().is_some() {
        return facts
            .initializer_index(definition)
            .and_then(|index| facts.initializers.get(index))
            .filter(|initializer| {
                matches!(initializer.kind, crate::sema::model::InitializerKind::Const)
            })
            .map(|initializer| initializer.semantic_source().into())
            .ok_or("selected initializer has no original declaration");
    }
    facts
        .crates
        .as_deref()
        .ok_or("selected initializer has no current imported owner")?
        .constant_initializer(facts, definition)?
        .ok_or("selected initializer has no authenticated imported original")
}

fn finish_result(
    facts: &mut Declarations,
    template: &Template,
    result: ImportedResult<'_>,
    mut substitution: crate::types::substitute::Bound,
    mut contract: Contract,
) -> Result<super::initializers::SourceMaterialized, &'static str> {
    let ImportedResult {
        instance,
        requested,
        original,
        imported,
    } = result;
    let actual = super::caller_transport::result_root(
        facts,
        template.body.source,
        crate::sema::values::execution::CallerInstance::Inline(instance),
        template.body.result,
    )?;
    let before = substitution.steps;
    let actual = substitution.apply(&mut facts.types, actual)?;
    facts.body_work.canonical_steps += substitution.steps - before;
    let obligation = contract.obligations.len();
    contract.obligations.push(crate::body::regions::Obligation {
        source: original.source.into(),
        kind: crate::body::regions::Kind::Coercion {
            actual,
            expected: imported,
            unsize: false,
            reference: None,
        },
    });
    let materialized = materialize_anonymous(facts, template, instance, substitution, contract)?;
    let expected = match materialized
        .contract
        .obligations
        .get(obligation)
        .map(|row| &row.kind)
    {
        Some(crate::body::regions::Kind::Coercion {
            actual,
            expected,
            unsize: false,
            reference: None,
        }) if *actual == materialized.body.result => *expected,
        _ => return Err("anonymous result lost its actual coercion obligation"),
    };
    result_shape(facts, materialized.body.result, expected)?;
    Ok(super::initializers::SourceMaterialized::interface(
        materialized,
        requested,
        expected,
        obligation,
    ))
}

fn result_shape(
    facts: &mut Declarations,
    actual: crate::types::TypeId,
    expected: crate::types::TypeId,
) -> Result<(), &'static str> {
    let mut shape = crate::types::substitute::Bound::shape();
    let result = (|| {
        let actual = shape.apply_bounded(&mut facts.types, actual, 1_000_000, 64 * 1024 * 1024)?;
        let expected = shape.apply_bounded(
            &mut facts.types,
            expected,
            1_000_000_usize.saturating_sub(shape.steps),
            64 * 1024 * 1024,
        )?;
        if actual != expected {
            return Err("anonymous result requires a non-lifetime representation conversion");
        }
        Ok(())
    })();
    facts.body_work.canonical_steps = facts.body_work.canonical_steps.saturating_add(shape.steps);
    result
}

fn anonymous_inputs(
    facts: &mut Declarations,
    instance: InlineInstance,
    original: &Contract,
) -> Result<Inputs, &'static str> {
    let mut inputs = match instance.enclosing() {
        Context::Callable(callable) => {
            if matches!(
                facts.types.kind(callable.ty()),
                Some(crate::types::Kind::Closure { .. })
            ) {
                inputs::closure(facts, callable, true)?
            } else if let Some(inputs) =
                inputs::original_function_context(facts, instance, original)?
            {
                inputs
            } else {
                inputs::select(facts, callable)?
            }
        }
        Context::Initializer(initializer) => initializer_inputs(facts, initializer)?,
        Context::SourceInitializer(witness) => {
            let result = witness.result(facts)?;
            let selected = witness.resolve(facts, result)?;
            initializer_inputs(facts, selected.selected)?
        }
    };
    inputs.caller = crate::sema::values::execution::CallerInstance::Inline(instance);
    // A zero-universal anonymous contract cannot mention enclosing lifetime slots;
    // the full selected callable still validates and remains in its cache identity.
    if original.universals == 0 {
        inputs.captures.clear();
    }
    if inputs.captures.len() > original.universals as usize {
        return Err("anonymous enclosing lifetime interface requires explicit slot transport");
    }
    // Anonymous bodies have no callable signature comparison or receiver execution.
    inputs.comparison = None;
    Ok(inputs)
}

fn materialize_anonymous(
    facts: &mut Declarations,
    template: &Template,
    instance: InlineInstance,
    mut substitution: crate::types::substitute::Bound,
    mut contract: Contract,
) -> Result<Materialized, &'static str> {
    contract.key = BodyKey::AnonymousInstance(instance);
    let (body, destruction) = super::materialize(
        facts,
        template,
        Selection::Anonymous(instance),
        &mut substitution,
        Some(&mut contract),
        None,
        ProofContext {
            premises: Premises::Required,
            caller: None,
            cleanup: None,
        },
    )?;
    Ok(Materialized {
        body,
        destruction,
        contract,
        copy_scope: None,
    })
}

pub(super) fn initializer_inputs(
    facts: &Declarations,
    instance: crate::sema::values::Instance,
) -> Result<Inputs, &'static str> {
    let selected = instance.selected_arguments(facts)?;
    Ok(Inputs {
        caller: crate::sema::values::execution::CallerInstance::Initializer(instance),
        instance: None,
        bindings: selected.bindings,
        captures: selected.regions,
        comparison: None,
        connections: None,
    })
}

/// Lifetime-only source bodies do not pass through generic materialization.
/// Select their exact callable identity without changing the body owner or ABI.
pub(crate) fn original_context(
    facts: &Declarations,
    body: &Body,
) -> Result<Option<Instance>, &'static str> {
    if !facts
        .inline_constants
        .as_deref()
        .is_some_and(|registry| registry.has_children_origin(body.source))
    {
        return Ok(None);
    }
    let owner = match body.owner {
        Owner::Function { definition, .. } => Some(definition),
        Owner::Closure { identity, .. } => facts
            .closures
            .identity(identity)
            .and_then(crate::sema::closures::Body::owner),
        _ => None,
    };
    if owner.is_some_and(|owner| facts.generics.has_parameters(owner)) {
        return Ok(None);
    }
    let ty = match body.owner {
        Owner::Function { definition, .. } => facts
            .definitions
            .get(definition.0 as usize)
            .copied()
            .flatten(),
        Owner::Closure { identity, .. } => body
            .source
            .source()
            .and_then(|source| facts.node(source))
            .and_then(|node| node.ty)
            .or_else(|| {
                let ty = facts.closures.identity(identity)?.execution?.self_ty;
                Some(match facts.types.kind(ty) {
                    Some(crate::types::Kind::Reference { referent, .. }) => referent,
                    _ => ty,
                })
            }),
        _ => None,
    };
    let Some(ty) = ty else {
        return Ok(None);
    };
    if facts.types.contains_parameters(ty) != Some(false)
        || facts.types.contains_projections(ty) != Some(false)
    {
        return Ok(None);
    }
    let callable = if matches!(
        facts.types.kind(ty),
        Some(crate::types::Kind::Closure { .. })
    ) {
        Instance::closure(&facts.types, ty)?
    } else {
        Instance::new(&facts.types, ty)?
    };
    Ok(Some(callable))
}

pub(crate) fn close_operands(facts: &Declarations, body: &mut Body) -> Result<(), &'static str> {
    if let Some(callable) = original_context(facts, body)? {
        operands(facts, body, Selection::Callable(callable))?;
    }
    Ok(())
}
