//! Group typed lifetime facts by body without repeating resolution or inference.
pub use crate::sema::nested_outputs::Link as OutputLink;
mod allocation;
mod anonymous;
mod builtins;
mod clause_terms;
mod creator;
mod formed_inputs;
mod incremental;
mod proof;
use super::ir::{BodyOrigin, NodeKey, ProofSite};
use crate::support::hash::HashMap;
use crate::{
    sema::model::Declarations,
    types::{RegionId, TypeId, outlives::Pair},
};
use anonymous::header as anonymous_header;
pub use builtins::BuiltinRequirements;
pub(in crate::body) use formed_inputs::retain_input_formation;
pub use incremental::Collector;
pub use proof::Proof;

#[derive(Clone, Copy)]
pub enum Kind {
    Variable {
        id: RegionId,
        needs_provenance: bool,
    },
    Membership {
        region: RegionId,
        captures: crate::types::GenericArgs,
    },
    /// Region upper bound from function-owned storage; loan liveness is separate.
    LocalBorrow(RegionId),
    Equality(Pair),
    Outlives(Pair),
    Coercion {
        actual: TypeId,
        expected: TypeId,
        unsize: bool,
        reference: Option<crate::sema::model::ReferenceConversion>,
    },
    WellFormed(TypeId),
    /// Declaration formation under one preserved clause binder, not a universal use.
    ScopedWellFormed {
        ty: TypeId,
        bound_regions: u32,
    },
    TypeOutlives {
        ty: TypeId,
        shorter: RegionId,
    },
}
#[derive(Clone, Copy)]
pub struct Obligation {
    pub source: ProofSite,
    pub kind: Kind,
}

