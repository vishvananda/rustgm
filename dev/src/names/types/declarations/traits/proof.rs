use super::super::generics::{CLONE, COPY, ParameterDecl, substitute::DeferredProjection};
use super::selection::{ArgumentKey, Head, nominal_arguments};
mod associated;
mod assumptions;
pub(super) mod auto_traits;
mod bound_results;
mod callable;
mod captured_results;
mod comparison_proof;
mod conditions;
mod constant_receiver;
mod constraints;
mod declarations;
mod family_results;
mod impl_conditions;
mod instantiation;
mod iteration;
mod method_lookup;
mod open_goals;
use open_goals::{HeaderInputs, HeaderMode};
mod projection_regions;
mod quantified;
mod refutation;
mod subgoals;
pub(in crate::names::types::declarations) use subgoals::closed_type;
mod tuple;
mod unsize;
pub(in crate::names::types) use assumptions::Assumptions;
use assumptions::projection_arguments_on_result;
pub(super) use assumptions::{Elaboration, projected_trait_premise};
pub(in crate::names::types) use bound_results::SignatureProjection;
pub(super) use constraints::PredicateTypeGraph;
pub(in crate::names::types) use constraints::ProjectionEqualityScope;
pub(in crate::names::types::declarations) use constraints::SignatureEquations;
pub(super) use instantiation::{
    complete_projection_arguments, instantiate, instantiate_with_projections, replace_region,
    substitute_condition_type, substitute_type,
};
pub(in crate::names::types) use quantified::AnnotationPremise;
pub(in crate::names::types) use quantified::{DispatchEquation, EquationMatchWork};

use super::{
    Application, Argument, Checker, ClosureId, ConstArgument, DefId, Error, GenericKind, HashMap,
    HashSet, Implementation, List, Missing, NonZeroU32, Predicate, Region, RegionFact,
    RegionOrigin, RegionUnit, Result, Shape, Site, Substitute, Syntax, Term, Terms,
    TypeEnvironment, TypeId, TypedCrate, Types, UNIT, constants, formation, projections, regions,
    results, selection, site_key, store, table_slot,
};
use crate::names::Kind;
use crate::names::external::CallTrait;
use crate::names::types::store::Primitive;
use crate::names::types::terms::{Class, Failure, Relation};
use std::collections::VecDeque;

use crate::names::types::declarations::traits::ProofContext;

pub(in crate::names::types) const UNSATISFIED: &str =
    "trait obligation requires an unambiguous matching assumption or implementation";

fn numeric_primitives(class: Option<Class>) -> impl Iterator<Item = usize> + Clone {
    class.into_iter().flat_map(|class| {
        Primitive::ALL
            .into_iter()
            .enumerate()
            .filter_map(move |(index, primitive)| {
                matches!(
                    (class, primitive),
                    (Class::Integer, Primitive::Integer(_)) | (Class::Float, Primitive::Float(_))
                )
                .then_some(index)
            })
    })
}

pub(super) fn has_previewable_result(types: &Types, terms: &Terms, result: Term) -> bool {
    let root = terms.find_root(result);
    // A numeric class carries an inference constraint even before the
    // caller chooses a width. A completely open type does not.
    terms.shape(types, root).is_some()
        || matches!(
            terms.variable_class(root),
            Some(Class::Integer | Class::Float)
        )
}

#[derive(Clone)]
pub(in crate::names::types) struct Goal {
    pub(in crate::names::types) definition: DefId,
    pub(in crate::names::types) assumption_only: bool,
    pub(in crate::names::types) origin: Option<GoalOrigin>,
    pub(in crate::names::types) subject: Term,
    pub(in crate::names::types) lifetimes: List,
    pub(in crate::names::types) arguments: Vec<Argument>,
}

#[derive(Clone, Copy)]
pub(in crate::names::types) enum GoalOrigin {
    Annotation,
    ProjectionAnnotation,
    InferredProjection,
    Callable {
        executes: bool,
    },
    CallableEquation,
    QuantifiedCallableInput,
    ImplHeaderProjection,
    Quantified {
        sourced: bool,
        retain_assumption: bool,
    },
    Dispatch {
        scoped_result: bool,
    },
    EarlyConstant,
    EarlyConstantType,
    PatternConstant,
    ProjectedNominal,
    MethodProbe,
    OperatorReceiver(TypeId),
    OperatorInput,
}

impl Goal {
    pub(in crate::names::types) fn from_application(types: &Types, goal: Application) -> Self {
        Self {
            definition: goal.definition,
            assumption_only: false,
            origin: None,
            subject: goal.subject.into(),
            lifetimes: goal.lifetimes,
            arguments: types.arguments.get(goal.arguments).to_vec(),
        }
    }

    pub(in crate::names::types) fn resolve(
        &self,
        types: &mut Types,
        terms: &mut Terms,
    ) -> std::result::Result<Option<Application>, Failure> {
        let Some(subject) = terms.finish_known(types, self.subject)? else {
            return Ok(None);
        };
        Ok(self
            .resolve_arguments(types, terms)?
            .map(|arguments| Application {
                definition: self.definition,
                subject,
                lifetimes: self.lifetimes,
                arguments,
            }))
    }

    pub(super) fn resolve_arguments(
        &self,
        types: &mut Types,
        terms: &mut Terms,
    ) -> std::result::Result<Option<List>, Failure> {
        resolve_projection_arguments(types, terms, &self.arguments)
    }
}

pub(in crate::names::types) fn resolve_projection_arguments(
    types: &mut Types,
    terms: &mut Terms,
    written: &[Argument],
) -> std::result::Result<Option<List>, Failure> {
    if written.iter().all(|argument| match *argument {
        Argument::Type(ty) => ty.concrete().is_some(),
        Argument::Const(value) => !matches!(value, ConstArgument::Infer(_)),
    }) {
        return Ok(Some(types.arguments.intern(written)));
    }
    let mut arguments = Vec::with_capacity(written.len());
    for &argument in written {
        match argument {
            Argument::Type(term) => {
                let Some(ty) = terms.finish_known(types, term)? else {
                    return Ok(None);
                };
                arguments.push(ty.into());
            }
            Argument::Const(value) => {
                let value = terms.const_root(value);
                if matches!(value, ConstArgument::Infer(_)) {
                    return Ok(None);
                }
                arguments.push(Argument::Const(value));
            }
        }
    }
    Ok(Some(types.arguments.intern(&arguments)))
}

#[derive(Clone, Copy)]
pub(in crate::names::types) enum Evidence {
    Assumed(Application),
    Builtin,
    BuiltinOperator(TypeId),
    BuiltinIterator {
        item: TypeId,
        cursor: TypeId,
    },
    Implemented {
        implementation: Implementation,
        arguments: List,
        lifetimes: List,
    },
}

pub(in crate::names::types) enum Outcome {
    Missing,
    Deferred,
    Partial,
    Proven(Evidence),
}

#[derive(Clone, Copy)]
pub(in crate::names::types) enum InherentMatch {
    Incompatible,
    Applicable,
    Unsatisfied(Option<CapabilityFailure>),
    RegionMismatch,
}

#[derive(Clone, Copy)]
pub(in crate::names::types) struct CapabilityFailure {
    capability: regions::Capability,
    projected: bool,
}

impl CapabilityFailure {
    pub(super) fn requires_sized(self) -> bool {
        self.capability == regions::Capability::Sized
    }

    fn diagnostic(self) -> &'static str {
        regions::CapabilityCause::Argument.diagnostic(self.capability)
    }
}

impl InherentMatch {
    pub(in crate::names::types) fn record_unsatisfied(&mut self, candidate: Self) {
        if matches!(candidate, Self::Unsatisfied(_) | Self::RegionMismatch) {
            *self = if matches!(self, Self::Unsatisfied(_) | Self::RegionMismatch) {
                Self::Unsatisfied(None)
            } else {
                candidate
            };
        }
    }

    pub(in crate::names::types) fn diagnostic(self) -> Option<&'static str> {
        match self {
            Self::Unsatisfied(Some(failure)) => Some(failure.diagnostic()),
            Self::RegionMismatch => Some(regions::OUTLIVES),
            _ => None,
        }
    }

    pub(in crate::names::types) fn projection_diagnostic(self) -> Option<&'static str> {
        match self {
            Self::Unsatisfied(Some(failure)) if failure.projected => Some(failure.diagnostic()),
            _ => None,
        }
    }
}

enum ConditionSite<'a> {
    InherentReceiver {
        proof: &'a mut regions::Proof,
        callable: &'a mut callable::CallableLookupWork,
        published: &'a mut bool,
    },
    Implementation {
        goal: &'a Goal,
        probing: bool,
        grouped: bool,
    },
    InherentConstant,
    Other,
    ProjectionPremises,
}

pub(super) enum Conditions {
    Complete,
    Pending,
    Rejected(Option<CapabilityFailure>),
    RejectedClosure { closure: ClosureId, lifetime: bool },
    RegionMismatch,
}

impl Conditions {
    fn from_status(status: Option<bool>) -> Self {
        match status {
            Some(true) => Self::Complete,
            Some(false) => Self::Pending,
            None => Self::Rejected(None),
        }
    }

    pub(super) fn status(self) -> Option<bool> {
        match self {
            Self::Complete => Some(true),
            Self::Pending => Some(false),
            Self::Rejected(_) | Self::RejectedClosure { .. } | Self::RegionMismatch => None,
        }
    }
}

#[derive(Default)]
pub(in crate::names::types) struct ProofEvidence {
    pub(in crate::names::types) rejected_negative: bool,
    pub(in crate::names::types) opaque_assumption: bool,
}

#[derive(Default)]
pub(in crate::names::types) struct TraitProof {
    pub(in crate::names::types) evidence: ProofEvidence,
    active: open_goals::ActiveGoals,
    depth: u16,
    inductive_depth: u16,
    opaque_depth: u16,
    cycle_hits: u32,
    // While checking a marker's fields, the shallowest active goal
    // that this proof has used to close a cycle.
    cycle_depth: u16,
    pub(in crate::names::types) alias_equalities: u32,
    pub(in crate::names::types) callable_lifetime_mismatch: bool,
    /// A method's dispatch is selected before its arguments, so the
    /// selected header's lifetimes open as fresh regions for the trait
    /// inputs it fixes, as `impl Convert<&Program> for Item` does for
    /// `item.convert(program)`.
    pub(in crate::names::types) open_header_lifetimes: bool,
    pub(in crate::names::types) requirements: Vec<Predicate>,
    pub(in crate::names::types) equalities: Vec<(Region, Region)>,
    memo: HashMap<Application, (Implementation, List, List)>,
    memo_feature_owner: Option<DefId>,
    next_witness: Option<NonZeroU32>,
    quantified_witnesses: Option<Box<quantified::Witnesses>>,
    annotation_premise: Option<Box<AnnotationPremise>>,
    body_condition_mode: Option<bool>,
    implementation_conditions: Option<Box<conditions::ImplementationConditions>>,
    constant_request: Option<(DefId, Option<TypeId>)>,
    pub(in crate::names::types) constant_receiver: Option<ConstantReceiverScope>,
    witness_mode: WitnessMode,
    // Binders between the caller's assumptions and the goals and roots of
    // the proof in progress. A result read from the caller is shifted past them.
    premise_binders: u32,
    selecting_instance: bool,
    instance_selections: Option<Box<subgoals::InstanceSelections>>,
    instance_scope: Option<(usize, super::super::store::TypeCheckpoint)>,
    projection_regions: Option<Box<regions::substitute::Substituter>>,
    caller_equation: Option<Box<constraints::CallableEquationWork>>,
    closed_subgoals: Option<Box<subgoals::ClosedSubgoals>>,
    call_output_work: Option<Box<callable::CallOutputWork>>,
}

#[derive(Default)]
pub(in crate::names::types) struct InherentProbe {
    traits: TraitProof,
    regions: regions::Proof,
    recent: Option<((DefId, TypeId, usize), InherentMatch)>,
    callable: Option<Box<callable::CallableLookupWork>>,
}

pub(in crate::names::types) struct InherentScope<'a> {
    proof: &'a mut regions::Proof,
    base: NonZeroU32,
    aliases: &'a [Region],
    callable: Option<&'a mut callable::CallableLookupWork>,
}

impl InherentProbe {
    pub(in crate::names::types) fn invalidate(&mut self) {
        self.recent = None;
    }

