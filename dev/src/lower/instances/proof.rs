//! Orchestrate append-only body proofs without retaining semantic borrows across demand.
mod asyncproof;
#[cfg(test)]
#[path = "../../../tests/invariants/exposure_stages.rs"]
mod exposure_stages;
mod forwarding;
mod origins;
#[cfg(test)]
#[path = "../../../tests/invariants/resumeverify.rs"]
mod resumeverify;
#[cfg(test)]
mod tests;
use crate::{
    body::{
        drops,
        ir::{Body, Program},
        regions::Contract,
    },
    borrow::{
        self,
        destruction::{dependencies::Dependencies, glue},
        incremental, templates,
    },
    sema::{self, model::Declarations},
    types::{instance::Instance, outlives::QueryCache},
};

pub(super) struct Builder {
    program: Program,
    bodies: Vec<incremental::Proved>,
    /// The originals' exact proof reservation; later proofs are demanded.
    originals: usize,
    queries: QueryCache,
    verifier: incremental::Verifier,
    recipes: Option<glue::Cache>,
    dependencies: Dependencies,
    adapters: bool,
    forwarding: crate::support::hash::HashMap<usize, forwarding::Bridge>,
    original_regions: Option<crate::support::hash::HashMap<crate::body::ir::BodyKey, RegionProof>>,
    future_store: Option<crate::types::arena::Identity>,
}
// Pending destruction retains a source or imported proof site inline.
#[cfg(test)]
const _: [(); 1816] = [(); size_of::<Builder>()];

enum RegionProof {
    Ordinary(borrow::regions::Body),
    Parent(borrow::regions::Retained),
}
pub(super) enum Staged {
    Ordinary(Box<incremental::PairedProved>),
    Parent(incremental::OwnedParent),
}
impl Staged {
    pub(super) fn body(&self) -> &Body {
        match self {
            Self::Ordinary(p) => p.body(),
            Self::Parent(p) => p.body(),
        }
    }
    pub(super) fn paired(&self) -> &incremental::PairedProved {
        match self {
            Self::Ordinary(p) => p,
            Self::Parent(p) => p.paired(),
        }
    }
}
enum Original<'a> {
    Ordinary(&'a crate::resolve::expansion::Report),
    Factory(&'a crate::body::factories::Permit),
    Adapter(usize, &'a crate::body::adapters::Template),
}
impl<'a> Original<'a> {
    fn defining_report(
        &self,
        facts: &Declarations,
        body: &Body,
        input: &Contract,
        cleanup: bool,
    ) -> Option<&'a crate::resolve::expansion::Report> {
        let Self::Ordinary(report) = self else {
            return None;
        };
        (facts.source_bindings.is_some()
            && (body.const_context || input.requires_defining_cleanup_preparation())
            && body.instance.is_none()
            && matches!(
                body.owner,
                crate::body::ir::Owner::Function {
                    execution: None,
                    ..
                }
            )
            && cleanup)
            .then_some(*report)
    }
}
#[derive(Default)]
pub(super) struct FutureCleanup {
    pub types: Vec<crate::types::TypeId>,
}
#[derive(Default)]
pub(super) struct CleanupCalls {
    pub ordinary: Vec<Instance>,
    pub futures: Option<Box<FutureCleanup>>,
}
/// Make room for one more element. A full container that a demanded body
/// grows adds slots for as many bodies as were demanded so far, so the first
/// demanded body never doubles the originals' exact reservation and demanded
/// growth stays proportional to demanded bodies; other growth doubles as usual.
fn reserve<T>(values: &mut Vec<T>, demanded: Option<usize>) -> Result<(), &'static str> {
    match demanded {
        Some(count) if values.len() == values.capacity() => values.try_reserve_exact(count.max(4)),
        _ => values.try_reserve(1),
    }
    .map_err(|_| "proof assembly allocation failed")
}
/// A container that grew from `before` to `after` slots pays the added
/// slots' actual bytes and one unit per element it moved. Growth driven by a
/// demanded instance, adapter or factory pays the demand budget, whose fixed
/// cap bounds instantiation by output as rustc's limits do. Any other growth
/// is originals-proportional and pays lowering's input-graph account.
fn pay_growth<T>(
    facts: &mut Declarations,
    demand: Option<&mut usize>,
    length: usize,
    (before, after): (usize, usize),
) -> Result<(), &'static str> {
    let added = after.saturating_sub(before);
    if added == 0 {
        return Ok(());
    }
    let bytes = added.saturating_mul(size_of::<T>());
    let Some(budget) = demand else {
        return facts.pay_lowering_growth(length, bytes);
    };
    facts.body_work.canonical_steps = facts.body_work.canonical_steps.saturating_add(length);
    *budget = budget.saturating_add(bytes);
    if *budget > super::demand::BODY_BYTES {
        return Err(super::demand::BODIES_EXCEEDED);
    }
    Ok(())
}
fn factory_requirements(
    facts: &Declarations,
    body: &mut Body,
    permit: &crate::body::factories::Permit,
) -> Result<drops::Requirements, &'static str> {
    use crate::{body::ir::Owner, types::future::Operation};
    let custom = facts
        .destructors
        .implementations()
        .iter()
        .map(|entry| entry.item);
    let mut query = if permit.future().is_some()
        && matches!(body.owner, Owner::FutureEntry { key, .. } if key.operation == Operation::Poll)
    {
        let mut query = crate::types::destruction::NeedsDrop::sparse_ordinary(custom);
        drops::settle_cleanup_free_children(facts, body, &mut query)?;
        query
    } else if permit.generator().is_some() {
        let mut query = crate::types::destruction::NeedsDrop::sparse_ordinary(custom);
        drops::values::refine_generated_children(facts, body, &mut query)?;
        query
    } else if let crate::body::factories::Permit::Lending(lending) = permit {
        let mut query = crate::types::destruction::NeedsDrop::sparse_ordinary(custom);
        crate::body::lending::record_factory_values(facts, body, lending, &mut query)?;
        query
    } else {
        crate::types::destruction::NeedsDrop::new(custom)
    };
    drops::requirements(facts, body, &mut query)
}

