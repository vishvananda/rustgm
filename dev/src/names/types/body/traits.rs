use crate::names::types::FactResult;
use crate::on_demand::OnDemand;
mod bound_methods;
mod callable_scopes;
mod dispatch_diagnostic;

mod header_receivers;
mod method_use;
mod opaque_dispatch;
pub(super) use opaque_dispatch::{CompoundOpaqueDispatch, QualifiedOpaqueCall};
mod quantified;
mod quantified_dispatch;
mod signature_projections;

use super::super::declarations::traits::{
    Application, Assumptions, ConstantReceiverScope, Evidence, Goal, GoalOrigin, InherentMatch,
    InherentProbe, Outcome, TraitProof, UNSATISFIED,
};
use super::super::declarations::{
    Annotation,
    generics::{Argument, ConstArgument, NominalApplications, rebase_callable_requirement},
};
use super::super::regions::quantified::Id as QuantifierId;
use super::super::regions::{
    scoped_proofs::Position,
    substitute::{Substitution, WitnessRebase},
};
use super::super::terms::{Dependency, Failure};
use super::{
    Body, Capability, CapabilityCause, Checker, Class, DefId, Error, ExpansionError, Function,
    HashMap, Missing, NodeLink, NonZeroU32, Predicate, Reference, Region, RegionFact, RegionOrigin,
    RegionUnit, Relation, Result, Shape, Site, Syntax, Term, Terms, TypeId, TypedCrate, Types,
    UNIT, Value, declarations, methods, store, table_slot,
};
use crate::fasthash::HashSet;
use callable_scopes::CallableScopes;
pub(super) use opaque_dispatch::{OpaqueDispatch, ParentDispatch};
use std::ops::Range;

type CallableQuantifiers = HashMap<(Site, DefId), Vec<super::super::regions::quantified::Clause>>;

#[derive(Default)]
pub(super) struct TraitWork {
    pub(super) assumptions: Assumptions,
    pending_assumptions: Option<DefId>,
    pub(super) proof: TraitProof,
    inherent_probe: Option<Box<InherentProbe>>,
    pending: Vec<(Site, Goal)>,
    quantified: OnDemand<Vec<quantified::QuantifiedUse>>,
    quantified_binders: Option<Box<super::super::regions::scoped_proofs::BinderGroups>>,
    closed_nominal_quantifiers: Option<Box<HashSet<TypeId>>>,
    quantified_calls: Option<Box<quantified::QuantifiedCalls>>,
    quantified_argument_context: Option<Box<quantified::QuantifiedArgumentContext>>,
    callable_quantifiers: Option<Box<quantified::CallableQuantifiers>>,
    specialized_callable_quantifiers: Option<Box<CallableQuantifiers>>,
    ordered_callable_proofs: Option<Box<quantified::OrderedCallableProofs>>,
    signature_projections: Option<Box<signature_projections::SignatureProofWork>>,
    deferred: Vec<(Site, Goal)>,
    gathered_items: usize,
    universal_aliases: Vec<Region>,
    pub(super) universal_count: u32,
    dispatch_alias_source: Option<Site>,
    record_alias_source: Option<Site>,
    opaque_result_aliases: Option<Site>,
    pub(super) header_receiver_signature: Option<Function>,
    header_receiver_use: Option<(Site, TypeId)>,
    alias_bindings_start: Option<usize>,
    named_aliases: Option<Box<super::super::regions::NamedAliasScopes>>,
    callable_scopes: Option<Box<CallableScopes>>,
    projection_captures: Option<Box<SignatureProjectionCaptures>>,
    type_captures: [Option<(TypeId, TypeId)>; 2],
    constructor_context: Option<(TypeId, store::List)>,
    receiver_context: Option<(TypeId, TypeId)>,
    readiness: Option<Box<Readiness>>,
    type_contracts: Option<Box<NominalTypeContracts>>,
    nominal_requirements: Option<Box<NominalRequirements>>,
    call_inputs: Option<Box<CallInputs>>,
    bound_items: Option<Box<HashSet<Term>>>,
    projected_results: Option<Box<ProjectedResults>>,
    pub(super) witness_captures: Option<Box<WitnessRebase>>,
    pub(super) normalized_requirements: Option<Box<HashMap<TypeId, TypeId>>>,
    pub(super) storage_outlives: Option<Box<HashSet<TypeId>>>,
}

#[derive(Default)]
struct SignatureProjectionCaptures {
    premises: HashMap<(DefId, Application), bool>,
    used: Vec<store::List>,
}

impl TraitWork {
    // A parked child shares inference terms with its parent, but its
    // observers go away when the child leaves scope. Move the unresolved
    // goals back to the worklist so the next inference pass can see the
    // caller's bindings and subscribe to any remaining dependencies.
    fn requeue_blocked(&mut self) -> bool {
        let Some(readiness) = self.readiness.take() else {
            return false;
        };
        self.deferred.extend(
            readiness
                .blocked
                .into_iter()
                .flatten()
                .map(|(goal, _)| goal),
        );
        self.deferred.append(&mut self.pending);
        std::mem::swap(&mut self.pending, &mut self.deferred);
        true
    }

    // A pending projection and the trait that consumes its result
    // can be blocked on the same input. Preserve the consumer's
    // diagnostic when no candidate determined that input.
    pub(super) fn blocked_projection_consumer(
        &self,
        site: Site,
        dependencies: &[Dependency],
    ) -> bool {
        self.readiness.as_ref().is_some_and(|work| {
            work.blocked
                .iter()
                .flatten()
                .any(|((source, goal), waiting)| {
                    *source == site
                        && !goal.arguments.is_empty()
                        && waiting
                            .iter()
                            .any(|id| dependencies.binary_search(id).is_ok())
                })
        })
    }

    pub(super) fn parked_obligations(&self) -> impl Iterator<Item = &Obligation> {
        self.readiness.iter().flat_map(|work| {
            work.blocked
                .iter()
                .flatten()
                .map(|(obligation, _)| obligation)
        })
    }

    pub(super) fn unsettled_dispatches(&self) -> impl Iterator<Item = &Obligation> {
        self.pending
            .iter()
            .chain(self.parked_obligations())
            .filter(|(_, goal)| matches!(goal.origin, Some(GoalOrigin::Dispatch { .. })))
    }

    pub(super) fn call_operand_types(&self, site: Site) -> impl Iterator<Item = Argument> {
        self.call_inputs.iter().flat_map(move |inputs| {
            let head = inputs.heads.get(&site).copied();
            std::iter::successors(head, |index| {
                inputs.operands[index.get() as usize - 1].previous
            })
            .map(|index| Argument::Type(inputs.operands[index.get() as usize - 1].value))
        })
    }

    pub(super) fn annotation_regions(
        &mut self,
        start: NonZeroU32,
        inspect: bool,
    ) -> (&Assumptions, Option<super::super::regions::BodyAliases<'_>>) {
        let aliases = inspect.then_some(super::super::regions::BodyAliases {
            annotation_start: start,
            count: self.universal_count,
            aliases: &mut self.universal_aliases,
            deferred: &mut self.dispatch_alias_source,
            named: &mut self.named_aliases,
        });
        (&self.assumptions, aliases)
    }
}

#[derive(Default)]
struct ProjectedResults {
    pending: HashMap<Site, PendingProjection>,
    items: HashMap<Term, ProjectedResult>,
    last_application: Option<ProjectedApplication>,
    retained_dispatch: Option<(Application, DefId, DefId)>,
    dispatch_equation: Option<Box<declarations::traits::DispatchEquation>>,
    family_trait_slots: Vec<(Site, NonZeroU32)>,
}

struct PendingProjection {
    trait_definition: DefId,
    result: ProjectedResult,
    stored: Option<Term>,
}

struct ProjectedApplication {
    key: ProjectedApplicationKey,
    invocation: TypeId,
    callable: TypeId,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProjectedApplicationKey {
    Assumed(TypeId),
    Implemented(DefId, store::List, store::List),
}

#[derive(Clone, Copy)]
pub(super) struct ProjectedResult {
    pub(super) declaration: DefId,
    pub(super) callable: Term,
    pub(super) invocation: Term,
}

pub(super) type Obligation = (Site, Goal);

pub(super) struct ConstantWitnesses {
    request: Option<(DefId, Option<TypeId>)>,
    header_argument: Option<(u32, bool)>,
    pub(super) selection: store::List,
    pub(super) receiver: Option<(NonZeroU32, NonZeroU32)>,
    pub(super) referent: Option<TypeId>,
    pub(super) declared_result: bool,
    pub(super) follows_initializer: bool,
}

impl ConstantWitnesses {
    fn retain_proof_scopes(
        &mut self,
        checker: &mut Checker<'_>,
        proof: &mut TraitProof,
        site: Site,
        (goal, selected): (&Goal, bool),
        regions: &mut RegionUnit,
    ) -> Result<()> {
        if selected && let Some((revision, resumed)) = self.header_argument {
            let resumed = resumed || revision != checker.const_argument_header_revision();
            proof.retain_const_argument_scopes(checker, site, goal, regions, resumed)?;
        }
        let Some(scope) = proof.constant_receiver.take() else {
            return Ok(());
        };
        match scope {
            ConstantReceiverScope::Inferred(end) => {
                self.receiver = Some((regions.next, end));
                while regions.next < end {
                    regions.fresh(
                        &mut checker.typed.regions,
                        site,
                        RegionOrigin::QuantifiedProof,
                    );
                }
            }
            ConstantReceiverScope::Declaration(end) => {
                while regions.next < end {
                    regions.fresh(
                        &mut checker.typed.regions,
                        site,
                        RegionOrigin::ConstantDeclarationProof,
                    );
                }
            }
            ConstantReceiverScope::Ready {
                follows_initializer,
            } => self.follows_initializer = follows_initializer,
            ConstantReceiverScope::Reference(referent) => self.referent = Some(referent),
            ConstantReceiverScope::ClosedNominal(_) => {}
        }
        self.declared_result = matches!(
            scope,
            ConstantReceiverScope::Declaration(_) | ConstantReceiverScope::Ready { .. }
        );
        Ok(())
    }
}

#[derive(Default)]
struct Readiness {
    blocked: Vec<Option<(Obligation, Vec<Dependency>)>>,
    dependencies: Vec<Dependency>,
    ready: Vec<u32>,
}

#[derive(Default)]
struct CallInputs {
    heads: HashMap<Site, NonZeroU32>,
    operands: Vec<CallInput>,
}

#[derive(Default)]
struct NominalRequirements {
    ty: Option<TypeId>,
    predicates: Vec<Predicate>,
}

#[derive(Default)]
struct NominalTypeContracts {
    walk: NominalApplications,
    inputs: HashMap<TypeId, Range<usize>>,
    requirements: Vec<Predicate>,
    staged: Vec<(Site, Predicate)>,
    early_terms: Option<Box<Terms>>,
}

impl NominalTypeContracts {
    // Late-bound arguments can give each invocation a new type. Bound
    // retained storage while still sharing repeated callable input types.
    const INPUT_LIMIT: usize = 128;
    const REQUIREMENT_LIMIT: usize = 1024;

    fn clear(&mut self) {
        self.inputs.clear();
        self.requirements.clear();
        self.staged.clear();
    }
}

struct CallInput {
    source: Site,
    parameter: Term,
    value: Term,
    previous: Option<NonZeroU32>,
}

impl TraitWork {
    pub(super) fn has_universal_aliases(&self) -> bool {
        !self.universal_aliases.is_empty()
    }

    pub(super) fn staged_contracts(&self) -> usize {
        self.type_contracts
            .as_ref()
            .map_or(0, |contracts| contracts.staged.len())
    }

    pub(super) fn universal_alias(&self, region: Region) -> Region {
        match region {
            Region::Bound { depth: 0, index } => self
                .universal_aliases
                .get(index as usize)
                .copied()
                .unwrap_or(region),
            _ => region,
        }
    }

    pub(super) fn constant_declaration_captures(
        &mut self,
        types: &mut Types,
        arguments: store::List,
        lifetimes: store::List,
    ) -> (store::List, store::List) {
        let Some(&Region::Pending(first)) = self.universal_aliases.first() else {
            return (arguments, lifetimes);
        };
        let aliases = (0_u32..)
            .zip(&self.universal_aliases)
            .map(|(index, &alias)| (Region::Bound { depth: 0, index }, alias));
        self.witness_captures
            .get_or_insert_with(Box::default)
            .captures(types, first, aliases, arguments, lifetimes)
    }

    pub(super) fn is_universal_alias(&self, region: Region) -> bool {
        super::super::regions::universal_alias_index(&self.universal_aliases, region).is_some()
    }

    pub(super) fn adopt_signature_aliases(&mut self, count: u32) {
        self.universal_aliases.extend(Region::first_pending(count));
    }