    pub(in crate::names::types) fn candidate(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        (owner, actual): (DefId, Term),
        (base, aliases, retain_callable_shapes): (NonZeroU32, &[Region], bool),
    ) -> Result<InherentMatch> {
        // Closed receivers outside header transactions reuse the last probe
        // in this body. Open receivers must compare their actual captures.
        let revision = checker.type_publication_revision();
        let types = &checker.typed.types;
        let key = (checker.header_readiness.is_none() && aliases.is_empty())
            .then(|| terms.root(actual).concrete())
            .flatten()
            .filter(|&ty| {
                !types.has_parameters(ty)
                    && !types.has_regions(ty)
                    && !types.contains_projection(ty)
            })
            .map(|ty| (owner, ty, revision));
        if let Some((previous, outcome)) = self.recent
            && key == Some(previous)
        {
            checker.spend_trait_work(source)?;
            return Ok(outcome);
        }
        let callable =
            retain_callable_shapes.then(|| self.callable.get_or_insert_with(Box::default).as_mut());
        let outcome = self.traits.probe_inherent_candidate(
            (checker, source, terms),
            assumptions,
            owner,
            actual,
            Some(InherentScope {
                proof: &mut self.regions,
                base,
                aliases,
                callable,
            }),
        )?;
        if matches!(
            outcome,
            InherentMatch::Applicable | InherentMatch::RegionMismatch
        ) && revision == checker.type_publication_revision()
            && let Some(key) = key
        {
            self.recent = Some((key, outcome));
        }
        Ok(outcome)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
enum WitnessMode {
    #[default]
    Matched,
    Fresh,
    Opened,
}

#[derive(Clone, Copy)]
pub(in crate::names::types) enum ConstantReceiverScope {
    Inferred(NonZeroU32),
    Declaration(NonZeroU32),
    Ready { follows_initializer: bool },
    Reference(TypeId),
    ClosedNominal(TypeId),
}

#[derive(Clone, Copy)]
enum Candidate<'a> {
    Assumption(Application),
    ResultAssumption(Application, &'a Assumptions),
    Implementation(Implementation),
}

pub(super) struct HeaderMatch {
    pub(super) arguments: Vec<Argument>,
    pub(super) lifetimes: Vec<Region>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct ProjectionHeader<'a> {
    pub(super) nesting: u32,
    pub(super) commit: bool,
    pub(super) retain_equalities: bool,
    pub(super) shape_only: bool,
    pub(super) witness: Option<NonZeroU32>,
    pub(super) assumptions: Option<&'a Assumptions>,
}

impl Checker<'_> {
    pub(in crate::names::types) fn owner_predicates(&self, owner: DefId) -> &[(Site, Predicate)] {
        if let Some(goals) = self.typed.associated.predicates.get(&owner) {
            goals
        } else if let Some(contract) = self.typed.contracts.signatures.get(&owner) {
            &contract.predicates
        } else if let Some(nominal) = self.typed.contracts.nominals.get(&owner) {
            &nominal.declared
        } else {
            &[]
        }
    }

    pub(in crate::names::types) fn validate_closed_traits(&mut self) -> Result<()> {
        if !self.has_trait_predicates() {
            return Ok(());
        }
        let mut bounds = Vec::new();
        for (&owner, predicates) in self
            .typed
            .associated
            .predicates
            .iter()
            .chain(
                self.typed
                    .contracts
                    .signatures
                    .iter()
                    .map(|(def, signature)| (def, &signature.predicates)),
            )
            .chain(
                self.typed
                    .contracts
                    .nominals
                    .iter()
                    .map(|(def, nominal)| (def, &nominal.declared)),
            )
        {
            if self
                .graph
                .metadata
                .as_ref()
                .is_some_and(|metadata| metadata.locate(owner).is_some())
            {
                continue;
            }
            bounds.extend(predicates.iter().filter_map(|&(site, predicate)| {
                if self.has_erased_binder(site) {
                    return None;
                }
                let closed = match predicate {
                    Predicate::Trait(goal) => self.closed_trait(goal),
                    Predicate::ProjectionEq(left, right) => {
                        self.closed_trait(self.projection_goal(left).1)
                            && closed_type(&self.typed.types, right, false)
                    }
                    _ => false,
                };
                closed.then_some((site_key(site), site, predicate))
            }));
        }
        bounds.sort_unstable_by_key(|&(key, ..)| key);
        bounds.dedup_by(|a, b| {
            a.0 == b.0
                && (a.2 == b.2
                    || self.typed.trait_aliases.is_none()
                    || self
                        .resolved_type(a.1)
                        .is_none_or(|def| self.graph.def(def).kind != Kind::TraitAlias))
        });
        let mut proof = TraitProof::default();
        let mut terms = Terms::default();
        let assumptions = Assumptions::default();
        let mut regions = regions::Proof::default();
        for (_, source, predicate) in bounds {
            regions.start(0, 0, &[]);
            if let Predicate::ProjectionEq(left, right) = predicate {
                if !proof.prove_projection_equality(
                    self,
                    source,
                    &assumptions,
                    (left, right),
                    &mut regions,
                )? || regions.check(self.graph, source).is_err()
                {
                    return Err(self.error(source, "incompatible types"));
                }
                continue;
            }
            let Predicate::Trait(goal) = predicate else {
                unreachable!()
            };
            if !proof.prove_application(
                self,
                source,
                &mut terms,
                &assumptions,
                goal,
                &mut regions,
            )? || regions.check(self.graph, source).is_err()
            {
                let message = if self.is_auto_trait(goal.definition) {
                    "non-generic bound is not satisfied at declaration"
                } else {
                    "closed trait bounds require an implementation proof"
                };
                return Err(self.error(source, message));
            }
        }
        Ok(())
    }

    pub(in crate::names::types) fn closed_trait(&self, goal: Application) -> bool {
        self.closed_trait_inputs(goal, false)
    }

    pub(in crate::names::types) fn validate_default_traits(
        &mut self,
        field_witness_ends: &HashMap<DefId, NonZeroU32>,
    ) -> Result<()> {
        if self.generics.defaults.is_empty() || !self.has_trait_predicates() {
            return Ok(());
        }
        let mut proof = TraitProof::default();
        let mut terms = Terms::default();
        let mut regions = regions::Proof::default();
        let assumptions = Assumptions::default();
        let mut previous = None;
        for index in 0..self.generics.parameters.len() {
            let param = self.generics.parameters[index];
            let owner = param.owner;
            if param.default.is_none() || previous == Some(owner) {
                continue;
            }
            previous = Some(owner);
            let predicates: Vec<_> = self
                .owner_predicates(owner)
                .iter()
                .filter_map(|&(site, predicate)| {
                    let Predicate::Trait(goal) = predicate else {
                        return None;
                    };
                    (!self.has_erased_binder(site)
                        && !self.generics.default_bound_has_lifetime(site)
                        && !self.closed_trait(goal))
                    .then_some(goal)
                })
                .collect();
            if predicates.is_empty() {
                continue;
            }
            let mut arguments = self.rigid_arguments(owner)?;
            let source = self.graph.def(param.def).source_site()?;
            let self_type = self.typed.traits.schemas.get(&owner).map_or(
                (owner, super::super::store::UNIT),
                |schema| {
                    (
                        schema.self_def,
                        self.typed.traits.identities[&owner].subject,
                    )
                },
            );
            let checkpoint = self.typed.types.checkpoint();
            for (slot, index) in self.generics.range(owner).enumerate() {
                let param = self.generics.parameters[index];
                if let Some(&default) = self.generics.defaults.get(&param.def) {
                    arguments[slot] =
                        TypeEnvironment::new(self, source, self_type, owner, &[], &arguments)
                            .argument(default)?;
                }
            }
            let mut env = TypeEnvironment::new(self, source, self_type, owner, &[], &arguments);
            let mut retained_witnesses = false;
            // Field and default proofs use independent region graphs. Keep
            // their recorded witnesses distinct within the same owner.
            let mut offset = field_witness_ends
                .get(&owner)
                .map_or(0, |end| end.get() - 1);
            if env.checker.listing.semantics {
                offset += env
                    .checker
                    .typed
                    .contracts
                    .arities
                    .get(&owner)
                    .copied()
                    .unwrap_or(0);
            }
            for original in predicates {
                let goal = env.application(original)?;
                if goal == original || !env.checker.closed_trait_inputs(goal, true) {
                    continue;
                }
                regions.start_default_scope(offset);
                let proved = proof.prove_opened_declaration(
                    env.checker,
                    source,
                    &mut terms,
                    &assumptions,
                    goal,
                    &mut regions,
                )?;
                if !proved || regions.check(env.checker.graph, source).is_err() {
                    return Err(env.checker.error(
                        source,
                        "non-generic bound is not satisfied by a parameter default",
                    ));
                }
                let end = regions.declaration_witness_base().get() - 1;
                if env.checker.listing.semantics && end != offset {
                    retained_witnesses = true;
                    offset = end;
                }
            }
            if !retained_witnesses {
                proof.start_body();
                regions.forget_type_summaries();
                env.checker.typed.types.rewind(checkpoint);
            }
        }
        Ok(())
    }

    fn closed_trait_inputs(&self, goal: Application, allow_local: bool) -> bool {
        self.closed_trait_inputs_with(goal, |ty| closed_type(&self.typed.types, ty, allow_local))
    }

    fn closed_trait_inputs_with(
        &self,
        goal: Application,
        mut closed: impl FnMut(TypeId) -> bool,
    ) -> bool {
        let types = &self.typed.types;
        types
            .region_lists
            .get(goal.lifetimes)
            .iter()
            .all(|&region| region == Region::Static)
            && closed(goal.subject)
            && types
                .arguments
                .get(goal.arguments)
                .iter()
                .all(|argument| match *argument {
                    Argument::Type(ty) => ty.concrete().is_some_and(&mut closed),
                    Argument::Const(value) => {
                        !matches!(value, ConstArgument::Parameter(_) | ConstArgument::Infer(_))
                    }
                })
    }
}

impl TraitProof {
    pub(in crate::names::types) fn start_body(&mut self) {
        self.memo.clear();
    }

    pub(super) fn retain_closed_call(
        &mut self,
        goal: Application,
        implementation: Implementation,
        arguments: List,
    ) {
        // A completed region-free proof under the empty environment can
        // serve the callable's matching premise in the same empty environment.
        if self.memo.len() < 65_536 {
            self.memo
                .insert(goal, (implementation, arguments, List::EMPTY));
        }
    }

    pub(in crate::names::types) fn prove(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: &Goal,
        witness_base: Option<NonZeroU32>,
    ) -> Result<Outcome> {
        self.prove_with_constant(
            (checker, source, terms),
            assumptions,
            goal,
            witness_base,
            (None, None),
        )
    }

    pub(in crate::names::types) fn select_callable_instance(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        goal: &Goal,
    ) -> Result<Outcome> {
        // Body typing retains the call's universal obligations. Storage
        // selection needs the implementation and its value arguments.
        let assumptions = Assumptions::default();
        if checker.graph.has_source_sysroot() {
            self.instance_scope = Some((
                std::ptr::from_ref(&assumptions).addr(),
                checker.typed.types.checkpoint(),
            ));
        }
        self.selecting_instance = true;
        let result = self.prove(checker, source, terms, &assumptions, goal, None);
        self.selecting_instance = false;
        self.instance_scope = None;
        result
    }