impl Builder {
    pub(super) fn append_selected_template(
        &mut self,
        report: &crate::resolve::expansion::Report,
        facts: &mut Declarations,
        retained: templates::Retained,
        original: crate::body::transported_originals::Original,
        prepared: &Contract,
    ) -> Result<templates::Retained, crate::resolve::package::Error> {
        self.append_template_with(report, facts, retained, original, prepared, false)
    }
    pub(super) fn append_synthesized_template(
        &mut self,
        report: &crate::resolve::expansion::Report,
        facts: &mut Declarations,
        retained: templates::Retained,
        original: crate::body::transported_originals::Original,
        prepared: &Contract,
    ) -> Result<templates::Retained, crate::resolve::package::Error> {
        self.append_template_with(report, facts, retained, original, prepared, true)
    }
    fn append_template_with(
        &mut self,
        report: &crate::resolve::expansion::Report,
        facts: &mut Declarations,
        retained: templates::Retained,
        original: crate::body::transported_originals::Original,
        prepared: &Contract,
        synthesized: bool,
    ) -> Result<templates::Retained, crate::resolve::package::Error> {
        let custom = facts
            .destructors
            .implementations()
            .iter()
            .map(|implementation| implementation.item)
            .collect::<Vec<_>>();
        let mut queries = std::mem::take(&mut self.queries).attach(
            &facts.types,
            &facts.lifetimes.nominal_requirements,
            &facts.lifetimes.callables,
        );
        let regions = if synthesized {
            borrow::regions::check_one(
                &facts.types,
                &facts.lifetimes.variances,
                &mut queries,
                prepared,
                &original.template().body,
            )
        } else {
            borrow::regions::check_one_imported(
                &facts.types,
                &facts.lifetimes.variances,
                &mut queries,
                prepared,
                &original.template().body,
            )
        };
        self.queries = queries.into_cache();
        let mut regions = regions.map_err(|e| super::diagnostic(report, e.source, e.message))?;
        let loans = crate::pipeline::cdrop::selected(
            report,
            facts,
            original.template(),
            prepared,
            &mut regions,
            &custom,
            !synthesized,
        )
        .map_err(|message| {
            super::diagnostic(
                report,
                Some(original.template().body.source.into()),
                message,
            )
        })?;
        let result = if synthesized {
            retained.append_synthesized(original, prepared, &facts.types, regions, loans)
        } else {
            retained.append(original, prepared, &facts.types, regions, loans)
        };
        result.map_err(|e| super::diagnostic(report, e.node, e.message))
    }
    pub(super) fn append_original<C: super::staged_originals::Collect>(
        &mut self,
        report: &crate::resolve::expansion::Report,
        facts: &mut Declarations,
        originals: &mut super::staged_originals::Context<'_, '_, '_, C>,
        staged: Staged,
        input: &Contract,
    ) -> Result<usize, crate::resolve::package::Error> {
        let error = |message: &str| report.body_error(input.source, message);
        facts.body_work.canonical_steps = facts.body_work.canonical_steps.saturating_add(1);
        let body = staged.body();
        let signature = match body.owner {
            crate::body::ir::Owner::Function {
                signature,
                execution,
                ..
            }
            | crate::body::ir::Owner::Closure {
                signature,
                execution,
                ..
            } => Some(execution.unwrap_or(signature)),
            _ => None,
        };
        if !std::ptr::eq(staged.paired().input(), input)
            || body.instance.is_some()
            || body.key() != input.key
            || body.source != input.source
            || input.signature != signature
        {
            return Err(error(
                "completed original changed its exact retained input or owner",
            ));
        }
        let proved = match staged {
            Staged::Ordinary(proved) => (*proved).into_proved(),
            Staged::Parent(parent) => parent.into_proved().map_err(|(_, e)| error(e))?,
        };
        let index = self
            .append_proved(facts, proved)
            .map_err(|e| super::diagnostic(report, e.node, e.message))?;
        originals
            .collector
            .original(facts, &self.bodies[index], input)?;
        Ok(index)
    }

    pub(super) fn push_original<C: super::staged_originals::Collect>(
        &mut self,
        report: &crate::resolve::expansion::Report,
        facts: &mut Declarations,
        originals: &mut super::staged_originals::Context<'_, '_, '_, C>,
        (body, requirements): (Body, Option<drops::Requirements>),
        input: &Contract,
    ) -> Result<usize, crate::resolve::package::Error> {
        let index = self
            .push(report, facts, originals.checked, body, input, requirements)
            .map_err(|e| super::diagnostic(report, e.node, e.message))?;
        let proved = &self.bodies[index];
        originals.collector.original(facts, proved, input)?;
        Ok(index)
    }