    pub(super) fn clear(&mut self) {
        self.assumptions.clear();
        self.pending_assumptions = None;
        self.proof.start_body();
        if let Some(probe) = &mut self.inherent_probe {
            probe.invalidate();
        }
        self.pending.clear();
        if let Some(quantified) = self.quantified.get_mut() {
            quantified.clear();
        }
        if let Some(specialized) = &mut self.specialized_callable_quantifiers {
            specialized.clear();
        }
        if let Some(nominals) = &mut self.closed_nominal_quantifiers {
            nominals.clear();
        }
        self.deferred.clear();
        self.gathered_items = 0;
        if let Some(context) = &mut self.quantified_argument_context {
            context.clear();
        }
        if let Some(ordered) = &mut self.ordered_callable_proofs {
            ordered.clear_calls();
        }
        self.universal_aliases.clear();
        self.alias_bindings_start = None;
        if let Some(captures) = &mut self.projection_captures {
            captures.premises.clear();
            captures.used.clear();
        }
        if let Some(named) = &mut self.named_aliases {
            named.proofs.clear();
            named.references.clear();
        }
        self.universal_count = 0;
        self.dispatch_alias_source = None;
        self.opaque_result_aliases = None;
        self.record_alias_source = None;
        self.header_receiver_signature = None;
        self.header_receiver_use = None;
        self.callable_scopes = None;
        self.type_captures = [None; 2];
        self.constructor_context = None;
        self.receiver_context = None;
        self.readiness = None;
        if let Some(contracts) = &mut self.type_contracts {
            contracts.clear();
        }
        if let Some(requirements) = &mut self.nominal_requirements {
            requirements.ty = None;
            requirements.predicates.clear();
        }
        if let Some(inputs) = &mut self.call_inputs {
            inputs.heads.clear();
            inputs.operands.clear();
        }
        if let Some(calls) = &mut self.quantified_calls {
            calls.clear();
        }
        if let Some(items) = &mut self.bound_items {
            items.clear();
        }
        if let Some(completed) = &mut self.normalized_requirements {
            completed.clear();
        }
        if let Some(roots) = &mut self.storage_outlives {
            roots.clear();
        }
        if let Some(results) = &mut self.projected_results {
            results.pending.clear();
            results.items.clear();
            results.last_application = None;
            results.retained_dispatch = None;
            results.family_trait_slots.clear();
        }
    }

    pub(super) fn projected_result(&self, site: Site) -> Option<ProjectedResult> {
        Some(self.projected_results.as_ref()?.pending.get(&site)?.result)
    }

    fn pending_projection(&self, site: Site, definition: DefId) -> bool {
        self.projected_results
            .as_ref()
            .and_then(|results| results.pending.get(&site))
            .is_some_and(|pending| pending.trait_definition == definition)
    }

    fn take_projected_result(
        &mut self,
        site: Site,
        definition: DefId,
    ) -> Option<PendingProjection> {
        use std::collections::hash_map::Entry;
        match self.projected_results.as_mut()?.pending.entry(site) {
            Entry::Occupied(entry) if entry.get().trait_definition == definition => {
                Some(entry.remove())
            }
            _ => None,
        }
    }

    pub(super) fn invalidate_assumption_proofs(&mut self) {
        self.proof.start_body();
        if let Some(probe) = &mut self.inherent_probe {
            probe.invalidate();
        }
        if let Some(completed) = &mut self.normalized_requirements {
            completed.clear();
        }
        if let Some(results) = &mut self.projected_results {
            results.last_application = None;
        }
    }

    pub(super) fn projected_call(&self, site: Site, item: Term) -> Option<ProjectedResult> {
        let results = self.projected_results.as_ref()?;
        results
            .pending
            .get(&site)
            .map(|pending| pending.result)
            .or_else(|| results.items.get(&item).copied())
    }

    pub(super) fn retain_projected_item(&mut self, site: Site, item: Term) {
        let Some(results) = &mut self.projected_results else {
            return;
        };
        if let Some(pending) = results.pending.get_mut(&site) {
            pending.stored = Some(item);
            results.items.insert(item, pending.result);
        }
    }

    fn push_call_input(&mut self, input: CallInput) -> FactResult<NonZeroU32> {
        let inputs = self.call_inputs.get_or_insert_with(Box::default);
        let index = NonZeroU32::MIN
            .checked_add(crate::source::output_index(inputs.operands.len())?)
            .ok_or(Missing("trait input index"))?;
        inputs.operands.push(input);
        Ok(index)
    }

    pub(super) fn finish_call_inputs(
        &mut self,
        callee: Site,
        constructor: Option<Site>,
        head: Option<NonZeroU32>,
    ) -> FactResult<()> {
        if let Some(head) = head {
            let heads = &mut self
                .call_inputs
                .as_mut()
                .ok_or(Missing("call inputs"))?
                .heads;
            heads.insert(callee, head);
            if let Some(call) = constructor {
                heads.insert(call, head);
            }
        }
        Ok(())
    }

    pub(super) fn outlives_call_source(
        &self,
        site: Site,
        ty: TypeId,
        terms: &mut Terms,
    ) -> Option<Site> {
        let inputs = self.call_inputs.as_ref()?;
        inputs
            .subject(site, ty.into(), terms)
            .or_else(|| inputs.unique_source(site))
    }
}

impl Body<'_, '_> {
    pub(super) fn start_function_assumptions(
        &mut self,
        function: Function,
        binders: u32,
    ) -> Result<()> {
        if self.checker.for_lowir || self.checker.inspect_traits {
            self.scoped_self = self.checker.scoped_method_self(function.def);
        }
        let binders = self
            .checker
            .typed
            .contracts
            .body_universals
            .get(&function.def)
            .copied()
            .unwrap_or(binders);
        self.begin_trait_assumptions(function.def, binders, Some(function))
    }

    fn retain_projected_signature_regions(
        &mut self,
        function: Function,
        binders: u32,
    ) -> FactResult<bool> {
        let Shape::Function {
            parameters: parameters_list,
            result,
            ..
        } = self.checker.typed.types.get(function.signature)
        else {
            unreachable!()
        };
        let crate::syntax::items::ItemKind::Function {
            parameters: written,
            ..
        } = self.checker.item(function.source).kind
        else {
            unreachable!()
        };
        let graph = self.checker.graph;
        let file = graph.modules.file(function.source.file);
        let arity = self.checker.typed.types.lists.get(parameters_list).len();
        let parameters = file
            .arena
            .children(written)
            .filter_map(|node| graph.unwrapped(function.source.child(node)))
            .take(arity)
            .enumerate()
            .map(|(index, source)| (source, Some(index)))
            .chain(std::iter::once((function.body, None)));
        let root = function.body;
        let scoped = self.prepare_callable_scopes(function.def, parameters_list);
        let mut result_premises = Vec::new();
        for (source, index) in parameters {
            let types = &self.checker.typed.types;
            let ty = index.map_or(result, |index| types.lists.get(parameters_list)[index]);
            let quantified =
                if scoped && index.is_some() && matches!(types.get(ty), Shape::Function { .. }) {
                    self.captured_projection_aliases(ty)
                } else {
                    store::List::EMPTY
                };
            let crate_data = &mut self.checker.typed;
            if !crate_data.types.contains_projection(ty) || !crate_data.types.has_regions(ty) {
                continue;
            }
            let free = &self.scratch.region_types.summary(crate_data, ty).free;
            let work = &mut self.scratch.trait_work;
            let aliases = &work.universal_aliases;
            let quantified = if quantified == store::List::EMPTY {
                None
            } else {
                Some(
                    work.callable_scopes
                        .as_mut()
                        .ok_or(Missing("callable scopes"))?
                        .quantified(quantified),
                )
            };
            for &region in free {
                if let Region::Bound { depth: 0, index } = region
                    && index < binders
                {
                    if quantified.is_some_and(|slots| slots.contains(&aliases[index as usize])) {
                        self.regions.fresh(
                            &mut crate_data.regions,
                            source,
                            RegionOrigin::QuantifiedProof,
                        );
                    } else {
                        let slot = self.regions.fresh(
                            &mut crate_data.regions,
                            source,
                            RegionOrigin::Inference,
                        );
                        crate_data
                            .regions
                            .push(RegionFact::equality(root, source, slot, region));
                    }
                }
            }
            if ty != result
                && let Some(premise) = self.checker.signature_outlives_projection(ty)
            {
                result_premises.push(premise);
            }
        }
        if scoped {
            let count = self.checker.typed.types.lists.get(parameters_list).len();
            for index in 0..count {
                let parameter = self.checker.typed.types.lists.get(parameters_list)[index];
                self.retain_captured_projection_use(root, parameter.into());
            }
            self.retain_captured_projection_use(root, result.into());
        }
        if !result_premises.is_empty() {
            self.retain_signature_result_premises(function.def, result_premises)?;
        }
        self.retain_inherited_projection_captures()?;
        Ok(scoped || self.has_explicit_projection_arguments())
    }

    fn retain_signature_result_premises(
        &mut self,
        owner: DefId,
        result_premises: Vec<(DefId, Application)>,
    ) -> FactResult<()> {
        let predicates = self.checker.owner_predicates(owner);
        let indexed = (result_premises.len() > 1 && predicates.len() > 8).then(|| {
            predicates
                .iter()
                .filter_map(|&(_, predicate)| match predicate {
                    Predicate::Trait(goal) => Some(goal),
                    _ => None,
                })
                .collect::<HashSet<_>>()
        });
        let env = Substitution {
            arguments: &self.scratch.trait_work.universal_aliases,
            captures: &[],
            remove_binder: false,
        };
        let mut seen = HashSet::default();
        let mut parents = Vec::new();
        self.scratch.substitutions.reset();
        let written = |checker: &Checker<'_>, goal| {
            indexed.as_ref().map_or_else(
                || {
                    checker
                        .owner_predicates(owner)
                        .iter()
                        .any(|&(_, predicate)| predicate == Predicate::Trait(goal))
                },
                |assumptions| assumptions.contains(&goal),
            )
        };
        for (member, goal) in result_premises {
            if !seen.insert((member, goal)) {
                continue;
            }
            // A written signature premise supplies the entire application.
            // Its region equations use the owner body's aliases.
            let applied = if written(self.checker, goal) {
                let applied = goal.substitute_regions(
                    &mut self.checker.typed.types,
                    &mut self.scratch.substitutions,
                    &env,
                );
                if applied != goal {
                    self.checker.retain_formal_result_scope(member, applied);
                    self.checker
                        .retain_signature_header_result(member, applied)?;
                }
                applied
            } else if let Some(applied) = self.checker.retain_nested_signature_result(
                (member, goal),
                &env,
                &mut self.scratch.substitutions,
                written,
                &mut parents,
            )? {
                applied
            } else {
                continue;
            };
            if applied == goal {
                continue;
            }
            self.scratch
                .trait_work
                .projection_captures
                .get_or_insert_with(Box::default)
                .premises
                .insert((member, applied), false);
        }
        Ok(())
    }

    pub(super) fn start_trait_assumptions(&mut self, owner: DefId, binders: u32) -> Result<()> {
        self.begin_trait_assumptions(owner, binders, None)
    }

    fn begin_trait_assumptions(
        &mut self,
        owner: DefId,
        binders: u32,
        function: Option<Function>,
    ) -> Result<()> {
        self.scratch.trait_work.assumptions.feature_owner = Some(owner);
        let has_environment = self.checker.has_trait_predicates()
            || self.checker.has_inherent_methods()
            || self.checker.typed.traits.constants.is_some();
        if self.checker.inspect_traits || self.checker.listing.semantics && has_environment {
            self.scratch.trait_work.universal_count = binders;
        }
        if self.checker.inspect_traits
            && binders != 0
            && self.scratch.trait_work.universal_aliases.is_empty()
            && let Some(function) = function
            && self.checker.header_receiver_input(owner).is_some()
        {
            self.scratch.trait_work.header_receiver_signature = Some(function);
            self.scratch.trait_work.pending_assumptions = Some(owner);
            self.trait_owner = Some(owner);
            return Ok(());
        }
        if has_environment {
            let root = self.regions.root;
            if self.checker.listing.semantics && binders != 0 {
                if self.checker.inspect_traits {
                    self.prepare_inherited_projection_arguments(owner)?;
                }
                if self.scratch.trait_work.universal_aliases.is_empty()
                    && self.trait_assumptions_use_universals(owner)
                    && self.allocate_universal_aliases(root)
                {
                    self.retain_inherited_projection_templates()?;
                    if self.checker.inspect_traits
                        && self.checker.has_projected_signature(owner)
                        && let Some(function) = function
                        && self.retain_projected_signature_regions(function, binders)?
                    {
                        self.scratch.trait_work.dispatch_alias_source = Some(root);
                    } else {
                        self.bind_universal_aliases(root);
                    }
                }
            }
            if self.checker.owner_predicates(owner).is_empty()
                && !self.checker.typed.traits.method_traits.contains_key(&owner)
                && !self.checker.typed.traits.identities.contains_key(&owner)
            {
                return Ok(());
            }
            // Keep the written types of local annotations ahead of the
            // caller's substituted proof inputs. Calls and method lookup
            // need those inputs when they start selecting a callable.
            self.trait_owner = Some(owner);
            self.scratch.trait_work.pending_assumptions = Some(owner);
            if !self.scratch.trait_work.has_universal_aliases() {
                self.prepare_trait_assumptions()?;
            }
        }
        Ok(())
    }