    pub(in crate::names::types) fn prove_with_constant(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        goal: &Goal,
        witness_base: Option<NonZeroU32>,
        (constant_request, body_condition_mode): (Option<(DefId, Option<TypeId>)>, Option<bool>),
    ) -> Result<Outcome> {
        self.requirements.clear();
        self.equalities.clear();
        self.evidence.rejected_negative = false;
        self.evidence.opaque_assumption = false;
        self.callable_lifetime_mismatch = false;
        self.alias_equalities = 0;
        self.constant_request = constant_request;
        self.body_condition_mode = body_condition_mode;
        if let Some(work) = &mut self.implementation_conditions {
            work.clear();
        }
        self.constant_receiver = None;
        if matches!(goal.origin, Some(GoalOrigin::ProjectionAnnotation))
            && let Some(premise) = &mut self.annotation_premise
        {
            premise.clear();
        }
        self.next_witness = witness_base;
        self.start_quantified_witnesses(u32::from(matches!(
            goal.origin,
            Some(GoalOrigin::Quantified { .. })
        )));
        self.witness_mode = if checker.listing.semantics && witness_base.is_some() {
            WitnessMode::Fresh
        } else {
            WitnessMode::Matched
        };
        if exact_call_trait(checker, terms, goal) {
            return Ok(Outcome::Proven(Evidence::Builtin));
        }
        if witness_base.is_none() || goal.assumption_only {
            return self.select(checker, source, terms, assumptions, goal);
        }
        let key = goal
            .resolve(&mut checker.typed.types, terms)
            .map_err(|failure| checker.error(source, failure.message()))?;
        if key.is_none()
            && (self.open_header_lifetimes
                || matches!(goal.origin, Some(GoalOrigin::EarlyConstant)))
        {
            // An inferred input may contain a lifetime from the selected header.
            // Open it before unifying so it cannot escape as a bound slot.
            self.witness_mode = WitnessMode::Fresh;
        }
        if !checker.graph.feature_bounds.is_empty()
            && self.memo_feature_owner != assumptions.feature_owner
        {
            // A closed type can select a different implementation when
            // the surrounding declaration supplies a feature premise.
            self.memo.clear();
            self.memo_feature_owner = assumptions.feature_owner;
        }
        if let Some(&(implementation, arguments, lifetimes)) =
            key.and_then(|key| self.memo.get(&key))
        {
            return Ok(Outcome::Proven(Evidence::Implemented {
                implementation,
                arguments,
                lifetimes,
            }));
        }
        let mut outcome = self.select_key(checker, source, terms, assumptions, goal, key)?;
        if self.witness_mode == WitnessMode::Opened
            && matches!(outcome, Outcome::Missing | Outcome::Deferred)
        {
            // A fresh witness can hide the exact type of a caller capability
            // assumption. Retry the rolled-back proof with matched regions.
            self.witness_mode = WitnessMode::Matched;
            outcome = self.select_key(checker, source, terms, assumptions, goal, key)?;
        }
        // Repeated indirect calls can share a closed, region-effect-free
        // proof. Fresh call lifetimes should not fill the memo.
        let indirect =
            checker.for_lowir && matches!(goal.origin, Some(GoalOrigin::Callable { .. }));
        let projected_nominal = matches!(goal.origin, Some(GoalOrigin::ProjectedNominal));
        if let Some(key) = key
            && self.memo.len() < 65_536
            && self.requirements.is_empty()
            && self.equalities.is_empty()
            && self.next_witness == witness_base
            && let Outcome::Proven(Evidence::Implemented {
                implementation,
                arguments,
                lifetimes,
            }) = &outcome
            && (*lifetimes == List::EMPTY && *arguments != List::EMPTY
                || (indirect || projected_nominal) && checker.closed_trait(key))
        {
            self.memo
                .insert(key, (*implementation, *arguments, *lifetimes));
        }
        Ok(outcome)
    }

    fn select(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: &Goal,
    ) -> Result<Outcome> {
        let key = goal
            .resolve(&mut checker.typed.types, terms)
            .map_err(|failure| checker.error(source, failure.message()))?;
        self.select_key(checker, source, terms, assumptions, goal, key)
    }

    fn select_key(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: &Goal,
        key: Option<Application>,
    ) -> Result<Outcome> {
        if let Some(key) = key
            && self.instance_selection_key(assumptions, goal, key)
        {
            return self.select_instance_cached(checker, source, terms, assumptions, goal, key);
        }
        if goal.origin.is_none()
            && !goal.assumption_only
            && self.constant_request.is_none()
            && let Some(key) = key
            && self.scoped_selection_key(checker, source, assumptions, key)
        {
            return self.select_scoped(checker, source, terms, assumptions, goal, key);
        }
        self.select_key_uncached(checker, source, terms, assumptions, goal, key)
    }

    fn select_key_uncached(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: &Goal,
        key: Option<Application>,
    ) -> Result<Outcome> {
        if self.depth >= 128 {
            return Err(checker.error(
                source,
                "trait implementation candidate work budget exhausted",
            ));
        }
        if !goal.assumption_only
            && Some(goal.definition) == checker.graph.language_drop
            && let Some(application) = key
            && application.arguments == List::EMPTY
            && application.lifetimes == List::EMPTY
            && let Shape::Aggregate(_, nominal, ..) = checker.typed.types.get(application.subject)
            && checker.typed.aggregates.destructors.contains_key(&nominal)
        {
            // Destructor formation checks the explicit impl for the whole
            // nominal. Structural drop glue supplies no trait evidence.
            return Ok(Outcome::Proven(Evidence::Builtin));
        }
        if let (Some(key), Some(language)) = (key, checker.constant_language.as_deref()) {
            let definition = Some(key.definition);
            let types = &checker.typed.types;
            let builtin = if definition == language.sized {
                types.sized(key.subject)
                    || types.has_parameters(key.subject)
                        && assumptions.implied.iter().any(|&(_, premise)| {
                            matches!(premise, Predicate::Capability(_, capability, _)
                                if capability.implies(regions::Capability::Sized))
                        })
                        && checker.typed.storage_formation([(key.subject, true)], |ty| {
                            assumptions.implied.iter().any(|&(_, premise)| {
                                matches!(premise, Predicate::Capability(subject, capability, _)
                                    if subject == ty && capability.implies(regions::Capability::Sized))
                            })
                        })
            } else {
                // The ordinary Destruct trait holds for every well-formed
                // type. Const contexts check the qualification separately.
                types.well_formed(key.subject)
                    && (definition == language.pointee_sized
                        || definition == language.destruct
                        || definition == language.meta_sized && !types.foreign_tail(key.subject))
            };
            if builtin && key.arguments == List::EMPTY && key.lifetimes == List::EMPTY {
                return Ok(Outcome::Proven(Evidence::Builtin));
            }
        } else if key.is_none() && callable::proves_closure_destruct(checker, terms, goal) {
            return Ok(Outcome::Proven(Evidence::Builtin));
        } else if key.is_none()
            && !goal.assumption_only
            && let Some(language) = checker.constant_language.as_deref()
            && [
                language.pointee_sized,
                language.meta_sized,
                language.sized,
                language.destruct,
            ]
            .contains(&Some(goal.definition))
            && goal.arguments.is_empty()
            && goal.lifetimes == List::EMPTY
        {
            let root = terms.root(goal.subject);
            if matches!(
                terms.variable_class(root),
                Some(Class::Integer | Class::Float)
            ) {
                // Each possible numeric type satisfies these sizing bounds
                // and, as every well-formed type, ordinary Destruct.
                return Ok(Outcome::Proven(Evidence::Builtin));
            }
            // In `&V: AsRef<[T]>`, the forwarding impl checks PointeeSized
            // before its `V: AsRef<[T]>` premise can determine T. Recheck
            // the slice after inference. It can never satisfy Sized.
            let shape = terms.shape(&checker.typed.types, root);
            if matches!(shape, Some(Shape::Slice(_))) && language.sized != Some(goal.definition) {
                return Ok(Outcome::Deferred);
            }
            if matches!(
                shape,
                Some(
                    Shape::Array(..)
                        | Shape::DependentArray(..)
                        | Shape::Aggregate(..)
                        | Shape::Tuple(..)
                        | Shape::Reference(..)
                        | Shape::Pointer(..)
                        | Shape::Item(..)
                        | Shape::Closure(..)
                )
            ) {
                // Complete the type's inferred arguments before checking its
                // storage and formation. Lookup can use the known outer shape.
                return Ok(Outcome::Deferred);
            }
        }
        let auto = checker.is_auto_trait(goal.definition);
        if let Some(key) = key {
            use std::collections::hash_map::Entry;
            match self.active.entry(key) {
                Entry::Vacant(slot) => {
                    slot.insert((self.depth + 1, self.opaque_depth));
                }
                Entry::Occupied(slot) => {
                    self.cycle_hits += 1;
                    let &(depth, opaque_depth) = slot.get();
                    self.cycle_depth = self.cycle_depth.min(depth);
                    if auto && !goal.assumption_only && opaque_depth != self.opaque_depth {
                        return Err(
                            checker.error(source, "cycle in opaque hidden-type proof dependencies")
                        );
                    }
                    // The enclosing proof still has to discharge every
                    // premise. Only a cycle of auto-trait goals is provisional.
                    if auto
                        && !goal.assumption_only
                        && depth > self.inductive_depth
                        && Self::can_close_auto_cycle(&checker.typed, key)
                    {
                        return Ok(Outcome::Proven(Evidence::Builtin));
                    }
                    return Ok(Outcome::Missing);
                }
            }
        }
        let previous_inductive = self.inductive_depth;
        self.depth += 1;
        if !auto || goal.assumption_only {
            self.inductive_depth = self.depth;
        }
        let result = self.select_open(checker, source, terms, assumptions, goal, key);
        self.depth -= 1;
        self.inductive_depth = previous_inductive;
        if let Some(key) = key {
            self.active.remove(&key);
        }
        result
    }

    fn select_uncached(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: &Goal,
        key: Option<Application>,
    ) -> Result<Outcome> {
        let root = terms.root(goal.subject);
        let instantiate_environment =
            !matches!(goal.origin, Some(GoalOrigin::ImplHeaderProjection))
                || root
                    .concrete()
                    .is_some_and(|ty| !checker.typed.types.contains_projection(ty));
        let heads = Head::proof_heads(&checker.typed.types, terms, root);
        let root = if matches!(heads[0], Some(Head::Opaque(_)))
            && root.concrete().is_none()
            && (checker.for_lowir || !goal.arguments.is_empty())
            && Self::infer_opaque_inputs(checker, source, terms, goal, root)?
        {
            let Some(ty) = terms
                .finish_known(&mut checker.typed.types, root)
                .map_err(|failure| checker.error(source, failure.message()))?
            else {
                return Ok(Outcome::Partial);
            };
            ty.into()
        } else {
            root
        };
        let numeric = terms
            .variable_class(root)
            .filter(|class| *class != Class::Any);
        let operator_peer = match goal.origin {
            Some(GoalOrigin::OperatorReceiver(peer)) if heads == [None, None] => Some(peer),
            _ => None,
        };
        if heads == [None, None] && numeric.is_none() && operator_peer.is_none() {
            return Ok(Outcome::Deferred);
        }
        // A complete intrinsic application already selects the object view.
        // Other in-scope views may differ in lifetime or trait arguments.
        if let Some(key) = key
            && checker.typed.types.has_object_types()
            && Self::object_evidence(&checker.typed.types, key)
        {
            return self.select_object((checker, source, terms), assumptions, key);
        }
        let rigid_subject = root.concrete().is_some_and(|ty| {
            let types = &checker.typed.types;
            // An opaque application has its own public bounds, even when
            // this exact capture has not been published in the caller yet.
            matches!(
                types.get(ty),
                Shape::Primitive(_) | Shape::Parameter(..) | Shape::Opaque(..)
            ) || !types.has_regions(ty) && matches!(types.get(ty), Shape::Projection(..))
        });
        let candidates = if goal.assumption_only || rigid_subject {
            root.concrete().map_or(&[] as &[Application], |ty| {
                assumptions.subject_premises(checker, ty, goal.definition)
            })
        } else {
            assumptions.matching(goal.definition)
        };
        let result_facts = assumptions.result_facts(
            checker,
            source,
            root.concrete().or(operator_peer),
            goal.definition,
        )?;
        let result_candidates = result_facts
            .as_ref()
            .map_or(&[][..], |facts| facts.matching(goal.definition));
        if let Some(key) = key.filter(|&key| {
            assumptions.contains(key)
                || result_facts
                    .as_ref()
                    .is_some_and(|facts| facts.contains(key))
        }) && (candidates.len() + result_candidates.len() == 1
            || !key.has_regions(&checker.typed.types))
        {
            if instantiate_environment
                && assumptions.quantified.is_some()
                && self.competing_quantified_assumption(
                    checker,
                    source,
                    terms,
                    assumptions,
                    goal,
                    Some(key),
                )?
            {
                return Ok(Outcome::Deferred);
            }
            return Ok(Outcome::Proven(Evidence::Assumed(key)));
        }
        let environment_candidates = candidates
            .iter()
            .copied()
            .filter(|candidate| candidate.definition == goal.definition);
        if key.is_none()
            && matches!(goal.origin, Some(GoalOrigin::InferredProjection))
            && let Some(outcome) = self.select_projection_caller(
                checker,
                source,
                (terms, assumptions, goal),
                environment_candidates.clone(),
                result_facts.as_ref(),
            )?
        {
            return Ok(outcome);
        }
        let member_candidates = result_facts.iter().flat_map(|facts| {
            result_candidates
                .iter()
                .copied()
                .filter(|&candidate| !assumptions.contains(candidate))
                .map(|candidate| Candidate::ResultAssumption(candidate, facts))
        });
        let mut candidates = environment_candidates
            .map(Candidate::Assumption)
            .chain(member_candidates)
            .peekable();
        let mut selected = None;
        let first = candidates.next_if(|_| goal.assumption_only);
        if let Some(candidate) = first
            && candidates.peek().is_none()
            && (!instantiate_environment || !assumptions.has_quantified_trait(goal.definition))
        {
            return self.try_candidate(
                (checker, source, terms),
                assumptions,
                goal,
                candidate,
                true,
            );
        }
        for candidate in first.into_iter().chain(candidates) {
            if let Some(outcome) = self.consider(
                (checker, source, terms),
                assumptions,
                goal,
                candidate,
                &mut selected,
            )? {
                if assumptions.try_concrete_impl(checker, goal, key) {
                    selected = None;
                    break;
                }
                return Ok(outcome);
            }
        }
        if let Some(candidate) = selected {
            if instantiate_environment
                && assumptions.quantified.is_some()
                && self.competing_quantified_assumption(
                    checker,
                    source,
                    terms,
                    assumptions,
                    goal,
                    key,
                )?
            {
                return Ok(Outcome::Deferred);
            }
            return self.try_candidate(
                (checker, source, terms),
                assumptions,
                goal,
                candidate,
                true,
            );
        }
        if instantiate_environment
            && assumptions.quantified.is_some()
            && let Some(application) =
                self.match_quantified_assumptions(checker, source, terms, assumptions, goal, key)?
        {
            return Ok(Outcome::Proven(Evidence::Assumed(application)));
        }
        if let Some(facts) = result_facts.as_ref()
            && let Some(application) =
                self.match_quantified_assumptions(checker, source, terms, facts, goal, key)?
        {
            return Ok(Outcome::Proven(Evidence::Assumed(application)));
        }
        if let Some(subject) = root.concrete()
            && let Some(evidence) = self.select_proven_result_bound(
                checker,
                source,
                (terms, assumptions),
                subject,
                (goal, key),
            )?
        {
            return Ok(Outcome::Proven(evidence));
        }
        if goal.assumption_only || operator_peer.is_some() {
            return Ok(Outcome::Missing);
        }
        self.select_without_assumption(
            checker,
            source,
            terms,
            assumptions,
            (goal, key),
            (root, heads, numeric),
        )
    }

