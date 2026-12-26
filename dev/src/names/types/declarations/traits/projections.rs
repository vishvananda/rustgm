use super::generics::NominalApplications;
use super::generics::substitute::DeferredProjection;
use super::{
    Annotation, Application, Argument, Assumptions, CONST_CAPTURE, Checker, Children, Class,
    ClosureId, ConstArgument, DefId, DispatchEquation, EquationMatchWork, Evidence, ExpansionError,
    FileId, GenericKind, Goal, GoalOrigin, Graph, HashMap, HashSet, Implementation, InputType,
    ItemKind, LifetimeMode, List, Missing, NameId, NodeId, NonZeroU32, Outcome, Predicate,
    Primitive, ProjectionRequirement, Region, RegionFact, RegionOrigin, RegionUnit, Result, Shape,
    Site, Substitute, Syntax, Term, Terms, TraitProof, TypeEnvironment, TypeFlavor, TypeId,
    TypedCrate, Types, UNIT, closed_type, formation, proof, regions, results, table_slot,
};
use crate::names::types::terms::{ProjectionProvenance, Relation};

mod captured;
mod closed_alias;
mod header_receivers;
mod lifetime_fields;
mod result_equations;
pub(in crate::names::types::declarations) use result_equations::ConcreteCaptureScope;

type PredicateAnnotations = HashMap<DefId, Vec<(Site, TypeId)>>;

const ALIAS_SIZED: &str = "alias projection requires a Sized type argument";
pub(super) const MISSING_IMPLEMENTATION: &str =
    "associated type requires an unambiguous implementation";
pub(in crate::names::types) const ASSOCIATED_LIFETIME: &str = "associated type lifetime requirement is not satisfied: required lifetime does not outlive its target";
pub(in crate::names::types) const MISSING_VALIDATED_IMPLEMENTATION: &str =
    "associated type requires an unambiguous validated implementation";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::names::types) enum ProjectionInputs {
    Infer,
    Fixed,
}

#[derive(Clone, Copy)]
pub(in crate::names::types) enum ProjectionSubstitution<'a> {
    Ordinary,
    Alias,
    AppliedCallableAlias(TypeId),
    Callable(&'a [Predicate]),
    CapturedSignature(List, &'a [Predicate]),
    BorrowedFamily(&'a [Predicate]),
    DeferredCallable,
    DeferredConstructor,
    ForwardedStorage,
    Field {
        enclosing: Option<Term>,
        container: Option<Term>,
        open_lifetimes: bool,
    },
}

enum ProjectionUse<'a> {
    Written {
        subject: Option<TypeId>,
        arguments: Option<List>,
    },
    Alias,
    Substituted {
        callable: Option<&'a mut CallableProjectionParents>,
        provenance: Option<&'a mut SubstitutionSource>,
        open_lifetimes: bool,
        inherited_callable: bool,
        alias: bool,
        applied_callable_alias: bool,
        caller_proves: bool,
        result_input: bool,
        signature_comparison: ranked_signature::Comparison,
    },
}

struct CallableProjectionParents {
    destination: ParentDestination,
    seen: CallableParents,
}

enum ParentDestination {
    TraitDispatch(DefId),
    Invocation,
}

#[derive(Default)]
struct SubstitutionSource {
    inputs: Option<(TypeId, List)>,
    projection: Option<TypeId>,
}

#[derive(Default)]
pub(super) struct CallableParents {
    first: Option<Application>,
    others: Option<HashSet<Application>>,
}

impl CallableParents {
    pub(super) fn insert(&mut self, application: Application) -> bool {
        match self.first {
            None => {
                self.first = Some(application);
                true
            }
            Some(first) if first == application => false,
            Some(_) => self
                .others
                .get_or_insert_with(HashSet::default)
                .insert(application),
        }
    }
}
mod contracts;
mod header_inputs;
mod local;
mod ranked_signature;
mod receivers;
mod scoped;
mod shorthand;
mod specialization;
pub(in crate::names::types::declarations) use contracts::HeaderResultInputs;
pub(super) use contracts::{EquationOrigin, RecursiveResultHeaders, ResultEquations};
pub(super) use local::FamilyDemand;
pub(in crate::names::types) use local::{
    BodyProjections, LocalProjections, ProjectionPause, ProjectionProof,
};
pub(in crate::names::types::declarations) use receivers::SignatureReceivers;
pub(in crate::names::types::declarations) use shorthand::Shorthand;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::names::types) struct Selection {
    pub(in crate::names::types) owner: DefId,
    pub(in crate::names::types) arguments: List,
    pub(in crate::names::types) lifetimes: List,
}

impl Selection {
    pub(in crate::names::types) fn new(owner: DefId, arguments: List, lifetimes: List) -> Self {
        Self {
            owner,
            arguments,
            lifetimes,
        }
    }

    pub(super) fn needs_dispatch_scope(self, types: &Types) -> bool {
        types.region_lists.get(self.lifetimes).iter().any(|region| matches!(region, Region::Pending(_)))
            || types.arguments.get(self.arguments).iter().any(|arg| {
                matches!(arg, Argument::Type(ty) if ty.concrete().is_none_or(|id| !closed_type(types, id, true)))
            })
    }

    pub(in crate::names::types) fn at(self, site: Site) -> (Site, DefId, List, List) {
        (site, self.owner, self.lifetimes, self.arguments)
    }
}

type FormedBounds = HashMap<DefId, Vec<(Site, Predicate)>>;

#[derive(Default)]
pub(super) struct ClosedProjections {
    selected: HashMap<Application, Selection>,
    normalized: HashMap<TypeId, TypeId>,
    substituted: Option<Box<HashMap<(DefId, Application), TypeId>>>,
    pending: Vec<(Site, Application)>,
    scratch: Option<Box<ProofWork>>,
    declarations: Vec<scoped::DeclarationProjection>,
    pub(super) normalized_headers: Option<Box<HashSet<DefId>>>,
    pub(super) predicate_annotations: Option<Box<PredicateAnnotations>>,
    // Keep written predicates intact for closed-bound checks and for
    // specialization at calls. A function's own proofs use the argument
    // shapes established in its complete declaration environment.
    formed_bounds: Option<Box<FormedBounds>>,
    callable_templates: HashMap<DefId, bool>,
    ranked_signatures: Option<Box<ranked_signature::Premises>>,
    member_assumptions: Option<Box<Assumptions>>,
    folded_signatures: Option<Box<scoped::FoldedSignatures>>,
    header_receivers: Option<Box<header_receivers::HeaderReceivers>>,
    alias_parents: Option<Box<HashMap<TypeId, Box<[Application]>>>>,
    executable_normalized: HashMap<TypeId, TypeId>,
    storage_types: HashMap<TypeId, Option<TypeId>>,
    shorthand_bounds: HashMap<DefId, HashMap<DefId, Vec<Site>>>,
    shorthand_inheritance: Option<Box<HashMap<(DefId, NameId), bool>>>,
    impl_shorthand_bounds: Option<Box<HashMap<DefId, Box<[Application]>>>>,
}

#[derive(Default)]
struct ProofWork {
    solver: TraitProof,
    terms: Terms,
    regions: regions::Proof,
    applications: NominalApplications,
    assumptions: Assumptions,
    rebase: Option<Box<regions::substitute::WitnessRebase>>,
    callable_alias: Option<Box<specialization::CallableAliasWork>>,
    opaque_walk: Option<Box<specialization::OpaqueWalk>>,
}

impl ProofWork {
    fn select(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        goal: Application,
        required: bool,
        (member, memo): (Option<DefId>, Option<&mut TraitProof>),
    ) -> Result<Option<(Selection, Option<TypeId>)>> {
        self.regions.start(0, 0, &[]);
        let witness = self.regions.declaration_witness_base();
        let Some(Evidence::Implemented {
            implementation,
            mut arguments,
            mut lifetimes,
        }) = self.solver.check_closed_projection(
            checker,
            site,
            &mut self.terms,
            &self.assumptions,
            goal,
            &mut self.regions,
        )?
        else {
            return Ok(None);
        };
        if required {
            self.regions
                .check_outlives(checker.graph, site, formation::ARGUMENT_LIFETIME)?;
        } else if !self.regions.outlives_satisfiable(checker.graph, site)? {
            return Ok(None);
        }
        // The selection cache supplies substitutions to later projections
        // and dispatches. Its captures must outlive this proof workspace.
        let mut result = None;
        if self.solver.opened_witnesses(witness) && !self.solver.equalities.is_empty() {
            let rebase = self.rebase.get_or_insert_with(Box::default);
            if rebase.prepare(witness, self.solver.equalities.iter().copied()) {
                if let Some(member) = member {
                    // Form the selected result in the same scope as its parent.
                    // Only the rebased type can escape into the shared cache.
                    let opened = checker.selected_associated_result(
                        site,
                        member,
                        implementation.owner,
                        arguments,
                        lifetimes,
                    )?;
                    result = Some(rebase.rewrite_type(&mut checker.typed.types, opened));
                }
                (arguments, lifetimes) =
                    rebase.prepared_captures(&mut checker.typed.types, arguments, lifetimes);
            }
        }
        if let Some(memo) = memo
            && lifetimes == List::EMPTY
            && !self.solver.has_region_evidence(witness)
        {
            memo.retain_closed_call(goal, implementation, arguments);
        }
        Ok(Some((
            Selection::new(implementation.owner, arguments, lifetimes),
            result,
        )))
    }