    pub(super) fn prepare_trait_assumptions(&mut self) -> Result<()> {
        if let Some(function) = self.scratch.trait_work.header_receiver_signature.take() {
            let root = self.regions.root;
            let binders = self.scratch.trait_work.universal_count;
            self.prepare_inherited_projection_arguments(function.def)?;
            if self.trait_assumptions_use_universals(function.def)
                && self.allocate_universal_aliases(root)
            {
                self.retain_inherited_projection_templates()?;
                if self.retain_projected_signature_regions(function, binders)? {
                    self.scratch.trait_work.dispatch_alias_source = Some(root);
                } else {
                    self.bind_universal_aliases(root);
                }
            }
        }
        let work = &mut self.scratch.trait_work;
        let Some(owner) = work.pending_assumptions.take() else {
            return Ok(());
        };
        work.assumptions.source_body =
            self.checker.for_lowir && self.checker.graph.has_source_sysroot();
        let root = self.regions.root;
        if work.has_universal_aliases() {
            work.assumptions.extend_body(
                self.checker,
                owner,
                root,
                (&work.universal_aliases, &mut self.scratch.substitutions),
            )?;
        } else {
            work.assumptions.extend(self.checker, owner, root)?;
        }
        work.assumptions
            .normalize_source_callable_premises(self.checker, root, 0)?;
        if !self.scratch.closure_body && !work.assumptions.derived.is_empty() {
            // A closure opening this owner starts with its already
            // published body premises. Reopening the proof inputs does
            // not add another copy to the enclosing signature.
            self.checker
                .typed
                .contracts
                .nominal_implied_types
                .entry(owner)
                .or_default()
                .extend_from_slice(&work.assumptions.derived);
        }
        Ok(())
    }

    pub(super) fn probe_inherent_candidate(
        &mut self,
        site: Site,
        owner: DefId,
        actual: Term,
    ) -> Result<InherentMatch> {
        if self.checker.typed.contracts.quantifiers.get().is_some()
            && self
                .checker
                .owner_predicates(owner)
                .iter()
                .any(|&(_, predicate)| matches!(predicate, Predicate::ForAll(_)))
        {
            let retain_callable_shapes = matches!(
                self.checker.syntax(site),
                Syntax::MethodCall(..) | Syntax::GenericMethodCall(..)
            ) && self.has_callable_receiver(owner, actual);
            // Lookup views use private slots after both the published bodies
            // and the caller's current region arguments.
            let base = if retain_callable_shapes {
                self.regions
                    .next
                    .max(table_slot(self.scratch.completed_body_regions)?)
            } else {
                self.regions.next
            };
            // Opening an impl's binder for lookup is speculative. Keep its
            // witnesses and region graph separate from the selected proof.
            let work = &mut self.scratch.trait_work;
            work.inherent_probe
                .get_or_insert_with(Box::default)
                .candidate(
                    self.checker,
                    site,
                    &mut self.scratch.terms,
                    &work.assumptions,
                    (owner, actual),
                    (base, &work.universal_aliases, retain_callable_shapes),
                )
        } else {
            let work = &mut self.scratch.trait_work;
            work.proof.probe_inherent_candidate(
                (self.checker, site, &mut self.scratch.terms),
                &work.assumptions,
                owner,
                actual,
                None,
            )
        }
    }

    pub(super) fn has_callable_receiver(&mut self, owner: DefId, actual: Term) -> bool {
        self.checker.inspect_generics
            && self.checker.owner_has_call_output(owner)
            && self.has_callable_arguments(actual)
    }

    pub(super) fn has_callable_arguments(&mut self, actual: Term) -> bool {
        let (actual, Some(Shape::Aggregate(_, _, _, arguments))) = self.shape(actual) else {
            return false;
        };
        let types = &self.checker.typed.types;
        let terms = &mut self.scratch.terms;
        let count = terms.item_arguments(types, actual, arguments).len();
        for index in 0..count {
            if let Argument::Type(term) = terms.item_arguments(types, actual, arguments)[index] {
                let root = terms.root(term);
                if matches!(
                    terms.shape(types, root),
                    Some(Shape::Function { .. } | Shape::Item(..))
                ) {
                    return true;
                }
            }
        }
        false
    }

    pub(super) fn retain_universal_aliases(&mut self, source: Site) {
        // Signature proof may have opened these already. Otherwise the first
        // bound operation opens them for the whole caller, including later uses.
        if self.allocate_universal_aliases(source) {
            self.bind_universal_aliases(source);
        }
    }

    pub(super) fn open_opaque_result_aliases(&mut self, source: Site) {
        if self.allocate_universal_aliases(source) {
            self.scratch.trait_work.opaque_result_aliases = Some(source);
        }
    }

    pub(super) fn finish_opaque_result_aliases(&mut self) {
        if let Some(source) = self.scratch.trait_work.opaque_result_aliases.take() {
            self.bind_universal_aliases(source);
        }
    }

    pub(super) fn allocate_universal_aliases(&mut self, source: Site) -> bool {
        let work = &mut self.scratch.trait_work;
        self.regions.allocate_aliases(
            &mut self.checker.typed.regions,
            source,
            work.universal_count,
            &mut work.universal_aliases,
        )
    }

    pub(super) fn open_written_callable_lifetimes(&mut self, lifetimes: &[Site]) {
        if self.scratch.trait_work.universal_count != 0
            && self.scratch.trait_work.universal_aliases.is_empty()
            && let Some(&source) = lifetimes
                .iter()
                .find(|site| self.checker.references.contains_key(site))
        {
            self.open_dispatch_aliases(source);
        }
    }

    pub(super) fn open_dispatch_aliases(&mut self, source: Site) {
        if self.allocate_universal_aliases(source) {
            // Keep the caller binders available to inference, and publish
            // the scope bindings after the equations from dispatch.
            self.scratch.trait_work.dispatch_alias_source = Some(source);
        }
    }

    pub(super) fn open_inferred_reference_self(&mut self, source: Site, operand: Term) {
        if self.scratch.trait_work.universal_count != 0
            && !self.scratch.trait_work.has_universal_aliases()
            && matches!(
                self.shape(operand).1,
                Some(Shape::Reference(_, Region::Bound { depth: 0, .. }, _))
            )
        {
            self.open_dispatch_aliases(source);
        }
    }

    pub(super) fn retain_inferred_bound_self(
        &mut self,
        source: Site,
        item: Term,
        operand: Term,
    ) -> bool {
        let Some(Shape::Item(method, ..)) = self.shape(item).1 else {
            return false;
        };
        let Some(Shape::Reference(_, Region::Bound { depth: 0, .. }, referent)) =
            self.shape(operand).1
        else {
            return false;
        };
        let Some(subject) = self.scratch.terms.root(referent).concrete() else {
            return false;
        };
        let definition = self.checker.typed.traits.method_traits[&method].0;
        let has_bound = self
            .scratch
            .trait_work
            .assumptions
            .for_subject(subject)
            .iter()
            .any(|bound| bound.definition == definition);
        if has_bound {
            self.retain_universal_aliases(source);
        }
        has_bound
    }

    fn open_written_reference_self(&mut self, source: Site, subject: Term) -> Term {
        let Some(Shape::Reference(mutable, region @ Region::Bound { depth: 0, .. }, referent)) =
            self.shape(subject).1
        else {
            return subject;
        };
        self.open_dispatch_aliases(source);
        let region = self.scratch.trait_work.universal_alias(region);
        self.scratch.terms.structure(
            &mut self.checker.typed.types,
            Shape::Reference(mutable, region, referent),
            &[],
        )
    }

    pub(super) fn has_written_callable_lifetimes(&self, lifetimes: store::List) -> bool {
        self.scratch.trait_work.has_universal_aliases()
            && self
                .checker
                .typed
                .types
                .region_lists
                .get(lifetimes)
                .iter()
                .any(|&region| self.scratch.trait_work.is_universal_alias(region))
    }

    pub(super) fn alias_callable_type_arguments(&mut self, arguments: &mut [Argument]) {
        if !self.scratch.trait_work.has_universal_aliases() {
            return;
        }
        let mut started = false;
        for argument in arguments {
            if let Argument::Type(term) = *argument
                && let Some(ty) = term.concrete()
                && self.checker.typed.types.has_regions(ty)
            {
                *argument = self.alias_callable_type(ty, &mut started).into();
            }
        }
    }

    fn alias_callable_type(&mut self, ty: TypeId, started: &mut bool) -> TypeId {
        let work = &mut self.scratch.trait_work;
        for &(original, captured) in work.type_captures.iter().flatten() {
            if original == ty {
                return captured;
            }
        }
        let substitute = &mut self.scratch.substitutions;
        if !*started {
            substitute.reset();
            *started = true;
        }
        // Only the caller's free regions use this map. Nested callable
        // binders keep their slots.
        let aliases = &work.universal_aliases;
        let captured =
            substitute.rewrite(&mut self.checker.typed.types, ty, 0, &|region, nesting| {
                if let Region::Bound { depth, index } = region
                    && depth == nesting
                {
                    return aliases.get(index as usize).copied().unwrap_or(region);
                }
                region
            });
        // Adjacent operands can alternate between different projected types.
        // Keep a bounded cache of structural substitutions in this body.
        work.type_captures[1] = work.type_captures[0];
        work.type_captures[0] = Some((ty, captured));
        captured
    }

    pub(super) fn scoped_projection_operand(&mut self, operand: Term) -> Option<(Term, Term)> {
        let original = self.scratch.terms.root(operand).concrete()?;
        let types = &self.checker.typed.types;
        if !matches!(types.get(original), Shape::Projection(..)) || !types.has_regions(original) {
            return None;
        }
        let applied = self.alias_callable_type(original, &mut false);
        (applied != original).then(|| (original.into(), applied.into()))
    }

    pub(super) fn retain_projected_argument_capture(&mut self, applied: Term) -> FactResult<()> {
        let Some(captures) = &mut self.scratch.trait_work.projection_captures else {
            return Ok(());
        };
        let projection = self.checker.projection_goal(applied.resolved_type()?);
        let Some(used) = captures.premises.get_mut(&projection) else {
            return Ok(());
        };
        if !std::mem::replace(used, true) {
            // The first use consumes the signature's retained premise.
            captures.used.push(projection.1.lifetimes);
        }
        captures.used.push(projection.1.lifetimes);
        Ok(())
    }

    pub(super) fn projected_path_has_type_captures(
        &self,
        site: Site,
        method: DefId,
        arguments: &[Argument],
    ) -> bool {
        self.checker.inspect_traits
            && self.scratch.trait_work.has_universal_aliases()
            && self.checker.has_projected_signature(method)
            && matches!(self.checker.syntax(site), Syntax::Qualified(_, Some(_), _))
            && arguments.iter().any(|argument| {
                matches!(argument, Argument::Type(term) if term.concrete()
                    .is_some_and(|ty| self.checker.typed.types.has_regions(ty)))
            })
    }

    pub(super) fn inherent_receiver_context(&mut self, ty: TypeId) -> Result<TypeId> {
        if !self.scratch.trait_work.has_universal_aliases() {
            return Ok(ty);
        }
        if let Some((input, opened)) = self.scratch.trait_work.receiver_context
            && input == ty
        {
            return Ok(opened);
        }
        let substitute = &mut self.scratch.substitutions;
        substitute.reset();
        let opened = substitute.apply(
            &mut self.checker.typed.types,
            ty,
            0,
            &Substitution {
                arguments: &self.scratch.trait_work.universal_aliases,
                captures: &[],
                remove_binder: false,
            },
        );
        if opened != ty {
            self.checker.prepare_scoped_application(opened)?;
        }
        self.scratch.trait_work.receiver_context = Some((ty, opened));
        Ok(opened)
    }

    pub(super) fn constructor_context_arguments(
        &mut self,
        hint: TypeId,
        arguments: store::List,
    ) -> store::List {
        if let Some((previous, opened)) = self.scratch.trait_work.constructor_context
            && previous == hint
        {
            return opened;
        }
        // The caller aliases remain fixed for this body. Reuse the last
        // opening while each constructor still selects its own lifetimes.
        let mut opened = self.checker.typed.types.arguments.get(arguments).to_vec();
        self.alias_callable_type_arguments(&mut opened);
        let opened = self.checker.typed.types.arguments.intern(&opened);
        self.scratch.trait_work.constructor_context = Some((hint, opened));
        opened
    }

    pub(super) fn bind_universal_aliases(&mut self, source: Site) {
        self.scratch.trait_work.alias_bindings_start = Some(self.checker.typed.regions.len());
        for (index, &alias) in (0_u32..).zip(&self.scratch.trait_work.universal_aliases) {
            self.checker.typed.regions.push(RegionFact::equality(
                self.regions.root,
                source,
                alias,
                Region::Bound { depth: 0, index },
            ));
        }
    }

    pub(super) fn finish_record_result_aliases(&mut self) -> FactResult<()> {
        if self.body_projected_record_result().is_some() {
            self.retain_declared_record_storage()?;
            self.bind_universal_aliases(self.regions.root);
        }
        Ok(())
    }

    pub(super) fn finish_record_formation_aliases(&mut self) {
        if let Some(site) = self.scratch.trait_work.record_alias_source.take() {
            self.bind_universal_aliases(site);
        }
    }