    fn select_without_assumption(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        (goal, key): (&Goal, Option<Application>),
        (root, heads, numeric): (Term, [Option<Head>; 2], Option<Class>),
    ) -> Result<Outcome> {
        use crate::names::source_bindings::Role;
        if checker.graph.role(Role::Coroutine) == Some(goal.definition)
            && let Some(Shape::Coroutine(_, arguments)) = terms.shape(&checker.typed.types, root)
        {
            let input = terms.item_arguments(&checker.typed.types, root, arguments)[0];
            let expected = Goal {
                arguments: vec![input],
                ..goal.clone()
            };
            let matched = self.equate(
                checker,
                source,
                terms,
                &expected,
                goal,
                (&mut [], None, true),
            )?;
            return Ok(if matched.is_ok() {
                Outcome::Proven(Evidence::Builtin)
            } else {
                Outcome::Missing
            });
        }
        if let Some(outcome) =
            self.select_builtin_application(checker, source, terms, assumptions, (goal, key))?
        {
            return Ok(outcome);
        }
        if let Some(key) = key
            && key.arguments == List::EMPTY
            && key.lifetimes == List::EMPTY
            && let Shape::Generator(_, item, _) = checker.typed.types.get(key.subject)
        {
            if checker.generator_iterator(goal.definition) {
                return Ok(Outcome::Proven(Evidence::BuiltinIterator {
                    item,
                    cursor: key.subject,
                }));
            }
            if checker
                .graph
                .role(crate::names::source_bindings::Role::FusedIterator)
                == Some(goal.definition)
            {
                return Ok(Outcome::Proven(Evidence::Builtin));
            }
        }
        if let Some(marker) = checker.source_shape_marker(goal.definition)
            && let Some(implemented) =
                marker.implemented_by(terms.shape(&checker.typed.types, root))
        {
            return Ok(if implemented {
                Outcome::Proven(Evidence::Builtin)
            } else {
                Outcome::Missing
            });
        }
        if let Some(key) = key
            && checker.builtin_field(source, key)?.is_some()
        {
            return Ok(Outcome::Proven(Evidence::Builtin));
        }
        if let Some(result) = key.and_then(|key| checker.builtin_operator_result(key)) {
            return Ok(Outcome::Proven(Evidence::BuiltinOperator(result)));
        }
        if let Some(outcome) = Self::prove_scalar_comparison(checker, terms, goal, key) {
            return Ok(outcome);
        }
        if let Some(kind) = checker.graph.call_trait(goal.definition) {
            if let Some(Shape::Reference(mutable, _, child)) =
                terms.shape(&checker.typed.types, root)
            {
                let Some(forwarded_kind) = kind.forwarded(mutable) else {
                    return Ok(Outcome::Missing);
                };
                let definition = checker
                    .graph
                    .call_traits
                    .as_ref()
                    .ok_or(Missing("call traits"))?
                    .definitions[forwarded_kind as usize];
                let forwarded = Goal {
                    definition,
                    subject: child,
                    arguments: goal.arguments.clone(),
                    ..*goal
                };
                return self.select(checker, source, terms, assumptions, &forwarded);
            }
            return self.prove_call_trait(checker, source, terms, assumptions, goal, (root, kind));
        }
        if matches!(
            terms.shape(&checker.typed.types, root),
            Some(Shape::Item(..) | Shape::Function { .. } | Shape::Closure(..))
        ) && let Some(kind) = checker.graph.source_call_kind(goal.definition)
        {
            return self.prove_call_trait(checker, source, terms, assumptions, goal, (root, kind));
        }
        if let Some(Shape::Closure(id, ..)) = terms.shape(&checker.typed.types, root)
            && checker.typed.is_async_closure(id)
            && let Some(kind) = checker.graph.source_async_call_kind(goal.definition)
        {
            return self.prove_call_trait(checker, source, terms, assumptions, goal, (root, kind));
        }
        let outcome = self.select_implementation(
            checker,
            source,
            terms,
            assumptions,
            (goal, key),
            (root, heads, numeric),
        )?;
        if let Outcome::Proven(Evidence::Implemented { implementation, .. }) = outcome
            && checker
                .graph
                .policy_flag(implementation.owner, crate::names::api_policy::NEGATIVE)
        {
            self.evidence.rejected_negative |= self.depth == 1;
            return Ok(Outcome::Missing);
        }
        if matches!(outcome, Outcome::Missing)
            && let Some(outcome) =
                self.prove_product_fields(checker, source, terms, assumptions, (goal, key, root))?
        {
            return Ok(outcome);
        }
        if matches!(outcome, Outcome::Missing)
            && let Some(outcome) =
                self.prove_comparison(checker, source, terms, assumptions, (goal, key))?
        {
            return Ok(outcome);
        }
        if matches!(outcome, Outcome::Missing)
            && let Some(conversion) = checker.graph.iteration_trait(goal.definition)
        {
            let subject = key.map(|key| key.subject);
            return self.prove_iterator_blanket(
                checker,
                source,
                (terms, assumptions),
                goal,
                (conversion, subject),
            );
        }
        if matches!(outcome, Outcome::Missing)
            && checker
                .graph
                .clone_hook
                .as_ref()
                .is_some_and(|header| header.definition == goal.definition)
        {
            let types = &checker.typed.types;
            if let Some(key) = key {
                if types.is_copy(key.subject)
                    || types.has_parameters(key.subject) && types.is_clone(key.subject)
                    || matches!(
                        checker.graph.slice_cursor_parts(types, key.subject),
                        Some((false, ..))
                    )
                {
                    return Ok(Outcome::Proven(Evidence::Builtin));
                }
            } else {
                let cursor = matches!(terms.shape(types, root), Some(Shape::Aggregate(def, ..))
                    if checker.graph.slice_cursors.as_deref()
                        .is_some_and(|(headers, _)| headers[0].nominal.definition == def));
                // Every numeric type is Copy. A literal's type, like a slice
                // cursor's element, decides the call once it is inferred.
                if cursor || numeric.is_some() {
                    return Ok(Outcome::Deferred);
                }
            }
        }
        if matches!(outcome, Outcome::Missing) && checker.is_auto_trait(goal.definition) {
            return self.prove_auto_trait(checker, source, terms, assumptions, key);
        }
        Ok(outcome)
    }

    fn select_builtin_application(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        (goal, key): (&Goal, Option<Application>),
    ) -> Result<Option<Outcome>> {
        if checker
            .graph
            .role(crate::names::source_bindings::Role::Unsize)
            == Some(goal.definition)
        {
            return match key {
                Some(key) => self
                    .prove_pointee_unsize(checker, source, terms, assumptions, key)
                    .map(Some),
                None => self.infer_pointee_unsize(checker, source, terms, assumptions, goal),
            };
        }
        let Some(key) = key else {
            use crate::names::source_bindings::Role;
            if checker.graph.role(Role::Future) == Some(goal.definition)
                && goal.arguments.is_empty()
                && goal.lifetimes == List::EMPTY
                && matches!(
                    terms.shape(&checker.typed.types, terms.find_root(goal.subject)),
                    Some(Shape::Future(..))
                )
            {
                return Ok(Some(Outcome::Proven(Evidence::Builtin)));
            }
            return Ok(callable::open_copy_clone(checker, terms, goal));
        };
        if checker.builtin_copy_trait(key.definition, key.subject) {
            return Ok(Some(Outcome::Proven(Evidence::Builtin)));
        }
        if checker
            .graph
            .role(crate::names::source_bindings::Role::Future)
            == Some(key.definition)
            && key.arguments == List::EMPTY
            && key.lifetimes == List::EMPTY
            && checker.typed.future_output(key.subject).is_some()
        {
            return Ok(Some(Outcome::Proven(Evidence::Builtin)));
        }
        let ty = if checker.is_pointee_application(key) {
            checker.pointee_metadata_result(source, key)?
        } else if checker.is_discriminant_application(key) {
            checker.discriminant_projection_result(key)
        } else {
            return Ok(None);
        };
        Ok(Some(Outcome::Proven(ty.map_or(
            Evidence::Assumed(key),
            Evidence::BuiltinOperator,
        ))))
    }

