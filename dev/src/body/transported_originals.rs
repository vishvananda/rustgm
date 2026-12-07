//! Immutable imported originals share one owner; no row is a Checked or Permit.
mod callsite_coordinates;
mod decoded_bodies;
pub(crate) use decoded_bodies::{Target as SourceTarget, demand_target as demand_source_target};
mod encoded_assembly;
mod encoded_literals;
mod encoded_texts;
mod external_call_premises;
#[path = "transported_originals/reconstruction.rs"]
mod selected_original;
pub(crate) use selected_original::{
    demand as demand_selected, demand_closure as demand_selected_closure,
    validate as validate_selected,
};
mod interface_goals;
mod invocations;
mod non_type_calls;
mod operations;
mod remapped_call_results;
mod remapped_field_types;
pub(crate) use remapped_call_results::collect as collect_call_results;
pub(crate) use remapped_field_types::prove as prove_types;
mod rebuilt_inputs;
mod rebuilt_operations;
mod regional_records;
mod safety_requests;
#[cfg(test)]
#[path = "../../tests/invariants/postloan_callable_cache.rs"]
mod tests;
mod untupled_calls;
mod variant_facts;
mod versioned_calls;
use crate::{
    body::{ir::BodyKey, regions::Contract, templates::Template},
    resolve::{expansion::Report, model::DefId, package::Error},
    sema::model::Declarations,
    support::{
        crates,
        hash::{HashMap, HashSet},
    },
};
use std::rc::Rc;
pub(crate) use versioned_calls::{
    prepare_single as collect_versioned_calls, prove_single as prove_versioned_calls,
};
pub(crate) struct Original {
    template: Template,
    contract: Contract,
}
impl Original {
    pub(crate) const fn from_parts(template: Template, contract: Contract) -> Self {
        Self { template, contract }
    }
    pub(crate) fn template(&self) -> &Template {
        &self.template
    }
    pub(crate) fn contract(&self) -> &Contract {
        &self.contract
    }
}
#[derive(Default)]
pub(crate) struct ImportedOriginals {
    rows: Vec<Original>,
    index: HashMap<DefId, usize>,
    closures: HashMap<crate::types::closure::ClosureId, usize>,
    anonymous: HashMap<crate::resolve::body_origin::ImportedBodyId, usize>,
    resumable_bodies: Option<Box<HashSet<BodyKey>>>,
    steps: usize,
    payload: usize,
}
impl ImportedOriginals {
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Original> {
        self.rows.iter()
    }
    pub(crate) fn get(&self, definition: DefId) -> Option<&Original> {
        self.index
            .get(&definition)
            .and_then(|&index| self.rows.get(index))
    }
    pub(crate) fn closure(&self, identity: crate::types::closure::ClosureId) -> Option<&Original> {
        self.closures
            .get(&identity)
            .and_then(|&index| self.rows.get(index))
    }
    pub(crate) fn anonymous(
        &self,
        body: crate::resolve::body_origin::ImportedBodyId,
    ) -> Option<&Original> {
        self.anonymous
            .get(&body)
            .and_then(|&index| self.rows.get(index))
    }
    pub(crate) fn at(&self, index: usize) -> Option<&Original> {
        self.rows.get(index)
    }
    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }
    pub(crate) fn steps(&self) -> usize {
        self.steps
    }
    pub(crate) fn retained_bytes(&self) -> usize {
        size_of::<Self>()
            .saturating_add(2 * size_of::<usize>())
            .saturating_add(crate::support::retained::vector(&self.rows))
            .saturating_add(crate::support::retained::map(&self.index))
            .saturating_add(crate::support::retained::map(&self.closures))
            .saturating_add(crate::support::retained::map(&self.anonymous))
            .saturating_add(self.resumable_bodies.as_ref().map_or(0, |ids| {
                size_of::<HashSet<BodyKey>>() + ids.capacity() * size_of::<BodyKey>()
            }))
            .saturating_add(self.payload)
    }
    fn charge(&mut self, count: usize) -> Result<(), &'static str> {
        self.steps = self.steps.saturating_add(count);
        if self.steps > crates::MAX_COMPONENTS {
            return Err("imported original construction work budget exceeded");
        }
        Ok(())
    }
    pub(crate) fn append_bound(&self) -> crate::support::retained::Growth {
        use crate::support::retained::Growth;
        let mut growth = Growth::vector::<Original>(self.rows.len(), self.rows.capacity(), 1);
        growth.include(Growth::map::<DefId, usize>(
            self.index.len(),
            self.index.capacity(),
            1,
        ));
        growth.include(Growth::map::<crate::types::closure::ClosureId, usize>(
            self.closures.len(),
            self.closures.capacity(),
            1,
        ));
        growth.include(Growth::map::<
            crate::resolve::body_origin::ImportedBodyId,
            usize,
        >(self.anonymous.len(), self.anonymous.capacity(), 1));
        growth
    }
    pub(crate) fn append_selected(&mut self, row: Original) -> Result<(), &'static str> {
        self.retain(row)
    }
    fn retain(&mut self, row: Original) -> Result<(), &'static str> {
        use crate::body::ir::Owner;
        match row.template.body.owner {
            Owner::Function { definition, .. }
            | Owner::Initializer {
                definition,
                kind: crate::sema::model::InitializerKind::Const,
            } => {
                let std::collections::hash_map::Entry::Vacant(slot) = self.index.entry(definition)
                else {
                    return Err("duplicate imported executable original");
                };
                slot.insert(self.rows.len());
            }
            Owner::Closure { identity, .. } => {
                let std::collections::hash_map::Entry::Vacant(slot) = self.closures.entry(identity)
                else {
                    return Err("duplicate imported closure original");
                };
                slot.insert(self.rows.len());
            }
            Owner::AnonymousConstant => {
                let crate::resolve::body_origin::BodyOrigin::Imported(origin) =
                    row.template.body.source
                else {
                    return Err("imported anonymous original lost its imported body origin");
                };
                let std::collections::hash_map::Entry::Vacant(slot) =
                    self.anonymous.entry(origin.id())
                else {
                    return Err("duplicate imported anonymous original");
                };
                slot.insert(self.rows.len());
            }
            Owner::AsyncBody { .. } | Owner::GeneratorBody { .. } => {
                if !self
                    .resumable_bodies
                    .get_or_insert_with(Default::default)
                    .insert(row.template.body.key())
                {
                    return Err("duplicate imported resumable original");
                }
            }
            _ => {
                return Err("imported original lost its defining declaration owner");
            }
        }
        self.payload = self
            .payload
            .saturating_add(row.template.body.allocation_bytes())
            .saturating_add(row.template.destruction.allocation_bytes())
            .saturating_add(interface_goals::allocation(&row.contract));
        self.rows.push(row);
        Ok(())
    }
    fn prepare(
        &mut self,
        rows: &crates::generics::Rows,
        available: usize,
    ) -> Result<(), &'static str> {
        self.charge(rows.functions.len().saturating_add(rows.originals.len()))?;
        let mut growth = rows
            .functions
            .len()
            .saturating_mul(4 * (size_of::<Original>() + size_of::<(DefId, usize)>()));
        for body in &rows.originals {
            let ports = body
                .locals
                .len()
                .saturating_add(body.values.len())
                .saturating_add(1);
            let obligations = ports
                .saturating_add(body.values.len())
                .saturating_add(body.blocks.len());
            let header = &rows.functions[body.body.0 as usize];
            let formals = (header.parameters.end - header.parameters.start) as usize;
            let clauses = (header.clauses.end - header.clauses.start) as usize;
            if let Some(calls) = &rows.calls {
                for value in &body.values {
                    self.charge(1)?;
                    let crates::generics::ValueKind::Call {
                        callee, arguments, ..
                    } = value.kind
                    else {
                        continue;
                    };
                    let crates::generics::Type::FunctionItem(app) =
                        rows.types[body.values[callee as usize].ty.0 as usize]
                    else {
                        return Err("call allocation lost its exact application");
                    };
                    let app = &calls.applications[app.0 as usize];
                    let target = &rows.functions[app.target.0 as usize];
                    let formals = (app.arguments.end - app.arguments.start) as usize;
                    let bounds = (target.clauses.end - target.clauses.start) as usize;
                    let inputs = (arguments.end - arguments.start) as usize;
                    growth = growth
                        .saturating_add(
                            4 * (formals + inputs + 1)
                                .saturating_mul(size_of::<crate::body::regions::Obligation>()),
                        )
                        .saturating_add(
                            4 * (formals + bounds).saturating_mul(size_of::<(
                                crate::body::ir::ProofSite,
                                crate::types::parameters::predicates::Predicate,
                            )>()),
                        );
                }
            }
            growth = growth
                .saturating_add(4 * operations::allocation(body))
                .saturating_add(
                    4 * obligations.saturating_mul(size_of::<crate::body::regions::Obligation>()),
                )
                .saturating_add(
                    4 * ports.saturating_mul(
                        size_of::<(
                            crate::body::ir::ProofSite,
                            crate::types::parameters::predicates::Predicate,
                        )>() + size_of::<bool>(),
                    ),
                )
                .saturating_add(
                    4 * formals.saturating_mul(
                        size_of::<crate::types::parameters::ParameterId>()
                            + size_of::<crate::body::regions::Obligation>()
                            + size_of::<(
                                crate::body::ir::ProofSite,
                                crate::types::parameters::predicates::Predicate,
                            )>(),
                    ),
                )
                .saturating_add(
                    4 * clauses
                        .saturating_mul(size_of::<crate::types::parameters::clauses::Clause>()),
                )
                .saturating_add(
                    size_of::<crate::body::regions::BuiltinRequirements>() + 2 * size_of::<usize>(),
                );
        }
        if self.retained_bytes().saturating_add(growth) > crates::MAX_BYTES.min(available) {
            return Err("imported original construction storage budget exceeded");
        }
        Ok(())
    }
}
/// Exact source-only input correspondence. The caller owns failed-query accounting.
pub(crate) fn validate_source_parts(
    facts: &Declarations,
    body: &crate::body::ir::Body,
    contract: &Contract,
    steps: &mut usize,
) -> Result<bool, &'static str> {
    let Some(view) = source_view(facts, body, steps)? else {
        return Ok(false);
    };
    rebuilt_operations::validate(facts, &view, body, steps)?;
    rebuilt_inputs::validate(facts, &view, body, contract, steps)?;
    Ok(true)
}