    pub(super) fn publish_named_alias_scopes(&mut self) {
        let work = &mut self.scratch.trait_work;
        let facts = &mut self.checker.typed.regions;
        let previous = facts.len();
        let body = self.regions.root;
        if let Some(named) = &mut work.named_aliases {
            facts.extend(named.proofs.drain(..).flat_map(|proof| proof.facts(body)));
        }
        if let Some(captures) = &mut work.projection_captures {
            let regions = &self.checker.typed.types.region_lists;
            facts.extend(captures.used.drain(..).flat_map(|lifetimes| {
                regions
                    .get(lifetimes)
                    .iter()
                    .copied()
                    .map(|region| RegionFact::equality(body, body, region, region))
            }));
        }
        let added = facts.len() - previous;
        if added != 0
            && let Some(start) = work.alias_bindings_start
        {
            // Local alias proofs are ready before the body's universal
            // bindings close. Publish the completed scopes as one block.
            facts[start..].rotate_right(added);
        }
    }

    pub(super) fn named_alias_reference(&self, ty: Term, bound: Region) -> bool {
        ty.concrete().is_some_and(|ty| {
            self.scratch
                .trait_work
                .named_aliases
                .as_ref()
                .is_some_and(|named| named.references.contains(&(ty, bound)))
        })
    }

    pub(super) fn inspects_bound_call(&self, item: Term) -> bool {
        self.scratch
            .trait_work
            .bound_items
            .as_ref()
            .is_some_and(|items| items.contains(&item))
    }

    pub(super) fn has_competing_const_bound(&self, source: Site) -> bool {
        let work = &self.scratch.trait_work;
        if !self.checker.listing.semantics
            || work.universal_count == 0
            || work.has_universal_aliases()
            || !matches!(
                self.checker.syntax(source),
                Syntax::Qualified(_, Some(_), _)
            )
        {
            return false;
        }
        let Some((site, goal)) = work.pending.last() else {
            return false;
        };
        let Some(subject) = goal.subject.concrete().filter(|_| *site == source) else {
            return false;
        };
        let types = &self.checker.typed.types;
        work.assumptions.for_subject(subject).iter().any(|bound| {
            bound.definition == goal.definition
                && types
                    .arguments
                    .get(bound.arguments)
                    .iter()
                    .zip(&goal.arguments)
                    .any(|(bound, written)| {
                        matches!((bound, written), (Argument::Const(left), Argument::Const(right))
                            if right.is_closed() && left != right)
                    })
        })
    }

    pub(super) fn call_has_named_trait_capture(&mut self, item: Term) -> bool {
        let work = &self.scratch.trait_work;
        if work.universal_aliases.is_empty() {
            return false;
        }
        let (_, Some(Shape::Item(def, _, _, regions))) = self.shape(item) else {
            return false;
        };
        self.trait_item_captures(def, regions)
            .iter()
            .any(|&region| self.scratch.trait_work.is_universal_alias(region))
    }

    fn trait_item_captures(&self, def: DefId, regions: store::List) -> &[Region] {
        if regions == store::List::EMPTY {
            return &[];
        }
        let typed = &self.checker.typed;
        let Some(&(definition, _)) = typed.traits.method_traits.get(&def) else {
            return &[];
        };
        let count = typed
            .types
            .region_lists
            .get(typed.traits.identities[&definition].lifetimes)
            .len();
        let regions = typed.types.region_lists.get(regions);
        &regions[..regions.len().min(count)]
    }

    pub(super) fn prove_captured_call_result(
        &mut self,
        source: Site,
        item: Term,
        result: Term,
    ) -> Result<()> {
        let Some(Shape::Reference(_, region, _)) = self.shape(result).1 else {
            return Ok(());
        };
        let Some(Shape::Item(method, _, _, captures)) = self.shape(item).1 else {
            unreachable!();
        };
        if !self.trait_item_captures(method, captures).contains(&region) {
            return Ok(());
        }
        self.prove_ready_dispatch(source)
    }

    pub(super) fn prove_ready_dispatch(&mut self, source: Site) -> Result<()> {
        let Some((site, goal)) = self.scratch.trait_work.pending.last() else {
            return Ok(());
        };
        let terms = &mut self.scratch.terms;
        if *site != source
            || !matches!(goal.origin, Some(GoalOrigin::Dispatch { .. }))
            || terms.root(goal.subject).concrete().is_none()
            || goal.arguments.iter().any(|&arg| match arg {
                Argument::Type(ty) => terms.root(ty).concrete().is_none(),
                Argument::Const(ConstArgument::Infer(_)) => true,
                Argument::Const(_) => false,
            })
        {
            return Ok(());
        }
        self.prove_last_dispatch()
    }

    pub(super) fn infer_dispatch_result(&mut self, source: Site, result: Term) -> Result<()> {
        let output = match self.shape(result).1 {
            Some(Shape::Reference(_, _, ty)) if self.checker.graph.has_source_sysroot() => ty,
            None => result,
            _ => return Ok(()),
        };
        let Some((site, goal)) = self.scratch.trait_work.pending.last() else {
            return Ok(());
        };
        let terms = &self.scratch.terms;
        let output = terms.find_root(output);
        if *site != source
            || output.concrete().is_some()
            || !matches!(goal.origin, Some(GoalOrigin::Dispatch { .. }))
            || terms.find_root(goal.subject).concrete().is_none()
            || !goal
                .arguments
                .iter()
                .any(|&arg| matches!(arg, Argument::Type(ty) if terms.find_root(ty) == output))
        {
            return Ok(());
        }
        // A receiver can determine a trait argument returned directly or
        // under a borrow. A closure capturing the result needs this type to
        // decide whether a read copies the value or consumes it.
        self.prove_last_dispatch()
    }

    fn prove_last_dispatch(&mut self) -> Result<()> {
        // Leave any unsettled obligation in the body worklist.
        let goal = self
            .scratch
            .trait_work
            .pending
            .pop()
            .ok_or(Missing("pending trait obligation"))?;
        if !matches!(self.prove_body_trait(goal.0, &goal.1)?, Outcome::Proven(_)) {
            self.scratch.trait_work.pending.push(goal);
        }
        Ok(())
    }

    pub(super) fn settle_object_call_result(&mut self, source: Site) -> Result<()> {
        let work = &self.scratch.trait_work;
        if work.projected_result(source).is_some()
            && let Some((site, goal)) = work.pending.last()
            && *site == source
            && let Some(subject) = self.scratch.terms.root(goal.subject).concrete()
            && matches!(self.checker.typed.types.get(subject), Shape::Object(..))
        {
            self.prove_ready_dispatch(source)?;
        }
        Ok(())
    }

    fn dispatch_proof_position(&self) -> FactResult<Option<Position>> {
        (self.checker.inspect_generics && !self.const_query)
            .then(|| Position::body(&self.checker.typed, self.regions.next.get()))
            .transpose()
    }

    fn retain_dispatch_proof(&mut self, source: Site, start: Option<Position>) -> FactResult<()> {
        let Some(start) = start else { return Ok(()) };
        self.checker.typed.retain_dispatch_proof(
            self.regions.root,
            source,
            start,
            self.regions.next.get(),
        )?;

        Ok(())
    }

    pub(super) fn projected_scalar_operand_conflicts(
        &mut self,
        callee: Site,
        index: usize,
        actual: Term,
        expected: Term,
    ) -> FactResult<bool> {
        let work = &self.scratch.trait_work;
        if work.projected_result(callee).is_none() {
            return Ok(false);
        }
        let Some((_, goal)) = work.pending.iter().rev().find(|(site, goal)| {
            *site == callee
                && goal.assumption_only
                && matches!(goal.origin, Some(GoalOrigin::Dispatch { .. }))
        }) else {
            return Ok(false);
        };
        let types = &self.checker.typed.types;
        let terms = &mut self.scratch.terms;
        let (Some(actual), Some(expected), Some(subject)) = (
            terms.root(actual).concrete(),
            terms.root(expected).concrete(),
            terms.root(goal.subject).concrete(),
        ) else {
            return Ok(false);
        };
        if actual == expected
            || !matches!(types.get(actual), Shape::Primitive(_))
            || !matches!(types.get(expected), Shape::Primitive(_))
            || !matches!(types.get(subject), Shape::Projection(..))
        {
            return Ok(false);
        }
        let method = self.checker.references[&callee];
        let Shape::Item(_, signature, ..) = types.get(self.checker.typed.definition_type(method)?)
        else {
            unreachable!();
        };
        let Shape::Function { parameters, .. } = types.get(signature) else {
            unreachable!();
        };
        let Some(&input) = types.lists.get(parameters).get(index) else {
            return Ok(false);
        };
        let Shape::Parameter(parameter, ..) = types.get(input) else {
            return Ok(false);
        };
        // For a direct scalar input there is no further coercion that could
        // meet the retained parent premise. Its projected result cannot be
        // used with this operand.
        Ok(self
            .checker
            .generics
            .argument(goal.definition, &goal.arguments, parameter)
            == Some(Argument::Type(expected.into())))
    }

    pub(super) fn take_operand_dispatch(
        &mut self,
        source: Site,
        result: Term,
        hint: Term,
    ) -> Option<Obligation> {
        let work = &mut self.scratch.trait_work;
        let (site, goal) = work.pending.last()?;
        if *site != source
            || !matches!(goal.origin, Some(GoalOrigin::Dispatch { .. }))
            || !goal.assumption_only
            || goal.arguments.len() < 2
        {
            return None;
        }
        let terms = &mut self.scratch.terms;
        let subject = terms.root(goal.subject).concrete()?;
        let types = &self.checker.typed.types;
        let result = terms.root(result);
        let hint = terms.root(hint);
        if terms.shape(types, hint).is_none()
            || terms.shape(types, result).is_some()
            || !goal
                .arguments
                .iter()
                .any(|&argument| matches!(argument, Argument::Type(ty) if terms.root(ty) == result))
        {
            return None;
        }
        let mut projected = false;
        let mut independent = false;
        for bound in work.assumptions.for_subject(subject) {
            if bound.definition == goal.definition {
                if bound.contains_projection(types) {
                    projected = true;
                } else {
                    independent = true;
                }
                if projected && independent {
                    break;
                }
            }
        }
        if !projected || !independent {
            return None;
        }
        // Let the operands establish an independent complete assumption
        // before their result is related to the surrounding expression.
        work.pending.pop()
    }

    pub(super) fn settle_operand_dispatch(
        &mut self,
        dispatch: Obligation,
        result: Term,
    ) -> Result<()> {
        let result = self.scratch.terms.root(result);
        let known_input = dispatch.1.arguments.iter().any(|&argument| {
            if let Argument::Type(ty) = argument {
                let ty = self.scratch.terms.root(ty);
                ty != result && ty.concrete().is_some()
            } else {
                false
            }
        });
        if !known_input
            || !matches!(
                self.prove_body_trait(dispatch.0, &dispatch.1)?,
                Outcome::Proven(_)
            )
        {
            self.scratch.trait_work.pending.push(dispatch);
        }
        Ok(())
    }

    pub(super) fn inferred_trait_result_capture(
        &mut self,
        def: DefId,
        signature: Term,
        regions: store::List,
        hint: Term,
    ) -> Option<Reference> {
        if self.scratch.trait_work.universal_count == 0 || regions == store::List::EMPTY {
            return None;
        }
        let expected = Reference::from_shape(self.shape(hint).1)?;
        if !matches!(expected.region, Region::Bound { depth: 0, .. }) {
            return None;
        }
        let Some(Shape::Function { result, .. }) = self.shape(signature).1 else {
            return None;
        };
        let Some(Shape::Reference(_, capture @ Region::Pending(_), _)) = self.shape(result).1
        else {
            return None;
        };
        if !self.trait_item_captures(def, regions).contains(&capture)
            || self.scratch.trait_work.is_universal_alias(capture)
        {
            return None;
        }
        Some(expected)
    }

    pub(super) fn retain_inferred_trait_result(&mut self, source: Site, expected: Reference) {
        self.open_dispatch_aliases(source);
        // The caller's result type has a body-local spelling in the same
        // environment as the trait capture and its implementation witness.
        let region = self.scratch.trait_work.universal_alias(expected.region);
        if let Some(referent) = self.scratch.terms.root(expected.referent).concrete() {
            self.checker
                .typed
                .types
                .intern(Shape::Reference(expected.mutable, region, referent));
        }
    }

    pub(super) fn record_trait_call_input(
        &mut self,
        source: Site,
        parameter: Term,
        value: Term,
        previous: Option<NonZeroU32>,
    ) -> FactResult<Option<NonZeroU32>> {
        let types = &self.checker.typed.types;
        let mut needs_provenance = |term| {
            self.scratch
                .terms
                .root(term)
                .concrete()
                .is_none_or(|ty| types.has_regions(ty) || types.has_parameters(ty))
        };
        Ok(if needs_provenance(parameter) || needs_provenance(value) {
            Some(self.scratch.trait_work.push_call_input(CallInput {
                source,
                parameter,
                value,
                previous,
            })?)
        } else {
            previous
        })
    }

    fn trait_assumptions_use_universals(&mut self, owner: DefId) -> bool {
        let typed = &self.checker.typed;
        let walk = &mut self.scratch.region_types;
        let implicit = typed
            .traits
            .method_traits
            .get(&owner)
            .map(|&(decl, _)| typed.traits.identities[&decl])
            .or_else(|| typed.traits.identities.get(&owner).copied());
        implicit.is_some_and(|goal| goal.uses_outer_lifetimes(typed, walk))
            || self
                .checker
                .owner_predicates(owner)
                .iter()
                .any(|&(_, predicate)| match predicate {
                    Predicate::Trait(goal) => goal.uses_outer_lifetimes(typed, walk),
                    Predicate::ForAll(id) => match typed.quantified(id).predicate {
                        Predicate::Trait(goal) => goal.uses_lifetime_frame(typed, walk, 1),
                        Predicate::ProjectionEq(left, right) => {
                            [left, right].into_iter().any(|ty| {
                                walk.summary(typed, ty)
                                    .free
                                    .iter()
                                    .any(|region| matches!(region, Region::Bound { depth: 1, .. }))
                            })
                        }
                        _ => false,
                    },
                    _ => false,
                })
    }