    fn select_implementation(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        (goal, key): (&Goal, Option<Application>),
        (root, heads, numeric): (Term, [Option<Head>; 2], Option<Class>),
    ) -> Result<Outcome> {
        let (closed, early_arguments) =
            Self::prepare_impl_lookup(checker, source, terms, goal, key)?;
        let traits = &checker.typed.traits;
        // A declaration can demand an exact header before coherence has
        // checked the compatible open headers. Those remain candidates.
        let mut refined_heads = None;
        let mut exact = None;
        if let Some(key) = key
            && let Some(&header) = traits.by_application.get(&key)
        {
            let Some(header) = header else {
                return Ok(Outcome::Missing);
            };
            let index = header.get() - 1;
            let implementation = traits.implementations[index as usize];
            if implementation.universals == 0
                && !checker.parameterized(implementation.owner)
                && checker.owner_predicates(implementation.owner).is_empty()
                && !checker
                    .typed
                    .associated
                    .header_inputs
                    .contains_key(&implementation.owner)
                && (checker.typed.traits.coherent || {
                    let heads =
                        checker.refine_callable_heads(goal.definition, heads, root.concrete());
                    refined_heads = Some(heads);
                    let blanket = (heads[0] != Some(Head::Parameter)).then_some(Head::Parameter);
                    !heads.into_iter().flatten().chain(blanket).any(|head| {
                        !checker
                            .typed
                            .traits
                            .candidates_for((goal.definition, head), true)
                            .is_empty()
                    })
                })
            {
                return Ok(Outcome::Proven(Evidence::Implemented {
                    implementation,
                    arguments: List::EMPTY,
                    lifetimes: List::EMPTY,
                }));
            }
            if closed
                && implementation.universals == 0
                && !checker.parameterized(implementation.owner)
            {
                exact = Some(index);
            }
        }
        // The subject can be known before the rest of the application. Its
        // callable shape can rule out headers while their other arguments
        // are still being inferred.
        let heads = refined_heads.unwrap_or_else(|| {
            checker.refine_callable_heads(goal.definition, heads, root.concrete())
        });
        // A numeric variable has a finite set of possible outer heads.
        // Probe those buckets before fallback, without searching unrelated impls.
        let numeric_heads =
            numeric_primitives(numeric).map(|index| Head::Exact(TypeId::new(2 + index)));
        let blanket = (heads[0] != Some(Head::Parameter)).then_some(Head::Parameter);
        let buckets = heads
            .into_iter()
            .flatten()
            .chain(numeric_heads)
            .chain(blanket);
        let nominal = root
            .concrete()
            .and_then(|subject| nominal_arguments(&checker.typed.types, subject));
        let indexed = ArgumentKey::new(early_arguments, nominal);
        let filter = if indexed != ArgumentKey::OPEN {
            for head in buckets.clone() {
                checker.typed.index_candidate_arguments(
                    (goal.definition, Some(head)),
                    closed,
                    indexed,
                );
            }
            indexed.into()
        } else if matches!(heads[0], Some(Head::Reference(_)))
            && let Some(referent) =
                selection::ReferentHead::in_operand(&checker.typed.types, terms, root)
        {
            checker
                .typed
                .index_candidate_referents((goal.definition, heads[0]), closed);
            selection::CandidateFilter::Referent(referent)
        } else {
            indexed.into()
        };
        let arguments = key.map(|key| key.arguments).or(early_arguments);
        let mut scan = selection::HeaderScan::default();
        {
            let typed = &checker.typed;
            let mut probe =
                |index| scan.consider(typed, terms, root, arguments, &goal.arguments, index);
            if let Some(index) = exact {
                probe(index);
            }
            // Only the first two compatible candidates affect this branch.
            // Leave the full, ordered proof search to the loop below.
            'scan: for head in buckets.clone() {
                for group in
                    typed
                        .traits
                        .proof_candidates((goal.definition, Some(head)), closed, filter)
                {
                    for &index in group {
                        if probe(index) {
                            break 'scan;
                        }
                    }
                }
            }
        }
        if !scan.multiple && scan.rejected != 0 {
            checker.charge_trait_work(source, scan.rejected)?;
        }
        let Some(first) = scan.first else {
            return Ok(Outcome::Missing);
        };
        if !scan.multiple {
            let implementation = checker.typed.traits.implementations[first as usize];
            let candidate = Candidate::Implementation(implementation);
            if checker.typed.traits.coherent
                && self.constant_request.is_none()
                && (self.next_witness.is_none() || self.witness_mode == WitnessMode::Matched)
                && goal.lifetimes == List::EMPTY
                && goal.arguments.is_empty()
                && let Some(receiver) = root.concrete()
                && let Some(evidence) = Self::nominal_evidence(checker, receiver, implementation)
            {
                return Ok(Outcome::Proven(evidence));
            }
            // A recursive condition needs the matched cycle key before the
            // committed proof can open fresh regions. A header with no
            // recursive conditions needs just the committed match.
            if self.next_witness.is_some()
                && implementation.universals != 0
                && checker
                    .owner_predicates(implementation.owner)
                    .iter()
                    .any(|&(_, predicate)| matches!(predicate, Predicate::Trait(_)))
                && matches!(
                    self.try_candidate(
                        (checker, source, terms),
                        assumptions,
                        goal,
                        candidate,
                        false
                    )?,
                    Outcome::Missing
                )
            {
                return Ok(Outcome::Missing);
            }
            // Re-probing the sole header at every nested condition would
            // duplicate the proof tree. A failed transaction rolls back.
            return self.try_candidate(
                (checker, source, terms),
                assumptions,
                goal,
                candidate,
                true,
            );
        }
        let mut selected = None;
        if let Some(index) = exact {
            let implementation = checker.typed.traits.implementations[index as usize];
            self.consider(
                (checker, source, terms),
                assumptions,
                goal,
                Candidate::Implementation(implementation),
                &mut selected,
            )?;
        }
        for head in buckets {
            let key = (goal.definition, Some(head));
            let counts = checker
                .typed
                .traits
                .proof_candidates(key, closed, filter)
                .map(<[u32]>::len);
            let mut positions = [0; 4];
            while let Some(index) = checker.typed.traits.next_proof_candidate(
                key,
                closed,
                filter,
                counts,
                &mut positions,
            ) {
                let implementation = checker.typed.traits.implementations[index as usize];
                if !compatible_arguments(
                    &checker.typed.types,
                    terms,
                    implementation.application.arguments,
                    arguments,
                    &goal.arguments,
                ) {
                    checker.spend_trait_work(source)?;
                    continue;
                }
                if let Some(outcome) = self.consider(
                    (checker, source, terms),
                    assumptions,
                    goal,
                    Candidate::Implementation(implementation),
                    &mut selected,
                )? {
                    return Ok(outcome);
                }
            }
        }
        let Some(candidate) = selected else {
            return Ok(Outcome::Missing);
        };
        self.try_candidate((checker, source, terms), assumptions, goal, candidate, true)
    }

    // For an unconditional impl whose header simply repeats the nominal
    // parameters, the receiver already contains the full substitution.
    // There is no inference transaction or premise search to perform.
    fn nominal_evidence(
        checker: &Checker<'_>,
        receiver: TypeId,
        implementation: Implementation,
    ) -> Option<Evidence> {
        let types = &checker.typed.types;
        let owner = implementation.owner;
        let header = implementation.application;
        if header.arguments != List::EMPTY
            || header.lifetimes != List::EMPTY
            || checker.typed.associated.header_inputs.contains_key(&owner)
            || !checker.owner_predicates(owner).is_empty()
            || checker
                .graph
                .policy_flag(owner, crate::names::api_policy::NEGATIVE)
            || checker
                .typed
                .traits
                .results
                .as_ref()
                .is_some_and(|r| r.normalized_impl_header(owner))
        {
            return None;
        }
        let (
            Shape::Aggregate(name, _, regions, arguments),
            Shape::Aggregate(def, _, binders, formal),
        ) = (types.get(receiver), types.get(header.subject))
        else {
            return None;
        };
        let parameters = &checker.generics.parameters[checker.generics.range(owner)];
        let pattern = types.arguments.get(formal);
        let actual = types.arguments.get(arguments);
        let slots = types.region_lists.get(binders);
        let inputs = types.region_lists.get(regions);
        if name != def
            || slots.len() != implementation.universals as usize
            || inputs.len() != slots.len()
            || !regions::substitute::is_identity(slots)
            || parameters.len() != pattern.len()
            || parameters.len() != actual.len()
            || inputs.iter().any(|r| matches!(r, Region::Bound { .. }))
            || types.contains_projection(receiver)
        {
            return None;
        }
        for (index, parameter) in parameters.iter().enumerate() {
            let (Argument::Type(arg), Argument::Type(value)) = (pattern[index], actual[index])
            else {
                return None;
            };
            if !matches!(types.get(arg.concrete()?), Shape::Parameter(id, _) if id == parameter.def)
                || parameter.required & (COPY | CLONE) != 0
                || parameter.sized && !types.sized(value.concrete()?)
            {
                return None;
            }
        }
        Some(Evidence::Implemented {
            implementation,
            arguments,
            lifetimes: regions,
        })
    }

    fn prepare_impl_lookup(
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        goal: &Goal,
        application: Option<Application>,
    ) -> Result<(bool, Option<List>)> {
        let mut arguments = None;
        let Some(application) = application else {
            if checker.metadata_work.is_some() {
                let subject = terms.root(goal.subject);
                let shape = terms.shape(&checker.typed.types, subject);
                if shape.is_some() {
                    checker.demand_impls_for_shape(source, goal.definition, shape)?;
                } else {
                    use crate::names::metadata::ImplHead;
                    checker.demand_imported_impls(
                        source,
                        goal.definition,
                        Some(ImplHead::Blanket),
                    )?;
                    for index in numeric_primitives(terms.variable_class(subject)) {
                        let head = ImplHead::Primitive(u8::try_from(index)?);
                        checker.demand_imported_impls(source, goal.definition, Some(head))?;
                    }
                }
            }
            if checker.header_readiness.is_some() {
                let subject = terms.root(goal.subject);
                if let Some(shape) = terms.shape(&checker.typed.types, subject) {
                    let head = Head::of_shape(&checker.typed.types, subject, shape);
                    if !goal.arguments.is_empty() {
                        let types = &mut checker.typed.types;
                        arguments = goal
                            .resolve_arguments(types, terms)
                            .map_err(|failure| checker.error(source, failure.message()))?;
                        arguments = arguments
                            .filter(|&args| selection::exact_arguments(&checker.typed.types, args));
                    }
                    checker.require_partial_trait_headers(source, terms, goal, head, arguments)?;
                }
            }
            return Ok((false, arguments));
        };
        checker.require_early_trait_headers(source, application)?;
        let arguments = application.arguments;
        // An exact trait argument also partitions non-nominal heads,
        // including the primitive operator families. Open headers stay
        // in the wildcard group throughout inference and replay.
        let indexed =
            arguments != List::EMPTY && selection::exact_arguments(&checker.typed.types, arguments);
        Ok((
            checker.closed_trait(application),
            indexed.then_some(arguments),
        ))
    }

    fn select_projection_caller(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        (terms, assumptions, goal): (&mut Terms, &Assumptions, &Goal),
        candidates: impl Iterator<Item = Application> + Clone,
        result_facts: Option<&Assumptions>,
    ) -> Result<Option<Outcome>> {
        let result_premises = assumptions
            .result_contracts
            .as_deref()
            .and_then(|contracts| contracts.projected_premises.as_deref());
        if assumptions.has_quantified_trait(goal.definition)
            || result_facts.is_some_and(|facts| facts.has_quantified_trait(goal.definition))
            || result_facts.is_none_or(|facts| facts.matching(goal.definition).is_empty())
                && !result_premises.is_some_and(|premises| {
                    candidates
                        .clone()
                        .any(|candidate| premises.contains(&candidate))
                })
        {
            return Ok(None);
        }
        // The caller's bounds and their supertraits can determine an
        // open projection before bounds from its receiver's member.
        let mut selected = None;
        for candidate in candidates.filter(|candidate| {
            result_premises.is_none_or(|premises| !premises.contains(candidate))
        }) {
            if let Some(outcome) = self.consider(
                (checker, source, terms),
                assumptions,
                goal,
                Candidate::Assumption(candidate),
                &mut selected,
            )? {
                return Ok(Some(outcome));
            }
        }
        selected
            .map(|candidate| {
                self.try_candidate((checker, source, terms), assumptions, goal, candidate, true)
            })
            .transpose()
    }

