//! Full declared formals and actual body absence survive canonical header staging.
use super::{Declarations, Error, Header, Headers, Parameter, error, mapped_source, s};
use crate::{
    resolve::body_origin::DeclarationOrigin,
    sema::declaration_inputs::Input,
    types::{arguments::Argument, parameters::environment::Environment},
};
use std::sync::Arc;

pub(in crate::sema::crates::typed_headers) struct Callable {
    pub header: Header,
    pub regions: crate::sema::lifetimes::FunctionRegions,
    pub receiver: Option<(crate::types::TypeId, u32)>,
}

pub(super) fn parameters(
    context: &mapped_source::Context<'_>,
    graph: &mapped_source::Graph,
    scope: &s::ParameterScope,
    store: &mut crate::types::Store,
    budget: &mut Headers,
) -> Result<Vec<Parameter>, Error> {
    let rows = context.descriptor.rows();
    let slots = scope.declared.slice(&rows.slots).map_err(error)?;
    budget.reserve(slots.len().saturating_mul(size_of::<Parameter>()))?;
    let mut parameters = Vec::with_capacity(slots.len());
    for (offset, slot) in slots.iter().enumerate() {
        budget.charge(1)?;
        if slot.owner != scope.owner {
            return Err(error(
                "source generic binding belongs to another actual owner",
            ));
        }
        let Some(binding) = slot.definition else {
            if slot.kind != s::ParameterKind::Region {
                return Err(error(
                    "source type formal omitted its actual resolver definition",
                ));
            }
            continue;
        };
        // Function lifetimes live in FunctionRegions, never in generics.parameters.
        if slot.kind == s::ParameterKind::Region
            && !mapped_source::slot_bindings::template_lifetime(&rows.declarations, slot)
            && context.descriptor.profile().declaration_policies()
        {
            continue;
        }
        let binding = context.definition(binding, budget)?;
        let ordinal = scope
            .declared
            .start
            .checked_add(
                u32::try_from(offset)
                    .map_err(|_| error("source generic binding ordinal overflow"))?,
            )
            .ok_or_else(|| error("source generic slot reference overflow"))?;
        let argument = graph.slot(s::SlotRef(ordinal))?;
        // Written nominal and trait lifetimes are leading template arguments.
        if !matches!(argument, Argument::Type(_) | Argument::Const(_))
            && !mapped_source::slot_bindings::template_lifetime(&rows.declarations, slot)
        {
            return Err(error(
                "source named early lifetime requires its wider callable profile",
            ));
        }
        let default = if let Some(value) =
            s::const_defaults::find(&rows.cold().const_defaults, s::SlotRef(ordinal))
        {
            Some(super::materialized_defaults::materialize(
                rows, slot, argument, value, store, budget,
            )?)
        } else {
            slot.default
                .map(|ty| graph.ty(ty).map(Argument::Type))
                .transpose()?
        };
        parameters.push(Parameter {
            binding,
            anonymous: false,
            argument,
            default,
        });
    }
    budget.observed.vector(&parameters);
    Ok(parameters)
}