pub(crate) type NestedRequirements = std::sync::Arc<[Obligation]>;
#[derive(Clone)]
pub struct Contract {
    pub key: super::ir::BodyKey,
    pub source: BodyOrigin,
    pub signature: Option<TypeId>,
    pub universals: u32,
    pub assumptions: Vec<Pair>,
    pub parameters: Vec<crate::types::parameters::ParameterId>,
    pub type_assumptions: Vec<crate::types::parameters::clauses::Clause>,
    pub obligations: Vec<Obligation>,
    pub proofs: Vec<Proof>,
    pub builtins: Option<std::sync::Arc<BuiltinRequirements>>,
    pub output: Option<std::sync::Arc<crate::sema::nested_outputs::Link>>,
    /// Specialized nested inputs can be discharged without granting output formation.
    pub require_result_formation: bool,
}
impl Contract {
    /// A required defining owner must finish preparation before any loan proof.
    #[must_use]
    pub fn requires_defining_cleanup_preparation(&self) -> bool {
        self.builtins
            .as_deref()
            .is_some_and(BuiltinRequirements::has_defining)
    }
    /// Materialize demanded nominal requirements before borrowing immutable proof facts.
    /// # Errors
    /// Rejects malformed types and exhausted nominal preparation resources.
    pub fn prepare_outlives(
        &self,
        types: &mut crate::types::Store,
        bounds: &mut crate::types::outlives::Bounds,
    ) -> Result<(), &'static str> {
        if let Some(signature) = self.signature {
            bounds.prepare(types, signature)?;
        }
        for obligation in &self.obligations {
            if let Kind::WellFormed(ty) | Kind::ScopedWellFormed { ty, .. } = obligation.kind {
                bounds.prepare(types, ty)?;
            }
        }
        Ok(())
    }
    fn constant(source: NodeKey) -> Self {
        Self {
            key: super::ir::BodyKey::Anonymous(source),
            source: source.into(),
            signature: None,
            universals: 0,
            assumptions: Vec::new(),
            parameters: Vec::new(),
            type_assumptions: Vec::new(),
            obligations: Vec::new(),
            proofs: Vec::new(),
            builtins: None,
            output: None,
            require_result_formation: false,
        }
    }
}
pub struct Contracts<'a> {
    pub callables: &'a crate::types::callable::Templates,
    pub nominal_requirements: &'a crate::types::outlives::Bounds,
    pub bodies: Vec<Contract>,
}
/// All variables precede obligations that use them. Indices remain the globally
/// allocated semantic region identities, even when body declarations interleave.
///
/// # Errors
/// Rejects missing body owners and overflowing inference identities.
pub fn collect(facts: &Declarations) -> Result<Contracts<'_>, &'static str> {
    collect_except(facts, |_| false)
}
/// Like `collect`, dropping the facts of every nested body for which `dropped`
/// holds and that has no owner: one inside a bring-up stub whose body did not
/// type, which proves nothing.
pub(crate) fn collect_except(
    facts: &Declarations,
    dropped: impl Fn(NodeKey) -> bool,
) -> Result<Contracts<'_>, &'static str> {
    let mut bodies = Vec::new();
    let mut index = HashMap::default();
    let mut consuming = HashMap::default();
    let mut creators = creator::Creators::default();
    for function in &facts.functions {
        if let Some(source) = function.body {
            if facts
                .lending_family_functions(*function)
                .is_some_and(|(_, alternative)| alternative.definition == function.definition)
            {
                consuming.insert(function.definition, bodies.len());
            } else {
                index.insert(source, bodies.len());
            }
            bodies.push(function_contract(facts, function, source, &mut creators)?);
        }
    }
    for closure in facts.closures.all() {
        if facts.registered_lending_original(closure) {
            continue;
        }
        if index
            .insert(closure.semantic_source(), bodies.len())
            .is_some()
        {
            return Err("duplicate closure lifetime owner");
        }
        bodies.push(closure_contract(facts, closure, &mut creators)?);
    }
    for initializer in &facts.initializers {
        index.insert(initializer.semantic_source(), bodies.len());
        bodies.push(initializer_contract(facts, initializer)?);
    }
    for (source, _) in facts.constant_bodies() {
        if index.insert(source, bodies.len()).is_some() {
            return Err("duplicate anonymous constant lifetime owner");
        }
        let mut contract = Contract::constant(source);
        anonymous_header(facts, &mut contract, &mut creators)?;
        bodies.push(contract);
    }
    for (source, generator) in facts.generator_blocks() {
        if index.insert(source, bodies.len()).is_some() {
            return Err("duplicate generator lifetime owner");
        }
        bodies.push(generator_contract(facts, source, generator)?);
    }
    constructors(facts, &mut bodies, &mut index)?;
    for contract in &mut bodies {
        output_interface(facts, contract)?;
    }
    incremental::Cursor::default().visit(facts, |body, source, fact| {
        let Some(&target) = index.get(&body) else {
            return if dropped(body) {
                Ok(())
            } else {
                Err("lifetime obligation has no body owner")
            };
        };
        match fact {
            incremental::Fact::Obligation(_, kind) => {
                bodies[target].obligations.push(Obligation {
                    source: source.into(),
                    kind,
                });
            }
            incremental::Fact::Proof(proof) => {
                bodies[target].proofs.push(Proof::from_source(proof));
            }
            // One pass after analysis sees final origins: a reserved region
            // still belongs to proof evidence.
            incremental::Fact::Reserved(_) => {}
        }
        Ok(())
    })?;
    for (source, requirements) in &facts.generics.builtin_requirements {
        let index = index
            .get(source)
            .copied()
            .ok_or("builtin requirement has no body contract")?;
        BuiltinRequirements::replace_source(&mut bodies[index].builtins, requirements);
    }
    attach_function_obligations(facts, &index, &consuming, &mut bodies)?;
    super::length_methods::append_contract(facts, &mut bodies)?;
    Ok(Contracts {
        bodies,
        callables: &facts.lifetimes.callables,
        nominal_requirements: &facts.lifetimes.nominal_requirements,
    })
}
fn attach_function_obligations(
    facts: &Declarations,
    index: &HashMap<NodeKey, usize>,
    consuming: &HashMap<crate::resolve::model::DefId, usize>,
    bodies: &mut [Contract],
) -> Result<(), &'static str> {
    // The authored body facts are common to both execution modes. Copy them
    // before appending any declaration-specific debt of either Future.
    for &target in consuming.values() {
        let source = bodies[target]
            .source
            .source()
            .ok_or("consuming body is not authored")?;
        let original = *index
            .get(&source)
            .ok_or("consuming body lost its primary source facts")?;
        let (before, remaining) = bodies.split_at_mut(target);
        let primary = before
            .get(original)
            .ok_or("consuming body precedes its primary original")?;
        carry_async_source_facts(facts, primary, &mut remaining[0])?;
    }
    for function in &facts.functions {
        if let Some(body) = function.body {
            let &target = consuming
                .get(&function.definition)
                .or_else(|| index.get(&body))
                .ok_or("lifetime obligation has no body owner")?;
            append_function_obligations(facts, function.definition, &mut bodies[target])?;
        }
    }
    Ok(())
}

fn append_function_obligations(
    facts: &Declarations,
    definition: crate::resolve::model::DefId,
    contract: &mut Contract,
) -> Result<(), &'static str> {
    clause_terms::collect(facts, definition, |source, kind| {
        contract.obligations.push(Obligation { source, kind });
        Ok(())
    })?;
    opaque_members(facts, definition, |source, kind| {
        contract.obligations.push(Obligation {
            source: source.into(),
            kind,
        });
        Ok(())
    })
}