    fn consider<'a>(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        goal: &Goal,
        candidate: Candidate<'a>,
        selected: &mut Option<Candidate<'a>>,
    ) -> Result<Option<Outcome>> {
        let outcome = self.try_candidate(
            (checker, source, terms),
            assumptions,
            goal,
            candidate,
            false,
        )?;
        if !matches!(outcome, Outcome::Missing) {
            if let Some(previous) = *selected {
                if let (Candidate::Implementation(next), Candidate::Implementation(previous)) =
                    (candidate, previous)
                {
                    let traits = &checker.typed.traits;
                    if traits.specializes(previous.owner, next.owner) {
                        return Ok(None);
                    }
                    if matches!(outcome, Outcome::Proven(_))
                        && traits.specializes(next.owner, previous.owner)
                    {
                        *selected = Some(candidate);
                        return Ok(None);
                    }
                }
                return Ok(Some(Outcome::Deferred));
            }
            *selected = Some(candidate);
        }
        Ok(None)
    }

    fn try_candidate(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        goal: &Goal,
        candidate: Candidate<'_>,
        commit: bool,
    ) -> Result<Outcome> {
        checker.spend_trait_work(source)?;
        let checkpoint = terms.checkpoint();
        let types = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let requirements = self.requirements.len();
        let equalities = self.equalities.len();
        let witness_base = self.next_witness;
        let witness_mode = self.witness_mode;
        let receiver = self.constant_receiver;
        let condition_mark = self.checkpoint_conditions();
        let body_condition_mode = self.body_condition_mode;
        if !commit {
            self.body_condition_mode = None;
            if condition_mark.is_some() {
                self.suspend_condition_capture()?;
            }
        }
        let open_inferred_input = witness_base.is_some() && checker.for_lowir && checker.graph.has_source_sysroot()
            && matches!(goal.origin, Some(GoalOrigin::Dispatch { .. } | GoalOrigin::OperatorInput))
            && matches!(candidate, Candidate::Implementation(implementation) if implementation.universals != 0)
            && goal.arguments.iter().any(|&argument| {
                matches!(argument, Argument::Type(ty) if terms.shape(&checker.typed.types, terms.find_root(ty)).is_none())
            });
        if open_inferred_input {
            // An inferred argument may contain the candidate's lifetime.
            // Give that lifetime a witness so the remaining premises can
            // rule out a candidate before it participates in selection.
            self.witness_mode = WitnessMode::Fresh;
        } else if !commit
            && !matches!(candidate, Candidate::Implementation(implementation)
            if checker.typed.contracts.quantifiers.get().is_some()
                && checker.owner_predicates(implementation.owner).iter()
                    .any(|&(_, predicate)| matches!(predicate, Predicate::ForAll(_))))
        {
            // Applicability uses matched regions and the ordinary cycle key.
            // Only replay the selected candidate with fresh proof regions.
            self.next_witness = None;
        }
        let owns_subgoals = match candidate {
            Candidate::Implementation(implementation) => {
                self.begin_candidate_subgoals(checker, source, assumptions, implementation.owner)
            }
            Candidate::Assumption(_) | Candidate::ResultAssumption(..) => false,
        };
        let mark = self.provisional_mark();
        let result = self.match_candidate(
            checker,
            source,
            terms,
            assumptions,
            goal,
            (candidate, commit, &checkpoint),
        );
        if owns_subgoals {
            self.end_subgoals(checker)?;
        }
        self.body_condition_mode = body_condition_mode;
        let retain = commit && matches!(result, Ok(Outcome::Proven(_) | Outcome::Partial));
        terms.resolve_checkpoint(checkpoint, retain);
        if !retain {
            // Header and storage demands may publish types beyond the probe's mark.
            // Roll back equations without removing those declaration facts.
            if revision == checker.type_publication_revision() {
                checker.typed.types.rewind(types);
            }
            self.restore_witnesses(witness_base);
            if open_inferred_input {
                self.witness_mode = witness_mode;
            }
            self.constant_receiver = receiver;
        }
        let retain_effects = matches!(result, Ok(Outcome::Proven(_))) && commit;
        if !retain_effects {
            if self.cycle_hits != 0 {
                let unchanged = revision == checker.type_publication_revision();
                self.discard_provisional_auto_traits(if unchanged { mark } else { 0 });
            }
            self.requirements.truncate(requirements);
            self.equalities.truncate(equalities);
            if commit
                && self.depth == 1
                && self.body_condition_mode.is_some()
                && let Some(work) = &mut self.implementation_conditions
            {
                // The root candidate may have created this scratch. A retry
                // starts at the same proof root with fresh binder groups.
                work.clear();
            }
        }
        self.finish_condition_candidate(condition_mark, retain_effects)?;
        result
    }

    fn match_candidate(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: &Goal,
        (candidate, commit, checkpoint): (
            Candidate<'_>,
            bool,
            &crate::names::types::terms::Checkpoint,
        ),
    ) -> Result<Outcome> {
        let implementation = match candidate {
            Candidate::Assumption(application) => {
                return self.match_assumption(
                    checker,
                    source,
                    terms,
                    (assumptions, None),
                    goal,
                    application,
                );
            }
            Candidate::ResultAssumption(application, facts) => {
                return self.match_assumption(
                    checker,
                    source,
                    terms,
                    (assumptions, Some(facts)),
                    goal,
                    application,
                );
            }
            Candidate::Implementation(implementation) => implementation,
        };
        if !checker.permits_bound_features(assumptions.feature_owner, implementation.owner) {
            return Ok(Outcome::Missing);
        }
        if self.depth == 1
            && matches!(goal.origin, Some(GoalOrigin::MethodProbe))
            && checker
                .graph
                .policy_flag(implementation.owner, crate::names::api_policy::NEGATIVE)
        {
            // A negative header cannot supply a method, even if its
            // applicability remains unknown until the receiver settles.
            return Ok(Outcome::Missing);
        }
        if commit && self.depth == 1 {
            self.prepare_constant_receiver(checker, source, terms, goal, implementation)?;
        }
        let first_equality = self.equalities.len();
        let input = HeaderInputs::implementation(
            (checker, source, terms),
            goal,
            implementation,
            ProjectionHeader {
                assumptions: Some(assumptions),
                ..ProjectionHeader::default()
            },
        )?;
        let header = implementation.application;
        let HeaderMatch {
            mut arguments,
            lifetimes,
        } = match self.match_header((checker, source, terms), goal, header, input, None)? {
            Ok(_) if input.mode == HeaderMode::OpenDeref => {
                return Ok(input.receiver_outcome(terms, checkpoint));
            }
            Ok(applied) => applied,
            Err(Failure::Unresolved) if input.infers_argument(checker, terms, goal, header) => {
                return Ok(Outcome::Partial);
            }
            Err(failure) => return Ok(Self::header_outcome(failure)),
        };
        let header_equations = self.equalities.len();
        let inferred_negative = match self.check_conditions(
            (checker, source, terms),
            assumptions,
            (
                implementation.owner,
                ConditionSite::Implementation {
                    goal,
                    probing: !commit,
                    grouped: commit
                        && self.body_condition_mode.is_some()
                        && (self.depth == 1
                            || self
                                .implementation_conditions
                                .as_ref()
                                .is_some_and(|work| work.in_scope())),
                },
            ),
            &lifetimes,
            &mut arguments,
        )? {
            Conditions::Complete => false,
            Conditions::Pending
                if checker
                    .graph
                    .policy_flag(implementation.owner, crate::names::api_policy::NEGATIVE)
                    && checker.owner_predicates(implementation.owner).is_empty()
                    && refutation::covers_open_arguments(
                        checker,
                        terms,
                        goal.subject,
                        (implementation.owner, &arguments),
                        (checkpoint, &self.equalities[first_equality..]),
                    ) =>
            {
                // All remaining inference choices meet the implicit
                // capabilities. Refutation needs no concrete substitutions.
                true
            }
            Conditions::Pending => return Ok(Outcome::Partial),
            Conditions::Rejected(_)
            | Conditions::RejectedClosure { .. }
            | Conditions::RegionMismatch => {
                return Ok(Outcome::Missing);
            }
        };
        if checker
            .typed
            .associated
            .header_inputs
            .contains_key(&implementation.owner)
        {
            let Some(application) = goal
                .resolve(&mut checker.typed.types, terms)
                .map_err(|failure| checker.error(source, failure.message()))?
            else {
                return Ok(Outcome::Partial);
            };
            let types = &checker.typed.types;
            // Each application of a higher-ranked callable already has a
            // well-formed argument tuple. The implementation still owes
            // formation of its receiver and every explicit condition.
            let arguments = if matches!(goal.origin, Some(GoalOrigin::QuantifiedCallableInput)) {
                &[]
            } else {
                types.arguments.get(application.arguments)
            };
            let inputs = std::iter::once(application.subject).chain(arguments.iter().filter_map(
                |&argument| match argument {
                    Argument::Type(ty) => ty.concrete(),
                    Argument::Const(_) => None,
                },
            ));
            self.requirements.extend(
                inputs
                    .filter(|&ty| {
                        types.has_regions(ty)
                            || types.has_parameters(ty)
                                && checker.typed.nominal_parameter_outlives(ty)
                    })
                    .map(Predicate::WellFormed),
            );
        }
        if commit
            && self.depth == 1
            && header_equations != 0
            && checker
                .typed
                .traits
                .results
                .as_ref()
                .is_some_and(|results| results.normalized_impl_header(implementation.owner))
        {
            // Premise checking appends independent equations. Only the
            // header comparison relates the caller to this alias.
            self.alias_equalities = u32::try_from(header_equations)?;
        }
        let arguments = if inferred_negative {
            List::EMPTY
        } else {
            checker.typed.types.arguments.intern(&arguments)
        };
        let lifetimes = checker.typed.types.region_lists.intern(&lifetimes);
        Ok(Outcome::Proven(Evidence::Implemented {
            implementation,
            arguments,
            lifetimes,
        }))
    }

    fn match_assumption(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        (assumptions, result_facts): (&Assumptions, Option<&Assumptions>),
        goal: &Goal,
        application: Application,
    ) -> Result<Outcome> {
        let scoped = if result_facts.is_none() {
            self.scope_assumption(&mut checker.typed.types, application)
        } else {
            application
        };
        if checker.for_lowir
            && Self::open_opaque_match(checker, source, terms, goal.subject, scoped.subject)?
        {
            return Ok(Outcome::Deferred);
        }
        let applied = self.open_call_trait_assumption(checker, source, terms, goal, scoped)?;
        let source_callable =
            assumptions.source_body && checker.graph.source_call_kind(goal.definition).is_some();
        let opaque = applied.arguments != List::EMPTY
            && matches!(checker.typed.types.get(applied.subject), Shape::Opaque(..));
        let may_normalize = (assumptions.has_equations()
            || opaque
            || source_callable
            || result_facts.is_some_and(Assumptions::has_equations))
            && applied.contains_projection(&checker.typed.types);
        let checkpoint = may_normalize.then(|| (terms.checkpoint(), self.equalities.len()));
        let matched = self.match_header(
            (checker, source, terms),
            goal,
            applied,
            HeaderInputs::default(),
            None,
        );
        if let Some((checkpoint, equalities)) = checkpoint {
            let retain = matches!(matched, Ok(Ok(_)));
            terms.resolve_checkpoint(checkpoint, retain);
            if !retain {
                self.equalities.truncate(equalities);
            }
        }
        let mut matched = matched?;
        let mut premise = applied;
        if may_normalize
            && (matches!(matched, Err(Failure::OpaqueProjection))
                || source_callable && matches!(matched, Err(Failure::Mismatch)))
        {
            // A source callable's argument tuple can contain a result of an
            // implementation proved in this scope. Projections of the same
            // member can have different receivers and the same normal form.
            // A premise derived from an associated type shares that
            // member's equations, including those used by its supertraits.
            let header = if let Some(facts) = result_facts.filter(|facts| facts.has_equations()) {
                facts.normalize_application_equations(checker, source, applied)?
            } else {
                applied
            };
            // An opaque producer can expose a projection of its input in a
            // public bound. Once that input is known, resolve the projection
            // against the caller's assumptions and selected implementations.
            let normalized = if source_callable || opaque {
                self.normalize_application(checker, source, assumptions, header)?
            } else if assumptions.has_equations() {
                assumptions.normalize_application_equations(checker, source, header)?
            } else {
                header
            };
            if normalized != applied {
                premise = normalized;
                matched = self.match_header(
                    (checker, source, terms),
                    goal,
                    normalized,
                    HeaderInputs::default(),
                    None,
                )?;
            }
        }
        let matched = self.match_normalized_callable_goal(
            (checker, source, terms),
            (assumptions, goal, premise),
            matched,
        )?;
        Ok(match matched {
            Ok(_) => Outcome::Proven(Evidence::Assumed(application)),
            Err(failure) => {
                if self.depth == 1 && failure == Failure::OpaqueProjection {
                    self.evidence.opaque_assumption = true;
                }
                Self::header_outcome(failure)
            }
        })
    }

    fn header_outcome(failure: Failure) -> Outcome {
        match failure {
            Failure::Unresolved | Failure::EscapingTraitBinder => Outcome::Deferred,
            _ => Outcome::Missing,
        }
    }

    fn match_header(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        goal: &Goal,
        header: Application,
        inputs: HeaderInputs<'_>,
        caller_scope: Option<(u32, Vec<Region>)>,
    ) -> Result<std::result::Result<HeaderMatch, Failure>> {
        let owner = inputs.owner;
        let universals = inputs.universals;
        let arguments = owner.map_or_else(Vec::new, |owner| fresh_arguments(checker, terms, owner));
        let (nesting, mut lifetimes) = caller_scope
            .map(|(depth, lifetimes)| (Some(depth), lifetimes))
            .unwrap_or_default();
        let mut mappings = Vec::new();
        if nesting.is_none() {
            if universals != 0
                && self.witness_mode != WitnessMode::Matched
                && self.next_witness.is_some()
            {
                if matches!(goal.origin, Some(GoalOrigin::CallableEquation)) {
                    // The written equation compares the matched trait inputs
                    // before opening the selected impl for its result.
                    let types = &checker.typed.types;
                    let mut small = [None; 4];
                    let matched = if let Some(slots) = small.get_mut(..universals as usize) {
                        slots
                    } else {
                        mappings.resize(universals as usize, None);
                        &mut mappings[..]
                    };
                    for (&formal, &actual) in types
                        .region_lists
                        .get(header.lifetimes)
                        .iter()
                        .zip(types.region_lists.get(goal.lifetimes))
                    {
                        if matches!(formal, Region::Bound { depth: 0, index } if index < universals)
                        {
                            self.equal_regions(formal, actual, matched, true);
                        }
                    }
                    mappings.clear();
                }
                self.witness_mode = WitnessMode::Opened;
                let first = self.next_witness;
                for _ in 0..universals {
                    lifetimes.push(self.witness_region(checker, source)?);
                }
                self.record_condition_allocation(first)?;
            } else {
                mappings.resize(universals as usize, None);
            }
        }
        let mut projections = Vec::new();
        let projected = owner.is_some() && header.contains_projection(&checker.typed.types);
        let mapped_projections = projected && !mappings.is_empty();
        let scratch = (!lifetimes.is_empty()).then(|| {
            self.projection_regions
                .get_or_insert_with(Box::default)
                .as_mut()
        });
        let expected = instantiate_with_projections(
            checker,
            source,
            terms,
            header,
            owner,
            (&lifetimes, &arguments),
            (scratch, projected.then_some(&mut projections)),
        )?;
        let first_equality = self.equalities.len();
        // A caller's open argument cannot take a header type that names one
        // of the impl's lifetimes, as `?A` for `Ext<&'a T>`. rustc gives those
        // lifetimes fresh variables before relating the header; here they
        // take the regions the rest of the header settles, and the header is
        // compared again with them below.
        let blocked = match self.equate(
            checker,
            source,
            terms,
            &expected,
            goal,
            (&mut mappings, nesting, inputs.retain_equalities),
        )? {
            Ok(()) => false,
            Err(Failure::EscapingTraitBinder) if owner.is_some() && nesting.is_none() => true,
            Err(failure) => return Ok(Err(failure)),
        };
        if nesting.is_none()
            && self.next_witness.is_none()
            && let Some((owner, assumptions)) = owner.zip(inputs.assumptions)
            && mappings.iter().any(Option::is_none)
        {
            self.infer_associated_lifetimes(
                (checker, source, terms),
                assumptions,
                owner,
                &arguments,
                inputs.mode == HeaderMode::Shape,
                &mut mappings,
            )?;
        }
        if inputs.mode != HeaderMode::Required && mappings.iter().any(Option::is_none) {
            return Ok(Err(Failure::Unresolved));
        }
        let first = self.next_witness;
        for region in mappings {
            lifetimes.push(match region {
                Some(region) => region,
                None if self.next_witness.is_some() => self.witness_region(checker, source)?,
                None => Region::Static,
            });
        }
        self.record_condition_allocation(first)?;
        if blocked {
            if lifetimes
                .iter()
                .any(|region| matches!(region, Region::Bound { .. }))
            {
                // The goal's own binder supplies one of these lifetimes. A
                // caller hole still cannot capture it.
                return Ok(Err(Failure::EscapingTraitBinder));
            }
            // The first comparison bound everything but the blocked inputs;
            // this one derives all of the header's region equations again.
            self.equalities.truncate(first_equality);
            projections.clear();
            let expected = instantiate_with_projections(
                checker,
                source,
                terms,
                header,
                owner,
                (&lifetimes, &arguments),
                (
                    self.projection_regions.as_deref_mut(),
                    projected.then_some(&mut projections),
                ),
            )?;
            // Every slot is settled, but the header relation still rejects
            // a hole that would capture a binder of the goal's own.
            let mut settled: Vec<_> = lifetimes.iter().copied().map(Some).collect();
            if let Err(failure) = self.equate(
                checker,
                source,
                terms,
                &expected,
                goal,
                (&mut settled, nesting, inputs.retain_equalities),
            )? {
                return Ok(Err(failure));
            }
        } else if mapped_projections {
            // The ordinary header equations establish the impl's lifetime
            // arguments. Apply them to the written projections before
            // substituting types that already use the caller's regions.
            projections.clear();
            let expected = instantiate_with_projections(
                checker,
                source,
                terms,
                header,
                owner,
                (&lifetimes, &arguments),
                (
                    self.projection_regions.as_deref_mut(),
                    Some(&mut projections),
                ),
            )?;
            let equalities = self.equalities.len();
            if let Err(failure) = self.equate(
                checker,
                source,
                terms,
                &expected,
                goal,
                (&mut [], nesting, false),
            )? {
                return Ok(Err(failure));
            }
            // This replay attaches the deferred projections to the goal.
            // The first comparison already retained the other header equations.
            self.equalities.truncate(equalities);
        }
        let applied = HeaderMatch {
            arguments,
            lifetimes,
        };
        if !projections.is_empty() {
            // An open trait argument can delay matching a header such as
            // Read<I, (O, I::Part)> for Taken<F, I, O>. The receiver may
            // already fix I, in which case the projection still requires
            // I to implement its declaring trait.
            if matches!(goal.origin, Some(GoalOrigin::MethodProbe))
                && let Some(assumptions) = inputs.assumptions
            {
                for projection in &projections {
                    if projection.depth == 0
                        && projection.regions == List::EMPTY
                        && projection.arguments.is_empty()
                        && projection.family.is_none()
                        && let Some(ty) = terms.find_root(projection.subject).concrete()
                        && matches!(checker.typed.types.get(ty), Shape::Primitive(_))
                    {
                        let required = Goal {
                            definition: checker.typed.types.declaring_trait(projection.member),
                            subject: ty.into(),
                            lifetimes: List::EMPTY,
                            arguments: Vec::new(),
                            assumption_only: false,
                            origin: None,
                        };
                        if self
                            .check_premise(checker, source, terms, assumptions, &required)?
                            .is_none()
                        {
                            return Ok(Err(Failure::Mismatch));
                        }
                    }
                }
            }
            return self.match_projected_header(
                (checker, source, terms),
                inputs,
                applied,
                projections,
            );
        }
        Ok(Ok(applied))
    }

    pub(super) fn projection_header(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        goal: &Goal,
        implementation: Implementation,
        request: ProjectionHeader<'_>,
    ) -> Result<std::result::Result<HeaderMatch, Failure>> {
        let ordinary = self.try_projection_header(
            (checker, source, terms),
            goal,
            implementation,
            request,
            None,
        )?;
        if !matches!(
            ordinary,
            Err(Failure::Unresolved | Failure::EscapingTraitBinder)
        ) {
            return Ok(ordinary);
        }
        let Some(lifetimes) =
            Self::projection_header_lifetimes(&checker.typed.types, implementation, goal)
        else {
            return Ok(ordinary);
        };
        self.try_projection_header(
            (checker, source, terms),
            goal,
            implementation,
            request,
            Some((request.nesting, lifetimes)),
        )
    }

    pub(super) fn try_projection_header(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        goal: &Goal,
        implementation: Implementation,
        request: ProjectionHeader<'_>,
        caller_scope: Option<(u32, Vec<Region>)>,
    ) -> Result<std::result::Result<HeaderMatch, Failure>> {
        checker.spend_trait_work(source)?;
        let input =
            HeaderInputs::implementation((checker, source, terms), goal, implementation, request)?;
        let checkpoint = terms.checkpoint();
        let types = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        self.equalities.clear();
        self.next_witness = request.witness;
        self.witness_mode = WitnessMode::Matched;
        let result = self.match_header(
            (checker, source, terms),
            goal,
            implementation.application,
            input,
            caller_scope,
        );
        let result = if input.mode != HeaderMode::Required
            && matches!(&result, Ok(Ok(_)))
            && !terms.preserves_bindings(&checkpoint)
        {
            Ok(Err(Failure::Unresolved))
        } else {
            result
        };
        let retain = request.commit && matches!(&result, Ok(Ok(_)));
        terms.resolve_checkpoint(checkpoint, retain);
        if !retain {
            if revision == checker.type_publication_revision() {
                checker.typed.types.rewind(types);
            }
            self.equalities.clear();
            self.next_witness = None;
        }
        result
    }

    pub(super) fn projection_header_lifetimes(
        types: &Types,
        implementation: Implementation,
        goal: &Goal,
    ) -> Option<Vec<Region>> {
        let written = types.region_lists.get(implementation.application.lifetimes);
        if implementation.universals == 0 || (implementation.universals as usize) > written.len() {
            return None;
        }
        let mut substitutions = vec![None; implementation.universals as usize];
        for (&left, &right) in written.iter().zip(types.region_lists.get(goal.lifetimes)) {
            if let Region::Bound { depth: 0, index } = left
                && let Some(slot) = substitutions.get_mut(index as usize)
            {
                slot.get_or_insert(right);
            }
        }
        // Explicit trait arguments supply the impl lifetimes before a caller
        // type hole can see the header. All other equations remain pending.
        substitutions.into_iter().collect()
    }

    pub(super) fn complete_projection_header(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        owner: DefId,
        applied: &mut HeaderMatch,
        (witness, binders): (Option<NonZeroU32>, u32),
    ) -> Result<Conditions> {
        self.requirements.clear();
        self.equalities.clear();
        self.next_witness = witness;
        self.witness_mode = WitnessMode::Matched;
        let predicates = checker.owner_predicates(owner);
        if !predicates.is_empty()
            && applied
                .arguments
                .iter()
                .all(|arg| matches!(arg, Argument::Const(_)))
            && predicates
                .iter()
                .all(|&(_, predicate)| matches!(predicate, Predicate::Region(..)))
        {
            // Region-only premises never assign terms or select further
            // implementations. Repeated applications need only rebase the
            // written edges and resolve their existing const equations.
            let mut complete = true;
            for argument in &mut applied.arguments {
                let Argument::Const(value) = argument else {
                    unreachable!();
                };
                *value = terms.const_root(*value);
                complete &= !matches!(value, ConstArgument::Infer(_));
            }
            self.retain_projection_region_requirements(predicates, &applied.lifetimes);
            return Ok(if complete {
                Conditions::Complete
            } else {
                Conditions::Pending
            });
        }
        let checkpoint = terms.checkpoint();
        let types = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        // The parent of a projection under callable binders is applied in
        // that scope. The caller's assumptions remain outside those binders.
        let result = self.under_binders(binders, |proof| {
            proof.check_conditions(
                (checker, source, terms),
                assumptions,
                (owner, ConditionSite::ProjectionPremises),
                &applied.lifetimes,
                &mut applied.arguments,
            )
        });
        let retain = matches!(result, Ok(Conditions::Complete | Conditions::Pending));
        terms.resolve_checkpoint(checkpoint, retain);
        if !retain && revision == checker.type_publication_revision() {
            checker.typed.types.rewind(types);
        }
        result
    }

    // Runs `proof` on goals and roots applied under `binders` more binders
    // than the caller's assumptions.
    pub(in crate::names::types::declarations::traits) fn under_binders<T>(
        &mut self,
        binders: u32,
        proof: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let enclosing = self.premise_binders;
        self.premise_binders = enclosing + binders;
        let result = proof(self);
        self.premise_binders = enclosing;
        result
    }

    fn witness_region(&mut self, checker: &Checker<'_>, source: Site) -> Result<Region> {
        let id = self.next_witness.ok_or(Missing("next witness index"))?;
        self.next_witness =
            Some(id.checked_add(1).ok_or_else(|| {
                checker.error(source, "trait lifetime inference budget exhausted")
            })?);
        if let Some(witnesses) = &mut self.quantified_witnesses {
            witnesses.record(id);
        }
        Ok(Region::Pending(id))
    }

    // Pending retains a structurally compatible candidate with unresolved inputs.

    pub(in crate::names::types) fn publish_witnesses(
        &mut self,
        source: Site,
        unit: &mut RegionUnit,
        facts: &mut Vec<RegionFact>,
    ) {
        self.publish_witness_facts(source, unit, facts, RegionOrigin::Inference);
    }

    pub(super) fn publish_scoped_witnesses(
        &mut self,
        source: Site,
        unit: &mut RegionUnit,
        facts: &mut Vec<RegionFact>,
    ) {
        self.publish_witness_facts(source, unit, facts, RegionOrigin::ProjectionWitness);
    }

    pub(in crate::names::types) fn publish_quantified_witnesses(
        &mut self,
        source: Site,
        unit: &mut RegionUnit,
        facts: &mut Vec<RegionFact>,
    ) {
        self.publish_witness_facts(source, unit, facts, RegionOrigin::QuantifiedProof);
    }

    fn publish_witness_facts(
        &mut self,
        source: Site,
        unit: &mut RegionUnit,
        facts: &mut Vec<RegionFact>,
        origin: RegionOrigin,
    ) {
        if let Some(end) = self.next_witness.take() {
            let mut scoped = self
                .quantified_witnesses
                .as_ref()
                .into_iter()
                .flat_map(|witnesses| &witnesses.origins)
                .peekable();
            // Partial inference can expose a type containing these regions.
            // Publish its slots, leaving its obligations for the eventual proof.
            while unit.next < end {
                while scoped.peek().is_some_and(|&&(id, _)| id < unit.next) {
                    scoped.next();
                }
                let origin = scoped
                    .next_if(|&&(id, _)| id == unit.next)
                    .map_or(origin, |&(_, origin)| origin);
                unit.fresh(facts, source, origin);
            }
        }
        self.start_quantified_witnesses(0);
    }

    pub(in crate::names::types) fn opened_witnesses(&self, base: NonZeroU32) -> bool {
        self.next_witness.is_some_and(|end| end > base)
    }

    pub(in crate::names::types) fn opened_witness_count(&self, base: NonZeroU32) -> u32 {
        self.next_witness
            .map_or(0, |end| end.get().saturating_sub(base.get()))
    }

    pub(in crate::names::types) fn discard_witness_opening(&mut self) {
        self.next_witness = None;
        self.requirements.clear();
        self.equalities.clear();
        self.alias_equalities = 0;
        self.start_quantified_witnesses(0);
    }

    pub(in crate::names::types) fn reopen_value_selection(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        application: Application,
        implementation: Implementation,
        unit: &RegionUnit,
    ) -> Result<Outcome> {
        terms.reset();
        self.requirements.clear();
        self.equalities.clear();
        self.next_witness = Some(unit.next);
        self.witness_mode = WitnessMode::Fresh;
        let application = if application.contains_projection(&checker.typed.types) {
            self.normalize_application(checker, source, assumptions, application)?
        } else {
            application
        };
        let goal = Goal::from_application(&checker.typed.types, application);
        self.try_candidate(
            (checker, source, terms),
            assumptions,
            &goal,
            Candidate::Implementation(implementation),
            true,
        )
    }

    pub(super) fn compare_opened_projection_header(
        &mut self,
        checker: &Checker<'_>,
        source: Site,
        terms: &mut Terms,
        opened: &Goal,
        actual: &Goal,
    ) -> Result<()> {
        self.equalities.clear();
        let checkpoint = terms.checkpoint();
        let result = self.equate(
            checker,
            source,
            terms,
            opened,
            actual,
            (&mut [], None, true),
        );
        terms.resolve_checkpoint(checkpoint, false);
        result?.map_err(|failure| checker.error(source, failure.message()))
    }

    pub(super) fn retain_projection_region_requirements(
        &mut self,
        predicates: &[(Site, Predicate)],
        lifetimes: &[Region],
    ) {
        self.requirements.clear();
        self.requirements
            .extend(predicates.iter().map(|&(_, predicate)| {
                let Predicate::Region(left, right) = predicate else {
                    unreachable!()
                };
                Predicate::Region(
                    replace_region(left, lifetimes),
                    replace_region(right, lifetimes),
                )
            }));
    }

    fn equate(
        &mut self,
        checker: &Checker<'_>,
        source: Site,
        terms: &mut Terms,
        expected: &Goal,
        actual: &Goal,
        (mappings, nesting, retain_equalities): (&mut [Option<Region>], Option<u32>, bool),
    ) -> Result<std::result::Result<(), Failure>> {
        let types = &checker.typed.types;
        if expected.arguments.len() != actual.arguments.len()
            || types.region_lists.get(expected.lifetimes).len()
                != types.region_lists.get(actual.lifetimes).len()
        {
            return Ok(Err(Failure::Mismatch));
        }
        let lifetimes = types
            .region_lists
            .get(expected.lifetimes)
            .iter()
            .zip(types.region_lists.get(actual.lifetimes));
        if !mappings.is_empty() {
            // Prefer a written trait argument when choosing the region to
            // substitute for a matched impl parameter.
            for (&left, &right) in lifetimes.clone() {
                if retain_equalities {
                    Self::match_header_region(left, right, mappings);
                } else {
                    self.equal_regions(left, right, mappings, false);
                }
            }
        }
        let mut opaque = false;
        let mut escapes_binder = false;
        for (left, right) in std::iter::once((
            Argument::Type(expected.subject),
            Argument::Type(actual.subject),
        ))
        .chain(
            expected
                .arguments
                .iter()
                .copied()
                .zip(actual.arguments.iter().copied()),
        ) {
            let result = match (left, right) {
                (Argument::Type(left), Argument::Type(right)) => {
                    let relation = if let Some(nesting) = nesting {
                        Relation::LocalTraitHeader(nesting)
                    } else if mappings.is_empty() {
                        Relation::TraitEqual
                    } else {
                        Relation::TraitHeader
                    };
                    let result = terms.relate(types, left, right, relation, true);
                    if result.is_ok() {
                        for &(left, right) in &terms.region_pairs {
                            self.equal_regions(left, right, mappings, retain_equalities);
                        }
                    }
                    result
                }
                (Argument::Const(left), Argument::Const(right)) => terms.unify_consts(left, right),
                _ => return Ok(Err(Failure::Mismatch)),
            };
            match result {
                Ok(()) => {}
                Err(Failure::Budget) => {
                    return Err(checker.error(source, Failure::Budget.message()));
                }
                Err(Failure::OpaqueProjection) => opaque = true,
                Err(Failure::EscapingTraitBinder) => escapes_binder = true,
                Err(failure) => return Ok(Err(failure)),
            }
        }
        if escapes_binder {
            return Ok(Err(Failure::EscapingTraitBinder));
        }
        if opaque {
            return Ok(Err(Failure::OpaqueProjection));
        }
        if mappings.is_empty() || retain_equalities {
            for (&left, &right) in lifetimes {
                self.equal_regions(left, right, mappings, retain_equalities);
            }
        }
        Ok(Ok(()))
    }

    fn match_header_region(left: Region, right: Region, mappings: &mut [Option<Region>]) -> Region {
        if let Region::Bound { depth: 0, index } = left
            && let Some(slot) = mappings.get_mut(index as usize)
        {
            *slot.get_or_insert(right)
        } else {
            left
        }
    }

    fn equal_regions(
        &mut self,
        left: Region,
        right: Region,
        mappings: &mut [Option<Region>],
        retain_equalities: bool,
    ) {
        let left = Self::match_header_region(left, right, mappings);
        if left != right || retain_equalities {
            self.equalities.push((right, left));
        }
    }
}