    pub(super) fn new<'report>(
        report: &'report crate::resolve::expansion::Report,
        facts: &Declarations,
        mut program: Program,
    ) -> Result<(Self, origins::Originals<'report>), &'static str> {
        let ordinary = origins::Originals::take(report, facts, &mut program)?;
        // Whole-program region tables exist only for body inspection views;
        // proofs and lowering read the per-body contracts instead.
        program.region_equalities = Vec::new();
        program.coercions = Vec::new();
        program.outlives = Vec::new();
        program.body_regions = Vec::new();
        let methods = program.drops.as_ref().map(|d| d.methods.as_slice());
        let recipes = methods.map(glue::Cache::new).transpose()?;
        let verifier = incremental::Verifier::new(methods)?;
        // One proof slot per original is originals-proportional lowering
        // storage, reserved exactly and paid at its actual slots.
        let mut proofs = Vec::new();
        proofs
            .try_reserve_exact(ordinary.bodies().len())
            .map_err(|_| "proof assembly allocation failed")?;
        facts.pay_lowering_growth(0, crate::support::retained::vector(&proofs))?;
        Ok((
            Self {
                program,
                originals: proofs.capacity(),
                bodies: proofs,
                queries: QueryCache::default(),
                verifier,
                recipes,
                dependencies: Dependencies::default(),
                adapters: false,
                forwarding: crate::support::hash::HashMap::default(),
                original_regions: None,
                future_store: None,
            },
            ordinary,
        ))
    }
    pub(super) fn bind_future_store(
        &mut self,
        facts: &Declarations,
        templates: &templates::Checked<'_>,
    ) -> Result<(), &'static str> {
        if !self.bodies.is_empty() || self.future_store.is_some() {
            return Err("future builder must bind its actual source arena before proved append");
        }
        if let Some(arena) = templates.existing_future_store(&facts.types)? {
            facts.charge_caller_inputs(1, size_of::<Self>())?;
            self.future_store = Some(arena.clone());
        }
        Ok(())
    }
    pub(super) fn require_current_store(
        &self,
        types: &crate::types::Store,
    ) -> Result<(), &'static str> {
        if self
            .future_store
            .as_ref()
            .is_some_and(|arena| !types.has_identity(arena))
        {
            return Err("future builder belongs to another actual type store");
        }
        Ok(())
    }

    pub(super) fn future_caller(
        &self,
        types: &crate::types::Store,
        index: usize,
        request: super::dependencies::FutureDemand,
    ) -> Result<incremental::FutureCaller<'_>, &'static str> {
        self.require_current_store(types)?;
        let arena = self
            .future_store
            .as_ref()
            .ok_or("future caller requires its actual completed source arena")?;
        self.bodies
            .get(index)
            .ok_or("future caller has no actual proved body")?
            .future_caller(types, arena, request.site, request.instance)
    }
    pub(super) fn body(&self, index: usize) -> Result<&Body, &'static str> {
        self.bodies
            .get(index)
            .map(incremental::Proved::body)
            .ok_or("missing proved instance body")
    }
    pub(super) const fn has_adapters(&self) -> bool {
        self.adapters
    }
    pub(super) fn prepare_original_regions(
        &mut self,
        facts: &mut Declarations,
        inputs: &crate::support::hash::HashMap<crate::body::ir::BodyKey, Contract>,
        bodies: &[Body],
    ) -> Result<(), borrow::Error> {
        if !bodies.iter().any(|body| {
            inputs
                .get(&body.key())
                .is_some_and(|input| input.output.is_some())
        }) {
            return Ok(());
        }
        let sources: crate::support::hash::HashSet<_> = bodies
            .iter()
            .filter_map(|body| {
                inputs
                    .get(&body.key())
                    .and_then(|input| input.output.as_ref())
                    .map(|link| [body.source, link.parent])
            })
            .flatten()
            .collect();
        let bodies: Vec<_> = bodies
            .iter()
            .filter(|body| sources.contains(&body.source))
            .collect();
        for body in &bodies {
            let input = inputs.get(&body.key()).ok_or_else(|| borrow::Error {
                moved: None,
                node: Some(body.source.into()),
                message: "missing original output contract".into(),
            })?;
            input
                .prepare_outlives(&mut facts.types, &mut facts.lifetimes.nominal_requirements)
                .map_err(|message| borrow::Error {
                    moved: None,
                    node: Some(body.source.into()),
                    message: message.into(),
                })?;
        }
        let contracts = crate::body::regions::Contracts {
            bodies: Vec::new(),
            callables: &facts.lifetimes.callables,
            nominal_requirements: &facts.lifetimes.nominal_requirements,
        };
        let regions = borrow::regions::check_nested_bodies(
            &facts.types,
            &facts.lifetimes.variances,
            &contracts,
            bodies.iter().map(|&body| {
                inputs
                    .get(&body.key())
                    .map(|input| (input, body))
                    .ok_or_else(|| borrow::regions::Error {
                        source: Some(body.source.into()),
                        message: "missing original output contract".into(),
                    })
            }),
        )
        .map_err(|e| borrow::Error {
            moved: None,
            node: e.source,
            message: e.message,
        })?;
        let mut retained = crate::support::hash::HashMap::with_capacity_and_hasher(
            regions.bodies.len(),
            crate::support::hash::BuildFxHasher::default(),
        );
        for proof in regions.bodies {
            if retained
                .insert(proof.key, RegionProof::Ordinary(proof))
                .is_some()
            {
                return Err(borrow::Error {
                    moved: None,
                    node: None,
                    message: "duplicate original region proof".into(),
                });
            }
        }
        self.original_regions = Some(retained);
        Ok(())
    }
    pub(super) fn prepare_parent_regions(
        &mut self,
        facts: &mut Declarations,
        inputs: &crate::support::hash::HashMap<crate::body::ir::BodyKey, std::sync::Arc<Contract>>,
        bodies: &[Body],
    ) -> Result<(), borrow::Error> {
        let error = |message: &str| borrow::Error {
            moved: None,
            node: None,
            message: message.into(),
        };
        for body in bodies {
            inputs
                .get(&body.key())
                .ok_or_else(|| error("conditional group lost its contract"))?
                .prepare_outlives(&mut facts.types, &mut facts.lifetimes.nominal_requirements)
                .map_err(error)?;
        }
        let contracts = crate::body::regions::Contracts {
            bodies: Vec::new(),
            callables: &facts.lifetimes.callables,
            nominal_requirements: &facts.lifetimes.nominal_requirements,
        };
        let pairs = bodies
            .iter()
            .map(|body| {
                inputs
                    .get(&body.key())
                    .map(|input| (std::sync::Arc::clone(input), body))
                    .ok_or_else(|| error("conditional group lost its contract"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let retained = borrow::regions::check_retained_group(
            &facts.types,
            &facts.lifetimes.variances,
            &contracts,
            pairs,
        )
        .map_err(|e| borrow::Error {
            moved: None,
            node: e.source,
            message: e.message,
        })?;
        self.original_regions = Some(
            retained
                .into_iter()
                .map(|proof| (proof.input().key, RegionProof::Parent(proof)))
                .collect(),
        );
        Ok(())
    }
    pub(super) fn stage_parent(
        &mut self,
        facts: &mut Declarations,
        templates: &templates::Checked<'_>,
        (body, requirements): (Body, Option<drops::Requirements>),
        pending: Option<crate::body::conditional_inputs::Pending>,
    ) -> Result<Staged, borrow::Error> {
        let source = body.source;
        let retained = self
            .original_regions
            .as_mut()
            .and_then(|r| r.remove(&body.key()))
            .ok_or_else(|| borrow::Error {
                moved: None,
                node: Some(source.into()),
                message: "missing paired conditional region proof".into(),
            })?;
        let RegionProof::Parent(retained) = retained else {
            return Err(borrow::Error {
                moved: None,
                node: Some(source.into()),
                message: "conditional parent has an ordinary region cache row".into(),
            });
        };
        let history_gap =
            origins::parent_history_gap(facts, &body, retained.input(), requirements.as_ref())?;
        let owned_cleanup = self.program.drops.is_some();
        let mut catalog = owned_cleanup
            .then(|| self.recipes.take())
            .flatten()
            .map(|cache| cache.attach(&facts.types, &facts.aggregates, &facts.members));
        let mut environment = borrow::Environment {
            types: &facts.types,
            definitions: &facts.aggregates,
            derives: &facts.derives,
            source_copy: facts.uses_source_copy(),
            copies: &mut facts.copies,
        };
        let proved = match pending {
            Some(pending) => self
                .verifier
                .prove_parent(
                    &mut environment,
                    templates,
                    retained,
                    body,
                    (pending, &mut facts.body_work.canonical_steps),
                    catalog.as_mut(),
                )
                .map(Staged::Parent),
            None => self
                .verifier
                .prove_paired(
                    &mut environment,
                    templates,
                    retained,
                    body,
                    catalog.as_mut(),
                )
                .map(|proved| Staged::Ordinary(Box::new(proved))),
        };
        if owned_cleanup {
            self.recipes = catalog.map(glue::Catalog::into_cache);
        }
        let proved = proved?;
        if history_gap {
            return Err(borrow::Error {
                moved: None,
                node: Some(source.into()),
                message: "const conditional parent value-history qualification is not implemented"
                    .into(),
            });
        }
        self.retain_row(facts, requirements, None)
            .map_err(|message| borrow::Error {
                moved: None,
                node: Some(source.into()),
                message: message.into(),
            })?;
        Ok(proved)
    }
    pub(super) fn append_proved(
        &mut self,
        facts: &mut Declarations,
        mut proof: incremental::Proved,
    ) -> Result<usize, borrow::Error> {
        self.require_current_store(&facts.types)
            .map_err(|message| borrow::Error {
                moved: None,
                node: Some(proof.body().source.into()),
                message: message.into(),
            })?;
        proof
            .resolve_callables(&mut facts.types, None)
            .map_err(|message| borrow::Error {
                moved: None,
                node: Some(proof.body().source.into()),
                message: message.into(),
            })?;
        self.adapters |= proof
            .body()
            .closure_calls
            .as_deref()
            .is_some_and(crate::body::invocation_entries::Entries::has_adapters);
        let source = proof.body().source;
        self.retain_proof(facts, proof, None)
            .map_err(|message| borrow::Error {
                moved: None,
                node: Some(source.into()),
                message: message.into(),
            })
    }
    pub(super) fn push(
        &mut self,
        report: &crate::resolve::expansion::Report,
        facts: &mut Declarations,
        templates: &templates::Checked<'_>,
        body: Body,
        input: &Contract,
        requirements: Option<drops::Requirements>,
    ) -> Result<usize, borrow::Error> {
        self.push_inner(
            facts,
            templates,
            body,
            input,
            requirements,
            (Original::Ordinary(report), None),
        )
    }
    /// Push a demanded instance; its proof and row growth pay `demand`.
    pub(super) fn push_instance(
        &mut self,
        report: &crate::resolve::expansion::Report,
        facts: &mut Declarations,
        templates: &templates::Checked<'_>,
        (body, input): (Body, &Contract),
        requirements: Option<drops::Requirements>,
        demand: &mut usize,
    ) -> Result<usize, borrow::Error> {
        self.push_inner(
            facts,
            templates,
            body,
            input,
            requirements,
            (Original::Ordinary(report), Some(demand)),
        )
    }
    pub(super) fn push_future_factory(
        &mut self,
        facts: &mut Declarations,
        templates: &templates::Checked<'_>,
        prepared: crate::body::coroutines::Constructed,
        budget: &mut usize,
    ) -> Result<usize, borrow::Error> {
        let error = |message: &str| borrow::Error {
            moved: None,
            node: Some(prepared.body.source.into()),
            message: message.into(),
        };
        facts
            .charge_caller_inputs(1, size_of::<crate::body::coroutines::Permit>())
            .map_err(error)?;
        // A direct child call can first demand the public Pin and Poll types
        // under their entry signature's binder, separately from its CFG types.
        crate::body::instantiate::prepare_signature(facts, prepared.body.owner).map_err(error)?;
        self.push_validated_factory(
            facts,
            templates,
            prepared.body,
            &prepared.contract,
            budget,
            crate::body::factories::Permit::Future(Box::new(prepared.permit)),
        )
    }
    pub(super) fn push_factory(
        &mut self,
        facts: &mut Declarations,
        templates: &templates::Checked<'_>,
        selected: crate::sema::primitive_methods::Selected,
        body: Body,
        input: &Contract,
        budget: &mut usize,
    ) -> Result<usize, borrow::Error> {
        let permit = crate::body::primitive_methods::validate(facts, selected, &body, input)
            .map_err(|message| borrow::Error {
                moved: None,
                node: Some(body.source.into()),
                message: message.into(),
            })?;
        self.push_validated_factory(
            facts,
            templates,
            body,
            input,
            budget,
            crate::body::factories::Permit::Primitive(permit),
        )
    }
    pub(super) fn push_generator_factory(
        &mut self,
        facts: &mut Declarations,
        templates: &templates::Checked<'_>,
        prepared: crate::body::generators::Constructed,
        budget: &mut usize,
    ) -> Result<usize, borrow::Error> {
        self.push_validated_factory(
            facts,
            templates,
            prepared.body,
            &prepared.contract,
            budget,
            crate::body::factories::Permit::Generator(Box::new(prepared.permit)),
        )
    }
    pub(super) fn push_fn_pointer_factory(
        &mut self,
        facts: &mut Declarations,
        templates: &templates::Checked<'_>,
        selected: crate::sema::compiler_items::pointers::Address,
        body: Body,
        input: &Contract,
        budget: &mut usize,
    ) -> Result<usize, borrow::Error> {
        let permit =
            crate::body::pointers::validate(facts, selected, &body, input).map_err(|message| {
                borrow::Error {
                    moved: None,
                    node: Some(body.source.into()),
                    message: message.into(),
                }
            })?;
        self.push_validated_factory(
            facts,
            templates,
            body,
            input,
            budget,
            crate::body::factories::Permit::FunctionPointer(permit),
        )
    }
    pub(super) fn push_clone_factory(
        &mut self,
        facts: &mut Declarations,
        templates: &templates::Checked<'_>,
        selected: crate::sema::compiler_items::clone_shims::Shim,
        body: Body,
        input: &Contract,
        budget: &mut usize,
    ) -> Result<usize, borrow::Error> {
        let permit = crate::body::clone_shims::validate(facts, selected, &body, input).map_err(
            |message| borrow::Error {
                moved: None,
                node: Some(body.source.into()),
                message: message.into(),
            },
        )?;
        self.push_validated_factory(
            facts,
            templates,
            body,
            input,
            budget,
            crate::body::factories::Permit::Clone(permit),
        )
    }
    pub(super) fn push_lending_factory(
        &mut self,
        facts: &mut Declarations,
        templates: &templates::Checked<'_>,
        selected: crate::sema::lending_methods::Method,
        mut body: Body,
        mut input: Contract,
        budget: &mut usize,
    ) -> Result<usize, borrow::Error> {
        let source = body.source;
        let error = |message: &str| borrow::Error {
            moved: None,
            node: Some(source.into()),
            message: message.into(),
        };
        let permit =
            crate::body::lending::validate(facts, selected, &body, &input).map_err(error)?;
        // The graph is now immutable. Ordinary captured-entry selection only
        // adds its own lifetime debts and selected execution metadata.
        crate::body::invocation_entries::select(facts, &mut body, &mut input).map_err(error)?;
        self.push_validated_factory(
            facts,
            templates,
            body,
            &input,
            budget,
            crate::body::factories::Permit::Lending(permit),
        )
    }
    fn push_validated_factory(
        &mut self,
        facts: &mut Declarations,
        templates: &templates::Checked<'_>,
        mut body: Body,
        input: &Contract,
        budget: &mut usize,
        permit: crate::body::factories::Permit,
    ) -> Result<usize, borrow::Error> {
        // Source mode needs this exact generated body's Copy/cleanup decisions;
        // its compiler permit is not physical Copy or caller-scope permission.
        let prepared = if facts.uses_source_copy() {
            let mut prepared = input.clone();
            match permit.future() {
                Some(future) => crate::body::copy_requirements::prepare_generated(
                    facts,
                    &body,
                    &mut prepared,
                    future,
                ),
                None => crate::body::copy_requirements::prepare(facts, &body, &mut prepared),
            }
            .map_err(|message| borrow::Error {
                moved: None,
                node: Some(body.source.into()),
                message,
            })?;
            *budget = budget.saturating_add(
                prepared
                    .retained_bytes()
                    .saturating_sub(input.retained_bytes()),
            );
            if *budget > super::demand::BODY_BYTES {
                return Err(borrow::Error {
                    moved: None,
                    node: Some(body.source.into()),
                    message: "factory source contracts exceed their retained instance budget"
                        .into(),
                });
            }
            Some(prepared)
        } else {
            None
        };
        let input = prepared.as_ref().unwrap_or(input);
        let requirements =
            factory_requirements(facts, &mut body, &permit).map_err(|message| borrow::Error {
                moved: None,
                node: Some(body.source.into()),
                message: message.into(),
            })?;
        self.prepay_forwarding(facts, budget, body.source)?;
        let index = self.push_inner(
            facts,
            templates,
            body,
            input,
            Some(requirements),
            (Original::Factory(&permit), Some(budget)),
        )?;
        self.forwarding
            .insert(index, forwarding::Bridge::Factory(permit));
        Ok(index)
    }
    pub(super) fn push_adapter(
        &mut self,
        report: &crate::resolve::expansion::Report,
        facts: &mut Declarations,
        templates: &templates::Checked<'_>,
        source: usize,
        mut prepared: crate::body::adapters::Prepared,
        budget: &mut usize,
    ) -> Result<usize, borrow::Error> {
        let error = |message: &str| borrow::Error {
            moved: None,
            node: Some(prepared.body.source.into()),
            message: message.into(),
        };
        prepared
            .template
            .validate(
                &facts.types,
                self.body(source).map_err(error)?,
                &prepared.body,
            )
            .map_err(error)?;
        prepared
            .template
            .validate_contract(&facts.types, &prepared.input)
            .map_err(error)?;
        // One adapter visits only its own types. A dense query would initialize
        // a slot for every type in the entire session on its first demand.
        let mut query = crate::types::destruction::NeedsDrop::sparse_ordinary(
            facts
                .destructors
                .implementations()
                .iter()
                .map(|implementation| implementation.item),
        );
        let requirements = crate::body::drops::requirements(facts, &prepared.body, &mut query)
            .map_err(|message| borrow::Error {
                moved: None,
                node: Some(prepared.body.source.into()),
                message: message.into(),
            })?;
        crate::body::promote::instance(report, facts, &mut prepared.body, &requirements).map_err(
            |error| borrow::Error {
                moved: None,
                node: Some(prepared.body.source.into()),
                message: error.to_string(),
            },
        )?;
        self.prepay_forwarding(facts, budget, prepared.body.source)?;
        let index = self.push_inner(
            facts,
            templates,
            prepared.body,
            &prepared.input,
            Some(requirements),
            (Original::Adapter(source, &prepared.template), Some(budget)),
        )?;
        self.forwarding
            .insert(index, forwarding::Bridge::Adapter(source));
        Ok(index)
    }
    fn push_inner(
        &mut self,
        facts: &mut Declarations,
        templates: &templates::Checked<'_>,
        body: Body,
        input: &Contract,
        requirements: Option<drops::Requirements>,
        (original, demand): (Original<'_>, Option<&mut usize>),
    ) -> Result<usize, borrow::Error> {
        self.require_current_store(&facts.types)
            .map_err(|message| borrow::Error {
                moved: None,
                node: Some(body.source.into()),
                message: message.into(),
            })?;
        let contract = self.regions(facts, &body, input)?;
        if let Some(report) = original.defining_report(facts, &body, input, self.recipes.is_some())
        {
            let mut proof = crate::pipeline::cdrop::ordinary(
                report,
                facts,
                body,
                (input, requirements.as_ref()),
                contract,
                &mut self.verifier,
                &mut self.recipes,
            )?;
            proof
                .resolve_callables(&mut facts.types, None)
                .map_err(|message| borrow::Error {
                    moved: None,
                    node: Some(input.source.into()),
                    message: message.into(),
                })?;
            return self.retain(facts, (proof, requirements), input, demand);
        }
        let owned_cleanup = self.program.drops.is_some();
        let mut catalog = owned_cleanup
            .then(|| self.recipes.take())
            .flatten()
            .map(|cache| cache.attach(&facts.types, &facts.aggregates, &facts.members));
        let mut environment = borrow::Environment {
            types: &facts.types,
            definitions: &facts.aggregates,
            derives: &facts.derives,
            source_copy: facts.uses_source_copy(),
            copies: &mut facts.copies,
        };
        let fold_constructors = matches!(original, Original::Ordinary(_));
        let proof = match original {
            Original::Adapter(index, template) => {
                let source = self.bodies.get(index).ok_or_else(|| borrow::Error {
                    moved: None,
                    node: Some(input.source.into()),
                    message: "receiver adapter has no proved original source".into(),
                })?;
                self.verifier.prove_adapter(
                    &mut environment,
                    templates,
                    &contract,
                    body,
                    catalog.as_mut(),
                    (source, template),
                )
            }
            ordinary => {
                let factory = if let Original::Factory(permit) = ordinary {
                    Some(permit)
                } else {
                    None
                };
                self.verifier.prove(
                    &mut environment,
                    templates,
                    &contract,
                    body,
                    catalog.as_mut(),
                    factory,
                )
            }
        };
        if owned_cleanup {
            self.recipes = catalog.map(glue::Catalog::into_cache);
        }
        let mut proof = proof?;
        let members = &facts.members;
        let is_constructor = |item: crate::types::ItemId| {
            members
                .constructor(crate::resolve::model::DefId(item.0))
                .is_some()
        };
        let constructor_caller = fold_constructors.then_some(incremental::NativeCaller {
            is_constructor: &is_constructor,
            proof: &contract,
        });
        proof
            .resolve_callables(&mut facts.types, constructor_caller)
            .map_err(|message| borrow::Error {
                moved: None,
                node: Some(input.source.into()),
                message: message.into(),
            })?;
        self.adapters |= proof
            .body()
            .closure_calls
            .as_deref()
            .is_some_and(crate::body::invocation_entries::Entries::has_adapters);
        self.retain(facts, (proof, requirements), input, demand)
    }
    /// Append a proof and its pending row, paying both containers' growth.
    fn retain(
        &mut self,
        facts: &mut Declarations,
        (proof, requirements): (incremental::Proved, Option<drops::Requirements>),
        input: &Contract,
        mut demand: Option<&mut usize>,
    ) -> Result<usize, borrow::Error> {
        let error = |message: &str| borrow::Error {
            moved: None,
            node: Some(input.source.into()),
            message: message.into(),
        };
        let index = self
            .retain_proof(facts, proof, demand.as_deref_mut())
            .map_err(error)?;
        self.retain_row(facts, requirements, demand)
            .map_err(error)?;
        Ok(index)
    }
    /// Proofs of demanded instances, adapters and factories grow past the
    /// originals' reservation with instantiation, not input, and pay
    /// `demand`. Each capacity change pays its actual added slots before the
    /// proof moves in.
    fn retain_proof(
        &mut self,
        facts: &mut Declarations,
        proof: incremental::Proved,
        demand: Option<&mut usize>,
    ) -> Result<usize, &'static str> {
        let index = self.bodies.len();
        let before = self.bodies.capacity();
        let demanded = demand.is_some().then(|| self.demanded().saturating_add(1));
        reserve(&mut self.bodies, demanded)?;
        let after = self.bodies.capacity();
        pay_growth::<incremental::Proved>(facts, demand, index, (before, after))?;
        self.bodies.push(proof);
        Ok(index)
    }
    /// Proofs appended so far, originals first.
    pub(super) fn proved(&self) -> usize {
        self.bodies.len()
    }
    /// Proofs retained after the originals' exact reservation.
    fn demanded(&self) -> usize {
        self.bodies.len().saturating_sub(self.originals)
    }
    /// Pending cleanup rows pushed back beyond `Originals::take`'s exact
    /// reservation pay their actual added slots the same way.
    fn retain_row(
        &mut self,
        facts: &mut Declarations,
        requirements: Option<drops::Requirements>,
        demand: Option<&mut usize>,
    ) -> Result<(), &'static str> {
        // The proof this row belongs to is already counted.
        let demanded = demand.is_some().then(|| self.demanded());
        let (Some(pending), Some(requirements)) = (&mut self.program.drops, requirements) else {
            return Ok(());
        };
        let length = pending.bodies.len();
        let before = pending.bodies.capacity();
        reserve(&mut pending.bodies, demanded)?;
        let after = pending.bodies.capacity();
        pay_growth::<drops::Requirements>(facts, demand, length, (before, after))?;
        pending.bodies.push(requirements);
        Ok(())
    }
    fn regions(
        &mut self,
        facts: &mut Declarations,
        body: &Body,
        input: &Contract,
    ) -> Result<borrow::regions::Body, borrow::Error> {
        self.require_current_store(&facts.types)
            .map_err(|message| borrow::Error {
                moved: None,
                node: Some(body.source.into()),
                message: message.into(),
            })?;
        input
            .prepare_outlives(&mut facts.types, &mut facts.lifetimes.nominal_requirements)
            .map_err(|message| borrow::Error {
                moved: None,
                node: Some(input.source.into()),
                message: message.into(),
            })?;
        let mut queries = std::mem::take(&mut self.queries).attach(
            &facts.types,
            &facts.lifetimes.nominal_requirements,
            &facts.lifetimes.callables,
        );
        let result = if body.instance.is_none() {
            self.original_regions
                .as_mut()
                .and_then(|regions| regions.remove(&body.key()))
                .map(|proof| match proof {
                    RegionProof::Ordinary(proof) => Ok(proof),
                    RegionProof::Parent(_) => Err(borrow::regions::Error {
                        source: Some(body.source.into()),
                        message: "paired parent proof requires its actual owner path".into(),
                    }),
                })
        } else {
            None
        }
        .unwrap_or_else(|| {
            borrow::regions::check_one(
                &facts.types,
                &facts.lifetimes.variances,
                &mut queries,
                input,
                body,
            )
        });
        self.queries = queries.into_cache();
        result.map_err(|e| borrow::Error {
            moved: None,
            node: e.source,
            message: e.message,
        })
    }
    pub(super) fn cleanup_dependencies(
        &mut self,
        facts: &mut Declarations,
        index: usize,
    ) -> Result<CleanupCalls, &'static str> {
        let Some(plan) = self.bodies.get(index).and_then(incremental::Proved::plan) else {
            return Ok(CleanupCalls::default());
        };
        let cache = self
            .recipes
            .as_mut()
            .ok_or("missing instance cleanup recipes")?;
        let requests = self.dependencies.collect(cache.recipes(), plan)?;
        self.select_cleanup(facts, &requests)
    }
    pub(super) fn object_dependencies(
        &mut self,
        facts: &mut Declarations,
        types: &[crate::types::TypeId],
    ) -> Result<CleanupCalls, &'static str> {
        if types.is_empty() {
            return Ok(CleanupCalls::default());
        }
        if let Some(source) = facts.source_bindings.as_deref() {
            source.require_source_destructors_prepared()?;
        }
        // A table's concrete type has erased lifetimes, so it is not the type
        // whose projected fields the converting body normalized.
        for &ty in types {
            crate::body::instantiate::prepare_storage_root(facts, ty)?;
        }
        if self.recipes.is_none() {
            if self.program.drops.is_some() || !facts.destructors.implementations().is_empty() {
                return Err("exposure roots lost their owned destructor environment");
            }
            self.recipes = Some(glue::Cache::exposed_empty(
                &mut facts.types,
                &mut facts.aggregates,
            )?);
        }
        let cache = self.recipes.take().ok_or("missing exposure catalog")?;
        let mut catalog = cache.attach(&facts.types, &facts.aggregates, &facts.members);
        let roots = types
            .iter()
            .map(|&ty| catalog.expose(ty))
            .collect::<Result<Vec<_>, _>>();
        self.recipes = Some(catalog.into_cache());
        let cache = self
            .recipes
            .as_ref()
            .ok_or("missing object destruction recipes")?;
        let requests = self
            .dependencies
            .exposed(cache.recipes(), roots?.into_iter().flatten())?;
        self.select_cleanup(facts, &requests)
    }
    fn select_cleanup(
        &mut self,
        facts: &mut Declarations,
        requests: &[glue::Id],
    ) -> Result<CleanupCalls, &'static str> {
        let cache = self
            .recipes
            .as_mut()
            .ok_or("missing selected destruction recipes")?;
        let mut methods = Vec::with_capacity(requests.len());
        let mut futures: Option<Box<FutureCleanup>> = None;
        for &id in requests {
            let recipe = *cache
                .recipes()
                .get(id)
                .ok_or("missing demanded cleanup recipe")?;
            let instance = match recipe.method {
                Some(glue::Method::Definition(method)) => {
                    let ty = facts
                        .definitions
                        .get(method.0 as usize)
                        .copied()
                        .flatten()
                        .ok_or("missing destructor function item")?;
                    Instance::new(&facts.types, ty)?
                }
                Some(glue::Method::Unresolved(_)) => {
                    let instance = sema::destructors::select(facts, recipe.ty)?
                        .ok_or("missing concrete destructor selection")?;
                    cache.resolve(&mut facts.types, id, instance)?;
                    instance
                }
                Some(glue::Method::Instance(instance)) => instance,
                Some(glue::Method::Future(future)) => {
                    facts.checked_future_definition(future)?;
                    if recipe.ty != future {
                        return Err(
                            "future cleanup recipe changed its complete selected application",
                        );
                    }
                    let (length, capacity) = futures
                        .as_deref()
                        .map_or((0, 0), |v| (v.types.len(), v.types.capacity()));
                    let growth = crate::support::retained::Growth::vector::<crate::types::TypeId>(
                        length, capacity, 1,
                    );
                    facts.charge_caller_inputs(
                        growth.work.saturating_add(1),
                        growth.bytes.saturating_add(if futures.is_none() {
                            size_of::<FutureCleanup>() + size_of::<CleanupCalls>()
                        } else {
                            0
                        }),
                    )?;
                    futures.get_or_insert_with(Box::default).types.push(future);
                    continue;
                }
                None => return Err("cleanup dependency has no method"),
            };
            methods.push(instance);
        }
        Ok(CleanupCalls {
            ordinary: methods,
            futures,
        })
    }
    #[cfg(test)]
    pub(super) fn observe_original(
        &self,
        facts: &Declarations,
        index: usize,
        input: &Contract,
    ) -> Result<(), borrow::Error> {
        let proved = self.bodies.get(index).ok_or_else(|| borrow::Error {
            moved: None,
            node: Some(input.source.into()),
            message: "ordinary original observer lost its actual proved body".into(),
        })?;
        super::upstream_originals::observe_ordinary(facts, proved, input);
        Ok(())
    }
    #[cfg(test)]
    pub(super) fn with_checked<T>(
        self,
        use_checked: impl FnOnce(&borrow::Checked<'_>) -> T,
    ) -> Result<T, borrow::Error> {
        Ok(self.assemble()?.with_checked(use_checked))
    }
    /// Complete the append-only proof; every original nested region proof
    /// must have been consumed by its body.
    pub(super) fn assemble(self) -> Result<incremental::Assembled, borrow::Error> {
        if self
            .original_regions
            .as_ref()
            .is_some_and(|proofs| !proofs.is_empty())
        {
            return Err(borrow::Error {
                moved: None,
                node: None,
                message: "unconsumed original nested region proof".into(),
            });
        }
        incremental::assemble_forwarded(
            self.program,
            self.bodies,
            self.recipes.map(glue::Cache::into_recipes),
            self.forwarding,
        )
    }
}