fn source_view<'a>(
    facts: &'a Declarations,
    body: &crate::body::ir::Body,
    steps: &mut usize,
) -> Result<Option<crate::sema::crates::SourceOriginal<'a>>, &'static str> {
    use crate::body::ir::Owner;
    let view = match body.owner {
        Owner::AsyncBody { .. } => {
            let definition = crate::body::coroutines::original(facts, body)?;
            crate::sema::crates::source_original(facts, definition, steps)?
                .ok_or("source async original lost its actual deferred body")?
        }
        Owner::GeneratorBody { .. } => {
            let definition = crate::body::generators::original(facts, body)?.owner;
            crate::sema::crates::source_original(facts, definition, steps)?
                .ok_or("source resumable original lost its actual deferred body")?
        }
        Owner::Function { definition, .. } | Owner::Initializer { definition, .. } => {
            if !crate::sema::crates::is_source_original(facts, definition, steps)? {
                return Ok(None);
            }
            crate::sema::crates::source_original(facts, definition, steps)?
                .ok_or("source original cannot execute an absent required method")?
        }
        Owner::Closure { identity, .. } => {
            if !crate::sema::crates::is_source_closure_original(facts, identity, steps)? {
                return Ok(None);
            }
            crate::sema::crates::source_closure_original(facts, identity, steps)?
                .ok_or("source closure original cannot execute an absent closure body")?
        }
        Owner::AnonymousConstant => {
            let crate::resolve::body_origin::BodyOrigin::Imported(origin) = body.source else {
                return Err("source anonymous original lost its imported body origin");
            };
            if !crate::sema::crates::is_source_anonymous_original(facts, origin.id(), steps)? {
                return Ok(None);
            }
            crate::sema::crates::source_anonymous_original(facts, origin.id(), steps)?
                .ok_or("source anonymous original cannot execute an absent anonymous body")?
        }
        _ => return Err("source original requires its actual imported declaration owner"),
    };
    Ok(Some(view))
}