fn carry_async_source_facts(
    facts: &Declarations,
    primary: &Contract,
    consuming: &mut Contract,
) -> Result<(), &'static str> {
    if primary.source != consuming.source
        || !matches!((primary.key, consuming.key), (
            super::ir::BodyKey::AsyncBody(a), super::ir::BodyKey::AsyncBody(b)
        ) if a != b)
    {
        return Err("consuming body does not share the authored async source");
    }
    let rows = primary
        .obligations
        .len()
        .saturating_add(primary.proofs.len());
    facts.charge_caller_inputs(rows, primary.retained_bytes())?;
    consuming.obligations.clone_from(&primary.obligations);
    consuming.proofs.clone_from(&primary.proofs);
    consuming.builtins.clone_from(&primary.builtins);
    Ok(())
}

fn opaque_members(
    facts: &Declarations,
    owner: crate::resolve::model::DefId,
    mut add: impl FnMut(NodeKey, Kind) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    for id in facts.opaques.owners.get(&owner).into_iter().flatten() {
        let declaration = facts
            .opaques
            .declarations
            .get(id)
            .ok_or("missing opaque result declaration")?;
        let Some(crate::types::Kind::Opaque(_, captures)) =
            facts.types.kind(declaration.application)
        else {
            return Err("invalid opaque capture application");
        };
        for &region in &declaration.free_regions {
            add(declaration.source()?, Kind::Membership { region, captures })?;
        }
    }
    Ok(())
}