    pub(super) fn queue_item_traits(&mut self, site: Site, def: DefId) {
        for index in 0..self.checker.owner_predicates(def).len() {
            match self.checker.owner_predicates(def)[index].1 {
                Predicate::Trait(goal) => self.queue_trait(site, goal),
                Predicate::ForAll(id) => self.queue_quantified(site, id),
                Predicate::ProjectionEq(left, right) => {
                    self.queue_projection_equality(site, left, right);
                }
                _ => {}
            }
        }
    }

    pub(super) fn queue_trait(&mut self, site: Site, goal: Application) {
        let goal = Goal::from_application(&self.checker.typed.types, goal);
        self.scratch.trait_work.pending.push((site, goal));
    }

    pub(super) fn queue_projected_nominal_trait(&mut self, site: Site, goal: Application) {
        let mut goal = Goal::from_application(&self.checker.typed.types, goal);
        goal.origin = Some(GoalOrigin::ProjectedNominal);
        self.scratch.trait_work.pending.push((site, goal));
    }

    pub(super) fn queue_lifetime_record_trait(&mut self, site: Site, goal: Application) {
        if self.allocate_universal_aliases(site) {
            self.scratch.trait_work.record_alias_source = Some(site);
        }
        let aliases = &self.scratch.trait_work.universal_aliases;
        let goal = goal.substitute_regions(
            &mut self.checker.typed.types,
            &mut self.scratch.substitutions,
            &Substitution {
                arguments: aliases,
                captures: &[],
                remove_binder: false,
            },
        );
        self.queue_projected_nominal_trait(site, goal);
    }

    pub(super) fn queue_annotation_trait(&mut self, site: Site, mut goal: Application) {
        let aliases = &self.scratch.trait_work.universal_aliases;
        if !aliases.is_empty() {
            goal = goal.substitute_regions(
                &mut self.checker.typed.types,
                &mut self.scratch.substitutions,
                &Substitution {
                    arguments: aliases,
                    captures: &[],
                    remove_binder: false,
                },
            );
        }
        let mut goal = Goal::from_application(&self.checker.typed.types, goal);
        goal.origin = Some(GoalOrigin::Annotation);
        self.scratch.trait_work.pending.push((site, goal));
    }

    pub(super) fn stage_nominal_type_contracts(&mut self, site: Site, ty: TypeId) -> Result<()> {
        if matches!(
            self.checker.typed.types.get(ty),
            Shape::Primitive(_) | Shape::Never | Shape::Parameter(..)
        ) {
            return Ok(());
        }
        let mut contracts = self
            .scratch
            .trait_work
            .type_contracts
            .take()
            .unwrap_or_default();
        if let Some(range) = contracts.inputs.get(&ty).cloned() {
            contracts.staged.extend(
                contracts.requirements[range]
                    .iter()
                    .map(|&predicate| (site, predicate)),
            );
        } else {
            self.collect_nominal_type_contracts(site, ty, &mut contracts)?;
        }
        self.scratch.trait_work.type_contracts = Some(contracts);
        Ok(())
    }

    pub(super) fn prove_early_constant_result(&mut self, site: Site, ty: TypeId) -> Result<bool> {
        let start = self.scratch.trait_work.staged_contracts();
        self.stage_nominal_type_contracts(site, ty)?;
        let has_requirements = self.scratch.trait_work.staged_contracts() != start;
        self.finish_nominal_type_contracts(start, GoalOrigin::EarlyConstantType)?;
        Ok(has_requirements)
    }

    pub(super) fn finish_indirect_call_contracts(
        &mut self,
        start: usize,
        executes: bool,
    ) -> Result<()> {
        self.finish_nominal_type_contracts(start, GoalOrigin::Callable { executes })
    }

    fn finish_nominal_type_contracts(&mut self, start: usize, origin: GoalOrigin) -> Result<()> {
        let Some(mut contracts) = self.scratch.trait_work.type_contracts.take() else {
            return Ok(());
        };
        for (site, requirement) in contracts.staged.drain(start..) {
            match requirement {
                Predicate::Trait(application) => {
                    let mut goal = Goal::from_application(&self.checker.typed.types, application);
                    goal.origin = Some(origin);
                    // An early value already has canonical result inputs.
                    // Settle its proofs before retaining work for body inference.
                    if matches!(origin, GoalOrigin::EarlyConstantType) {
                        let terms = contracts.early_terms.get_or_insert_with(Box::default);
                        terms.reset();
                        self.prepare_trait_assumptions()?;
                        if matches!(
                            self.prove_trait(site, &goal, None, Some(terms), None)?,
                            Outcome::Proven(_)
                        ) {
                            continue;
                        }
                    }
                    self.scratch.trait_work.pending.push((site, goal));
                }
                Predicate::ProjectionEq(left, right) => {
                    self.queue_projection_equality(site, left, right);
                }
                _ => unreachable!(),
            }
        }
        self.scratch.trait_work.type_contracts = Some(contracts);
        Ok(())
    }

    fn collect_nominal_type_contracts(
        &mut self,
        site: Site,
        input: TypeId,
        contracts: &mut NominalTypeContracts,
    ) -> Result<()> {
        let start = contracts.requirements.len();
        let mut cache_input = contracts.inputs.len() < NominalTypeContracts::INPUT_LIMIT;
        let early = self.const_query && !self.checker.status.aggregate_properties_ready;
        contracts.walk.start([input]);
        while let Some((ty, depth)) = contracts.walk.next(&self.checker.typed.types) {
            let shape = self.checker.typed.types.get(ty);
            if early && let Shape::Aggregate(def, index, ..) = shape {
                self.checker.require_nominal_predicates(def, index)?;
            }
            if !self.checker.generics.has_nominal_trait_bounds(Some(shape)) {
                continue;
            }
            self.with_nominal_requirements(site, ty, true, |body, predicates| {
                for &predicate in predicates {
                    let Some(requirement) = rebase_callable_requirement(
                        &mut body.checker.typed.types,
                        &mut body.scratch.substitutions,
                        predicate,
                        depth,
                    ) else {
                        continue;
                    };
                    contracts.staged.push((site, requirement));
                    if cache_input
                        && contracts.requirements.len() == NominalTypeContracts::REQUIREMENT_LIMIT
                    {
                        cache_input = false;
                        contracts.requirements.truncate(start);
                    }
                    if cache_input {
                        contracts.requirements.push(requirement);
                    }
                }
                Ok(())
            })?;
        }
        if cache_input {
            contracts
                .inputs
                .insert(input, start..contracts.requirements.len());
        }
        Ok(())
    }

    pub(super) fn with_nominal_requirements(
        &mut self,
        site: Site,
        ty: TypeId,
        trait_bounds: bool,
        use_predicates: impl FnOnce(&mut Self, &[Predicate]) -> Result<()>,
    ) -> Result<()> {
        if !trait_bounds {
            let predicates = self.checker.nominal_requirements(site, ty, false)?;
            return use_predicates(self, &predicates);
        }
        let mut recent = self
            .scratch
            .trait_work
            .nominal_requirements
            .take()
            .unwrap_or_default();
        if recent.ty != Some(ty) {
            // Capability properties can settle during inference. Keep those
            // requirements and let their consumer check the current properties.
            recent.predicates = self.checker.nominal_requirements(site, ty, true)?;
            recent.ty = Some(ty);
        }
        let result = use_predicates(self, &recent.predicates);
        self.scratch.trait_work.nominal_requirements = Some(recent);
        result
    }

    pub(super) fn specialize_trait_regions(
        &mut self,
        goal: Application,
        env: &Substitution<'_>,
    ) -> Application {
        goal.substitute_regions(
            &mut self.checker.typed.types,
            &mut self.scratch.substitutions,
            env,
        )
    }

    fn collect_callable_traits(&mut self) -> Result<()> {
        self.gather_callable_traits(None)
    }

    pub(super) fn captured_result_callee(&self, site: Site) -> Option<(Site, DefId)> {
        let (callee, def) = self.quantified_callee(site)?;
        let projection = self.checker.captured_result_proof(def)?;
        let receiver = self.checker.projection_goal(projection).1.subject;
        Some((callee, self.checker.projection_goal(receiver).1.definition))
    }

    pub(super) fn prove_captured_result_parent(&mut self, callee: (Site, DefId)) -> Result<()> {
        self.prepare_trait_assumptions()?;
        self.gather_callable_traits(Some(callee))
    }

    fn gather_callable_traits(&mut self, captured_parent: Option<(Site, DefId)>) -> Result<()> {
        if !self.checker.has_trait_predicates() {
            return Ok(());
        }
        let end = self.scratch.generic_items.len();
        for index in self.scratch.trait_work.gathered_items..end {
            let (site, item) = self.scratch.generic_items[index];
            let (item, Some(Shape::Item(def, signature, arguments, captures))) = self.shape(item)
            else {
                continue;
            };
            let specialized = self.scratch.generic_predicates.get(&(site, def));
            let goals: Vec<_> = if let Some(predicates) = specialized {
                predicates
                    .iter()
                    .filter_map(|&predicate| match predicate {
                        Predicate::Trait(goal) => Some(goal),
                        _ => None,
                    })
                    .collect()
            } else {
                self.checker
                    .owner_predicates(def)
                    .iter()
                    .chain(
                        self.checker
                            .typed
                            .traits
                            .elaborated
                            .get(&def)
                            .into_iter()
                            .flatten(),
                    )
                    .filter_map(|&(_, predicate)| match predicate {
                        Predicate::Trait(goal) => Some(goal),
                        _ => None,
                    })
                    .collect()
            };
            let scoped_equations = self.checker.inspect_traits
                && !self.checker.caller_signature_equations(def).is_empty()
                && !self.checker.has_projected_signature(def);
            if goals.is_empty() && !scoped_equations {
                continue;
            }
            let mut actuals = self
                .scratch
                .terms
                .item_arguments(&self.checker.typed.types, item, arguments)
                .to_vec();
            // An argument inferred before this obligation was collected can
            // carry a free lifetime, which must shift under a callable binder.
            for argument in &mut actuals {
                if let Argument::Type(ty) = argument {
                    *ty = self.scratch.terms.root(*ty);
                }
            }
            if scoped_equations {
                self.open_callable_equations(site, def, &actuals)?;
            }
            if self.prove_ordered_callable_predicates(
                site,
                (def, signature, captures),
                &actuals,
                &goals,
            )? {
                continue;
            }
            for goal in goals {
                if let Some(receiver) =
                    self.completed_header_receiver_goal(def, signature, captures, goal)
                {
                    if !matches!(self.prove_body_trait(site, &receiver)?, Outcome::Proven(_)) {
                        self.scratch.trait_work.pending.push((site, receiver));
                    }
                    continue;
                }
                let goal = self.apply_callable_trait(site, def, goal, (&actuals, false))?;
                if captured_parent == Some((site, goal.definition))
                    && matches!(self.prove_body_trait(site, &goal)?, Outcome::Proven(_))
                {
                    continue;
                }
                self.scratch.trait_work.pending.push((site, goal));
            }
        }
        self.scratch.trait_work.gathered_items = end;
        Ok(())
    }

    pub(super) fn solve_callable_traits(&mut self) -> Result<()> {
        self.prepare_trait_assumptions()?;
        self.collect_callable_traits()?;
        self.solve_queued_traits()?;
        if self.finish_record_field_storage()? {
            self.finish_local_projections()?;
        }
        // Generic item completion records the last outlives use for an
        // explicit projection argument before closing its caller alias.
        if !self.has_explicit_projection_arguments()
            && let Some(source) = self.scratch.trait_work.dispatch_alias_source.take()
        {
            self.bind_universal_aliases(source);
        }
        Ok(())
    }

    pub(super) fn finish_explicit_projection_aliases(&mut self) {
        if let Some(source) = self.scratch.trait_work.dispatch_alias_source.take() {
            self.bind_universal_aliases(source);
        }
    }

    /// Whether ordinary proof progress has a goal it could select now.
    pub(super) fn has_open_callable_traits(&self) -> bool {
        let work = &self.scratch.trait_work;
        !work.pending.is_empty()
            || work.readiness.is_some()
            || self.checker.has_trait_predicates()
                && work.gathered_items < self.scratch.generic_items.len()
    }