pub(crate) fn prove_original_types(
    facts: &mut Declarations,
    body: &crate::body::ir::Body,
    contract: &Contract,
    environment: &std::sync::Arc<crate::types::parameters::environment::Environment>,
) -> Result<Option<crate::body::regions::Proof>, &'static str> {
    let mut work = 0;
    let calls = source_view(facts, body, &mut work).and_then(|view| {
        view.map_or_else(
            || Ok(Vec::new()),
            |view| collect_call_results(facts, &view, body, &mut work),
        )
    });
    facts.body_work.canonical_steps = facts.body_work.canonical_steps.saturating_add(work);
    prove_types(facts, body, contract, environment, calls?)
}

pub(crate) fn prove_original_calls(
    facts: &mut Declarations,
    body: &crate::body::ir::Body,
    contract: &mut Contract,
    environment: &std::sync::Arc<crate::types::parameters::environment::Environment>,
) -> Result<(), String> {
    let mut work = 0;
    let pending = source_view(facts, body, &mut work).and_then(|view| {
        view.map(|view| collect_versioned_calls(facts, &view, body, &mut work))
            .transpose()
    });
    facts.body_work.canonical_steps = facts.body_work.canonical_steps.saturating_add(work);
    if let Some(pending) = pending? {
        prove_versioned_calls(facts, Arc::clone(environment), &pending, body, contract)?;
    }
    Ok(())
}