fn exact_call_trait(checker: &Checker<'_>, terms: &mut Terms, goal: &Goal) -> bool {
    let Some(kind) = checker.graph.call_trait(goal.definition) else {
        return false;
    };
    if goal.assumption_only || !callable::capture_supports(checker, terms, goal.subject, kind) {
        return false;
    }
    let [Argument::Type(required)] = goal.arguments[..] else {
        unreachable!()
    };
    let subject = terms.root(goal.subject);
    let types = &checker.typed.types;
    let signature = match terms.shape(types, subject) {
        Some(Shape::Function { .. }) => subject,
        Some(Shape::Item(_, signature, ..) | Shape::Closure(_, signature, ..)) => {
            terms.root(signature)
        }
        _ => return false,
    };
    signature == terms.root(required)
        && matches!(
            terms.shape(types, signature),
            Some(Shape::Function {
                unsafe_: false,
                abi: store::Abi::Rust,
                variadic: false,
                ..
            })
        )
}

// Known arguments can eliminate a header even while the complete goal is
// unresolved. Keep every uncertain match for full unification and proof.
pub(in crate::names::types::declarations) fn compatible_arguments(
    types: &Types,
    terms: &mut Terms,
    expected: List,
    resolved: Option<List>,
    actual: &[Argument],
) -> bool {
    if Some(expected) == resolved || actual.is_empty() {
        return true;
    }
    let actual = resolved.map_or(actual, |list| types.arguments.get(list));
    types
        .arguments
        .get(expected)
        .iter()
        .zip(actual)
        .all(|(&expected, &actual)| match (expected, actual) {
            (Argument::Type(left), Argument::Type(right)) => {
                // An unresolved input cannot eliminate a candidate by head.
                let Some(ty) = left.concrete() else {
                    return true;
                };
                let head = Head::of(types, ty);
                if matches!(head, Head::Parameter | Head::Projection(_)) {
                    return true;
                }
                let right = terms.root(right);
                terms.shape(types, right).is_none_or(|shape| {
                    matches!(shape, Shape::Projection(..))
                        || head == Head::of_shape(types, right, shape)
                })
            }
            (Argument::Const(left), Argument::Const(right)) if left.is_closed() => {
                let right = terms.const_root(right);
                matches!(right, ConstArgument::Infer(_)) || left == right
            }
            _ => true,
        })
}