    // A consumer of an inferred type can request ordinary proof progress
    // before the body is complete. Keep unsettled goals for body completion:
    // later equations may still select an impl or determine a numeric input.
    pub(super) fn advance_callable_traits(&mut self) -> Result<()> {
        self.collect_callable_traits()?;
        let mut pending = std::mem::take(&mut self.scratch.trait_work.pending);
        let mut readiness = self.scratch.trait_work.readiness.take();
        for goal in pending.drain(..) {
            let outcome = self.prove_body_trait(goal.0, &goal.1)?;
            if !matches!(outcome, Outcome::Proven(_)) {
                let readiness = readiness.get_or_insert_with(Box::default);
                let index = u32::try_from(readiness.blocked.len())?;
                readiness.blocked.push(None);
                self.park_trait(readiness, index, goal, Vec::new())?;
                if matches!(outcome, Outcome::Partial) {
                    // A unique partial implementation can expose inputs
                    // needed by its own earlier conditions.
                    readiness.ready.push(index);
                }
            }
        }
        if let Some(readiness) = &mut readiness {
            loop {
                readiness.ready.sort_unstable();
                readiness.ready.dedup();
                for index in 0..readiness.ready.len() {
                    let id = readiness.ready[index];
                    if let Some((goal, previous)) = readiness.blocked[id as usize].take()
                        && !matches!(self.prove_body_trait(goal.0, &goal.1)?, Outcome::Proven(_))
                    {
                        self.park_trait(readiness, id, goal, previous)?;
                    }
                }
                readiness.ready.clear();
                self.scratch.terms.ready_observers(&mut readiness.ready);
                if readiness.ready.is_empty() {
                    break;
                }
            }
        }
        self.scratch.trait_work.pending = pending;
        self.scratch.trait_work.readiness = readiness;
        Ok(())
    }

    /// Selects the pending method dispatch goals whose trait arguments
    /// still include `input` before an argument meets it. rustc resolves
    /// that input with the call's obligations first, so a unique
    /// implementation fixes it and the argument coerces to the header's
    /// type. A caller premise for the trait, quantified or not, instead
    /// fixes the input once the operand is checked, and an unproven goal
    /// stays pending. A type parameter of the method itself, as `B` of
    /// `fold<B, F>`, is no trait input: its argument infers it.
    ///
    /// Only the dispatch goal moves. The method's callable bounds, such as
    /// `F: FnMut(B, Self::Item) -> B`, are collected after the arguments,
    /// once a closure argument has settled the holes they name.
    pub(super) fn advance_dispatch_input(&mut self, input: Term) -> Result<()> {
        let input = self.scratch.terms.find_root(input);
        let scratch = &self.scratch;
        if !scratch
            .trait_work
            .pending
            .iter()
            .any(|(_, goal)| dispatch_takes(&scratch.terms, goal, input))
        {
            return Ok(());
        }
        self.prepare_trait_assumptions()?;
        let mut index = 0;
        while let Some((site, goal)) = self.scratch.trait_work.pending.get(index) {
            let work = &self.scratch.trait_work;
            if dispatch_takes(&self.scratch.terms, goal, input)
                && work.assumptions.matching(goal.definition).is_empty()
                && !work.assumptions.has_quantified_trait(goal.definition)
            {
                let (site, goal) = (*site, goal.clone());
                self.scratch.trait_work.proof.open_header_lifetimes = true;
                let outcome = self.prove_body_trait(site, &goal);
                self.scratch.trait_work.proof.open_header_lifetimes = false;
                if matches!(outcome?, Outcome::Proven(_)) {
                    self.scratch.trait_work.pending.remove(index);
                    continue;
                }
            }
            index += 1;
        }
        Ok(())
    }

    fn park_trait(
        &mut self,
        readiness: &mut Readiness,
        id: u32,
        obligation: Obligation,
        mut previous: Vec<Dependency>,
    ) -> Result<()> {
        let (site, goal) = &obligation;
        let dependencies = &mut readiness.dependencies;
        dependencies.clear();
        self.scratch
            .terms
            .dependencies(
                &self.checker.typed.types,
                std::iter::once(Argument::Type(goal.subject)).chain(goal.arguments.iter().copied()),
                dependencies,
            )
            .map_err(|failure| self.checker.error(*site, failure.message()))?;
        for &dependency in dependencies.iter() {
            if previous.binary_search(&dependency).is_err() {
                self.scratch.terms.observe(dependency, id);
            }
        }
        std::mem::swap(&mut previous, dependencies);
        readiness.blocked[id as usize] = Some((obligation, previous));
        Ok(())
    }

    fn apply_callable_trait(
        &mut self,
        site: Site,
        def: DefId,
        goal: Application,
        (actuals, symbolic): (&[Argument], bool),
    ) -> Result<Goal> {
        let owner = self.generic_owner(def);
        let mut goal = Goal::from_application(&self.checker.typed.types, goal);
        let deferred_inputs = !symbolic
            && self.checker.for_lowir
            && actuals.iter().any(|arg| match *arg {
                Argument::Type(term) => self.scratch.terms.find_root(term).concrete().is_none(),
                Argument::Const(value) => matches!(value, ConstArgument::Infer(_)),
            });
        let apply = |body: &mut Self, ty| {
            if deferred_inputs && body.checker.typed.types.contains_projection(ty) {
                body.instantiate_callable_predicate_type(site, owner, ty, actuals)
            } else if symbolic {
                // A predicate owns the selection of its projected subject.
                Annotation::new(
                    body.checker,
                    &mut body.scratch.terms,
                    &mut body.scratch.annotations,
                    None,
                    None,
                )
                .substitute_generic_type(site, owner, ty, &[], actuals)
            } else {
                body.apply_function_arguments(site, owner, ty, actuals)
            }
        };
        goal.subject = apply(self, goal.subject.resolved_type()?)?;
        for argument in &mut goal.arguments {
            *argument = match *argument {
                Argument::Type(ty) => Argument::Type(apply(self, ty.resolved_type()?)?),
                Argument::Const(ConstArgument::Parameter(param)) => self
                    .function_argument(owner, actuals, param)
                    .unwrap_or(*argument),
                Argument::Const(_) => *argument,
            };
        }
        Ok(goal)
    }

    pub(super) fn pause_closure_traits(&mut self) {
        self.scratch.terms.leave_observer_scope();
        self.scratch.trait_work.requeue_blocked();
    }

    pub(super) fn solve_queued_traits(&mut self) -> Result<()> {
        if self.scratch.trait_work.requeue_blocked() {
            self.scratch.terms.stop_observing();
        }
        let mut pending = std::mem::take(&mut self.scratch.trait_work.pending);
        let mut defaulted = false;
        let mut retried_partial = false;
        loop {
            let mut progress = false;
            let mut partial = false;
            let mut first_opaque = false;
            let mut first_lifetime_mismatch = false;
            let mut first_deferred = false;
            let mut first_negative = false;
            for obligation in pending.drain(..) {
                match self.prove_body_trait(obligation.0, &obligation.1)? {
                    Outcome::Proven(evidence) => {
                        if matches!(obligation.1.origin, Some(GoalOrigin::ProjectedNominal))
                            && let Evidence::Assumed(application) = evidence
                        {
                            self.retain_record_result_assumption(obligation.0, application);
                        }
                        if matches!(obligation.1.origin, Some(GoalOrigin::Dispatch { .. }))
                            && let Evidence::Assumed(application) = evidence
                            && self.scratch.trait_work.header_receiver_use
                                == Some((obligation.0, application.subject))
                        {
                            self.retain_header_receiver_parent(obligation.0, application.subject);
                        }
                        progress = true;
                    }
                    outcome => {
                        if self.scratch.trait_work.deferred.is_empty() {
                            first_deferred = matches!(outcome, Outcome::Deferred);
                            first_negative = matches!(outcome, Outcome::Missing)
                                && self.scratch.trait_work.proof.evidence.rejected_negative;
                            first_opaque = matches!(outcome, Outcome::Missing)
                                && self.scratch.trait_work.proof.evidence.opaque_assumption;
                            first_lifetime_mismatch = matches!(outcome, Outcome::Missing)
                                && self.scratch.trait_work.proof.callable_lifetime_mismatch;
                        }
                        partial |= matches!(outcome, Outcome::Partial);
                        self.scratch.trait_work.deferred.push(obligation);
                    }
                }
            }
            std::mem::swap(&mut pending, &mut self.scratch.trait_work.deferred);
            if pending.is_empty() {
                self.scratch.trait_work.pending = pending;
                return Ok(());
            }
            if progress || partial && !retried_partial {
                retried_partial = !progress;
                continue;
            }
            if partial
                && self.checker.for_lowir
                && self.infer_pending_operand_equations(Some(&pending))?
            {
                continue;
            }
            if defaulted {
                if self.checker.for_lowir
                    && self
                        .scratch
                        .local_projections
                        .pending
                        .as_deref()
                        .is_some_and(super::super::declarations::traits::projections::LocalProjections::has_selected_inferred_results)
                {
                    // A consumer may have fixed the output of an associated
                    // result. Complete the selected parent's premises in
                    // the same inference arena before rejecting its trait.
                    self.finish_local_projections()?;
                    continue;
                }
                let (site, goal) = &pending[0];
                if first_lifetime_mismatch {
                    return Err(self.checker.error(*site, super::super::regions::OUTLIVES));
                }
                if first_deferred
                    && self.checker.for_lowir
                    && matches!(goal.origin, Some(GoalOrigin::Dispatch { .. }))
                    && let Some(source) = self.unresolved_child_dispatch(*site, goal)
                {
                    return Err(self.checker.error(source, UNSATISFIED));
                }
                let message = if first_negative {
                    "negative implementation cannot become positive trait evidence"
                } else if first_opaque && matches!(goal.origin, Some(GoalOrigin::Dispatch { .. })) {
                    Failure::OpaqueProjection.message()
                } else if matches!(
                    goal.origin,
                    Some(
                        GoalOrigin::Annotation
                            | GoalOrigin::Callable { .. }
                            | GoalOrigin::EarlyConstantType
                    )
                ) {
                    "user trait obligation requires a matching assumption or implementation"
                } else {
                    UNSATISFIED
                };
                return Err(self.callable_requirement_failure(*site, goal, message));
            }
            defaulted = true;
            for (site, goal) in &pending {
                for term in
                    std::iter::once(goal.subject).chain(goal.arguments.iter().filter_map(|arg| {
                        match arg {
                            Argument::Type(term) => Some(*term),
                            Argument::Const(_) => None,
                        }
                    }))
                {
                    match self
                        .scratch
                        .terms
                        .finish(&mut self.checker.typed.types, term)
                    {
                        Ok(_) | Err(Failure::Unresolved) => {}
                        Err(failure) => return Err(self.checker.error(*site, failure.message())),
                    }
                }
            }
        }
    }

    pub(super) fn prove_body_trait(&mut self, site: Site, goal: &Goal) -> Result<Outcome> {
        use crate::names::source_bindings::Role;
        self.prepare_trait_assumptions()?;
        if self.checker.inspect_legacy_receivers()
            && self.checker.graph.role(Role::Pin).is_some()
            && Some(goal.definition) == self.checker.graph.role(Role::Deref)
            && matches!(goal.origin, None | Some(GoalOrigin::Callable { .. }))
            && let Some(ty) = self.scratch.terms.root(goal.subject).concrete()
            && matches!(self.checker.typed.types.get(ty), Shape::Reference(..))
        {
            declarations::traits::retain_condition_shape(
                &mut self.checker.typed.types,
                &mut super::super::regions::substitute::Substituter::default(),
                ty,
            );
        }
        if self.checker.for_lowir
            && (self.checker.graph.call_trait(goal.definition).is_some()
                || self.checker.graph.source_call_trait(goal.definition)
                || self
                    .checker
                    .graph
                    .source_async_call_kind(goal.definition)
                    .is_some())
        {
            self.prepare_callable_opaque_subject(site, goal.subject)?;
        }
        if self.checker.typed.types.has_object_types()
            && let Some(subject) = self.scratch.terms.root(goal.subject).concrete()
        {
            self.prepare_object_contract(subject);
        }
        if matches!(goal.origin, Some(GoalOrigin::Dispatch { .. }))
            && self
                .scratch
                .trait_work
                .pending_projection(site, goal.definition)
            && let Some(subject) = self.scratch.terms.root(goal.subject).concrete()
        {
            // Dispatch and its result normalization consume the same
            // published premises, including when an operand inferred Self.
            self.prepare_opaque_contract(site, subject)?;
        }
        let closure_inputs = if self.checker.for_lowir
            && matches!(goal.origin, None | Some(GoalOrigin::Callable { .. }))
            && (self.checker.graph.call_trait(goal.definition).is_some()
                || self.checker.graph.source_call_trait(goal.definition))
        {
            self.late_closure_input_witnesses(goal)
        } else {
            None
        };
        let outcome = self.prove_trait(site, goal, None, None, None)?;
        if let Outcome::Proven(_) = outcome
            && let Some((closure, inputs)) = closure_inputs
        {
            self.scratch
                .late_closure_inputs
                .get_or_insert_with(Box::default)
                .entry(closure)
                .or_default()
                .extend(inputs);
        }
        Ok(outcome)
    }

    fn prepare_callable_opaque_subject(&mut self, site: Site, mut subject: Term) -> Result<()> {
        loop {
            let (term, shape) = self.shape(subject);
            match shape {
                Some(Shape::Reference(_, _, target)) => subject = target,
                Some(Shape::Opaque(..)) => {
                    if let Some(ty) = self
                        .scratch
                        .terms
                        .finish_known(&mut self.checker.typed.types, term)
                        .map_err(|failure| self.checker.error(site, failure.message()))?
                    {
                        self.prepare_opaque_contract(site, ty)?;
                    }
                    return Ok(());
                }
                _ => return Ok(()),
            }
        }
    }

