//! Per-body source decisions retain exact identity and all ordinary selection debts.
use super::{
    ir::{Body, BodyKey, Rvalue},
    regions::{BuiltinRequirements, Contract, Proof},
};
use crate::{
    sema::model::{Declarations, SourceCopyRequirements},
    support::hash::{HashMap, HashSet},
    types::{
        GenericArgs, ItemId, Kind, TypeId,
        instance::Instance,
        parameters::{
            environment::Environment,
            predicates::{Bound, Predicate},
        },
        traits::Application,
    },
};
use std::sync::Arc;
mod carrier;
mod debt_transfer;
mod ephemeral_imports;
pub(crate) use ephemeral_imports::ImportedInputs;
mod indexed_inputs;
pub(in crate::body) mod materialized;
mod reproof;
pub(crate) use indexed_inputs::{OriginalIndexBudget, originals_and_source};
#[cfg(test)]
pub(crate) use indexed_inputs::{originals, originals_with_budget};
#[cfg(test)]
#[path = "../../tests/invariants/copy_carriers.rs"]
mod tests;

#[derive(Clone)]
pub(crate) struct Prepared {
    key: BodyKey,
    source: super::ir::BodyOrigin,
    instance: Option<Instance>,
    signatures: Option<(TypeId, TypeId)>,
    requirements: Arc<SourceCopyRequirements>,
    environment: Option<Arc<Environment>>,
    decisions: HashMap<TypeId, bool>,
}
impl Prepared {
    pub(crate) fn retained_bytes(&self) -> usize {
        let mut total = crate::support::retained::Allocation::default();
        total.map(&self.decisions);
        size_of::<Self>().saturating_add(total.bytes)
    }