    fn validate_inputs(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        subject: TypeId,
        arguments: List,
    ) -> Result<()> {
        let typed = &checker.typed;
        let args = typed.types.arguments.get(arguments);
        let scalar = |ty| matches!(typed.types.get(ty), Shape::Primitive(_) | Shape::Never);
        if scalar(subject)
            && args.iter().all(|&arg| match arg {
                Argument::Type(ty) => ty.concrete().is_some_and(scalar),
                Argument::Const(_) => true,
            })
        {
            // Primitive inputs have no nominal formation or region obligations.
            return Ok(());
        }
        if !typed.types.well_formed(subject) {
            return Err(checker.error(site, "associated type input must be well-formed"));
        }
        self.applications.start(
            std::iter::once(subject).chain(args.iter().filter_map(|arg| match arg {
                Argument::Type(ty) => ty.concrete(),
                Argument::Const(_) => None,
            })),
        );
        self.regions.start(0, 0, &[]);
        self.regions.well_formed(typed, subject, false, site);
        for arg in args {
            if let Argument::Type(ty) = arg {
                let ty = ty.resolved_type()?;
                if !typed.types.well_formed(ty) {
                    return Err(checker.error(site, "associated type input must be well-formed"));
                }
                self.regions.well_formed(typed, ty, false, site);
            }
        }
        while let Some((nominal, _)) = self.applications.next(&checker.typed.types) {
            for predicate in checker.nominal_requirements(site, nominal, false)? {
                if let Predicate::Trait(requirement) = predicate {
                    // A specialized nominal can still have a projected
                    // bound. Trait proof normalizes its inputs and checks the
                    // resulting obligations in this formation scope.
                    if !(checker.closed_trait(requirement)
                        || checker.graph.has_source_sysroot()
                            && requirement.contains_projection(&checker.typed.types))
                    {
                        return Err(checker
                            .error(site, "associated type projection requires normalization"));
                    }
                    if !self.solver.prove_application(
                        checker,
                        site,
                        &mut self.terms,
                        &self.assumptions,
                        requirement,
                        &mut self.regions,
                    )? {
                        return Err(checker.error(
                            site,
                            "nominal type argument must implement its declared trait",
                        ));
                    }
                } else if matches!(
                    predicate,
                    Predicate::ProjectionEq(..) | Predicate::ForAll(_)
                ) {
                    if !self.solver.prove_type_requirement(
                        checker,
                        site,
                        &mut self.terms,
                        &self.assumptions,
                        predicate,
                        &mut self.regions,
                    )? {
                        let message = if matches!(predicate, Predicate::ProjectionEq(..)) {
                            "nominal type argument must satisfy its associated type equality"
                        } else {
                            "nominal type argument must satisfy its quantified bound"
                        };
                        return Err(checker.error(site, message));
                    }
                } else {
                    self.regions
                        .predicate(&checker.typed, predicate, false, site);
                }
            }
        }
        self.regions
            .prove_capabilities(&checker.typed, checker.graph, site, [])?;
        self.regions
            .check_outlives(checker.graph, site, formation::ARGUMENT_LIFETIME)
    }
}