    pub(super) fn prove_constant_trait(
        &mut self,
        site: Site,
        goal: &Goal,
        request: (DefId, Option<TypeId>),
        (inspect, resumed): (bool, bool),
    ) -> Result<(Outcome, ConstantWitnesses)> {
        self.prepare_trait_assumptions()?;
        let mut opened = ConstantWitnesses {
            request: (self.const_query && self.initializer.is_none()).then_some(request),
            header_argument: (self.const_query
                && self.initializer.is_none()
                && inspect
                && self.checker.header_readiness.is_some())
            .then(|| (self.checker.const_argument_header_revision(), resumed)),
            selection: store::List::EMPTY,
            receiver: None,
            referent: None,
            declared_result: false,
            follows_initializer: false,
        };
        let outcome = self.prove_trait(site, goal, None, None, inspect.then_some(&mut opened))?;
        Ok((outcome, opened))
    }

    pub(super) fn prove_closed_pattern_trait(
        &mut self,
        site: Site,
        goal: &Goal,
    ) -> Result<Outcome> {
        self.prove_trait(site, goal, Some(&Assumptions::default()), None, None)
    }

    pub(super) fn prove_trait(
        &mut self,
        site: Site,
        goal: &Goal,
        value_environment: Option<&Assumptions>,
        proof_terms: Option<&mut Terms>,
        mut constant_witnesses: Option<&mut ConstantWitnesses>,
    ) -> Result<Outcome> {
        let dispatch_scope = if self.checker.inspect_generics
            && value_environment.is_none()
            && matches!(goal.origin, Some(GoalOrigin::Dispatch { .. }))
            && goal.lifetimes == store::List::EMPTY
        {
            self.dispatch_proof_position()?
        } else {
            None
        };
        let method_scope = dispatch_scope.and_then(|start| {
            let binders = self
                .checker
                .references
                .get(&site)
                .and_then(|&method| self.checker.borrowed_associated_output(method))
                .or_else(|| {
                    self.checker
                        .has_region_free_projected_method(site)
                        .then_some(0)
                })?;
            Some((binders, start))
        });
        let work = &mut self.scratch.trait_work;
        let witness_base = self.regions.next;
        let body_condition_mode = (value_environment.is_none()
            && !self.const_query
            && matches!(
                goal.origin,
                None | Some(GoalOrigin::Callable { executes: true })
            ))
        .then_some(self.checker.inspect_generics);
        let terms = proof_terms.unwrap_or(&mut self.scratch.terms);
        let mut prove = |checker: &mut Checker<'_>| {
            work.proof.prove_with_constant(
                (checker, site, terms),
                value_environment.unwrap_or(&work.assumptions),
                goal,
                value_environment.is_none().then_some(witness_base),
                (
                    constant_witnesses
                        .as_ref()
                        .and_then(|opened| opened.request),
                    body_condition_mode,
                ),
            )
        };
        let outcome = if self.const_query && self.checker.status.aggregate_properties_ready {
            self.checker.with_demanded_storage(prove)?
        } else {
            prove(self.checker)?
        };
        let mut value_evidence = None;
        if matches!(goal.origin, Some(GoalOrigin::EarlyConstant))
            && work.proof.opened_witnesses(witness_base)
            && !work.proof.equalities.is_empty()
            && let Outcome::Proven(Evidence::Implemented {
                implementation,
                arguments,
                lifetimes,
            }) = outcome
        {
            if let Some(opened) = constant_witnesses.as_deref_mut() {
                opened.selection = lifetimes;
            }
            // The value uses the caller captures. The requesting body still
            // owns the independently opened witnesses and all their debts.
            let first_selection = match work.proof.constant_receiver {
                Some(
                    ConstantReceiverScope::Inferred(end) | ConstantReceiverScope::Declaration(end),
                ) => end,
                _ => witness_base,
            };
            let (arguments, lifetimes) = work
                .witness_captures
                .get_or_insert_with(Box::default)
                .captures(
                    &mut self.checker.typed.types,
                    first_selection,
                    work.proof.equalities.iter().copied(),
                    arguments,
                    lifetimes,
                );
            value_evidence = Some(Evidence::Implemented {
                implementation,
                arguments,
                lifetimes,
            });
        }
        if let Some(opened) = constant_witnesses {
            let selected = matches!(outcome, Outcome::Proven(Evidence::Implemented { .. }));
            opened.retain_proof_scopes(
                self.checker,
                &mut work.proof,
                site,
                (goal, selected),
                &mut self.regions,
            )?;
        }
        if matches!(goal.origin, Some(GoalOrigin::Quantified { .. })) {
            work.proof.publish_quantified_witnesses(
                site,
                &mut self.regions,
                &mut self.checker.typed.regions,
            );
        } else {
            work.proof
                .publish_witnesses(site, &mut self.regions, &mut self.checker.typed.regions);
        }
        if let Outcome::Proven(_) = outcome {
            self.publish_proven_trait(
                site,
                goal,
                &outcome,
                value_environment.is_none(),
                witness_base,
                (dispatch_scope, method_scope),
            )?;
        }
        if let Outcome::Proven(evidence) = &outcome
            && value_environment.is_none()
            && matches!(goal.origin, Some(GoalOrigin::Dispatch { .. }))
            && let Some(pending) = self
                .scratch
                .trait_work
                .take_projected_result(site, goal.definition)
        {
            // An implicit dereference can prove a different trait at this site.
            // Only the method's dispatch supplies its associated result.
            if self.checker.inspect_traits && matches!(evidence, Evidence::Implemented { .. }) {
                self.retain_projected_dispatch(site, goal, pending.result.declaration)?;
            }
            self.resolve_projected_result(site, pending.result, goal, evidence)?;
            if let Some(item) = pending.stored
                && self
                    .scratch
                    .terms
                    .finish_known(&mut self.checker.typed.types, item)
                    .map_err(|failure| self.checker.error(site, failure.message()))?
                    .is_some()
            {
                // Its checked signature now carries the result. Subsequent
                // calls can open that signature without reapplying the projection.
                self.scratch
                    .trait_work
                    .projected_results
                    .as_mut()
                    .ok_or(Missing("projected results"))?
                    .items
                    .remove(&item);
            }
        }
        if value_environment.is_none()
            && let Outcome::Proven(Evidence::Implemented {
                implementation,
                lifetimes,
                ..
            }) = outcome
        {
            self.retain_folded_parent(site, goal, implementation, lifetimes)?;
        }
        Ok(value_evidence.map_or(outcome, Outcome::Proven))
    }

    fn publish_proven_trait(
        &mut self,
        site: Site,
        goal: &Goal,
        outcome: &Outcome,
        body_environment: bool,
        witness_base: NonZeroU32,
        (dispatch_scope, method_scope): (Option<Position>, Option<(u32, Position)>),
    ) -> Result<()> {
        let work = &mut self.scratch.trait_work;
        let condition_start = work
            .proof
            .has_implementation_conditions()
            .then(|| Position::body(&self.checker.typed, witness_base.get()))
            .transpose()?;
        if matches!(goal.origin, Some(GoalOrigin::Callable { executes: false })) {
            // Type checking still selects a valid implementation.
            // Region proof needs its constraints only on reachable calls.
            work.proof
                .requirements
                .retain(|predicate| matches!(predicate, Predicate::Capability(..)));
            work.proof.equalities.clear();
        }
        if self.checker.listing.semantics
            && matches!(outcome, Outcome::Proven(Evidence::Assumed(_)))
            && goal.subject.concrete().is_none()
        {
            // An assumption can determine the input of a structural goal.
            // Retain the resulting subject once its equations are committed.
            self.scratch
                .terms
                .finish_known(&mut self.checker.typed.types, goal.subject)
                .map_err(|failure| self.checker.error(site, failure.message()))?;
        }
        self.publish_trait_region_requirements(site, goal);
        let work = &mut self.scratch.trait_work;
        if let Some(start) = condition_start {
            let typed = &mut self.checker.typed;
            let end = Position::body(typed, self.regions.next.get())?;
            work.proof.publish_implementation_conditions(
                typed,
                (self.regions.root, site),
                (start, end),
            )?;
        } else if let Some((binders, start)) = method_scope {
            let caller_capture = matches!(outcome, Outcome::Proven(Evidence::Assumed(application))
                if binders != 0 && self.retain_opaque_dispatch_captures(site, application.subject));
            let proof = self.checker.typed.contracts.dispatch_proofs.len();
            self.retain_dispatch_proof(site, Some(start))?;
            if binders != 0 {
                let scopes = self
                    .checker
                    .typed
                    .contracts
                    .scoped_proofs
                    .get_or_insert_with(Box::default);
                if caller_capture {
                    scopes.push_caller_capture_binder(proof, binders)?;
                } else {
                    scopes.push_explicit_binder(proof, binders)?;
                }
            }
        } else if let Some(start) = dispatch_scope
            && matches!(self.checker.syntax(site), Syntax::Qualified(_, Some(_), _))
            && matches!(outcome, Outcome::Proven(Evidence::Assumed(application))
                if matches!(self.checker.typed.types.get(application.subject), Shape::Projection(..))
                    && !application.has_regions(&self.checker.typed.types))
        {
            let typed = &mut self.checker.typed;
            let proof = typed.contracts.dispatch_proofs.len();
            typed.retain_dispatch_proof(self.regions.root, site, start, self.regions.next.get())?;
            typed
                .contracts
                .scoped_proofs
                .get_or_insert_with(Box::default)
                .push_explicit_binder(proof, 0)?;
        }
        if self.checker.listing.semantics
            && body_environment
            && !matches!(
                goal.origin,
                Some(GoalOrigin::Quantified { sourced: true, .. })
            )
            && let Outcome::Proven(Evidence::Implemented {
                implementation,
                lifetimes,
                arguments,
            }) = *outcome
        {
            if self.checker.inspect_traits
                && lifetimes == store::List::EMPTY
                && matches!(goal.origin, Some(GoalOrigin::Dispatch { .. }))
                && self
                    .checker
                    .typed
                    .traits
                    .supertraits
                    .contains_key(&goal.definition)
                && self.checker.references.get(&site).is_some_and(|method| {
                    self.checker.typed.traits.method_traits.contains_key(method)
                })
                && !self.checker.publish_checked_dispatch_parents(
                    site,
                    implementation.owner,
                    arguments,
                )
                && let Some(application) = goal
                    .resolve(&mut self.checker.typed.types, &mut self.scratch.terms)
                    .map_err(|failure| self.checker.error(site, failure.message()))?
            {
                self.checker.retain_closed_dispatch_parents(
                    site,
                    application,
                    &mut self.regions,
                )?;
            }
            let traits = &mut self.checker.typed.traits;
            let uses = if matches!(
                goal.origin,
                Some(
                    GoalOrigin::Dispatch { .. }
                        | GoalOrigin::EarlyConstant
                        | GoalOrigin::EarlyConstantType
                        | GoalOrigin::PatternConstant
                )
            ) {
                &mut traits.dispatch_uses
            } else {
                &mut traits.uses
            };
            uses.push((site, implementation.owner, lifetimes, arguments));
        }
        Ok(())
    }

    fn publish_trait_region_requirements(&mut self, site: Site, goal: &Goal) {
        let work = &mut self.scratch.trait_work;
        let auto = self.checker.is_auto_trait(goal.definition);
        let operand = if !work.proof.requirements.is_empty() || !work.proof.equalities.is_empty() {
            work.call_inputs.as_ref().and_then(|inputs| {
                inputs
                    .subject(site, goal.subject, &mut self.scratch.terms)
                    .or_else(|| auto.then(|| inputs.unique_source(site)).flatten())
            })
        } else {
            None
        };
        let use_body_source =
            match goal.origin {
                Some(GoalOrigin::ProjectedNominal | GoalOrigin::PatternConstant) => {
                    !self.checker.inspect_traits
                }
                _ => operand.is_none()
                    && !work.proof.requirements.is_empty()
                    && (projected_tail_call(self.checker, self.regions.root, site)
                        || self
                            .checker
                            .graph
                            .comparison
                            .as_ref()
                            .is_some_and(|header| {
                                header.trait_kind(goal.definition).is_some()
                                    && matches!(self.checker.syntax(site), Syntax::Binary(op, ..)
                                if op.kind.precedence() == crate::syntax::COMPARISON)
                                    && site
                                        == super::super::regions::tail_expression(
                                            self.checker.graph,
                                            self.regions.root,
                                        )
                            })),
            };
        for predicate in work.proof.requirements.drain(..) {
            let source = if use_body_source
                && matches!(predicate, Predicate::Region(..) | Predicate::Type(..))
            {
                self.regions.root
            } else {
                operand.unwrap_or(site)
            };
            self.checker
                .typed
                .contracts
                .uses
                .push((self.regions.root, source, predicate));
        }
        let projected_dot = !work.proof.equalities.is_empty()
            && self.checker.for_lowir
            && matches!(goal.origin, Some(GoalOrigin::Dispatch { .. }))
            && matches!(
                self.checker.syntax(site),
                Syntax::MethodCall(..) | Syntax::GenericMethodCall(..)
            )
            && self
                .scratch
                .terms
                .root(goal.subject)
                .concrete()
                .is_some_and(|ty| {
                    matches!(self.checker.typed.types.get(ty), Shape::Projection(..))
                });
        let value_receiver_condition = !work.proof.equalities.is_empty()
            && goal.origin.is_none()
            && operand.is_none()
            && matches!(
                self.checker.syntax(site),
                Syntax::MethodCall(..) | Syntax::GenericMethodCall(..)
            )
            && self.checker.references.get(&site).is_some_and(|method| {
                self.checker.inherent.methods.contains_key(method)
                    && self
                        .checker
                        .typed
                        .associated
                        .member(*method)
                        .is_some_and(|member| matches!(member.receiver, Some((_, 0))))
            });
        for (index, (left, right)) in work.proof.equalities.drain(..).enumerate() {
            let source = match goal.origin {
                Some(
                    GoalOrigin::Annotation
                    | GoalOrigin::Dispatch { .. }
                    | GoalOrigin::EarlyConstant
                    | GoalOrigin::PatternConstant
                    | GoalOrigin::ProjectedNominal,
                ) if !projected_dot => self.regions.root,
                None if value_receiver_condition => self.regions.root,
                _ => operand.unwrap_or(site),
            };
            let equality = if index < work.proof.alias_equalities as usize {
                RegionFact::alias_equality
            } else {
                RegionFact::equality
            };
            self.checker
                .typed
                .regions
                .push(equality(self.regions.root, source, left, right));
        }
    }

    fn retain_projected_dispatch(&mut self, site: Site, goal: &Goal, member: DefId) -> Result<()> {
        let Some(application) = goal
            .resolve(&mut self.checker.typed.types, &mut self.scratch.terms)
            .map_err(|failure| self.checker.error(site, failure.message()))?
        else {
            return Ok(());
        };
        let typed = &mut self.checker.typed;
        if application.has_regions(&typed.types) {
            return Ok(());
        }
        let method = self.checker.references[&site];
        let retention = &mut self
            .scratch
            .trait_work
            .projected_results
            .as_mut()
            .ok_or(Missing("projected results"))?
            .retained_dispatch;
        if *retention == Some((application, member, method)) {
            return Ok(());
        }
        *retention = Some((application, member, method));
        let result = typed.types.intern(Shape::Projection(
            member,
            application.subject,
            application.lifetimes,
            application.arguments,
        ));
        let Shape::Item(_, signature, ..) = typed.types.get(typed.definition_type(method)?) else {
            unreachable!();
        };
        if let Shape::Function {
            binders: 0,
            parameters,
            unsafe_,
            abi,
            variadic,
            ..
        } = typed.types.get(signature)
            && typed.types.lists.get(parameters).iter().all(|&param| {
                !typed.types.has_parameters(param)
                    && !typed.types.has_regions(param)
                    && !typed.types.contains_projection(param)
            })
        {
            // These parameters need no substitution. Retain the applied
            // callable before replacing the associated result.
            typed.types.intern(Shape::Function {
                binders: 0,
                parameters,
                result,
                unsafe_,
                abi,
                variadic,
            });
        }
        Ok(())
    }

    fn resolve_projected_result(
        &mut self,
        site: Site,
        result: ProjectedResult,
        goal: &Goal,
        evidence: &Evidence,
    ) -> Result<()> {
        let key = match *evidence {
            Evidence::BuiltinOperator(ty) => {
                self.unify(result.invocation, ty.into(), site)?;
                return self.unify(result.callable, ty.into(), site);
            }
            Evidence::BuiltinIterator { item, cursor } => {
                let ty = self
                    .checker
                    .builtin_iteration_member(result.declaration, item, cursor)
                    .ok_or(Missing("builtin iteration member"))?;
                self.unify(result.invocation, ty.into(), site)?;
                return self.unify(result.callable, ty.into(), site);
            }
            Evidence::Assumed(application) => ProjectedApplicationKey::Assumed(
                self.checker.typed.types.intern(Shape::Projection(
                    result.declaration,
                    application.subject,
                    application.lifetimes,
                    application.arguments,
                )),
            ),
            Evidence::Implemented {
                implementation,
                arguments,
                lifetimes,
            } => {
                let def = self
                    .checker
                    .typed
                    .traits
                    .results()?
                    .definition(implementation.owner, result.declaration);
                ProjectedApplicationKey::Implemented(def, arguments, lifetimes)
            }
            Evidence::Builtin => {
                let Some(application) = goal
                    .resolve(&mut self.checker.typed.types, &mut self.scratch.terms)
                    .map_err(|failure| self.checker.error(site, failure.message()))?
                else {
                    return Err(self.checker.error(site, UNSATISFIED));
                };
                let projection = self.checker.typed.types.intern(Shape::Projection(
                    result.declaration,
                    application.subject,
                    application.lifetimes,
                    application.arguments,
                ));
                let invocation = self.normalize_required_type(site, projection)?;
                let callable = self.projected_callable_result(invocation);
                self.unify(result.invocation, invocation.into(), site)?;
                return self.unify(result.callable, callable.into(), site);
            }
        };
        let cached = self
            .scratch
            .trait_work
            .projected_results
            .as_ref()
            .ok_or(Missing("projected results"))?
            .last_application
            .as_ref()
            .filter(|entry| entry.key == key);
        let (mut invocation, mut callable) = if let Some(application) = cached {
            (application.invocation, application.callable)
        } else {
            let invocation = self.projected_invocation_result(site, key, *evidence)?;
            let callable = self.projected_callable_result(invocation);
            self.scratch
                .trait_work
                .projected_results
                .as_mut()
                .ok_or(Missing("projected results"))?
                .last_application = Some(ProjectedApplication {
                key,
                invocation,
                callable,
            });
            (invocation, callable)
        };
        // A family bound can supply the associated value even when its
        // parent trait is a premise. Normalize the result before unifying
        // the callable and the invocation so both use the same ABI.
        let family_bound = matches!(evidence, Evidence::Assumed(application)
            if matches!(self.checker.typed.types.get(application.subject),
                Shape::Projection(member, ..) if self.checker.family(member).is_some()));
        // An assumed call's output may already be fixed by a
        // higher-ranked equality. Retaining the unreduced projection
        // would keep every argument borrow live in the return value.
        let quantified = self.checker.for_lowir
            && matches!(evidence, Evidence::Assumed(application)
                if self.scratch.trait_work.assumptions.has_quantified_trait(application.definition))
            && self.scratch.trait_work.assumptions.has_quantified_equations();
        if family_bound || quantified || matches!(key, ProjectedApplicationKey::Implemented(..)) {
            let normalized = self.normalize_required_type(site, invocation)?;
            if normalized != invocation {
                invocation = normalized;
                callable = self.projected_callable_result(normalized);
            }
        }
        self.unify(result.invocation, invocation.into(), site)?;
        self.unify(result.callable, callable.into(), site)
    }

    fn projected_invocation_result(
        &mut self,
        site: Site,
        key: ProjectedApplicationKey,
        evidence: Evidence,
    ) -> Result<TypeId> {
        use declarations::generics::substitute::Substitute;
        match (key, evidence) {
            (ProjectedApplicationKey::Assumed(original), Evidence::Assumed(application)) => {
                // Named trait calls can discover opaque Self during operand
                // inference, after receiver lookup would have installed its
                // published equations.
                self.prepare_opaque_contract(site, application.subject)?;
                let mut roots = [original];
                self.scratch.trait_work.assumptions.normalize_equations(
                    self.checker,
                    site,
                    &mut roots,
                    0,
                )?;
                Ok(roots[0])
            }
            (
                ProjectedApplicationKey::Implemented(def, arguments, lifetimes),
                Evidence::Implemented { implementation, .. },
            ) => {
                let typed = &mut self.checker.typed;
                let output = typed.definition_type(def)?;
                if !typed.types.has_parameters(output) && !typed.types.has_regions(output) {
                    return Ok(output);
                }
                let lifetimes = typed.types.region_lists.get(lifetimes).to_vec();
                let arguments = typed.types.arguments.get(arguments).to_vec();
                let generics = &self.checker.generics;
                let invocation = Substitute::new(
                    &mut typed.types,
                    &mut self.scratch.terms,
                    self.checker.graph,
                    site,
                    |parameter| generics.argument(implementation.owner, &arguments, parameter),
                )
                .with_region_arguments(&lifetimes)
                .apply_callable(output, false, &mut self.scratch.call_substitution)?
                .resolved_type()?;
                Ok(invocation)
            }
            _ => unreachable!(),
        }
    }

    fn projected_callable_result(&mut self, ty: TypeId) -> TypeId {
        let types = &mut self.checker.typed.types;
        if !types.has_regions(ty) {
            return ty;
        }
        let substitutions = &mut self.scratch.substitutions;
        substitutions.reset();
        substitutions.rewrite(types, ty, 0, &|region, depth| {
            if matches!(region, Region::Bound { depth: owner, .. } if owner >= depth) {
                super::super::regions::substitute::shift(region, 1)
            } else {
                region
            }
        })
    }
}