pub(super) fn header(
    context: &mapped_source::Context<'_>,
    graph: &mapped_source::Graph,
    facts: &mut Declarations,
    scope: &s::ParameterScope,
    inputs: &Arc<[Input]>,
    environment: &Arc<Environment>,
    budget: &mut Headers,
) -> Result<Option<Callable>, Error> {
    let owner = scope.owner;
    budget.charge(1)?;
    let rows = context.descriptor.rows();
    let Some(s::HeaderRef::Function(index)) = rows.header(owner).map_err(error)? else {
        return Ok(None);
    };
    let raw = &rows.functions[index as usize];
    let constant = super::scheme_ports::callable_effect(context.descriptor, raw, budget)?;
    let definition = context.definition(owner, budget)?;
    let declaration = context.catalog.declaration(definition).map_err(error)?;
    let signature = graph.signature(
        context,
        facts,
        owner,
        s::BinderKind::OriginalFunction,
        raw.original,
        budget,
    )?;
    install_written_signature(context, graph, facts, (owner, definition), budget)?;
    let callable = graph.signature(
        context,
        facts,
        owner,
        s::BinderKind::PublicFunction,
        raw.callable,
        budget,
    )?;
    let body = match raw.body {
        s::FunctionBody::CompilerOperation(reference) => {
            let operation = rows
                .compiler_operations
                .get(reference.0 as usize)
                .ok_or_else(|| error("compiler operation lost its actual body recipe"))?;
            let id = context
                .imported
                .generic_body(context.descriptor.identity(), operation.body)
                .map_err(error)?;
            Some(context.catalog.origin(id).map_err(error)?)
        }
        s::FunctionBody::Absent | s::FunctionBody::Intrinsic(_) => None,
        s::FunctionBody::Original(reference)
        | s::FunctionBody::GeneratedAsync(reference)
        | s::FunctionBody::GeneratedResumable {
            body: reference, ..
        } => {
            let id = context
                .imported
                .generic_body(context.descriptor.identity(), reference)
                .map_err(error)?;
            Some(context.catalog.origin(id).map_err(error)?)
        }
    };
    if !graph
        .function(context.catalog, definition, body, raw.regions.total)
        .map_err(error)?
    {
        return Err(error(
            "source function changed its actual provider inventory",
        ));
    }
    let declared = raw.declared_inputs as usize;
    if declared > inputs.len() {
        return Err(error(
            "source declaration input prefix exceeds its actual full assumptions",
        ));
    }
    let regions = super::scheme_ports::prepare(context, graph, raw, scope, budget)?;
    let receiver = super::scheme_ports::receiver(graph, facts, raw, signature, budget)?;
    let header = Header {
        declaration: DeclarationOrigin::Imported(declaration),
        body,
        signature,
        callable,
        environment: Some(Arc::clone(environment)),
        inputs: Arc::clone(inputs),
        declared,
        universals: raw.regions.total,
        constant,
        conditional: raw.constness == crate::support::constness::Constness::Conditional,
        comptime: rows.is_comptime(owner),
    };
    match raw.body {
        s::FunctionBody::GeneratedAsync(reference) => {
            install_async_shape(facts, rows, definition, &header, reference, budget)?;
        }
        s::FunctionBody::GeneratedResumable { kind, .. } => {
            retain_resumable(facts, definition, &header, kind, budget)?;
        }
        _ => {}
    }
    Ok(Some(Callable {
        header,
        regions,
        receiver,
    }))
}

fn retain_resumable(
    facts: &mut Declarations,
    owner: crate::resolve::model::DefId,
    header: &Header,
    kind: s::ResumableKind,
    budget: &mut Headers,
) -> Result<(), Error> {
    let origin = header
        .body
        .ok_or_else(|| error("imported resumption lost its actual body origin"))?;
    let growth = facts.imported_resumable_growth();
    budget.charge(growth.work)?;
    budget.reserve(growth.bytes)?;
    facts
        .retain_imported_resumable(crate::sema::nested_outputs::ImportedHeader {
            owner,
            origin,
            constructor: header.callable,
            signature: header.signature,
            kind,
        })
        .map_err(error)
}

fn install_async_shape(
    facts: &mut Declarations,
    rows: s::ValidatedView<'_>,
    definition: crate::resolve::model::DefId,
    header: &Header,
    reference: crate::support::crates::owner_catalog::BodyRef,
    budget: &mut Headers,
) -> Result<(), Error> {
    budget.reserve(
        crate::types::Store::future_shape_allocation()
            + facts.types.node_allocation_bound(2)
            + crate::support::retained::new_map::<
                crate::resolve::model::DefId,
                crate::types::TypeId,
            >(1),
    )?;
    let original = rows.original(reference).map_err(error)?;
    budget.charge(original.values.len())?;
    let has_await = original
        .values
        .iter()
        .any(|value| matches!(value.kind, s::ValueKind::Await { .. }));
    facts
        .register_imported_async(
            definition,
            header.declaration,
            header.callable,
            header.signature,
            has_await,
        )
        .map_err(error)
}

fn install_written_signature(
    context: &mapped_source::Context<'_>,
    graph: &mapped_source::Graph,
    facts: &mut Declarations,
    (owner, definition): (
        crate::support::crates::owner_catalog::DeclarationRef,
        crate::resolve::model::DefId,
    ),
    budget: &mut Headers,
) -> Result<(), Error> {
    let rows = context.descriptor.rows();
    budget.charge(
        rows.cold()
            .written_signatures
            .len()
            .checked_ilog2()
            .unwrap_or(0) as usize,
    )?;
    if let Some(written) = rows.written_signature(owner) {
        let written = graph.signature(
            context,
            facts,
            owner,
            s::BinderKind::OriginalFunction,
            written,
            budget,
        )?;
        budget.reserve(crate::support::retained::new_map::<
            crate::resolve::model::DefId,
            crate::types::TypeId,
        >(1))?;
        if budget
            .written_signatures
            .insert(definition, written)
            .is_some()
        {
            return Err(error("duplicate installed written signature"));
        }
    }
    Ok(())
}