fn constructors(
    facts: &Declarations,
    bodies: &mut Vec<Contract>,
    index: &mut HashMap<NodeKey, usize>,
) -> Result<(), &'static str> {
    for (ordinal, ty) in facts.definitions.iter().enumerate() {
        let Some(crate::types::Kind::FunctionItem {
            item, signature, ..
        }) = ty.and_then(|ty| facts.types.kind(ty))
        else {
            continue;
        };
        if item.0 as usize != ordinal {
            continue;
        }
        let Some(variant) = facts
            .members
            .constructor(crate::resolve::model::DefId(item.0))
        else {
            continue;
        };
        let variant = facts.members.variants[variant.0 as usize];
        if facts
            .generics
            .parameters
            .contains_key(&crate::resolve::model::DefId(variant.owner.0))
        {
            continue;
        }
        // An imported constructor has only its referenced template contract.
        let Some(source) = variant.origin.diagnostic() else {
            continue;
        };
        if facts.members.at_node(source).is_some() && index.insert(source, bodies.len()).is_some() {
            return Err("duplicate constructor lifetime owner");
        }
        bodies.push(constructor(
            facts,
            crate::resolve::model::DefId(item.0),
            variant,
            source,
            signature,
        )?);
    }
    Ok(())
}
fn function_contract(
    facts: &Declarations,
    function: &crate::sema::model::Function,
    source: NodeKey,
    creators: &mut creator::Creators,
) -> Result<Contract, &'static str> {
    let owner = function.definition;
    if let Some(closure) = facts.lending_constructor(function) {
        let mut contract = closure_contract(facts, closure, creators)?;
        let future = facts
            .authored_async_body(function)?
            .ok_or("lending original lacks its actual Future")?;
        contract.key = super::ir::BodyKey::AsyncBody(future.identity);
        if contract.signature != Some(future.signature) {
            return Err("lending original changed its checked execution signature");
        }
        return Ok(contract);
    }
    let scheme = facts.lifetimes.functions.get(&owner);
    let mut contract = parameter_contract(facts, owner, source, Some(function.signature))?;
    if let Some(body) = facts.authored_async_body(function)? {
        contract.key = super::ir::BodyKey::AsyncBody(body.identity);
        contract.signature = Some(body.signature);
    }
    contract.universals = scheme.map_or(0, |s| s.total);
    contract.assumptions = scheme.map_or_else(Vec::new, |s| s.bounds.clone());
    creators.inherit_impl(facts, owner, &mut contract)?;
    super::defining_cleanups::mark_required(facts, function, &mut contract)?;
    Ok(contract)
}
fn generator_contract(
    facts: &Declarations,
    source: NodeKey,
    generator: &crate::sema::nested_outputs::GeneratorBlock,
) -> Result<Contract, &'static str> {
    let mut contract = parameter_contract(
        facts,
        generator.body.owner,
        source,
        Some(generator.body.signature),
    )?;
    contract.key = super::ir::BodyKey::GeneratorBody(generator.body.owner);
    Ok(contract)
}
fn closure_contract(
    facts: &Declarations,
    closure: &crate::sema::closures::Body,
    creators: &mut creator::Creators,
) -> Result<Contract, &'static str> {
    let signature = closure
        .execution
        .map_or(closure.signature, |execution| execution.signature);
    let mut contract = if let Some(owner) = closure.owner() {
        parameter_contract(facts, owner, closure.semantic_source(), Some(signature))?
    } else {
        Contract::constant(closure.semantic_source())
    };
    contract.key = super::ir::BodyKey::Closure(closure.identity);
    contract.signature = Some(signature);
    contract.universals = closure
        .execution
        .map_or(closure.universals, |execution| execution.universals);
    if let Some(scheme) = closure
        .owner()
        .and_then(|owner| facts.lifetimes.functions.get(&owner))
    {
        contract.assumptions.clone_from(&scheme.bounds);
    }
    if let Some(owner) = closure.owner()
        && closure.inherited
            >= facts
                .lifetimes
                .functions
                .get(&owner)
                .map_or(0, |scheme| scheme.total)
    {
        creators.inherit_impl(facts, owner, &mut contract)?;
        if let Some(implied) = creators.implied(facts, owner)? {
            contract.assumptions.extend_from_slice(&implied.regions);
            contract.type_assumptions.extend_from_slice(&implied.types);
        }
    }
    Ok(contract)
}
fn initializer_contract(
    facts: &Declarations,
    initializer: &crate::sema::model::Initializer,
) -> Result<Contract, &'static str> {
    let Some(schema) = facts.associated.schema(initializer.definition) else {
        let mut contract = Contract::constant(initializer.semantic_source());
        contract.key = super::ir::BodyKey::Declaration(initializer.definition);
        return Ok(contract);
    };
    let mut contract = parameter_contract(
        facts,
        initializer.definition,
        initializer.semantic_source(),
        None,
    )?;
    contract.universals = schema.captures;
    contract.assumptions.clone_from(&schema.bounds);
    Ok(contract)
}
pub(super) fn constructor(
    facts: &Declarations,
    definition: crate::resolve::model::DefId,
    variant: crate::sema::members::Variant,
    source: NodeKey,
    signature: TypeId,
) -> Result<Contract, &'static str> {
    callable(
        facts,
        crate::resolve::model::DefId(variant.owner.0),
        definition,
        source,
        signature,
    )
}
pub(crate) fn callable(
    facts: &Declarations,
    owner: crate::resolve::model::DefId,
    definition: crate::resolve::model::DefId,
    source: NodeKey,
    signature: TypeId,
) -> Result<Contract, &'static str> {
    let Some(crate::types::Kind::Function { bound_regions, .. }) = facts.types.kind(signature)
    else {
        return Err("constructor has no lifetime signature");
    };
    let mut contract = parameter_contract(facts, owner, source, Some(signature))?;
    contract.key = super::ir::BodyKey::Declaration(definition);
    contract.universals = bound_regions;
    // Signature well-formedness contributes the completed nominal requirements.
    Ok(contract)
}
fn parameter_contract(
    facts: &Declarations,
    owner: crate::resolve::model::DefId,
    source: NodeKey,
    signature: Option<TypeId>,
) -> Result<Contract, &'static str> {
    let mut parameters = Vec::new();
    for parameter in facts.generics.parameters_in_scope(owner) {
        if let crate::types::arguments::Argument::Type(ty) = parameter.argument {
            let Some(crate::types::Kind::Parameter(id)) = facts.types.kind(ty) else {
                return Err("body parameter must have a rigid identity");
            };
            parameters.push(id);
        }
    }
    let mut type_assumptions = Vec::new();
    for predicate in facts.generics.predicates_in_scope(owner) {
        if let Some(clause) = predicate.value.caller_outlives(&facts.types)? {
            type_assumptions.push(clause);
        }
    }
    Ok(Contract {
        key: super::ir::BodyKey::Declaration(owner),
        source: source.into(),
        signature,
        universals: 0,
        assumptions: Vec::new(),
        parameters,
        type_assumptions,
        obligations: Vec::new(),
        proofs: Vec::new(),
        builtins: None,
        output: None,
        require_result_formation: false,
    })
}

fn output_interface(facts: &Declarations, contract: &mut Contract) -> Result<(), &'static str> {
    let source = contract
        .source
        .source()
        .ok_or("source output collector cannot populate an imported contract")?;
    contract.output = facts
        .nested_outputs
        .as_deref()
        .and_then(|outputs| outputs.get(&source))
        .cloned();
    if let Some(output) = &contract.output {
        contract.universals = contract.universals.max(output.universals);
    }
    Ok(())
}