impl CallInputs {
    fn unique_source(&self, site: Site) -> Option<Site> {
        let input = &self.operands[self.heads.get(&site)?.get() as usize - 1];
        input.previous.is_none().then_some(input.source)
    }

    fn subject(&self, site: Site, subject: Term, terms: &mut Terms) -> Option<Site> {
        let mut next = self.heads.get(&site).copied();
        let subject = terms.root(subject);
        let mut matched = None;
        while let Some(index) = next {
            let input = &self.operands[index.get() as usize - 1];
            if (terms.root(input.parameter) == subject || terms.root(input.value) == subject)
                && matched.replace(input.source).is_some()
            {
                return None;
            }
            next = input.previous;
        }
        matched
    }
}

fn projected_tail_call(checker: &Checker<'_>, body: Site, site: Site) -> bool {
    if !checker.for_lowir || checker.typed.traits.results.is_none() {
        return false;
    }
    let tail = super::super::regions::tail_expression(checker.graph, body);
    let Syntax::Call(callee, _) = checker.syntax(tail) else {
        return false;
    };
    let callee = super::super::regions::tail_expression(checker.graph, tail.child(callee));
    (site == tail || site == callee)
        && checker
            .references
            .get(&callee)
            .is_some_and(|&def| checker.has_projected_signature(def))
}

#[derive(Clone, Copy)]
pub(super) struct BoundChoice {
    pub(super) declaration: DefId,
    application: Application,
    unique: bool,
    quantified_only: bool,
    quantified_slots: Option<NonZeroU32>,
}

impl BoundChoice {
    pub(super) fn is_plain_parameter_method(&self, typed: &TypedCrate) -> bool {
        !self.quantified_only
            && self.application.lifetimes == store::List::EMPTY
            && self.application.arguments == store::List::EMPTY
            && matches!(
                typed.types.get(self.application.subject),
                Shape::Parameter(..)
            )
    }

    pub(super) fn quantified_receiver_slots(&self) -> Option<NonZeroU32> {
        self.quantified_slots.filter(|_| self.quantified_only)
    }

    pub(super) fn has_quantified_lifetimes(&self) -> bool {
        self.quantified_only && self.application.lifetimes != store::List::EMPTY
    }

    pub(super) fn quantified_argument_slots(&self, checker: &Checker<'_>) -> Option<u32> {
        let slots = self.quantified_slots?.get();
        let types = &checker.typed.types;
        if self.application.lifetimes != store::List::EMPTY
            || !types
                .arguments
                .get(self.application.arguments)
                .iter()
                .any(|&arg| matches!(arg, Argument::Type(ty) if ty.may_have_regions(types)))
        {
            return None;
        }
        let item = checker.typed.definitions[self.declaration.index()]?;
        let Shape::Item(_, signature, ..) = types.get(item) else {
            return None;
        };
        let Shape::Function {
            binders: 1,
            parameters,
            result,
            ..
        } = types.get(signature)
        else {
            return None;
        };
        let [receiver] = types.lists.get(parameters) else {
            return None;
        };
        // With a receiver-only signature the selected assumption determines
        // every type input before any operand can constrain the call.
        (!types.has_parameters(result) && !types.has_regions(result) && !types.contains_projection(result)
            && matches!(types.get(*receiver), Shape::Reference(_, Region::Bound { depth: 0, index: 0 }, owner)
                if owner == checker.typed.traits.identities[&self.application.definition].subject))
            .then_some(slots)
    }

    pub(super) fn fixed_lifetimes(&self) -> store::List {
        if self.unique {
            self.application.lifetimes
        } else {
            store::List::EMPTY
        }
    }

    fn add(
        selection: &mut Option<Self>,
        declaration: DefId,
        application: Application,
        quantified: Option<u32>,
    ) -> bool {
        let fixed = quantified.is_none();
        if let Some(found) = selection {
            found.unique &= fixed && found.application == application;
            found.quantified_only &= !fixed;
            found.quantified_slots = None;
            found.declaration == declaration
        } else {
            *selection = Some(Self {
                declaration,
                application,
                unique: fixed,
                quantified_only: !fixed,
                quantified_slots: quantified.and_then(NonZeroU32::new),
            });
            true
        }
    }
}

// Whether a method dispatch goal still takes the open type `input` as one of
// its trait arguments.
fn dispatch_takes(terms: &Terms, goal: &Goal, input: Term) -> bool {
    matches!(goal.origin, Some(GoalOrigin::Dispatch { .. }))
        && goal
            .arguments
            .iter()
            .any(|argument| matches!(*argument, Argument::Type(ty) if terms.find_root(ty) == input))
}