    pub(crate) fn decision(
        &self,
        body: &Body,
        requirements: &Arc<SourceCopyRequirements>,
        environment: Option<&Arc<Environment>>,
        ty: TypeId,
    ) -> Result<bool, &'static str> {
        self.check(body, requirements, environment)?;
        if requirements.declaration.is_none() {
            return Err("source Copy language item is missing");
        }
        self.decisions
            .get(&ty)
            .copied()
            .ok_or("source Copy read has no exact selected requirement")
    }
    /// Optional qualification consumes the same selected read proof, never a premise.
    pub(crate) fn lookup(
        &self,
        body: &Body,
        requirements: &Arc<SourceCopyRequirements>,
        environment: Option<&Arc<Environment>>,
        ty: TypeId,
    ) -> Result<Option<bool>, &'static str> {
        self.check(body, requirements, environment)?;
        Ok(requirements
            .declaration
            .and_then(|_| self.decisions.get(&ty).copied()))
    }
    /// The read types that this body's own selection proved Copy.
    pub(crate) fn copied(
        &self,
        body: &Body,
        requirements: &Arc<SourceCopyRequirements>,
        environment: Option<&Arc<Environment>>,
    ) -> Result<impl Iterator<Item = TypeId> + '_, &'static str> {
        self.check(body, requirements, environment)?;
        Ok(self
            .decisions
            .iter()
            .filter_map(|(&ty, &copy)| copy.then_some(ty)))
    }
    fn check(
        &self,
        body: &Body,
        requirements: &Arc<SourceCopyRequirements>,
        environment: Option<&Arc<Environment>>,
    ) -> Result<(), &'static str> {
        if self.source != body.source
            || self.key != body.key()
            || self.instance != body.instance
            || self.signatures != signatures(body)
            || !Arc::ptr_eq(&self.requirements, requirements)
            || !same_environment(self.environment.as_ref(), environment)
        {
            return Err("source Copy decisions belong to another body or environment");
        }
        Ok(())
    }
}
fn signatures(body: &Body) -> Option<(TypeId, TypeId)> {
    body.owner.signatures()
}
fn same_environment(a: Option<&Arc<Environment>>, b: Option<&Arc<Environment>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

pub(crate) fn prepare(
    facts: &mut Declarations,
    body: &Body,
    contract: &mut Contract,
) -> Result<(), String> {
    prepare_scoped(facts, body, contract, None)
}

pub(in crate::body) fn prepare_scoped(
    facts: &mut Declarations,
    body: &Body,
    contract: &mut Contract,
    scope: Option<&materialized::InstanceScope>,
) -> Result<(), String> {
    prepare_using(facts, body, contract, scope, None, None)
        .map_err(crate::sema::dispatch::Failure::message)
}
pub(crate) fn prepare_original_selected(
    facts: &mut Declarations,
    body: &Body,
    contract: &mut Contract,
    preparation: &mut dyn crate::sema::dispatch::Preparation,
) -> Result<(), crate::sema::dispatch::Failure> {
    prepare_using(facts, body, contract, None, Some(preparation), None)
}

pub(in crate::body) fn prepare_selected(
    facts: &mut Declarations,
    body: &Body,
    contract: &mut Contract,
    scope: Option<&materialized::InstanceScope>,
    preparation: &mut dyn crate::sema::dispatch::Preparation,
) -> Result<(), crate::sema::dispatch::Failure> {
    prepare_using(facts, body, contract, scope, Some(preparation), None)
}
pub(crate) fn prepare_generated(
    facts: &mut Declarations,
    body: &Body,
    contract: &mut Contract,
    permit: &super::coroutines::Permit,
) -> Result<(), String> {
    permit.require_current(&facts.types, body)?;
    facts.checked_future_definition(permit.future())?;
    prepare_using(facts, body, contract, None, None, Some(permit))
        .map_err(crate::sema::dispatch::Failure::message)
}
fn prepare_using(
    facts: &mut Declarations,
    body: &Body,
    contract: &mut Contract,
    scope: Option<&materialized::InstanceScope>,
    preparation: Option<&mut dyn crate::sema::dispatch::Preparation>,
    future: Option<&super::coroutines::Permit>,
) -> Result<(), crate::sema::dispatch::Failure> {
    facts.in_imported_body(body.source.source().is_none(), |facts| {
        prepare_using_inner(facts, body, contract, scope, preparation, future)
    })
}

fn prepare_using_inner(
    facts: &mut Declarations,
    body: &Body,
    contract: &mut Contract,
    scope: Option<&materialized::InstanceScope>,
    mut preparation: Option<&mut dyn crate::sema::dispatch::Preparation>,
    future: Option<&super::coroutines::Permit>,
) -> Result<(), crate::sema::dispatch::Failure> {
    if scope.is_some() && facts.source_bindings.is_none() {
        return Err("instance Copy scope lost its current source catalog".into());
    }
    super::defining_cleanups::begin(facts, body, contract)?;
    let Some(catalog) = facts.source_bindings.as_deref() else {
        return super::defining_cleanups::prepare(facts, body, contract).map_err(Into::into);
    };
    catalog.require_source_destructors_prepared()?;
    if contract.key != body.key()
        || contract.source != body.source
        || contract.signature != signatures(body).map(|(_, owned)| owned)
    {
        return Err("source Copy contract belongs to another body".into());
    }
    let (declaration, goals) = if let Some(service) = &mut preparation {
        let types = read_types(facts, body, future)?;
        let declaration = if types.is_empty() {
            crate::sema::compiler_items::reserved_copy_declaration(facts)?
        } else {
            service
                .copy_declarations(facts)
                .map_err(crate::sema::dispatch::Failure::Preparation)?;
            crate::sema::compiler_items::copy_declaration(facts)?
        };
        (declaration, read_goals(facts, types, declaration)?)
    } else {
        let declaration = crate::sema::compiler_items::copy_declaration(facts)?;
        (
            declaration,
            read_requirements(facts, body, declaration, future)?,
        )
    };
    let requirements = Arc::new(SourceCopyRequirements { declaration, goals });
    let environment = contract
        .builtins
        .as_deref()
        .and_then(|requirements| requirements.environment.clone())
        .map_or_else(
            || reproof::fresh(facts, contract).map(Some),
            |value| Ok(Some(value)),
        )?;
    if let Some(scope) = scope {
        scope.check(facts, body, contract, environment.as_ref())?;
    }
    let decisions = if declaration.is_some() && !requirements.goals.is_empty() {
        if scope.is_none() {
            carrier::check(facts, body, contract, environment.as_ref())?;
        }
        let first = super::dispatch::copy_frontier(facts, contract)?;
        let selected = if let Some(service) = &mut preparation {
            crate::sema::compiler_items::copy_decisions_prepared(
                facts,
                environment.clone(),
                contract.universals,
                first,
                &requirements.goals,
                &mut **service,
            )?
        } else {
            // A declaration-time constant may wait for the recorded fact.
            crate::sema::compiler_items::copy_decisions_waiting(
                facts,
                environment.clone(),
                contract.universals,
                first,
                &requirements.goals,
            )?
        };
        // Template proofs already checked body-level Copy lifetime obligations.
        // Specialized instances reselect Copy modulo caller-proven regions for
        // drop elaboration without re-proving conditional impl bounds absent
        // from the generic signature.
        if body.instance.is_none() {
            contract
                .proofs
                .push(Proof::new(body.source, selected.proof));
        }
        selected.choices.into_iter().collect()
    } else {
        HashMap::default()
    };
    let prepared = Prepared {
        key: body.key(),
        source: body.source,
        instance: body.instance,
        signatures: signatures(body),
        requirements: Arc::clone(&requirements),
        environment: environment.clone(),
        decisions,
    };
    #[cfg(test)]
    tests::record(facts, body, &prepared);
    if let Some(builtins) = &mut contract.builtins {
        let builtins = Arc::make_mut(builtins);
        builtins.environment = environment;
        builtins.set_source_copy(requirements, prepared);
    } else {
        contract.builtins = Some(Arc::new(BuiltinRequirements::source(
            environment,
            requirements,
            prepared,
        )));
    }
    super::defining_cleanups::prepare(facts, body, contract)?;
    debt_transfer::prepare(facts, body, contract, scope, preparation)
}

fn read_requirements(
    facts: &mut Declarations,
    body: &Body,
    declaration: Option<crate::resolve::model::DefId>,
    future: Option<&super::coroutines::Permit>,
) -> Result<Vec<Predicate>, String> {
    let types = read_types(facts, body, future)?;
    read_goals(facts, types, declaration)
}
fn read_types(
    facts: &mut Declarations,
    body: &Body,
    future: Option<&super::coroutines::Permit>,
) -> Result<Vec<TypeId>, String> {
    facts.body_work.canonical_steps = facts
        .body_work
        .canonical_steps
        .checked_add(body.values.len())
        .ok_or("source Copy read discovery work exhausted")?;
    let mut types = HashSet::default();
    for value in &body.values {
        if let Rvalue::Read(place) = value.kind
            && !future
                .map(|permit| permit.state_read(&facts.types, body, place))
                .transpose()?
                .unwrap_or(false)
        {
            types.insert(value.ty);
        }
        if let Rvalue::Repeat {
            mode: super::ir::RepeatMode::Once,
            ..
        } = value.kind
        {
            match facts.types.kind(value.ty) {
                Some(Kind::Array { element, length }) if length > 1 => {
                    types.insert(element);
                }
                Some(Kind::ArrayTerm { element, .. }) => {
                    types.insert(element);
                }
                Some(Kind::Array { .. }) => {}
                _ => return Err("source Copy repeat lacks an array type".into()),
            }
        }
        if types.len() > 1_000_000 {
            return Err("source Copy requirement budget exceeded".into());
        }
    }
    if let Some(assembly) = &body.assembly {
        facts.body_work.canonical_steps = facts
            .body_work
            .canonical_steps
            .checked_add(assembly.operands.len())
            .ok_or("source Copy assembly discovery work exhausted")?;
        for ty in assembly
            .operands
            .iter()
            .filter_map(super::assembly::Operand::register_type)
        {
            types.insert(ty);
            if types.len() > 1_000_000 {
                return Err("source Copy requirement budget exceeded".into());
            }
        }
    }
    let mut types: Vec<_> = types.into_iter().collect();
    types.sort_unstable_by_key(|ty| ty.0);
    Ok(types)
}
fn read_goals(
    facts: &mut Declarations,
    types: Vec<TypeId>,
    declaration: Option<crate::resolve::model::DefId>,
) -> Result<Vec<Predicate>, String> {
    Ok(if let Some(declaration) = declaration {
        let application = facts.types.intern_trait_application(Application {
            item: ItemId(declaration.0),
            arguments: GenericArgs::EMPTY,
        })?;
        types
            .into_iter()
            .map(|ty| Predicate {
                ty,
                bound: Bound::Trait(application),
            })
            .collect()
    } else {
        Vec::new()
    })
}