pub(crate) fn lazy_source_originals(report: &Report) -> bool {
    !crate::support::sealed::self_check()
        && report.package.source_client().is_some()
        && report.resolution.crates.as_deref().is_some_and(|imported| {
            let mut has_source = false;
            for artifact in imported.dependencies().artifacts() {
                if let Some(payload) = artifact.generic_payload() {
                    if matches!(payload.view(), crates::generics::PayloadView::Source(_)) {
                        has_source = true;
                    } else {
                        return false;
                    }
                }
            }
            has_source
        })
}

/// Defer ordinary imports. Generated originals must join the defining proof
/// batch before executable callers can ask for their frame storage.
pub(crate) fn build_resumable_originals(
    report: &Report,
    facts: &mut Declarations,
    scratch: &mut crate::body::promote::Scratch,
) -> Result<Option<Rc<ImportedOriginals>>, Error> {
    let Some(linkage) = facts.crates.as_deref() else {
        return Ok(None);
    };
    let count = facts
        .opaques
        .body_results
        .len()
        .saturating_add(facts.imported_resumables().count());
    let pay = |facts: &Declarations, work, bytes| {
        facts
            .pay_lowering_growth(work, bytes)
            .map_err(|e| report.body_optional_error(None, e))
    };
    pay(facts, count, count.saturating_mul(4 * size_of::<DefId>()))?;
    let mut definitions = facts
        .opaques
        .body_results
        .keys()
        .copied()
        .filter(|&definition| linkage.original_callable(definition).is_some())
        .chain(facts.imported_resumables().map(|body| body.owner))
        .collect::<Vec<_>>();
    if definitions.is_empty() {
        return Ok(None);
    }
    let count = definitions.len();
    pay(
        facts,
        count.saturating_mul(1 + count.ilog2() as usize),
        size_of::<ImportedOriginals>().saturating_add(
            count.saturating_mul(4 * (size_of::<Original>() + size_of::<BodyKey>())),
        ),
    )?;
    definitions.sort_unstable_by_key(|definition| definition.0);
    let mut originals = ImportedOriginals::default();
    for definition in definitions {
        let row = demand_source_target(
            report,
            facts,
            SourceTarget::Declaration(definition),
            scratch,
        )?;
        let source = row.template.body.source;
        match row.template.body.owner {
            crate::body::ir::Owner::AsyncBody { .. } => {
                crate::body::coroutines::original_template(facts, &row.template, &row.contract)
                    .map_err(|e| report.body_error(source, e))?;
            }
            crate::body::ir::Owner::GeneratorBody { .. } => {
                let body = crate::body::generators::original(facts, &row.template.body)
                    .map_err(|e| report.body_error(source, e))?;
                if body.owner != definition {
                    return Err(report.body_error(source, "imported resumable body changed owner"));
                }
            }
            _ => {
                return Err(
                    report.body_error(source, "imported resumable lost its actual original")
                );
            }
        }
        pay(
            facts,
            1,
            row.template
                .retained_bytes()
                .saturating_add(row.contract.retained_bytes()),
        )?;
        originals
            .retain(row)
            .map_err(|e| report.body_error(source, e))?;
        if facts
            .constant_work
            .template_bytes
            .saturating_add(originals.retained_bytes())
            > 64 * 1024 * 1024
        {
            return Err(report.body_error(
                source,
                "imported resumable originals exceed aggregate storage budget",
            ));
        }
    }
    Ok(Some(Rc::new(originals)))
}