impl Checker<'_> {
    pub(super) fn record_normalized_impl_header(&mut self, owner: DefId) {
        if let Some(results) = &mut self.typed.traits.results {
            results
                .projections
                .normalized_headers
                .get_or_insert_with(Box::default)
                .insert(owner);
        }
    }

    pub(in crate::names::types) fn projection_goal(
        &self,
        projection: TypeId,
    ) -> (DefId, Application) {
        let types = &self.typed.types;
        let Shape::Projection(member, subject, lifetimes, arguments) = types.get(projection) else {
            unreachable!();
        };
        (
            member,
            Application {
                definition: types.declaring_trait(member),
                subject,
                lifetimes,
                arguments: types.arguments.trait_arguments(arguments),
            },
        )
    }

    pub(in crate::names::types) fn normalize_closed_projection(
        &mut self,
        site: Site,
        projection: TypeId,
        missing: &'static str,
    ) -> Result<TypeId> {
        let parent = self.projection_goal(projection);
        self.normalize_closed_application(site, projection, parent, missing)
    }

    pub(super) fn normalize_closed_application(
        &mut self,
        site: Site,
        projection: TypeId,
        parent: (DefId, Application),
        missing: &'static str,
    ) -> Result<TypeId> {
        if let Some(result) = self.closed_projection_result(projection) {
            return Ok(result);
        }
        let result = self.normalize_selected_projection(site, projection, parent, missing)?;
        self.retain_closed_projection_result(projection, result)?;
        Ok(result)
    }

    fn normalize_selected_projection(
        &mut self,
        site: Site,
        active: TypeId,
        parent: (DefId, Application),
        missing: &'static str,
    ) -> Result<TypeId> {
        let selected = self.select_projection_result(site, parent, missing)?;
        let result = if self.typed.types.contains_projection(selected) {
            let mut roots = [selected];
            self.normalize_closed_result_graph(site, &mut roots, Some(active), missing)?;
            roots[0]
        } else {
            selected
        };
        Ok(result)
    }

    fn normalize_substituted_projection(
        &mut self,
        site: Site,
        original: TypeId,
        parent: (DefId, Application),
        missing: &'static str,
    ) -> Result<TypeId> {
        let projections = &self.typed.traits.results()?.projections;
        if let Some(result) = projections
            .substituted
            .as_ref()
            .and_then(|cache| cache.get(&parent))
        {
            return Ok(*result);
        }
        let result = self.normalize_selected_projection(site, original, parent, missing)?;
        let projections = &mut self.typed.traits.results_mut()?.projections;
        projections
            .substituted
            .get_or_insert_with(Box::default)
            .insert(parent, result);
        self.typed.types.publication_revision += 1;
        Ok(result)
    }

    pub(super) fn closed_projection_result(&self, projection: TypeId) -> Option<TypeId> {
        let projections = &self.typed.traits.results.as_ref()?.projections;
        projections.normalized.get(&projection).copied()
    }

    pub(super) fn retain_closed_projection_result(
        &mut self,
        projection: TypeId,
        result: TypeId,
    ) -> Result<()> {
        self.typed
            .traits
            .results_mut()?
            .projections
            .normalized
            .insert(projection, result);
        self.typed.types.publication_revision += 1;
        Ok(())
    }

    pub(super) fn select_closed_projection_result(
        &mut self,
        site: Site,
        projection: TypeId,
        missing: &'static str,
    ) -> Result<TypeId> {
        let parent = self.projection_goal(projection);
        if self.family(parent.0).is_some() {
            return self.normalize_closed_family(site, projection, parent);
        }
        self.select_projection_result(site, parent, missing)
    }

    fn select_projection_result(
        &mut self,
        site: Site,
        (member, goal): (DefId, Application),
        missing: &'static str,
    ) -> Result<TypeId> {
        if let Some(result) = self.typed.types.object_associated_result(member, goal) {
            return Ok(result);
        }
        if let Some(result) = self.builtin_projection(site, member, goal)? {
            return Ok(result);
        }
        if matches!(self.typed.types.get(goal.subject), Shape::Opaque(..)) {
            let projection =
                self.typed
                    .types
                    .formal_projection(member, goal, (List::EMPTY, List::EMPTY))?;
            if let Some(result) = self.opaque_projection_result(site, projection, goal.subject)? {
                return Ok(result);
            }
        }
        if self.graph.iteration_trait(goal.definition).is_some() {
            let projection =
                self.typed
                    .types
                    .formal_projection(member, goal, (List::EMPTY, List::EMPTY))?;
            if let Some(result) =
                self.selected_projection_view(site, projection, (member, goal), 0)?
            {
                return Ok(result);
            }
        }
        self.select_closed_member(site, (member, goal), missing, None)
            .map(|(_, result)| result)
    }

    fn opaque_projection_result(
        &mut self,
        site: Site,
        projection: TypeId,
        subject: TypeId,
    ) -> Result<Option<TypeId>> {
        if !matches!(self.typed.types.get(subject), Shape::Opaque(..)) {
            return Ok(None);
        }
        if let Some(result) = self
            .opaque_predicates(site, subject, subject)?
            .into_iter()
            .find_map(|(_, predicate)| match predicate {
                Predicate::ProjectionEq(left, right) if left == projection => Some(right),
                _ => None,
            })
        {
            return Ok(Some(result));
        }
        let mut assumptions = Assumptions::default();
        assumptions.extend_opaque_contract(self, site, subject)?;
        Ok(assumptions.equation_result(&self.typed.types, projection))
    }

    pub(in crate::names::types::declarations::traits) fn generated_resumable_output(
        &self,
        member: DefId,
        goal: Application,
    ) -> Option<TypeId> {
        use crate::names::source_bindings::Role;
        if goal.lifetimes != List::EMPTY {
            return None;
        }
        if self.graph.role(Role::FutureOutput) == Some(member) && goal.arguments == List::EMPTY {
            return self.typed.future_output(goal.subject);
        }
        let [input, item, output] = self.typed.coroutine_types(goal.subject)?;
        if self.typed.types.arguments.get(goal.arguments) != [input.into()] {
            return None;
        }
        if self.graph.role(Role::CoroutineYield) == Some(member) {
            Some(item)
        } else if self.graph.role(Role::CoroutineReturn) == Some(member) {
            Some(output)
        } else {
            None
        }
    }

    pub(in crate::names::types) fn authored_resumable_output(
        &self,
        terms: &Terms,
        member: DefId,
        goal: &Goal,
    ) -> Option<Term> {
        use crate::names::source_bindings::Role;
        if goal.lifetimes != List::EMPTY {
            return None;
        }
        let types = &self.typed.types;
        let subject = terms.find_root(goal.subject);
        let role = |role| self.graph.role(role) == Some(member);
        match terms.shape(types, subject)? {
            Shape::Future(id, _, arguments)
                if subject.concrete().is_none()
                    && self.typed.async_function(id.owner).is_none()
                    && !self.graph.written_async_function(id.owner)
                    && role(Role::FutureOutput)
                    && goal.arguments.is_empty() =>
            {
                let [Argument::Type(output), ..] = terms.item_arguments(types, subject, arguments)
                else {
                    return None;
                };
                Some(*output)
            }
            Shape::Generator(_, item, _)
                if goal.arguments.is_empty()
                    && self.generator_iterator(goal.definition)
                    && self
                        .typed
                        .generator_contract
                        .is_some_and(|contract| contract.item == member) =>
            {
                Some(item)
            }
            Shape::Coroutine(_, arguments) => {
                let [
                    Argument::Type(input),
                    Argument::Type(item),
                    Argument::Type(output),
                    ..,
                ] = terms.item_arguments(types, subject, arguments)
                else {
                    return None;
                };
                let [Argument::Type(actual)] = goal.arguments.as_slice() else {
                    return None;
                };
                if terms.find_root(*input) != terms.find_root(*actual) {
                    return None;
                }
                if role(Role::CoroutineYield) {
                    Some(*item)
                } else if role(Role::CoroutineReturn) {
                    Some(*output)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub(in crate::names::types) fn has_open_resumable_projection(
        &self,
        terms: &Terms,
        member: DefId,
        subject: Term,
    ) -> bool {
        use crate::names::source_bindings::Role;
        let subject = terms.find_root(subject);
        if subject.concrete().is_some() {
            return false;
        }
        match terms.shape(&self.typed.types, subject) {
            Some(Shape::Future(..)) => {
                self.graph.role(Role::FutureOutput) == Some(member)
                    // The selected IntoFuture impl can forward this output.
                    || self
                        .graph
                        .role(Role::IntoFutureIntoFuture)
                        .is_some_and(|method| {
                            self.graph.def(method).scope == self.graph.def(member).scope
                        })
            }
            Some(Shape::Generator(..)) => self
                .typed
                .generator_contract
                .is_some_and(|contract| contract.item == member),
            Some(Shape::Coroutine(..)) => [Role::CoroutineYield, Role::CoroutineReturn]
                .into_iter()
                .any(|role| self.graph.role(role) == Some(member)),
            _ => false,
        }
    }

    fn builtin_projection(
        &mut self,
        site: Site,
        member: DefId,
        goal: Application,
    ) -> Result<Option<TypeId>> {
        use crate::names::source_bindings::Role;
        if self.graph.role(Role::Metadata) == Some(member) {
            return self.pointee_metadata_result(site, goal);
        }
        if self.graph.role(Role::Discriminant) == Some(member) {
            return Ok(self.discriminant_projection_result(goal));
        }
        if self.graph.role(Role::FieldBase) == Some(member) {
            return Ok(self.builtin_field(site, goal)?.map(|field| field.base));
        }
        if self.graph.role(Role::FieldType) == Some(member) {
            return Ok(self.builtin_field(site, goal)?.map(|field| field.ty));
        }
        if let Some(output) = self.generated_resumable_output(member, goal) {
            return Ok(Some(output));
        }
        if self.async_closure_projection(member, goal) {
            return TraitProof::default().async_closure_result(
                (self, site, &mut Terms::default()),
                &Assumptions::default(),
                member,
                goal,
                List::EMPTY,
            );
        }
        if self.source_builtin_output(member, goal.subject) {
            return TraitProof::default().project_call_output(
                self,
                site,
                &mut Terms::default(),
                &Assumptions::default(),
                goal,
            );
        }
        if let Shape::Generator(_, item, _) = self.typed.types.get(goal.subject)
            && self.generator_iterator(goal.definition)
            && let Some(result) = self.builtin_iteration_member(member, item, goal.subject)
        {
            return Ok(Some(result));
        }
        Ok(self.builtin_operator_projection(member, goal))
    }

    pub(in crate::names::types::declarations::traits) fn async_closure_projection(
        &self,
        member: DefId,
        goal: Application,
    ) -> bool {
        use crate::names::source_bindings::Role;
        matches!(self.typed.types.get(goal.subject), Shape::Closure(id, ..) if self.typed.is_async_closure(id))
            && [
                Role::AsyncFnOnceOutput,
                Role::CallOnceFuture,
                Role::CallRefFuture,
            ]
            .into_iter()
            .any(|role| self.graph.role(role) == Some(member))
    }

    pub(super) fn discriminant_projection_result(&self, goal: Application) -> Option<TypeId> {
        if !self.is_discriminant_application(goal) {
            return None;
        }
        let kind = self
            .typed
            .aggregates
            .discriminant_kind(&self.typed.types, goal.subject)?;
        Some(Primitive::Integer(kind).ty())
    }

    pub(super) fn is_discriminant_application(&self, goal: Application) -> bool {
        use crate::names::source_bindings::Role;
        self.graph.role(Role::DiscriminantKind) == Some(goal.definition)
            && goal.arguments == List::EMPTY
            && goal.lifetimes == List::EMPTY
            && self.typed.types.well_formed(goal.subject)
    }

    pub(super) fn pointee_metadata_result(
        &mut self,
        site: Site,
        goal: Application,
    ) -> Result<Option<TypeId>> {
        use crate::names::source_bindings::Role;
        use crate::names::types::layout::pointer::MetadataWord;
        if !self.is_pointee_application(goal) || self.graph.role(Role::Metadata).is_none() {
            return Ok(None);
        }
        // An instance may first name a generic record behind a raw pointer.
        // Its width alone cannot tell a slice length from a trait vtable.
        let pointee = goal.subject;
        if let Shape::Aggregate(_, _, _, arguments) = self.typed.types.get(pointee)
            && arguments != List::EMPTY
            && !self.typed.types.has_parameters(pointee)
            && !self.typed.aggregates.has_applied_fields(pointee)
        {
            self.prepare_storage_use(pointee)?;
        }
        let result = match self.typed.pointee_metadata_word(pointee) {
            Some(MetadataWord::Thin) => UNIT,
            Some(MetadataWord::Length) => {
                Primitive::Integer(crate::literal::number::IntType::Usize).ty()
            }
            Some(MetadataWord::Table(tail)) => {
                let Some(owner) = self.graph.role(Role::DynMetadata) else {
                    return Ok(None);
                };
                if self.typed.definitions[owner.index()].is_none()
                    && self.graph.def(owner).site.is_none()
                {
                    self.demand_imported_declaration(owner, site)?;
                }
                let types = &mut self.typed.types;
                let Some(Shape::Aggregate(_, nominal, ..)) =
                    self.typed.definitions[owner.index()].map(|ty| types.get(ty))
                else {
                    return Err(self.error(
                        site,
                        "dynamic metadata requires its language item definition",
                    ));
                };
                let arguments = types.arguments.intern(&[Argument::Type(tail.into())]);
                types.intern(Shape::Aggregate(owner, nominal, List::EMPTY, arguments))
            }
            None => return Ok(None),
        };
        Ok(Some(result))
    }

    pub(in crate::names::types) fn normalize_pointer_metadata(
        &mut self,
        site: Site,
        pointer: TypeId,
        metadata: TypeId,
    ) -> Result<TypeId> {
        use crate::names::source_bindings::Role;
        let types = &self.typed.types;
        if let (Shape::Pointer(_, pointee), Shape::Projection(member, subject, ..)) =
            (types.get(pointer), types.get(metadata))
            && pointee == subject
            && self.graph.role(Role::Metadata) == Some(member)
        {
            return self.normalize_closed_projection(
                site,
                metadata,
                "unsupported raw pointer metadata",
            );
        }
        Ok(metadata)
    }

    pub(super) fn is_pointee_application(&self, goal: Application) -> bool {
        use crate::names::source_bindings::Role;
        self.graph.role(Role::Pointee) == Some(goal.definition)
            && goal.arguments == List::EMPTY
            && goal.lifetimes == List::EMPTY
            && self.typed.types.well_formed(goal.subject)
    }

    fn select_closed_member(
        &mut self,
        site: Site,
        (member, goal): (DefId, Application),
        missing: &'static str,
        memo: Option<&mut TraitProof>,
    ) -> Result<(Selection, TypeId)> {
        let (selection, result) = self
            .select_closed_parent(site, goal, true, (Some(member), memo))?
            .ok_or_else(|| self.error(site, missing))?;
        let result = if let Some(result) = result {
            result
        } else {
            self.selected_associated_result(
                site,
                member,
                selection.owner,
                selection.arguments,
                selection.lifetimes,
            )?
        };
        Ok((selection, result))
    }

    pub(super) fn instantiate_selected_type(
        &mut self,
        site: Site,
        owner: DefId,
        template: TypeId,
        arguments: List,
        (lifetimes, reverse_tuples): (List, bool),
    ) -> Result<TypeId> {
        let types = &mut self.typed.types;
        if (arguments == List::EMPTY || !types.has_parameters(template))
            && (lifetimes == List::EMPTY || !types.has_regions(template))
        {
            return Ok(template);
        }
        let mut terms = Terms::default();
        let arguments = types.arguments.get(arguments).to_vec();
        let lifetimes = types.region_lists.get(lifetimes).to_vec();
        let generics = &self.generics;
        let mut subst = Substitute::new(types, &mut terms, self.graph, site, |def| {
            generics.argument(owner, &arguments, def)
        })
        .with_reversed_tuples(reverse_tuples);
        if !lifetimes.is_empty() {
            subst = subst.with_region_arguments(&lifetimes);
        }
        Ok(subst.apply(template)?.resolved_type()?)
    }

    pub(super) fn selected_associated_result(
        &mut self,
        site: Site,
        member: DefId,
        owner: DefId,
        arguments: List,
        lifetimes: List,
    ) -> Result<TypeId> {
        self.selected_associated_result_ordered(site, member, (owner, arguments, lifetimes), false)
    }

    pub(super) fn final_associated_type(&self, member: DefId, mut owner: DefId) -> bool {
        let Some(results) = &self.typed.traits.results else {
            return false;
        };
        loop {
            if let Some(definition) = results.find_definition(owner, member) {
                return !self
                    .graph
                    .policy_flag(definition, crate::names::api_policy::DEFAULT);
            }
            let Some(parent) = self.typed.traits.specialization_parent(owner) else {
                return false;
            };
            owner = parent.owner;
        }
    }

    pub(super) fn selected_associated_result_ordered(
        &mut self,
        site: Site,
        member: DefId,
        (owner, arguments, lifetimes): (DefId, List, List),
        reverse_tuples: bool,
    ) -> Result<TypeId> {
        if self.family(member).is_some() {
            return Err(self.error(
                site,
                "associated family projection requires a complete application",
            ));
        }
        let mut applied = Selection::new(owner, arguments, lifetimes);
        loop {
            let results = self.typed.traits.results()?;
            if let Some(definition) = results.find_definition(applied.owner, member) {
                let template = self.complete_selected_type(site, definition)?;
                return self.instantiate_selected_type(
                    site,
                    applied.owner,
                    template,
                    applied.arguments,
                    (applied.lifetimes, reverse_tuples),
                );
            }
            let Some(parent) = self.typed.traits.specialization_parent(applied.owner) else {
                return Err(
                    self.error(site, "implementation is missing a required associated type")
                );
            };
            applied = self.specialize_parent_application(site, applied, parent)?;
        }
    }

    pub(super) fn select_projection_parent(
        &mut self,
        site: Site,
        goal: Application,
        missing: &'static str,
    ) -> Result<Selection> {
        self.select_closed_parent(site, goal, true, (None, None))?
            .map(|(selection, _)| selection)
            .ok_or_else(|| self.error(site, missing))
    }

    fn select_closed_parent(
        &mut self,
        site: Site,
        goal: Application,
        required: bool,
        (member, memo): (Option<DefId>, Option<&mut TraitProof>),
    ) -> Result<Option<(Selection, Option<TypeId>)>> {
        self.demand_impls_for_subject(site, goal.definition, goal.subject)?;
        let projections = &mut self.typed.traits.results_mut()?.projections;
        if let Some(&selection) = projections.selected.get(&goal) {
            return Ok(Some((selection, None)));
        }
        if !self.closed_trait(goal) {
            return Err(self.error(site, "associated type projection requires normalization"));
        }
        let mut work = self
            .typed
            .traits
            .results_mut()?
            .projections
            .scratch
            .take()
            .unwrap_or_default();
        let selection = (|| {
            if self.status.aggregate_properties_ready {
                work.validate_inputs(self, site, goal.subject, goal.arguments)?;
            }
            let memo = memo.filter(|_| {
                self.status.aggregate_properties_ready
                    && self.typed.traits.coherent
                    && !goal.has_regions(&self.typed.types)
            });
            work.select(self, site, goal, required, (member, memo))
        })();
        let projections = &mut self.typed.traits.results_mut()?.projections;
        projections.scratch = Some(work);
        let Some((selection, result)) = selection? else {
            return Ok(None);
        };
        projections.selected.insert(goal, selection);
        if !self.status.aggregate_properties_ready {
            projections.pending.push((site, goal));
        }
        self.typed.types.publication_revision += 1;
        Ok(Some((selection, result)))
    }

    pub(in crate::names::types) fn validate_closed_projections(&mut self) -> Result<()> {
        let Some(results) = &mut self.typed.traits.results else {
            return Ok(());
        };
        if results.projections.pending.is_empty() {
            return self.validate_closed_families();
        }
        let pending = std::mem::take(&mut results.projections.pending);
        let mut work = results
            .projections
            .scratch
            .take()
            .ok_or(Missing("projection work item"))?;
        for (site, goal) in pending {
            let expected = self.typed.traits.results()?.projections.selected[&goal];
            work.validate_inputs(self, site, goal.subject, goal.arguments)?;
            if work
                .select(self, site, goal, true, (None, None))?
                .ok_or_else(|| self.error(site, MISSING_IMPLEMENTATION))?
                .0
                != expected
            {
                return Err(self.error(
                    site,
                    "associated type requires an unambiguous validated implementation",
                ));
            }
        }
        self.typed.traits.results_mut()?.projections.scratch = Some(work);
        self.validate_closed_families()
    }

    pub(in crate::names::types) fn validate_inherent_type_definitions(&mut self) -> Result<()> {
        let definitions = self.inherent.inherent_type_definitions();
        if definitions.is_empty() {
            return Ok(());
        }
        let mut work = ProofWork::default();
        for (def, owner) in definitions {
            let site = self.graph.def(def).source_site()?;
            let target = self.typed.definition_type(owner)?;
            let result = self.typed.definition_type(def)?;
            if !self.typed.types.well_formed(result) {
                return Err(self.error(site, "associated type definition must be well-formed"));
            }
            work.validate_inputs(self, site, target, List::EMPTY)?;
            work.validate_inputs(self, site, result, List::EMPTY)?;
        }
        Ok(())
    }
}

impl Annotation<'_, '_> {
    pub(super) fn demand_trait_default(&mut self, site: Site, root: Term) -> Result<Term> {
        let Some(ty) = root.concrete() else {
            return Ok(root);
        };
        if self.projections.generic_default || !self.checker.typed.types.contains_projection(ty) {
            return Ok(root);
        }
        let nesting = u32::try_from(self.frames.len().saturating_sub(1))?;
        if self.local && !closed_type(&self.checker.typed.types, ty, false) {
            let mut pending = Vec::new();
            let root = Substitute::new(
                &mut self.checker.typed.types,
                self.terms,
                self.checker.graph,
                site,
                |_| None,
            )
            .collect_projections(&mut pending)
            .apply(ty)?;
            return self.finish_projection_substitution(
                site,
                (root, ProjectionSubstitution::Ordinary),
                pending,
                (nesting, false, ProjectionInputs::Infer),
            );
        }
        self.checker
            .normalize_default_projections(site, ty, self.projection_owner, nesting)
            .map(Term::from)
    }

    pub(in crate::names::types) fn own_type_projection(
        &mut self,
        site: Site,
    ) -> Result<Option<Term>> {
        if !(self.checker.for_lowir || self.checker.inspect_traits) {
            return Ok(None);
        }
        let Some(results) = &self.checker.typed.traits.results else {
            return Ok(None);
        };
        let Syntax::Path(false, segments) = self.checker.syntax(site) else {
            return Ok(None);
        };
        let Some(&resolved) = self.checker.references.get(&site) else {
            return Ok(None);
        };
        let scope = self.checker.graph.def(resolved).scope;
        let Some(trait_def) = results.trait_at(scope) else {
            return Ok(None);
        };
        let mut path = self.checker.children(site, segments);
        if path.len() != 2 {
            return Ok(None);
        }
        let prefix = path.next().ok_or(Missing("path component"))?;
        let member = path.next().ok_or(Missing("path component"))?;
        drop(path);
        let file = self.checker.graph.modules.file(site.file);
        if !matches!(self.checker.syntax(prefix), Syntax::Name)
            || file.name(prefix.node)
                != self
                    .checker
                    .graph
                    .def(self.checker.typed.traits.schemas[&trait_def].self_def)
                    .name
        {
            return Ok(None);
        }
        let name = match self.checker.syntax(member) {
            Syntax::Name => member,
            Syntax::Applied(name, ..) => member.child(name),
            _ => return Ok(None),
        };
        let Some(def) = results.declaration(trait_def, file.name(name.node)) else {
            return Ok(None);
        };
        if self.checker.family(def).is_some() {
            self.check_self_projection_name(site, trait_def, file.name(name.node))?;
            self.checker.require_trait_identity(trait_def)?;
            let goal = self.checker.typed.traits.identities[&trait_def];
            let mut found = Some((def, goal));
            self.rebase_shorthand(
                &mut found,
                u32::try_from(self.frames.len().saturating_sub(1))?,
            );
            let goal =
                Goal::from_application(&self.checker.typed.types, found.ok_or(Missing("found"))?.1);
            return self
                .written_family_projection(site, member, def, goal)
                .map(Some);
        }
        if name != member {
            return Err(self.checker.error(
                member,
                "associated type arguments require advanced generic relationships",
            ));
        }
        if resolved != def {
            return Ok(None);
        }
        self.check_self_projection_name(site, trait_def, file.name(member.node))?;
        self.checker.require_formal_projection(trait_def, def)?;
        if self.checker.inspect_source_types() {
            let subject = self.checker.typed.traits.identities[&trait_def].subject;
            self.push_type_fact(prefix, subject.into())?;
        }
        let formal = self.checker.typed.definition_type(def)?;
        let depth = u32::try_from(self.frames.len().saturating_sub(1))?;
        let typed = &mut self.checker.typed;
        let ty = if depth == 0 {
            formal
        } else {
            self.substitutions.reset();
            self.substitutions
                .rewrite(&mut typed.types, formal, 0, &|region, nesting| {
                    if matches!(region, Region::Bound { depth, .. } if depth >= nesting) {
                        regions::substitute::shift(region, depth)
                    } else {
                        region
                    }
                })
        };
        if self.checker.inspect_traits {
            typed.retain_normalized_node(site, ty, ty);
        }
        if self.local_projections.is_some() {
            let (_, goal) = self.checker.projection_goal(ty);
            if let Some(assumed) = self.assumed_projection(goal, depth) {
                self.queue_result_contract(site, def, assumed)?;
                return self
                    .normalize_assumed_projection(site, ty, depth, true)
                    .map(|ty| Some(ty.into()));
            }
        }
        Ok(Some(ty.into()))
    }

    pub(super) fn check_self_projection_name(
        &mut self,
        site: Site,
        trait_def: DefId,
        name: NameId,
    ) -> Result<()> {
        if self.self_projection_traits.is_none() {
            let mut work = vec![trait_def];
            if let Some(source) = self.signature_source {
                let item = self.checker.item(source);
                let self_def = self.checker.typed.traits.schemas[&trait_def].self_def;
                for clause in self.checker.children(source, item.where_clause) {
                    if let Syntax::Where(None, subject, bounds) = self.checker.syntax(clause)
                        && self.checker.resolved_type(clause.child(subject)) == Some(self_def)
                    {
                        work.extend(self.checker.children(clause, bounds).filter_map(|bound| {
                            let Syntax::Bound(false, None, path, _) = self.checker.syntax(bound)
                            else {
                                return None;
                            };
                            self.checker
                                .resolved_type(bound.child(path))
                                .filter(|definition| {
                                    self.checker.typed.traits.schemas.contains_key(definition)
                                })
                        }));
                    }
                }
            }
            let mut seen = HashSet::default();
            while let Some(definition) = work.pop() {
                if !seen.insert(definition) {
                    continue;
                }
                if let Some(supers) = self.checker.typed.traits.supertraits.get(&definition) {
                    work.extend(supers.iter().map(|&(_, goal)| goal.definition));
                }
                work.extend(self.checker.owner_predicates(definition).iter().filter_map(
                    |&(site, predicate)| {
                        let Predicate::Trait(goal) = predicate else {
                            return None;
                        };
                        (self
                            .checker
                            .typed
                            .traits
                            .identities
                            .get(&definition)
                            .is_some_and(|identity| goal.subject == identity.subject)
                            && !self.checker.indirect_self_bound(site))
                        .then_some(goal.definition)
                    },
                ));
            }
            seen.remove(&trait_def);
            self.self_projection_traits = Some(Box::new(seen));
        }
        // Two paths can reach the same trait with different arguments.
        // The names above coincide, but the two projections are distinct.
        if let (Some(source), Some(owner)) = (self.signature_source, self.projection_owner)
            && self.projection_parent == Some(trait_def)
            && let Some(&identity) = self.checker.typed.traits.identities.get(&trait_def)
            && identity.arguments != List::EMPTY
            && let self_def = self.checker.typed.traits.schemas[&trait_def].self_def
            && self.checker.method_has_self_trait_bound(source, self_def)
        {
            self.declaration_shorthand(site, (self_def, name), (owner, identity.subject), 0)?;
        }
        let results = self.checker.typed.traits.results()?;
        if self
            .self_projection_traits
            .as_ref()
            .ok_or(Missing("self projection traits"))?
            .iter()
            .any(|&definition| results.declaration(definition, name).is_some())
        {
            return Err(self
                .checker
                .error(site, "ambiguous shorthand associated type"));
        }
        Ok(())
    }

    pub(in crate::names::types) fn qualified_projection(
        &mut self,
        site: Site,
        (subject, path, member): (NodeId, NodeId, NodeId),
        depth: usize,
    ) -> Result<Term> {
        let path = site.child(path);
        let Some(trait_def) = self
            .checker
            .resolved_type(path)
            .filter(|def| self.checker.typed.traits.schemas.contains_key(def))
        else {
            return Err(self
                .checker
                .error(path, "associated type requires a trait declaration"));
        };
        let member = site.child(member);
        let segment = if let Syntax::Path(false, parts) = self.checker.syntax(member)
            && self.checker.children(member, parts).len() == 1
        {
            self.checker
                .children(member, parts)
                .next()
                .ok_or(Missing("syntax child"))?
        } else {
            member
        };
        let member_name = match self.checker.syntax(segment) {
            Syntax::Name => segment,
            Syntax::Applied(name, ..) => segment.child(name),
            _ => {
                return Err(self.checker.error(
                    member,
                    "associated type arguments require advanced generic relationships",
                ));
            }
        };
        let name = self
            .checker
            .graph
            .modules
            .file(member_name.file)
            .name(member_name.node);
        let Some(declaration) = self
            .checker
            .typed
            .traits
            .results
            .as_ref()
            .and_then(|results| results.declaration(trait_def, name))
        else {
            return Err(self.checker.error(
                site,
                "qualified trait has no prepared associated type with this name",
            ));
        };
        if self.checker.family(declaration).is_some() {
            let subject = self.lower(site.child(subject), depth + 1)?;
            let (goal, _) = self.projection_trait_goal(site, path, subject, trait_def)?;
            return self.written_family_projection(site, member, declaration, goal);
        }
        if member != member_name {
            return Err(self.checker.error(
                member,
                "associated type arguments require advanced generic relationships",
            ));
        }
        let retain_contract = self.checker.inspect_traits
            && self.local_projections.is_some()
            && self.regions.is_some()
            && self.frames.len() <= 1
            && self.checker.typed.traits.schemas[&trait_def].lifetimes != 0
            && self
                .checker
                .typed
                .traits
                .results()?
                .has_result_contract(declaration);
        let subject_site = site.child(subject);
        let previous =
            std::mem::replace(&mut self.projections.receiver, self.checker.inspect_traits);
        let subject = self.lower_type(subject_site, depth + 1, retain_contract);
        self.projections.receiver = previous;
        let subject = subject?;
        let (goal, originals) = self.projection_trait_goal(site, path, subject, trait_def)?;
        if retain_contract {
            self.retain_partial_projection_contract(declaration, &goal)?;
        }
        let original_subject = if self.retains_written_projections() {
            self.checker.typed.source_type(subject_site, subject)
        } else {
            None
        };
        let nesting = u32::try_from(self.frames.len().saturating_sub(1))?;
        self.apply_projection(
            site,
            (declaration, goal),
            nesting,
            ProjectionUse::Written {
                subject: original_subject,
                arguments: originals,
            },
            ProjectionInputs::Infer,
        )
    }

    fn retain_partial_projection_contract(&mut self, member: DefId, goal: &Goal) -> Result<()> {
        let typed = &mut self.checker.typed;
        let regions = typed.types.region_lists.get(goal.lifetimes);
        if !regions.iter().any(|&region| region != Region::Static) || !goal.arguments.is_empty() {
            return Ok(());
        }
        // Retain the contract with its trait arguments supplied while
        // the subject still belongs to the surrounding inference graph.
        // The formal receiver has no caller slots. Number anonymous trait
        // inputs in this schematic application independently of the
        // surrounding body. The real goal keeps its original regions.
        let count = u32::try_from(regions.len())?;
        let slots = Region::first_pending(count)
            .zip(regions.iter().copied())
            .map(|(slot, region)| {
                if matches!(region, Region::Pending(_)) {
                    slot
                } else {
                    region
                }
            });
        let lifetimes = if slots.clone().eq(regions.iter().copied()) {
            goal.lifetimes
        } else if regions.len() <= 4 {
            let mut inline = [Region::Static; 4];
            let scoped = &mut inline[..regions.len()];
            for (place, region) in scoped.iter_mut().zip(slots) {
                *place = region;
            }
            typed.types.region_lists.intern(scoped)
        } else {
            typed.types.region_lists.intern(&slots.collect::<Vec<_>>())
        };
        let subject = typed.traits.identities[&goal.definition].subject;
        typed
            .types
            .intern(Shape::Projection(member, subject, lifetimes, List::EMPTY));
        Ok(())
    }

    fn apply_projection(
        &mut self,
        site: Site,
        (declaration, goal): (DefId, Goal),
        nesting: u32,
        mut usage: ProjectionUse<'_>,
        inputs: ProjectionInputs,
    ) -> Result<Term> {
        if self.checker.family(declaration).is_some() {
            return Err(self.checker.error(
                site,
                "associated family projection requires a complete application",
            ));
        }
        let needs_header = matches!(usage, ProjectionUse::Written { .. })
            && inputs == ProjectionInputs::Infer
            && self.local_projections.is_some()
            && self.regions.is_some()
            && self.projection_owner.is_none()
            && self.projection_alias.is_none()
            && self.checker.header_readiness.is_none()
            && goal.subject.concrete().is_none()
            && self
                .projection_assumptions
                .is_none_or(|assumptions| assumptions.matching(goal.definition).is_empty())
            && self
                .checker
                .typed
                .types
                .region_lists
                .get(goal.lifetimes)
                .iter()
                .any(|&region| region != Region::Static);
        let application = if needs_header {
            // A scoped goal with no matching caller premises requires an
            // impl. Let its header refine the subject before publishing the
            // completed application, including nominal arguments.
            None
        } else {
            goal.resolve(&mut self.checker.typed.types, self.terms)
                .map_err(|failure| self.checker.error(site, failure.message()))?
        };
        let written = matches!(usage, ProjectionUse::Written { .. })
            || matches!(usage, ProjectionUse::Alias) && application.is_some();
        if let Some(application) = application
            && let Some(result) = self.apply_known_projection(
                site,
                (declaration, application),
                nesting,
                &mut usage,
                (inputs, written),
            )?
        {
            return Ok(result);
        }
        if let Some(local) = &mut self.local_projections {
            if self.checker.header_readiness.is_some() {
                let Some(application) = application else {
                    return Err(self.checker.error(
                        site,
                        "associated projection inputs remain unresolved during header elaboration",
                    ));
                };
                self.checker
                    .require_early_trait_headers(site, application)?;
            }
            let work = local.pending();
            let written = matches!(usage, ProjectionUse::Written { .. });
            let alias = matches!(
                usage,
                ProjectionUse::Alias | ProjectionUse::Substituted { alias: true, .. }
            );
            let applied_callable_alias = matches!(
                usage,
                ProjectionUse::Substituted {
                    applied_callable_alias: true,
                    ..
                }
            );
            let open_lifetimes = written
                || matches!(
                    usage,
                    ProjectionUse::Substituted {
                        open_lifetimes: true,
                        ..
                    }
                );
            if let Some(application) = application
                && let ProjectionUse::Substituted {
                    provenance: Some(source),
                    ..
                } = &mut usage
            {
                let (subject, arguments) = source
                    .inputs
                    .unwrap_or((application.subject, application.arguments));
                // A selected local parent can erase caller regions. Keep its
                // applied source type available to the enclosing projection.
                source.projection = Some(self.checker.typed.types.intern(Shape::Projection(
                    declaration,
                    subject,
                    application.lifetimes,
                    arguments,
                )));
            }
            let regions = self
                .regions
                .as_deref_mut()
                .map(|regions| (regions, open_lifetimes));
            let caller_proves = matches!(
                usage,
                ProjectionUse::Substituted {
                    caller_proves: true,
                    ..
                }
            ) && self.checker.typed.traits.coherent
                && self.checker.header_readiness.is_none()
                && application.is_some_and(|application| {
                    !application.contains_projection(&self.checker.typed.types)
                })
                && self
                    .projection_assumptions
                    .is_none_or(|assumptions| assumptions.matching(goal.definition).is_empty());
            let (projected_source, result_input) = match usage {
                ProjectionUse::Substituted {
                    inherited_callable: true,
                    ..
                } => (local::ProjectionSource::InheritedCallable, false),
                ProjectionUse::Substituted {
                    provenance,
                    result_input,
                    signature_comparison,
                    ..
                } => {
                    let source =
                        provenance
                            .and_then(|source| source.projection)
                            .filter(|&source| {
                                self.checker
                                    .signature_outlives_projection(source)
                                    .is_some_and(|(_, original)| {
                                        application.is_some_and(|applied| applied != original)
                                            && self
                                                .checker
                                                .forwarded_result_parent(original)
                                                .is_some()
                                    })
                            });
                    (
                        local::ProjectionSource::Callable(source, signature_comparison),
                        result_input,
                    )
                }
                ProjectionUse::Written { .. } if self.projection_site.is_some() => (
                    local::ProjectionSource::Annotation(
                        self.projection_site
                            .ok_or(Missing("projection annotation"))?,
                    ),
                    false,
                ),
                _ => (
                    local::ProjectionSource::Callable(None, ranked_signature::Comparison::None),
                    false,
                ),
            };
            let preceding = matches!(
                projected_source,
                local::ProjectionSource::Callable(_, ranked_signature::Comparison::Captured)
            )
            .then(|| self.checker.typed.contracts.dispatch_proofs.len());
            let result = work.lower(
                (self.checker, self.terms),
                (site, nesting, written, inputs, caller_proves),
                (declaration, goal),
                self.projection_assumptions,
                (regions, self.alias_regions.as_mut()),
                (
                    projected_source,
                    result_input,
                    alias,
                    applied_callable_alias,
                ),
            )?;
            if written {
                if matches!(projected_source, local::ProjectionSource::Annotation(_))
                    && self.checker.typed.normalized_node(site).is_some()
                {
                    return Ok(result);
                }
                // Distinct applications can produce the same canonical type.
                // Retain a term specific to this expression's projection.
                let pending_result = self.terms.variable(Class::Any);
                self.terms
                    .relate(
                        &self.checker.typed.types,
                        pending_result,
                        result,
                        Relation::Equal,
                        false,
                    )
                    .map_err(|failure| self.checker.error(site, failure.message()))?;
                work.retain_result_source(pending_result, false)?;
                return Ok(pending_result);
            }
            if preceding
                .is_some_and(|first| first != self.checker.typed.contracts.dispatch_proofs.len())
            {
                local
                    .captured_signature_calls
                    .get_or_insert_with(Box::default)
                    .sites
                    .entry(site)
                    .or_default();
            }
            return Ok(result);
        }
        Err(self
            .checker
            .error(site, "associated type projection requires normalization"))
    }

    fn ready_projection_parent(
        &mut self,
        site: Site,
        declaration: DefId,
        goal: Application,
    ) -> Result<bool> {
        let Some(alias) = self.projection_alias else {
            return Ok(true);
        };
        if self.projections.generic_default || self.checker.parameterized(alias) {
            return Ok(false);
        }
        // Preserve the written projection before interning its selected type.
        // A closed alias can expose a proven result immediately. A missing
        // implementation is an error only when the alias is actually used.
        let projection = self
            .checker
            .typed
            .types
            .intern(goal.projection(declaration));
        let Some((_, result)) =
            self.checker
                .select_closed_parent(site, goal, false, (Some(declaration), None))?
        else {
            return Ok(false);
        };
        if let Some(result) = result
            && !self.checker.typed.types.contains_projection(result)
        {
            self.checker
                .retain_closed_projection_result(projection, result)?;
        }
        Ok(true)
    }

    fn apply_known_projection(
        &mut self,
        site: Site,
        (declaration, application): (DefId, Application),
        nesting: u32,
        usage: &mut ProjectionUse<'_>,
        (inputs, written): (ProjectionInputs, bool),
    ) -> Result<Option<Term>> {
        let formal = self
            .checker
            .typed
            .traits
            .identities
            .get(&application.definition)
            == Some(&application);
        let scoped_header = matches!(usage, ProjectionUse::Substituted { .. })
            && self.local_projections.is_some()
            && self.regions.is_some()
            && local::LocalProjections::substituted_callable(self.checker, site, inputs)
            && application.has_regions(&self.checker.typed.types);
        let public_opaque = self.checker.graph.has_source_sysroot()
            && matches!(
                self.checker.typed.types.get(application.subject),
                Shape::Opaque(..)
            )
            && self
                .projection_assumptions
                .is_some_and(|assumptions| assumptions.has_opaque_contract(application.subject));
        if formal
            || !public_opaque
                && !scoped_header
                && self.checker.closed_trait(application)
                && self.ready_projection_parent(site, declaration, application)?
        {
            let result =
                self.closed_or_formal_projection(site, declaration, application, usage, inputs)?;
            if !formal
                && matches!(
                    usage,
                    ProjectionUse::Substituted {
                        signature_comparison: ranked_signature::Comparison::Closed,
                        ..
                    }
                )
                && let Some(regions) = self.regions.as_deref_mut()
            {
                let typed = &mut self.checker.typed;
                let start = regions::scoped_proofs::Position::body(typed, regions.next.get())?;
                ranked_signature::retain_comparison(
                    typed,
                    regions,
                    site,
                    start,
                    List::EMPTY,
                    List::EMPTY,
                )?;
            }
            if !formal
                && let ProjectionUse::Substituted {
                    callable: Some(parents),
                    ..
                } = usage
                && !matches!(parents.destination, ParentDestination::TraitDispatch(def)
                    if def == application.definition)
                && parents.seen.insert(application)
            {
                let results = self.checker.typed.traits.results_mut()?;
                let selection = results.projections.selected[&application];
                let selection = if selection.needs_dispatch_scope(&self.checker.typed.types)
                    && let Some(regions) = self.regions.as_deref_mut()
                {
                    self.checker
                        .scope_dispatch_parent(site, application, regions)?
                } else {
                    selection
                };
                match parents.destination {
                    ParentDestination::TraitDispatch(definition) => {
                        let inherited_only = self
                            .checker
                            .is_transitive_dispatch_parent(definition, application);
                        let results = self.checker.typed.traits.results_mut()?;
                        let uses = if inherited_only {
                            &mut results.inherited_projection_uses
                        } else {
                            &mut results.projection_uses
                        };
                        uses.push(selection.at(site));
                    }
                    ParentDestination::Invocation => self
                        .local_projections
                        .as_deref_mut()
                        .ok_or(Missing("local projections"))?
                        .callable_parents
                        .as_deref_mut()
                        .ok_or(Missing("callable parents"))?
                        .1
                        .push(selection),
                }
            }
            if formal && let Some(assumed) = self.assumed_projection(application, nesting) {
                self.queue_result_contract(site, declaration, assumed)?;
                return self
                    .normalize_assumed_projection(site, result.resolved_type()?, nesting, written)
                    .map(|ty| Some(ty.into()));
            }
            return Ok(Some(result));
        }
        if let Some(assumed) = self.assumed_projection(application, nesting) {
            self.queue_result_contract(site, declaration, assumed)?;
            let original =
                self.retain_scoped_projection(site, declaration, application, nesting, written)?;
            return self
                .normalize_assumed_projection(site, original, nesting, written)
                .map(|ty| Some(ty.into()));
        }
        // A projected receiver can satisfy the parent trait through the
        // associated type's declaration. Preserve its abstract result before
        // probing blanket impls whose own premises may not hold here.
        if let Some(scope) = self.projection_assumptions
            && matches!(
                self.checker.typed.types.get(application.subject),
                Shape::Projection(..)
            )
            && !application.has_regions(&self.checker.typed.types)
            && let Some(facts) =
                scope.projection_result_facts(self.checker, site, application.subject)?
            && facts.contains(application)
            && !facts.has_quantified_trait(application.definition)
            && !facts.has_equations()
        {
            self.queue_result_contract(site, declaration, application)?;
            let original =
                self.retain_scoped_projection(site, declaration, application, nesting, written)?;
            return self
                .normalize_assumed_projection(site, original, nesting, written)
                .map(|ty| Some(ty.into()));
        }
        if self.projection_alias.is_some() || self.projection_owner.is_some() {
            let original =
                self.retain_scoped_projection(site, declaration, application, nesting, written)?;
            if let ProjectionUse::Substituted {
                provenance: Some(source),
                ..
            } = usage
            {
                source.projection = Some(original);
            }
            let result =
                self.normalize_scoped_callable(site, original, declaration, application, written)?;
            if self.retains_written_projections()
                && let ProjectionUse::Written { subject, arguments } = usage
                && (subject.is_some() || arguments.is_some())
            {
                let typed = &mut self.checker.typed;
                let written = typed.types.intern(Shape::Projection(
                    declaration,
                    subject.unwrap_or(application.subject),
                    application.lifetimes,
                    arguments.unwrap_or(application.arguments),
                ));
                typed.retain_normalized_node(site, written, result);
            }
            return Ok(Some(result.into()));
        }
        Ok(None)
    }

    pub(in crate::names::types) fn apply_projected_type(
        &mut self,
        site: Site,
        def: DefId,
        ty: TypeId,
        (lifetimes, arguments): (&[Region], &[Argument]),
        context: ProjectionSubstitution<'_>,
        scratch: Option<&mut super::generics::substitute::Scratch>,
    ) -> Result<Term> {
        let forwarded = matches!(context, ProjectionSubstitution::ForwardedStorage);
        let ty = if forwarded {
            ty
        } else {
            self.substitute_nominal_lifetimes(def, ty, lifetimes)
        };
        let mut pending = Vec::new();
        let generics = &self.checker.generics;
        let mut substitute = Substitute::new(
            &mut self.checker.typed.types,
            self.terms,
            self.checker.graph,
            site,
            |parameter| generics.argument(def, arguments, parameter),
        )
        .collect_projections(&mut pending);
        if forwarded {
            substitute = substitute.with_region_arguments(lifetimes);
        }
        let root = match scratch {
            Some(scratch) => substitute.apply_reusing(ty, scratch)?,
            None => substitute.apply(ty)?,
        };
        let nesting = u32::try_from(self.frames.len().saturating_sub(1))?;
        let inputs = if matches!(
            context,
            ProjectionSubstitution::Alias | ProjectionSubstitution::AppliedCallableAlias(_)
        ) {
            ProjectionInputs::Infer
        } else {
            ProjectionInputs::Fixed
        };
        let applied = self.finish_projection_substitution(
            site,
            (root, context),
            pending,
            (nesting, false, inputs),
        );
        // Alias parameter bounds alone never reject an application. Once
        // selection has failed, report an unsized concrete input at the use.
        if let Err(error) = &applied
            && inputs == ProjectionInputs::Infer
            && error.has_message(MISSING_IMPLEMENTATION)
            && self
                .checker
                .generics
                .range(def)
                .zip(arguments)
                .any(|(index, argument)| {
                    self.checker.generics.parameters[index].sized
                        && matches!(argument, Argument::Type(term)
                        if term.concrete().is_some_and(|ty| !self.checker.typed.types.sized(ty)))
                })
        {
            return Err(self.checker.error(site, ALIAS_SIZED));
        }
        applied
    }

    // Substitution has replaced each projection with a fresh result term.
    // A separate occurrence of its receiver in an input such as &C can
    // therefore distinguish f(&C, C::Item) from f(C::Item) -> C.
    fn projection_input_origin(
        &mut self,
        site: Site,
        signature: Term,
        subject: Term,
    ) -> Result<Option<GoalOrigin>> {
        let subject = self.terms.find_root(subject);
        if self.terms.variable_class(subject) != Some(Class::Any) {
            return Ok(None);
        }
        let types = &self.checker.typed.types;
        let Some(Shape::Function { parameters, .. }) = self.terms.shape(types, signature) else {
            return Ok(None);
        };
        for index in 0..self.terms.list_len(types, signature, parameters) {
            let input = self.terms.list_child(types, signature, parameters, index);
            if self
                .terms
                .mentions(types, subject, input)
                .map_err(|failure| self.checker.error(site, failure.message()))?
            {
                return Ok(None);
            }
        }
        Ok(Some(GoalOrigin::ProjectionOnly))
    }

    pub(in crate::names::types) fn finish_projection_substitution(
        &mut self,
        site: Site,
        (root, context): (Term, ProjectionSubstitution<'_>),
        pending: Vec<DeferredProjection>,
        (nesting, opened, inputs): (u32, bool, ProjectionInputs),
    ) -> Result<Term> {
        let alias_annotation = matches!(
            context,
            ProjectionSubstitution::Alias | ProjectionSubstitution::AppliedCallableAlias(_)
        );
        let direct_alias =
            alias_annotation && matches!(&pending[..], [request] if request.result == root);
        let mut symbolic_alias = alias_annotation
            && !direct_alias
            && self.checker.inspect_traits
            && self.projection_owner.is_some()
            && !pending.is_empty();
        // An invocation has opened the callable's binder. Its selected impl
        // can have a separate set of lifetimes for the projection's proof.
        let open_lifetimes = opened && inputs == ProjectionInputs::Infer
            || matches!(
                context,
                ProjectionSubstitution::Field {
                    open_lifetimes: true,
                    ..
                } | ProjectionSubstitution::ForwardedStorage
            );
        let before = if alias_annotation {
            self.local_projections
                .as_deref()
                .and_then(|work| work.pending.as_deref())
                .map_or(0, local::LocalProjections::request_count)
        } else {
            0
        };
        let mut requests = before;
        let mut callable = (self.checker.inspect_traits && !pending.is_empty())
            .then(|| {
                if self
                    .local_projections
                    .as_deref()
                    .and_then(|work| work.callable_parents.as_deref())
                    .is_some_and(|parents| parents.0 == Some(site))
                {
                    Some(ParentDestination::Invocation)
                } else {
                    self.checker
                        .references
                        .get(&site)
                        .and_then(|method| self.checker.typed.traits.method_traits.get(method))
                        .map(|&(definition, _)| ParentDestination::TraitDispatch(definition))
                }
            })
            .flatten()
            .map(|destination| CallableProjectionParents {
                destination,
                seen: CallableParents::default(),
            });
        let mut provenance = (self.checker.inspect_traits
            && pending.len() > 1
            && pending.iter().any(|request| {
                ProjectionProvenance::has_term_inputs(request.subject, &request.arguments)
            }))
        .then(|| {
            self.local_projections
                .as_deref_mut()
                .and_then(|work| work.provenance.take())
                .unwrap_or_default()
        });
        let callable_premises = match context {
            ProjectionSubstitution::Callable(predicates)
            | ProjectionSubstitution::BorrowedFamily(predicates)
            | ProjectionSubstitution::CapturedSignature(_, predicates) => predicates,
            _ => &[],
        };
        if !callable_premises.is_empty()
            && let Some(provenance) = &mut provenance
        {
            self.mark_projection_proof_inputs(provenance, &pending)?;
        }
        let indexed_premises = (callable_premises.len() > 8 && pending.len() > 1).then(|| {
            callable_premises
                .iter()
                .filter_map(|predicate| match *predicate {
                    Predicate::Trait(goal) => Some(goal),
                    _ => None,
                })
                .collect::<HashSet<_>>()
        });
        let family_inputs = if self.checker.for_lowir
            && !opened
            && self.local_projections.is_some()
            && pending.iter().any(|request| request.family.is_some())
            && let Some(Shape::Function { parameters, .. }) =
                self.terms.shape(&self.checker.typed.types, root)
        {
            self.local_projections
                .as_mut()
                .ok_or(Missing("local projections"))?
                .begin_family_scope(nesting + 1)?;
            Some(parameters)
        } else {
            None
        };
        let quantified_callable = (self.regions.is_some() && !pending.is_empty())
            .then(|| {
                self.checker
                    .signature_comparison_owner(site, context, (opened, inputs))
            })
            .flatten();
        for DeferredProjection {
            member,
            original,
            depth,
            subject,
            regions,
            arguments,
            result,
            family,
        } in pending
        {
            let goal = Goal {
                definition: self.checker.typed.types.declaring_trait(member),
                assumption_only: false,
                origin: self.projection_input_origin(site, root, subject)?,
                subject,
                lifetimes: regions,
                arguments,
            };
            let depth = nesting + depth - u32::from(opened);
            let mut source = SubstitutionSource::default();
            if let Some(provenance) = &mut provenance {
                source.inputs = provenance
                    .inputs(
                        &mut self.checker.typed.types,
                        self.terms,
                        goal.subject,
                        &goal.arguments,
                    )
                    .map_err(|failure| self.checker.error(site, failure.message()))?;
            }
            let retained = (provenance.is_some() || symbolic_alias).then_some(&mut source);
            let usage = if direct_alias {
                ProjectionUse::Alias
            } else {
                let caller_proves = !callable_premises.is_empty()
                    && self.callable_proves_projection(
                        original,
                        depth,
                        callable_premises,
                        indexed_premises.as_ref(),
                    );
                let signature_comparison =
                    match quantified_callable.filter(|_| depth == 1 && family.is_none()) {
                        Some(owner) => {
                            self.checker
                                .signature_premise(site, owner, original, goal.subject)?
                        }
                        None => ranked_signature::Comparison::None,
                    };
                ProjectionUse::Substituted {
                    callable: callable.as_mut(),
                    provenance: retained,
                    open_lifetimes,
                    inherited_callable: matches!(context, ProjectionSubstitution::DeferredCallable),
                    alias: alias_annotation,
                    applied_callable_alias: matches!(
                        context,
                        ProjectionSubstitution::AppliedCallableAlias(_)
                    ),
                    caller_proves,
                    result_input: provenance
                        .as_ref()
                        .is_some_and(|source| source.is_result_input(result)),
                    signature_comparison,
                }
            };
            let value = if let Some(family) = family {
                self.apply_deferred_family_projection(FamilyDemand {
                    site,
                    nesting: depth,
                    member,
                    goal,
                    family,
                    template: (!direct_alias).then_some(original),
                    scope: None,
                })?
            } else {
                self.apply_projection(site, (member, goal), depth, usage, inputs)?
            };
            symbolic_alias &= source.projection.is_some() && value.concrete() == source.projection;
            if alias_annotation
                && let Some(work) = self
                    .local_projections
                    .as_deref_mut()
                    .and_then(|work| work.pending.as_deref_mut())
            {
                let count = work.request_count();
                if count != requests {
                    work.retain_result_source(result, true)?;
                    requests = count;
                }
            }
            if let (Some(provenance), Some(original)) = (&mut provenance, source.projection)
                && value.concrete() != Some(original)
            {
                provenance.retain(result, original);
            }
            self.terms
                .relate(
                    &self.checker.typed.types,
                    result,
                    value,
                    Relation::Equal,
                    false,
                )
                .map_err(|failure| self.checker.error(site, failure.message()))?;
        }
        if let Some(parameters) = family_inputs {
            let types = &self.checker.typed.types;
            let count = self.terms.list_len(types, root, parameters);
            self.local_projections
                .as_mut()
                .ok_or(Missing("local projections"))?
                .end_family_scope(
                    (0..count).map(|index| self.terms.list_child(types, root, parameters, index)),
                )?;
        }
        if let (Some(mut provenance), Some(work)) = (provenance, &mut self.local_projections) {
            provenance.clear();
            work.provenance = Some(provenance);
        }
        self.finish_substituted_projection_root(
            site,
            root,
            context,
            requests != before,
            symbolic_alias,
        )
    }

    fn mark_projection_proof_inputs(
        &self,
        provenance: &mut ProjectionProvenance,
        pending: &[DeferredProjection],
    ) -> Result<()> {
        let results = self.checker.typed.traits.results()?;
        // Substitution emits prerequisites before their consumers. Walk
        // backward to retain the inputs of nested outlives proofs.
        for request in pending.iter().rev() {
            if request.subject.concrete().is_none()
                && (provenance.is_result_input(request.result)
                    || !results.header_outlives(request.member).is_empty()
                    || results
                        .written_contract(request.member)
                        .iter()
                        .any(|&(_, row)| matches!(row, Predicate::Type(..))))
            {
                provenance.mark_result_input(request.subject);
            }
        }
        Ok(())
    }

    fn finish_substituted_projection_root(
        &mut self,
        site: Site,
        root: Term,
        context: ProjectionSubstitution<'_>,
        added_requests: bool,
        symbolic_alias: bool,
    ) -> Result<Term> {
        if matches!(
            context,
            ProjectionSubstitution::DeferredCallable | ProjectionSubstitution::DeferredConstructor
        ) {
            return Ok(root);
        }
        if let Some(work) = self
            .local_projections
            .as_deref_mut()
            .and_then(|work| work.pending.as_deref_mut())
            && let Some(regions) = self.regions.as_deref_mut()
        {
            work.retain_callable_headers(self.checker, self.terms, site, regions)?;
        }
        if matches!(context, ProjectionSubstitution::BorrowedFamily(_)) {
            return Ok(root);
        }
        if added_requests
            && let Some(work) = self
                .local_projections
                .as_deref_mut()
                .and_then(|work| work.pending.as_deref_mut())
        {
            if let Some(aliases) = &self.alias_regions
                && let Some(applied) = work.finish_captured_alias_application(
                    self.checker,
                    self.terms,
                    site,
                    root,
                    aliases,
                )?
            {
                return Ok(applied);
            }
            // Keep the substituted graph until the pending parent proof
            // completes. The root alone cannot identify which field had a
            // provisional result once all it contains are canonical types.
            if self.checker.inspect_traits {
                let checkpoint = self.terms.checkpoint();
                let settled = self.terms.finish_known(&mut self.checker.typed.types, root);
                self.terms.resolve_checkpoint(checkpoint, false);
                let settled =
                    settled.map_err(|failure| self.checker.error(site, failure.message()))?;
                if let ProjectionSubstitution::AppliedCallableAlias(original) = context
                    && let Some(regions) = self.regions.as_deref_mut()
                {
                    work.finish_applied_callable_alias(
                        self.checker,
                        regions,
                        site,
                        original,
                        settled,
                    );
                }
            }
            work.retain_alias_application(site, root);
            return Ok(root);
        }
        if let ProjectionSubstitution::Field {
            enclosing,
            container,
            ..
        } = context
            && (enclosing.is_some() || container.is_some())
            && self.terms.root(root).concrete().is_none()
        {
            // Once the field's projections settle, publish the containing
            // records before interning the structural field type.
            for container in [enclosing, container].into_iter().flatten() {
                self.terms
                    .finish_known(&mut self.checker.typed.types, container)
                    .map_err(|failure| self.checker.error(site, failure.message()))?;
            }
        }
        match self.terms.finish_known(&mut self.checker.typed.types, root) {
            Ok(Some(ty)) => {
                if symbolic_alias
                    && matches!(self.checker.typed.types.get(ty), Shape::Projection(..))
                {
                    // A nested symbolic alias still has a normal form at the
                    // written occurrence. Its parents remain obligations.
                    self.checker.typed.retain_normalized_node(site, ty, ty);
                }
                Ok(ty.into())
            }
            Ok(None) => Ok(root),
            Err(failure) => Err(self.checker.error(site, failure.message())),
        }
    }

    fn callable_proves_projection(
        &mut self,
        original: TypeId,
        depth: u32,
        predicates: &[Predicate],
        indexed: Option<&HashSet<Application>>,
    ) -> bool {
        let (_, application) = self.checker.projection_goal(original);
        if indexed.is_none()
            && !predicates.iter().any(|predicate| {
                matches!(predicate, Predicate::Trait(goal) if goal.definition == application.definition)
            })
        {
            return false;
        }
        let types = &self.checker.typed.types;
        let needs_rebase = depth != 0
            && (types.has_regions(application.subject)
                || types.arguments.get(application.arguments).iter().any(|&arg| {
                    matches!(arg, Argument::Type(ty) if ty.concrete().is_none_or(|id| types.has_regions(id)))
                })
                || types.region_lists.get(application.lifetimes).iter().any(|region| {
                    matches!(region, Region::Bound { .. })
                }));
        let application = if needs_rebase {
            super::generics::rebase_callable_goal(
                &mut self.checker.typed.types,
                &mut self.substitutions,
                application,
                depth,
            )
        } else {
            Some(application)
        };
        application.is_some_and(|goal| {
            indexed.map_or_else(
                || predicates.contains(&Predicate::Trait(goal)),
                |goals| goals.contains(&goal),
            )
        })
    }

    fn closed_or_formal_projection(
        &mut self,
        site: Site,
        declaration: DefId,
        goal: Application,
        usage: &mut ProjectionUse<'_>,
        inputs: ProjectionInputs,
    ) -> Result<Term> {
        let (subject, arguments) = match usage {
            ProjectionUse::Written { subject, arguments } => (
                subject.unwrap_or(goal.subject),
                arguments.unwrap_or(goal.arguments),
            ),
            ProjectionUse::Substituted {
                provenance: Some(source),
                ..
            } => source.inputs.unwrap_or((goal.subject, goal.arguments)),
            _ => (goal.subject, goal.arguments),
        };
        let changed_inputs = (subject, arguments) != (goal.subject, goal.arguments);
        let retained_application = (changed_inputs
            && matches!(
                usage,
                ProjectionUse::Substituted {
                    provenance: Some(_),
                    ..
                }
            )
            && !self
                .checker
                .typed
                .traits
                .results()?
                .where_contract(declaration)
                .is_empty())
        .then(|| {
            self.checker
                .typed
                .types
                .intern(goal.projection(declaration))
        });
        let original = self.checker.typed.types.intern(Shape::Projection(
            declaration,
            subject,
            goal.lifetimes,
            arguments,
        ));
        let substituted = if let ProjectionUse::Substituted {
            provenance: Some(source),
            ..
        } = usage
        {
            source.projection = Some(original);
            true
        } else {
            false
        };
        let result = if self.checker.typed.traits.identities.get(&goal.definition) == Some(&goal) {
            self.checker
                .require_formal_projection(goal.definition, declaration)?;
            self.checker.typed.definition_type(declaration)?
        } else {
            let missing = match inputs {
                ProjectionInputs::Infer => MISSING_IMPLEMENTATION,
                ProjectionInputs::Fixed => MISSING_VALIDATED_IMPLEMENTATION,
            };
            if substituted && changed_inputs {
                // The original graph is for inspection. Sharing selection
                // uses the completed application and member identity.
                if let Some(key) = retained_application {
                    return self
                        .checker
                        .normalize_closed_application(site, key, (declaration, goal), missing)
                        .map(Into::into);
                }
                return self
                    .checker
                    .normalize_substituted_projection(site, original, (declaration, goal), missing)
                    .map(Into::into);
            }
            let key = if self.local && changed_inputs {
                // The original may mention a result supplied by this body.
                // Cache only the closed application proved independently.
                self.checker
                    .typed
                    .types
                    .intern(goal.projection(declaration))
            } else {
                original
            };
            self.checker
                .normalize_closed_application(site, key, (declaration, goal), missing)?
        };
        if matches!(usage, ProjectionUse::Written { .. } | ProjectionUse::Alias)
            && self.checker.inspect_traits
        {
            self.checker
                .typed
                .retain_normalized_node(site, original, result);
        }
        if self.projections.impl_header && result != original {
            self.checker.record_normalized_impl_header(
                self.projection_owner.ok_or(Missing("projection owner"))?,
            );
        }
        Ok(result.into())
    }
}