fn resolve_condition_type(
    checker: &mut Checker<'_>,
    source: Site,
    terms: &mut Terms,
    ty: TypeId,
    (owner, lifetimes, arguments): (DefId, &[Region], &[Argument]),
) -> Result<Option<TypeId>> {
    let open = |argument| match argument {
        Argument::Type(term) => term.concrete().is_none(),
        Argument::Const(value) => matches!(value, ConstArgument::Infer(_)),
    };
    let types = &checker.typed.types;
    if types.contains_projection(ty)
        && types.has_parameters(ty)
        && arguments.iter().copied().any(open)
        && types.generic_inputs(ty).into_iter().any(|parameter| {
            checker
                .generics
                .argument(owner, arguments, parameter)
                .is_some_and(open)
        })
    {
        // The candidate owns a projected condition whose inputs are still
        // being inferred by the call. Retry it with the rest of the header.
        return Ok(None);
    }
    let term = substitute_type(
        checker,
        source,
        terms,
        ty,
        Some(owner),
        lifetimes,
        arguments,
    )?;
    terms
        .finish_known(&mut checker.typed.types, term)
        .map_err(|failure| checker.error(source, failure.message()))
}

pub(in crate::names::types) fn retain_condition_shape(
    types: &mut Types,
    substitute: &mut regions::substitute::Substituter,
    ty: TypeId,
) {
    // The semantic inventory includes the region-independent type shape of
    // a selected condition. Keep local callable binders in that shape and
    // keep the original type on the actual obligation.
    substitute.rewrite(types, ty, 0, &static_condition_region);
}

fn retain_outlives_shape(
    types: &mut Types,
    substitute: &mut regions::substitute::Substituter,
    ty: TypeId,
    region: Region,
) {
    if region == Region::Static
        && let shape @ Shape::Function { binders: 1.., .. } = types.get(ty)
    {
        // Retain the static opening as a representative shape for inspection.
        // The actual outlives obligation still uses the quantified input so
        // its free captures, including any outer slots, require proof.
        substitute.map_signature(
            types,
            shape,
            0,
            &static_condition_region,
            regions::substitute::SignatureOrder::Inputs,
        );
        substitute.reset();
    } else {
        retain_condition_shape(types, substitute, ty);
    }
}

fn static_condition_region(region: Region, nesting: u32) -> Region {
    match region {
        Region::Pending(_) => Region::Static,
        Region::Bound { depth, .. } if depth >= nesting => Region::Static,
        _ => region,
    }
}

pub(super) fn parameter_capabilities(
    parameter: ParameterDecl,
) -> impl Iterator<Item = regions::Capability> {
    use regions::Capability::{Clone, Copy, Sized};
    [
        (parameter.sized, Sized),
        (parameter.required & COPY != 0, Copy),
        (parameter.required & CLONE != 0, Clone),
    ]
    .into_iter()
    .filter_map(|(needed, capability)| needed.then_some(capability))
}

fn cap_holds(
    types: &Types,
    assumptions: &Assumptions,
    ty: TypeId,
    cap: regions::Capability,
) -> bool {
    cap.holds(types, ty)
        || assumptions.implied.iter().any(|&(_, predicate)| {
            matches!(predicate, Predicate::Capability(subject, assumed, _)
            if subject == ty && assumed.implies(cap))
        })
}

impl TraitProof {
    pub(super) fn instantiate(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        header: Application,
        owner: Option<DefId>,
        regions: &[Region],
        arguments: &[Argument],
    ) -> Result<Goal> {
        let scratch = (!regions.is_empty()).then(|| {
            self.projection_regions
                .get_or_insert_with(Box::default)
                .as_mut()
        });
        instantiate(
            checker,
            source,
            terms,
            header,
            owner,
            (regions, arguments),
            scratch,
        )
    }
}

pub(super) fn fresh_arguments(
    checker: &Checker<'_>,
    terms: &mut Terms,
    owner: DefId,
) -> Vec<Argument> {
    checker.generics.parameters[checker.generics.range(owner)]
        .iter()
        .map(|parameter| match parameter.kind {
            GenericKind::Type => Argument::Type(terms.variable(Class::Any)),
            GenericKind::Const => Argument::Const(ConstArgument::Infer(terms.const_variable())),
            GenericKind::Lifetime => unreachable!(),
        })
        .collect()
}