pub(crate) fn build(
    report: &Report,
    facts: &mut Declarations,
    scratch: &mut crate::body::promote::Scratch,
) -> Result<Option<Rc<ImportedOriginals>>, Error> {
    let Some(imported) = report.resolution.crates.as_deref() else {
        return Ok(None);
    };
    if !imported
        .dependencies()
        .artifacts()
        .iter()
        .any(|a| a.generic_payload().is_some())
    {
        return Ok(None);
    }
    let catalog = imported
        .origin_catalog()
        .map_err(|e| report.body_optional_error(None, e))?
        .ok_or_else(|| {
            report.body_optional_error(None, "imported originals have no current catalog")
        })?;
    let (header_work, header_bound, _, _) = facts
        .crates
        .as_deref()
        .and_then(crate::sema::crates::Linkage::original_work)
        .ok_or_else(|| {
            report.body_optional_error(None, "imported originals lack completed header accounting")
        })?;
    if header_work > crates::MAX_COMPONENTS || header_bound > crates::MAX_BYTES {
        return Err(
            report.body_optional_error(None, "imported header accounting exceeds its budget")
        );
    }
    let mut originals = ImportedOriginals::default();
    let result = (|| {
        let available = (64_usize * 1024 * 1024).saturating_sub(facts.constant_work.template_bytes);
        for artifact in imported.dependencies().artifacts() {
            let Some(payload) = artifact.generic_payload() else {
                continue;
            };
            let context = Import {
                report,
                imported,
                catalog: &catalog,
                owner: artifact.identity(),
                payload,
            };
            if let crates::generics::PayloadView::Source(source) = payload.view() {
                decoded_bodies::append(
                    &context,
                    facts,
                    scratch,
                    &mut originals,
                    decoded_bodies::Allowance {
                        header_work,
                        header_bytes: header_bound,
                        templates: available,
                    },
                    source.descriptor().rows(),
                )?;
                continue;
            }
            let rows = payload
                .legacy_rows()
                .map_err(|e| report.body_optional_error(None, e))?;
            originals
                .prepare(rows, available)
                .map_err(|e| report.body_optional_error(None, e))?;
            for (function, raw) in rows.functions.iter().zip(&rows.originals) {
                let row = row(&context, facts, function, raw, scratch, &mut originals)?;
                let source = row.template.body.source;
                originals
                    .retain(row)
                    .map_err(|e| report.body_error(source, e))?;
            }
        }
        Ok::<_, Error>(())
    })();
    facts.body_work.canonical_steps = facts
        .body_work
        .canonical_steps
        .saturating_add(originals.steps());
    result?;
    Ok(Some(Rc::new(originals)))
}
use std::sync::Arc;

struct Import<'a> {
    report: &'a Report,
    imported: &'a crate::resolve::crates::Imported,
    catalog: &'a crate::resolve::body_origin::Catalog,
    owner: &'a crates::CrateIdentity,
    payload: &'a crates::generics::Payload,
}
fn row(
    context: &Import<'_>,
    facts: &mut Declarations,
    function: &crates::generics::Function,
    original: &crates::generics::Original,
    scratch: &mut crate::body::promote::Scratch,
    originals: &mut ImportedOriginals,
) -> Result<Original, Error> {
    let report = context.report;
    let definition = context
        .imported
        .generic_definition(context.owner, function.declaration)
        .map_err(|e| report.body_optional_error(None, e))?;
    let header = facts
        .function_header(definition)
        .map_err(|e| report.body_optional_error(None, e))?
        .ok_or_else(|| {
            report.body_optional_error(None, "missing imported original declaration header")
        })?;
    let environment = header
        .environment
        .cloned()
        .ok_or_else(|| report.body_optional_error(None, "missing imported original environment"))?;
    let source = header
        .body
        .ok_or_else(|| report.body_optional_error(None, "imported original body is absent"))?;
    let signature = header.signature;
    let types = facts
        .crates
        .as_ref()
        .ok_or_else(|| report.body_error(source, "missing imported original linkage"))?
        .original_types(context.owner)
        .map_err(|e| report.body_error(source, e))?;
    let operations = operations::Context {
        imported: context.imported,
        catalog: context.catalog,
        owner: context.owner,
        types,
        linkage: facts
            .crates
            .as_ref()
            .ok_or_else(|| report.body_error(source, "missing imported linkage"))?,
    };
    let mut body = operations::build(
        &operations,
        original,
        definition,
        signature,
        function.constant,
        originals,
    )
    .map_err(|e| report.body_error(source, e))?;
    let input = interface_goals::build(facts, context.payload, function, &body, originals)
        .map_err(|e| report.body_error(source, e))?;
    // Scoped destruction is computed from the exact declaration assumptions.
    let needed = crate::types::destruction::NeedsDrop::new(
        facts.destructors.implementations().iter().map(|i| i.item),
    );
    let destruction = crate::body::drops::requirements(
        facts,
        &body,
        &mut needed.scoped(Arc::clone(&environment)),
    )
    .map_err(|e| report.body_error(source, e))?;
    crate::body::promote::instance_reusing(report, facts, &mut body, &destruction, scratch)?;
    crate::body::constants::eligibility_charged(report, facts, &body)?;
    let template = Template {
        body,
        destruction,
        environment,
    };
    Ok(Original {
        template,
        contract: input,
    })
}
