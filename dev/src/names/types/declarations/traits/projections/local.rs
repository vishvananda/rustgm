use super::super::proof::{
    Conditions, HeaderMatch, ProjectionHeader, complete_projection_arguments, replace_region,
    substitute_type,
};
use super::super::selection::{ArgumentKey, Head, exact_arguments, nominal_term_arguments};
use super::ranked_signature::Comparison as SignatureComparison;
use super::{
    Application, Argument, Assumptions, Checker, Class, ClosureId, ConstArgument, DefId,
    DeferredProjection, DispatchEquation, EquationMatchWork, Evidence, ExpansionError, Goal,
    GoalOrigin, Graph, HashMap, HashSet, Implementation, List, MISSING_VALIDATED_IMPLEMENTATION,
    Missing, NonZeroU32, Outcome, Predicate, ProjectionInputs, ProjectionProvenance, Region,
    RegionFact, RegionOrigin, RegionUnit, Result, Selection, Shape, Site, Syntax, Term, Terms,
    TraitProof, TypeId, TypedCrate, Types, regions, table_slot,
};
use crate::names::types::FactResult;
use crate::names::types::terms::{Failure, Relation};
use crate::on_demand::OnDemand;
use crate::source::output_index;

mod aliases;
mod annotation;
mod caller_premises;
mod captured_alias;
mod families;
mod header_capture;
mod lifetime_fields;
mod partial;
mod return_inference;
pub(in crate::names::types::declarations::traits) use families::Demand as FamilyDemand;

use aliases::AliasSelection;
use captured_alias::CaptureScope;

use crate::names::types::declarations::traits::ProofContext;

struct SelectedProjection {
    implementation: Implementation,
    applied: HeaderMatch,
    equalities: Vec<(Region, Region)>,
    alias: AliasSelection,
    resolved_alias: Option<aliases::ResolvedAlias>,
    original: Option<TypeId>,
    template: TypeId,
    projected: bool,
    caller_proves: bool,
}

struct ProjectionOptions {
    shape_only: bool,
    open_lifetimes: bool,
    retain_equalities: bool,
}

type StalledProjection = (Site, Goal, Term);

type ProjectionHeaderMatch = (Implementation, HeaderMatch, Vec<(Region, Region)>);

const UNRESOLVED: &str = "associated projection inputs remain unresolved";
const UNSATISFIED: &str = "selected projection parent requirements are not satisfied";
const OUTLIVES: &str = "required lifetime does not outlive its target";

#[derive(Default)]
pub(in crate::names::types) struct BodyProjections {
    pub(in crate::names::types) assumed_contracts: Vec<(Site, DefId, Application)>,
    pub(in crate::names::types) pending: Option<Box<LocalProjections>>,
    pub(in crate::names::types) spare: Option<Box<LocalProjections>>,
    pub(in crate::names::types) equations: OnDemand<Vec<(Site, TypeId, TypeId)>>,
    pub(in crate::names::types) ready_equations: Option<Box<HashSet<(Site, TypeId, TypeId)>>>,
    pub(in crate::names::types) callable_parents: Option<Box<(Option<Site>, Vec<Selection>)>>,
    pub(super) provenance: Option<Box<ProjectionProvenance>>,
    pub(super) applied_alias_substitution: Option<Box<super::super::generics::substitute::Scratch>>,
    pub(in crate::names::types) captured_signature_calls: Option<Box<CapturedCalls>>,
    family_scope: Option<NonZeroU32>,
}

impl BodyProjections {
    pub(in crate::names::types) fn clear_ready_equations(&mut self) {
        if let Some(equations) = &mut self.ready_equations {
            equations.clear();
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(in crate::names::types) struct CapturedCall {
    pub(in crate::names::types) argument_borrows: Option<NonZeroU32>,
    pub(in crate::names::types) local_input: Option<Term>,
}

#[derive(Default)]
pub(in crate::names::types) struct CapturedCalls {
    pub(in crate::names::types) sites: HashMap<Site, CapturedCall>,
    pub(in crate::names::types) items: Vec<u32>,
}

#[derive(Default)]
pub(in crate::names::types) struct LocalProjections {
    borrowed_family_results: Option<Box<families::BorrowedResults>>,
    requests: Vec<Request>,
    alias_applications: Vec<(Site, Term)>,
    uses: Option<Box<ProjectionUses>>,
    proof: TraitProof,
    result_proof: Option<Box<TraitProof>>,
    proven: HashSet<(Application, DefId)>,
    field_header: Option<Box<MatchedHeader>>,
    callable_headers: Option<Box<CallableHeaders>>,
    quantified_aliases: Option<Box<aliases::QuantifiedAliases>>,
    annotation_comparisons: Option<Box<annotation::Comparisons>>,
    families: Option<Box<families::Requests>>,
    /// Requests deferred while a caller premise could still fix their open
    /// trait arguments, by site and trait. rustc commits to that premise.
    awaited_premises: Option<Box<HashSet<(Site, DefId)>>>,
    resolve_unbound_impls: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HeaderKey {
    Field(Application),
    Callable(Application, u32, bool),
}

impl HeaderKey {
    fn for_selection(
        checker: &Checker<'_>,
        goal: &Goal,
        request: ProjectionHeader,
        scope: ProjectionScope,
        fixed: Option<Application>,
    ) -> Option<Self> {
        if !checker.typed.traits.coherent || checker.header_readiness.is_some() {
            return None;
        }
        if matches!(
            scope,
            ProjectionScope::Opened | ProjectionScope::LifetimeField
        ) && request.nesting == 0
        {
            return fixed.map(Self::Field);
        }
        if matches!(scope, ProjectionScope::Callable) && goal.arguments.is_empty() {
            let application = Application {
                definition: goal.definition,
                subject: goal.subject.concrete()?,
                lifetimes: goal.lifetimes,
                arguments: List::EMPTY,
            };
            return Some(Self::Callable(
                application,
                request.nesting,
                request.retain_equalities,
            ));
        }
        None
    }
}

#[derive(Default)]
struct CallableHeaders {
    matches: [Option<MatchedHeader>; 2],
    next: usize,
    pending: Vec<(u32, Implementation, Option<TypeId>, bool)>,
    inherited: Option<(Site, DefId, Application, DefId)>,
    lifetimes: Vec<Region>,
    signature_inputs: HashSet<Region>,
}

impl BodyProjections {
    pub(in crate::names::types::declarations::traits) fn pending(
        &mut self,
    ) -> &mut LocalProjections {
        self.pending
            .get_or_insert_with(|| self.spare.take().unwrap_or_default())
    }

    pub(in crate::names::types) fn preopen_family_call(&mut self, site: Site) {
        self.pending().preopen_family_call(site);
    }

    pub(in crate::names::types) fn prepare_inherited_receiver(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        regions: &mut RegionUnit,
        source: Site,
        (owner, (member, parent)): (DefId, (DefId, Application)),
        (lifetimes, arguments): (&[Region], &[Argument]),
    ) -> Result<()> {
        let types = &checker.typed.types;
        let Shape::Parameter(parameter, _) = types.get(parent.subject) else {
            return Ok(());
        };
        let Some(Argument::Type(receiver)) = checker.generics.argument(owner, arguments, parameter)
        else {
            return Ok(());
        };
        let Some(receiver) = receiver.concrete() else {
            return Ok(());
        };
        if !matches!(
            types.get(receiver),
            Shape::Reference(_, Region::Pending(_), _)
        ) || !checker
            .typed
            .traits
            .results()?
            .header_outlives(member)
            .is_empty()
        {
            return Ok(());
        }

        let work = self.pending();
        let (goal, application) = if parent.arguments == List::EMPTY {
            // The subject is fixed. Use the header's lifetime buffer to
            // specialize a parent with only lifetime arguments.
            let headers = work.callable_headers.get_or_insert_with(Box::default);
            let lists = &mut checker.typed.types.region_lists;
            headers.lifetimes.clear();
            headers.lifetimes.extend(
                lists
                    .get(parent.lifetimes)
                    .iter()
                    .map(|&region| replace_region(region, lifetimes)),
            );
            let application = Application {
                subject: receiver,
                lifetimes: lists.intern(&headers.lifetimes),
                ..parent
            };
            (
                Goal::from_application(&checker.typed.types, application),
                application,
            )
        } else {
            let goal = work.proof.instantiate(
                (checker, source, terms),
                parent,
                Some(owner),
                lifetimes,
                arguments,
            )?;
            let Some(application) = goal
                .resolve(&mut checker.typed.types, terms)
                .map_err(|failure| checker.error(source, failure.message()))?
            else {
                return Ok(());
            };
            (goal, application)
        };
        let key = (checker.typed.traits.coherent && goal.arguments.is_empty())
            .then_some(HeaderKey::Callable(application, 0, false));
        let (implementation, arguments) =
            if let Some(header) = key.and_then(|key| work.matched_header(key)) {
                // Quantifying a completed header only needs its template
                // and type arguments. Its matched lifetimes stay in the cache.
                (header.implementation, Vec::new())
            } else {
                let request = ProjectionHeader {
                    witness: Some(regions.next),
                    commit: true,
                    ..ProjectionHeader::default()
                };
                let Some((implementation, applied, _)) = work.match_projection_header(
                    checker,
                    terms,
                    (source, &goal),
                    request,
                    (key, None, None, None),
                    &mut false,
                )?
                else {
                    return Ok(());
                };
                (implementation, applied.arguments)
            };
        let results = checker.typed.traits.results()?;
        let Some(template) = results
            .find_definition(implementation.owner, member)
            .and_then(|def| checker.typed.definitions[def.index()])
        else {
            return Ok(());
        };
        let types = &checker.typed.types;
        if implementation.universals == 0
            || types.contains_projection(template)
            || types.has_regions(template)
            || !matches!(
                types.get(implementation.application.subject),
                Shape::Reference(..)
            )
        {
            return Ok(());
        }
        // An inherited parent with a complete receiver can retain its
        // independent header scope before the provisional callable item.
        // The invocation still owns the selected implementation's premises.
        let headers = work.callable_headers.get_or_insert_with(Box::default);
        headers.quantify(
            (checker, source, terms),
            &mut work.proof,
            regions,
            implementation,
            (&arguments, None),
        )?;
        headers.inherited = Some((source, member, application, implementation.owner));
        Ok(())
    }
}

impl CallableHeaders {
    fn quantify(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        proof: &mut TraitProof,
        regions: &mut RegionUnit,
        implementation: Implementation,
        (arguments, comparison): (&[Argument], Option<List>),
    ) -> Result<Goal> {
        let start = comparison
            .map(|_| regions::scoped_proofs::Position::body(&checker.typed, regions.next.get()))
            .transpose()?;
        quantify_lifetimes(
            checker,
            source,
            regions,
            implementation.universals,
            &mut self.lifetimes,
        );
        let opened = proof.instantiate(
            (checker, source, terms),
            implementation.application,
            Some(implementation.owner),
            &self.lifetimes,
            arguments,
        )?;
        if let Some((start, written)) = start.zip(comparison) {
            super::ranked_signature::retain_comparison(
                &mut checker.typed,
                regions,
                source,
                start,
                written,
                opened.lifetimes,
            )?;
        }
        Ok(opened)
    }
}

fn quantify_lifetimes(
    checker: &mut Checker<'_>,
    source: Site,
    regions: &mut RegionUnit,
    count: u32,
    lifetimes: &mut Vec<Region>,
) {
    lifetimes.clear();
    lifetimes.extend((0..count).map(|_| {
        regions.fresh(
            &mut checker.typed.regions,
            source,
            RegionOrigin::QuantifiedProof,
        )
    }));
}

struct MatchedHeader {
    key: HeaderKey,
    implementation: Implementation,
    lifetimes: List,
    equalities: Vec<(Region, Region)>,
}

impl MatchedHeader {
    fn update(
        &mut self,
        key: HeaderKey,
        implementation: Implementation,
        lifetimes: List,
        equalities: &[(Region, Region)],
    ) {
        self.key = key;
        self.implementation = implementation;
        self.lifetimes = lifetimes;
        self.equalities.clear();
        self.equalities.extend_from_slice(equalities);
    }
}

#[derive(Default)]
struct ProjectionUses {
    results: HashMap<Term, u32>,
    deferred_calls: HashMap<Site, DeferredCall>,
    projected_items: HashMap<Term, Site>,
    sites: Vec<UseSites>,
    captured_inputs: Option<Box<HashMap<Term, (Term, usize)>>>,
    captured_initializers: Option<Box<HashSet<Site>>>,
}

struct DeferredCall {
    first: u32,
    rest: Vec<u32>,
}

#[derive(Clone, Copy)]
struct ProjectionLifetimes {
    escapes_binder: bool,
    operand_lifetime: bool,
}

struct Request {
    site: Site,
    uses: Option<NonZeroU32>,
    nesting: u32,
    written: bool,
    scope: ProjectionScope,
    caller_proves: bool,
    projected_source: Option<TypeId>,
    lifetimes: ProjectionLifetimes,
    declaration: DefId,
    goal: Goal,
    result: Term,
    selected: Option<Selected>,
    inputs: ProjectionInputs,
}

#[derive(Clone, Copy)]
enum ProjectionScope {
    Unscoped,
    Substituted,
    Opened,
    LifetimeField,
    Callable,
    InheritedCallable,
    Alias,
    AppliedCallableAlias,
}

impl ProjectionScope {
    fn is_callable(self) -> bool {
        matches!(self, Self::Callable | Self::InheritedCallable)
    }
}

#[derive(Clone, Copy)]
pub(super) enum ProjectionSource {
    Callable(Option<TypeId>, SignatureComparison),
    InheritedCallable,
    LifetimeField(TypeId),
    Annotation(Site),
}

fn alias_size_failure(
    checker: &Checker<'_>,
    site: Site,
    goal: Option<Application>,
) -> &'static str {
    let types = &checker.typed.types;
    if goal.is_some_and(|goal| types.has_parameters(goal.subject)) {
        return super::ALIAS_SIZED;
    }
    // At an inferred use, distinguish the selected default's own
    // parameter requirement from the parent of a written projection.
    if let Some(alias) = checker.resolved_type(site)
        && let Some(body) = checker.typed.definitions[alias.index()]
        && !types.contains_projection(body)
    {
        return regions::CapabilityCause::Argument.diagnostic(regions::Capability::Sized);
    }
    MISSING_VALIDATED_IMPLEMENTATION
}

struct HeaderScope<'a> {
    unit: Option<&'a mut RegionUnit>,
    kind: ProjectionScope,
    publish: Option<u32>,
    caller_proves: bool,
    projected_source: Option<TypeId>,
    result_input: bool,
    annotation: Option<Site>,
    signature_comparison: SignatureComparison,
}

#[derive(Clone, Copy, Default)]
struct UseSites {
    initializer: Option<Site>,
    operand: Option<Site>,
    invocation: Option<Site>,
}

impl UseSites {
    fn unresolved(
        self,
        checker: &Checker<'_>,
        site: Site,
        message: &'static str,
    ) -> ExpansionError {
        if let Some(invocation) = self.invocation {
            checker.error(invocation, Failure::OpaqueProjection.message())
        } else {
            checker.error(site, message)
        }
    }
}

enum Selected {
    Known(Application),
    PendingBuiltin,
    Published,
    Implemented(SelectedImpl),
    Assumed {
        application: Application,
        equalities: Vec<(Region, Region)>,
        quantified_result: Option<TypeId>,
    },
}

struct SelectedImpl {
    owner: DefId,
    original: Option<TypeId>,
    pending_result: Option<TypeId>,
    result_lifetimes: List,
    applied: HeaderMatch,
    equalities: Vec<(Region, Region)>,
    caller_proves: bool,
    alias_reborrow: bool,
    separate_alias_input: bool,
}

pub(in crate::names::types) struct ProjectionProof {
    pub site: Site,
    pub operand: Option<Site>,
    pub nesting: u32,
    pub application: Application,
    pub family_arguments: List,
    family_scope: Option<NonZeroU32>,
    pub family_requirements: std::ops::Range<u32>,
    pub equalities: Vec<(Region, Region)>,
    pub requirements: Vec<Predicate>,
}

impl ProjectionProof {
    pub(in crate::names::types) fn retain_requirements(
        &mut self,
        mut keep: impl FnMut(&Predicate) -> bool,
    ) {
        if self.family_requirements.is_empty() {
            self.requirements.retain(keep);
            return;
        }
        let old = self.family_requirements.clone();
        let mut index = 0;
        self.requirements.retain(|predicate| {
            let keep = keep(predicate);
            if !keep {
                self.family_requirements.start -= u32::from(index < old.start);
                self.family_requirements.end -= u32::from(index < old.end);
            }
            index += 1;
            keep
        });
    }
}

impl LocalProjections {
    fn needs_result_proof(
        types: &Types,
        terms: &Terms,
        selected: Option<&Selected>,
        result: Term,
    ) -> bool {
        matches!(selected, Some(Selected::Implemented(_)))
            && terms.shape(types, terms.find_root(result)).is_none()
    }

    pub(in crate::names::types) fn clear_for_reuse(
        &mut self,
        completed: Vec<ProjectionProof>,
        reuse_field_storage: bool,
    ) -> bool {
        // Reuse the box and ordinary work lists. Every proof, source index,
        // and inferred term belongs to the scope that just completed.
        let borrowed = self
            .borrowed_family_results
            .take()
            .and_then(|mut results| results.recycle().then_some(results));
        let mut families = (completed.capacity() != 0)
            .then(|| self.families.take())
            .flatten();
        if let Some(families) = &mut families {
            families.recycle(completed);
        } else if !reuse_field_storage && borrowed.is_none() {
            return false;
        }
        let requests = (self.requests.capacity() <= 64).then(|| std::mem::take(&mut self.requests));
        let aliases = (self.alias_applications.capacity() <= 64)
            .then(|| std::mem::take(&mut self.alias_applications));
        *self = Self::default();
        self.requests = requests.unwrap_or_default();
        self.alias_applications = aliases.unwrap_or_default();
        self.families = families;
        self.borrowed_family_results = borrowed;
        true
    }

    pub(in crate::names::types) fn request_count(&self) -> usize {
        self.requests.len()
    }

    pub(in crate::names::types) fn has_selected_inferred_results(&self) -> bool {
        !self.has_pending_families()
            && self
                .requests
                .iter()
                .all(|request| request.selected.is_some())
            && self
                .requests
                .iter()
                .any(|request| request.inputs == ProjectionInputs::Infer)
    }

    pub(in crate::names::types) fn tracks_result(&self, result: Term) -> bool {
        self.uses
            .as_ref()
            .is_some_and(|uses| uses.results.contains_key(&result))
    }

    pub(in crate::names::types) fn quantified_argument(
        &self,
        result: Term,
    ) -> Option<(DefId, Application, TypeId)> {
        let &request = self.uses.as_ref()?.results.get(&result)?;
        let request = &self.requests[request as usize];
        let Some(Selected::Assumed {
            application,
            quantified_result: Some(ty),
            ..
        }) = request.selected
        else {
            return None;
        };
        (request.written && request.nesting == 0).then_some((request.declaration, application, ty))
    }

    pub(super) fn retain_result_source(
        &mut self,
        result: Term,
        operand_lifetime: bool,
    ) -> FactResult<()> {
        let index = self.requests.len() - 1;
        self.requests[index].lifetimes.operand_lifetime = operand_lifetime;
        self.uses
            .get_or_insert_with(Box::default)
            .results
            .insert(result, output_index(index)?);
        Ok(())
    }

    pub(in crate::names::types) fn record_initializer(
        &mut self,
        first: usize,
        site: Site,
    ) -> FactResult<()> {
        for index in first..self.requests.len() {
            self.use_sites(index)?.initializer = Some(site);
        }
        Ok(())
    }

    pub(in crate::names::types) fn record_operand(&mut self, result: Term, site: Site) -> bool {
        let Some(uses) = self.uses.as_mut().filter(|_| result.concrete().is_none()) else {
            return false;
        };
        let Some(&index) = uses.results.get(&result) else {
            return false;
        };
        let request = &self.requests[index as usize];
        if request.lifetimes.operand_lifetime
            && let Some(slot) = request.uses
        {
            let sites = &mut uses.sites[(slot.get() - 1) as usize];
            if sites.initializer.is_some() {
                sites.operand.get_or_insert(site);
            }
        }
        matches!(&request.selected, Some(Selected::Implemented(selected)) if selected.alias_reborrow)
    }

    pub(in crate::names::types) fn record_invocation(
        &mut self,
        result: Term,
        site: Site,
    ) -> FactResult<()> {
        if result.concrete().is_none()
            && let Some(&index) = self
                .uses
                .as_ref()
                .and_then(|uses| uses.results.get(&result))
        {
            self.use_sites(index as usize)?
                .invocation
                .get_or_insert(site);
        }
        Ok(())
    }

    fn use_sites(&mut self, index: usize) -> FactResult<&mut UseSites> {
        let sites = &mut self.uses.get_or_insert_with(Box::default).sites;
        let request = &mut self.requests[index];
        let slot = if let Some(slot) = request.uses {
            slot
        } else {
            let slot = NonZeroU32::new(output_index(sites.len() + 1)?)
                .ok_or(Missing("projection use slot"))?;
            sites.push(UseSites::default());
            request.uses = Some(slot);
            slot
        };
        Ok(&mut sites[(slot.get() - 1) as usize])
    }

    fn sites(&self, request: &Request) -> FactResult<UseSites> {
        let Some(slot) = request.uses else {
            return Ok(UseSites::default());
        };
        self.uses
            .as_ref()
            .and_then(|uses| uses.sites.get((slot.get() - 1) as usize))
            .copied()
            .ok_or(Missing("projection use sites"))
    }

    pub(super) fn retain_alias_application(&mut self, source: Site, result: Term) {
        self.alias_applications.push((source, result));
    }

    pub(super) fn lower(
        &mut self,
        (checker, terms): (&mut Checker<'_>, &mut Terms),
        (site, nesting, written, inputs, caller_proves): (Site, u32, bool, ProjectionInputs, bool),
        (declaration, goal): (DefId, Goal),
        assumptions: Option<&Assumptions>,
        (regions, aliases): (
            Option<(&mut RegionUnit, bool)>,
            Option<&mut regions::BodyAliases<'_>>,
        ),
        (projected_source, result_input, alias, applied_callable_alias): (
            ProjectionSource,
            bool,
            bool,
            bool,
        ),
    ) -> Result<Term> {
        let mut escapes_binder = false;
        let annotation = match projected_source {
            ProjectionSource::Annotation(root) if nesting == 0 => Some(root),
            _ => None,
        };
        let scope = match regions {
            Some((_, true)) if matches!(projected_source, ProjectionSource::LifetimeField(_)) => {
                ProjectionScope::LifetimeField
            }
            Some((_, true)) => ProjectionScope::Opened,
            Some((_, false)) if matches!(projected_source, ProjectionSource::InheritedCallable) => {
                ProjectionScope::InheritedCallable
            }
            Some((_, false)) if Self::substituted_callable(checker, site, inputs) => {
                ProjectionScope::Callable
            }
            Some((_, false)) if applied_callable_alias => ProjectionScope::AppliedCallableAlias,
            Some((_, false)) if alias && (checker.inspect_traits || checker.for_lowir) => {
                ProjectionScope::Alias
            }
            Some((_, false)) => ProjectionScope::Substituted,
            None => ProjectionScope::Unscoped,
        };
        let (projected_source, signature_comparison) = match (projected_source, scope) {
            (ProjectionSource::Callable(source, comparison), ProjectionScope::Callable) => {
                (source, comparison)
            }
            (ProjectionSource::LifetimeField(source), ProjectionScope::LifetimeField) => {
                (Some(source), SignatureComparison::None)
            }
            _ => (None, SignatureComparison::None),
        };
        let selected = self.select_request(
            (checker, terms),
            assumptions,
            (site, nesting, declaration, inputs, &mut escapes_binder),
            &goal,
            HeaderScope {
                unit: regions.map(|(unit, _)| unit),
                kind: scope,
                publish: Some(u32::try_from(self.requests.len())?),
                caller_proves,
                projected_source,
                result_input,
                annotation,
                signature_comparison,
            },
            aliases,
        )?;
        let (selected, result) = match selected {
            Some((mut selected, result)) => {
                let result = Self::separate_alias_input(terms, scope, &goal, &mut selected, result);
                (Some(selected), result)
            }
            None if checker.for_lowir
                && (nesting == 0
                    || nesting == 1 && matches!(scope, ProjectionScope::Substituted)) =>
            {
                let preview = Self::preview_opaque_result(
                    checker,
                    terms,
                    (site, declaration, nesting),
                    &goal,
                    assumptions,
                )?;
                (None, preview.unwrap_or_else(|| terms.variable(Class::Any)))
            }
            None => (None, terms.variable(Class::Any)),
        };
        // Before invocation, the callable's result is under its own binder.
        // Only this binder can be settled by the invocation's operands.
        if checker.for_lowir
            && !written
            && (selected.is_none()
                || !checker.inspect_traits
                    && Self::needs_result_proof(
                        &checker.typed.types,
                        terms,
                        selected.as_ref(),
                        result,
                    ))
            && (!checker.inspect_traits && nesting <= 1
                || nesting == 0 && checker.typed.opaque_returns.is_some()
                || checker.graph.iteration_trait(goal.definition).is_some())
        {
            let index = u32::try_from(self.requests.len())?;
            self.uses
                .get_or_insert_with(Box::default)
                .deferred_calls
                .entry(site)
                .and_modify(|call| call.rest.push(index))
                .or_insert_with(|| DeferredCall {
                    first: index,
                    rest: Vec::new(),
                });
        }
        self.requests.push(Request {
            site,
            uses: None,
            nesting,
            written,
            scope,
            caller_proves,
            projected_source,
            lifetimes: ProjectionLifetimes {
                escapes_binder,
                operand_lifetime: false,
            },
            declaration,
            goal,
            result,
            selected,
            inputs,
        });
        Ok(result)
    }

    fn select_request(
        &mut self,
        (checker, terms): (&mut Checker<'_>, &mut Terms),
        assumptions: Option<&Assumptions>,
        (site, nesting, declaration, inputs, escapes_binder): (
            Site,
            u32,
            DefId,
            ProjectionInputs,
            &mut bool,
        ),
        goal: &Goal,
        mut scope: HeaderScope<'_>,
        aliases: Option<&mut regions::BodyAliases<'_>>,
    ) -> Result<Option<(Selected, Term)>> {
        use crate::names::source_bindings::Role;

        *escapes_binder = false;
        let lookup = (site, declaration, nesting);
        if Self::awaits_call_operands(checker, terms, lookup, goal, &scope, assumptions)?
            || Self::awaits_caller_receiver(checker, terms, site, goal, assumptions)?
        {
            return Ok(None);
        }
        let mut fixed = None;
        let quantified_parent = assumptions
            .is_some_and(|assumptions| assumptions.has_quantified_trait(goal.definition));
        let inferred_premises = if checker.for_lowir && inputs == ProjectionInputs::Infer {
            terms.root(goal.subject).concrete().zip(assumptions).map_or(
                &[][..],
                |(subject, assumptions)| {
                    assumptions.subject_premises(checker, subject, goal.definition)
                },
            )
        } else {
            &[]
        };
        let bound_receiver = Self::bound_receiver(checker, terms, goal)?;

        let pointee = checker.graph.role(Role::Pointee) == Some(goal.definition);
        let discriminant = checker.graph.role(Role::DiscriminantKind) == Some(goal.definition);
        let field = checker.graph.role(Role::Field) == Some(goal.definition);
        let library = pointee
            || discriminant
            || field
            || Self::generated_resumable_projection(checker, terms, goal)
            || checker
                .graph
                .source_async_call_kind(goal.definition)
                .is_some()
                && matches!(terms.shape(&checker.typed.types, terms.find_root(goal.subject)), Some(Shape::Closure(id, ..)) if checker.typed.is_async_closure(id))
            || checker.graph.operator_trait(goal.definition).is_some();
        let generator = checker.generator_iterator(goal.definition)
            && matches!(
                terms.shape(&checker.typed.types, terms.find_root(goal.subject)),
                Some(Shape::Generator(..))
            );
        let iterator = generator || checker.graph.iteration_trait(goal.definition).is_some();
        let projected_receiver = nesting != 0
            && checker.for_lowir
            && terms
                .find_root(goal.subject)
                .concrete()
                .is_some_and(|subject| {
                    matches!(checker.typed.types.get(subject), Shape::Projection(..))
                });
        let object_receiver = terms
            .find_root(goal.subject)
            .concrete()
            .is_some_and(|subject| matches!(checker.typed.types.get(subject), Shape::Object(..)));
        let application = if inputs == ProjectionInputs::Fixed
            || quantified_parent
            || !inferred_premises.is_empty()
            || library
            || iterator
            || projected_receiver
            || object_receiver
            || bound_receiver
        {
            goal.resolve(&mut checker.typed.types, terms)
                .map_err(|failure| checker.error(site, failure.message()))?
        } else {
            None
        };
        if let Some(result) = Self::direct_header_result(
            checker,
            terms,
            site,
            (declaration, goal),
            application,
            (object_receiver, library, generator),
        )? {
            return Ok(Some(result));
        }
        // Once a receiver is known, a caller premise can determine open
        // trait arguments, including the const length inside an array.
        let inferred_assumption = application.is_none()
            && checker.for_lowir
            && !checker.inspect_traits
            && inputs == ProjectionInputs::Infer
            && inferred_premises
                .iter()
                .any(|premise| premise.definition == goal.definition)
            && (nesting == 0
                || inferred_premises
                    .iter()
                    .filter(|premise| premise.definition == goal.definition)
                    .all(|premise| !premise.has_regions(&checker.typed.types)));
        let mut captured = None;
        let caller_application = application.and_then(|application| {
            if nesting == 0 || !application.has_regions(&checker.typed.types) {
                return Some(application);
            }
            if !checker.for_lowir
                || checker.inspect_traits
                // Associated type bounds live on their declaration. They
                // can determine a callback input even when this trait has
                // no entry in the caller's own premise index.
                || assumptions.is_none_or(|assumptions| {
                    !bound_receiver && !assumptions.has_trait(goal.definition)
                })
            {
                return None;
            }
            // The operand already supplied this opaque type in the caller.
            // Keep its exact capture key while looking up the public bound.
            // Only the resulting member crosses the callback binder.
            if matches!(scope.kind, ProjectionScope::Substituted)
                && assumptions.is_some_and(|facts| facts.has_opaque_contract(application.subject))
            {
                captured = Some(regions::substitute::Substituter::default());
                return Some(application);
            }
            // A callable result can depend solely on regions opened by its
            // caller. Rebase the trait inputs before consulting its premises.
            let mut substitute = regions::substitute::Substituter::default();
            let application = super::super::generics::rebase_callable_goal(
                &mut checker.typed.types,
                &mut substitute,
                application,
                nesting,
            )?;
            captured = Some(substitute);
            Some(application)
        });
        let consulted_premise = assumptions.is_some() && caller_application.is_some();
        if let std::ops::ControlFlow::Break(result) = self.select_caller_request(
            (checker, terms),
            (site, nesting, declaration),
            (goal, assumptions),
            &mut scope,
            (application, caller_application, captured),
            (inferred_assumption, quantified_parent, bound_receiver),
        )? {
            return Ok(result);
        }
        if let Some(application) = application {
            if (pointee && checker.is_pointee_application(application))
                || (discriminant && checker.is_discriminant_application(application))
            {
                let result = Self::original(checker, declaration, application);
                return Ok(Some((Selected::Known(application), result.into())));
            }
            if inputs == ProjectionInputs::Fixed {
                fixed = Some(application);
            }
            if iterator {
                let query = Goal::from_application(&checker.typed.types, application);
                let no_assumptions = Assumptions::default();
                let assumptions = assumptions.unwrap_or(&no_assumptions);
                match self
                    .proof
                    .prove(checker, site, terms, assumptions, &query, None)?
                {
                    Outcome::Proven(Evidence::BuiltinIterator { item, cursor }) => {
                        if let Some(ty) =
                            checker.builtin_iteration_member(declaration, item, cursor)
                        {
                            return Ok(Some((Selected::Known(application), ty.into())));
                        }
                    }
                    Outcome::Proven(Evidence::Assumed(matched)) => {
                        let original = Self::original(checker, declaration, matched);
                        let mut result = [original];
                        assumptions.normalize_equations(checker, site, &mut result, nesting)?;
                        let selected = Selected::Assumed {
                            application,
                            equalities: std::mem::take(&mut self.proof.equalities),
                            quantified_result: None,
                        };
                        return Ok(Some((selected, result[0].into())));
                    }
                    _ => {}
                }
            }
        } else if iterator
            && let Some(element) =
                pending_integer_range(checker.graph, &checker.typed.types, terms, goal.subject)
        {
            let (iteration, _) = checker
                .graph
                .iteration
                .as_deref()
                .ok_or(Missing("iteration protocol"))?;
            let result = if declaration == iteration.into_iter {
                goal.subject
            } else {
                element
            };
            return Ok(Some((Selected::PendingBuiltin, result)));
        } else if inputs == ProjectionInputs::Fixed
            && !(checker.for_lowir
                && !checker.inspect_traits
                && Self::fixed_projection_head(&checker.typed.types, terms, goal.subject))
        {
            // A structured receiver can expose a result shape with its current inputs.
            return Ok(None);
        } else if self.await_caller_premise(checker, terms, assumptions, (site, goal)) {
            return Ok(None);
        } else if terms
            .shape(&checker.typed.types, terms.find_root(goal.subject))
            .is_none()
            && assumptions.is_some_and(|assumptions| assumptions.has_trait(goal.definition))
        {
            // An operand can still select a caller premise for this trait.
            // Defer the result before a blanket header commits its own type.
            return Ok(None);
        }
        if consulted_premise && self.awaited_caller_premise(site, goal.definition) {
            // The operands settled the arguments, and the caller premise
            // that had to fix them does not match.
            return Err(checker.error(site, Failure::Mismatch.message()));
        }
        let selected = self.select(
            (checker, terms),
            (site, nesting, declaration, inputs, escapes_binder),
            (goal, assumptions),
            HeaderScope {
                unit: scope.unit.as_deref_mut(),
                ..scope
            },
            fixed,
            aliases,
        )?;
        if let Some((selection, result)) = selected {
            return Ok(Some((Selected::Implemented(selection), result)));
        }
        self.normalize_unselected_request(
            checker,
            terms,
            (site, nesting, declaration),
            goal,
            application,
            (*escapes_binder, assumptions, scope.unit),
        )
    }

    fn normalize_unselected_request(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        (site, nesting, declaration): (Site, u32, DefId),
        goal: &Goal,
        application: Option<Application>,
        (escapes_binder, assumptions, unit): (bool, Option<&Assumptions>, Option<&mut RegionUnit>),
    ) -> Result<Option<(Selected, Term)>> {
        if !escapes_binder
            && checker.for_lowir
            && (checker.graph.has_source_sysroot()
                || goal.subject.concrete().is_some_and(|subject| {
                    matches!(checker.typed.types.get(subject), Shape::Projection(..))
                }))
            && let (Some(assumptions), Some(unit)) = (assumptions, unit)
        {
            // Fully known inputs can distinguish overlapping headers by
            // their premises. Header-only selection cannot do that.
            let application = if application.is_some() {
                application
            } else {
                goal.resolve(&mut checker.typed.types, terms)
                    .map_err(|failure| checker.error(site, failure.message()))?
            };
            let Some(application) = application else {
                return Ok(None);
            };
            let original: Term = Self::original(checker, declaration, application).into();
            // A proved implementation can define its result in terms of
            // another projection supplied by the caller's bounds.
            let result = self.normalize_local_result(
                checker,
                site,
                (Some(assumptions), Some(unit)),
                (nesting, true),
                original,
            )?;
            if result != original {
                return Ok(Some((Selected::Known(application), result)));
            }
        }
        Ok(None)
    }

    fn direct_header_result(
        checker: &mut Checker<'_>,
        terms: &Terms,
        site: Site,
        (declaration, goal): (DefId, &Goal),
        application: Option<Application>,
        (object_receiver, library, generator): (bool, bool, bool),
    ) -> Result<Option<(Selected, Term)>> {
        if object_receiver
            && let Some(application) = application
            && let Some(result) = checker
                .typed
                .types
                .object_associated_result(declaration, application)
        {
            return Ok(Some((Selected::Known(application), result.into())));
        }
        if library
            && let Some(application) = application
            && let Some(result) = checker.builtin_projection(site, declaration, application)?
        {
            return Ok(Some((Selected::Known(application), result.into())));
        }
        if (generator || library)
            && let Some(output) = checker.authored_resumable_output(terms, declaration, goal)
        {
            return Ok(Some((
                application.map_or(Selected::PendingBuiltin, Selected::Known),
                output,
            )));
        }
        Ok(None)
    }

    fn generated_resumable_projection(checker: &Checker<'_>, terms: &Terms, goal: &Goal) -> bool {
        use crate::names::source_bindings::Role;
        let role = match terms.shape(&checker.typed.types, terms.find_root(goal.subject)) {
            Some(Shape::Future(..)) => Role::Future,
            Some(Shape::Coroutine(..)) => Role::Coroutine,
            _ => return false,
        };
        checker.graph.role(role) == Some(goal.definition)
    }

    fn fixed_projection_head(types: &Types, terms: &Terms, subject: Term) -> bool {
        matches!(
            terms.shape(types, terms.find_root(subject)),
            Some(
                Shape::Primitive(_)
                    | Shape::Aggregate(..)
                    | Shape::Array(..)
                    | Shape::DependentArray(..)
                    | Shape::Slice(_)
            )
        )
    }

    fn select_caller_request(
        &mut self,
        (checker, terms): (&mut Checker<'_>, &mut Terms),
        (site, nesting, declaration): (Site, u32, DefId),
        (goal, assumptions): (&Goal, Option<&Assumptions>),
        scope: &mut HeaderScope<'_>,
        (application, caller_application, mut captured): (
            Option<Application>,
            Option<Application>,
            Option<regions::substitute::Substituter>,
        ),
        (inferred_assumption, quantified_parent, bound_receiver): (bool, bool, bool),
    ) -> Result<std::ops::ControlFlow<Option<(Selected, Term)>>> {
        if let Some(assumptions) = assumptions
            && (inferred_assumption
                || caller_application.is_some_and(|application| {
                    quantified_parent
                        || bound_receiver
                        || !assumptions
                            .subject_premises(checker, application.subject, goal.definition)
                            .is_empty()
                }))
        {
            let mut query = caller_application.map_or_else(
                || goal.clone(),
                |application| Goal::from_application(&checker.typed.types, application),
            );
            query.assumption_only = true;
            if scope.annotation.is_some() && quantified_parent {
                query.origin = Some(GoalOrigin::ProjectionAnnotation);
            } else if inferred_assumption {
                query.origin = Some(GoalOrigin::InferredProjection);
            }
            match self
                .proof
                .prove(checker, site, terms, assumptions, &query, None)?
            {
                Outcome::Proven(Evidence::Assumed(matched)) => {
                    let application = if let Some(application) = application {
                        application
                    } else {
                        let Some(application) = goal
                            .resolve(&mut checker.typed.types, terms)
                            .map_err(|failure| checker.error(site, failure.message()))?
                        else {
                            return Ok(std::ops::ControlFlow::Break(None));
                        };
                        application
                    };
                    let ty = Self::original(checker, declaration, matched);
                    let mut result = [ty];
                    if matches!(query.origin, Some(GoalOrigin::ProjectionAnnotation))
                        && let (Some(annotation), Some(unit), Some(premise)) = (
                            scope.annotation,
                            scope.unit.as_deref_mut(),
                            self.proof.annotation_premise(),
                        )
                    {
                        result[0] = self
                            .annotation_comparisons
                            .get_or_insert_with(Box::default)
                            .resolve(
                                checker,
                                unit,
                                assumptions,
                                (site, annotation, declaration),
                                premise,
                                ty,
                            )?;
                        let original = Self::original(checker, declaration, application);
                        checker
                            .typed
                            .retain_normalized_node(site, original, result[0]);
                    } else {
                        let caller_depth = if captured.is_some() { 0 } else { nesting };
                        assumptions.normalize_equations(
                            checker,
                            site,
                            &mut result,
                            caller_depth,
                        )?;
                    }
                    // Bounds on a family belong to its declaration in
                    // the caller's scope. Select the member there, before
                    // moving the result back inside the callback's binder.
                    let caller_member = bound_receiver && captured.is_some();
                    if caller_member {
                        let term = self.normalize_local_result(
                            checker,
                            site,
                            (Some(assumptions), scope.unit.as_deref_mut()),
                            (0, false),
                            result[0].into(),
                        )?;
                        result[0] = term.concrete().ok_or(Missing("normalized family member"))?;
                    }
                    let mut equalities = std::mem::take(&mut self.proof.equalities);
                    if let Some(substitute) = &mut captured {
                        use regions::substitute::shift;
                        result[0] = substitute.lift_free_regions(
                            &mut checker.typed.types,
                            result[0],
                            nesting,
                        );
                        for (left, right) in &mut equalities {
                            *left = shift(*left, nesting);
                            *right = shift(*right, nesting);
                        }
                    }
                    // A public bound can include an equality on this very
                    // result. Normalize it before the result reaches a method.
                    let receiver = checker.typed.types.get(application.subject);
                    let normalized = if !caller_member
                        && (bound_receiver || matches!(receiver, Shape::Opaque(..)))
                    {
                        self.normalize_local_result(
                            checker,
                            site,
                            (Some(assumptions), scope.unit.as_deref_mut()),
                            (nesting, false),
                            result[0].into(),
                        )?
                    } else {
                        result[0].into()
                    };
                    let selected = Selected::Assumed {
                        application,
                        equalities,
                        quantified_result: (checker.inspect_traits
                            && quantified_parent
                            && !assumptions.contains(matched))
                        .then_some(result[0]),
                    };
                    return Ok(std::ops::ControlFlow::Break(Some((selected, normalized))));
                }
                Outcome::Missing => {}
                _ => return Ok(std::ops::ControlFlow::Break(None)),
            }
        }
        Ok(std::ops::ControlFlow::Continue(()))
    }

    pub(super) fn substituted_callable(
        checker: &Checker<'_>,
        site: Site,
        inputs: ProjectionInputs,
    ) -> bool {
        checker.inspect_traits
            && inputs == ProjectionInputs::Infer
            && checker.references.get(&site).is_some_and(|&def| {
                checker.has_projected_signature(def)
                    && if checker.typed.traits.method_traits.contains_key(&def) {
                        matches!(checker.syntax(site), Syntax::Qualified(..))
                    } else if checker.inherent.methods.contains_key(&def) {
                        matches!(
                            checker.syntax(site),
                            Syntax::Path(..) | Syntax::Qualified(..)
                        )
                    } else {
                        true
                    }
            })
    }

    fn compatible_implementation(
        (proof, resolve_unbound_impls, assumptions): (&mut TraitProof, bool, Option<&Assumptions>),
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        (source, nesting): (Site, u32),
        goal: &Goal,
        escapes_binder: &mut bool,
    ) -> Result<Option<Implementation>> {
        let root = terms.root(goal.subject);
        if checker.metadata_work.is_some() {
            let shape = terms.shape(&checker.typed.types, root);
            // An operand can still determine the head. An incomplete index
            // cannot establish a unique implementation for an unknown Self.
            if shape.is_none()
                && !resolve_unbound_impls
                && checker.has_pending_impl_buckets(goal.definition)
            {
                return Ok(None);
            }
            checker.demand_impls_for_shape(source, goal.definition, shape)?;
        }
        let heads = Head::proof_heads(&checker.typed.types, terms, root);
        let heads = checker.refine_callable_heads(goal.definition, heads, root.concrete());
        let known_head = heads != [None, None];
        let blanket = (known_head && heads[0] != Some(Head::Parameter)).then_some(Head::Parameter);
        let buckets = heads
            .into_iter()
            .flatten()
            .chain(blanket)
            .map(Some)
            .chain((!known_head).then_some(None))
            .map(|head| (goal.definition, head));
        let traits = &checker.typed.traits;
        let indexed = if traits.coherent
            && (!goal.arguments.is_empty() || matches!(heads[0], Some(Head::Nominal(_))))
            && buckets.clone().any(|bucket| {
                traits.proof_candidates(bucket, false, ArgumentKey::OPEN.into())[0].len() > 4
            }) {
            let typed = &mut checker.typed;
            let nominal = nominal_term_arguments(&mut typed.types, terms, root);
            let arguments = if goal.arguments.is_empty() {
                None
            } else {
                goal.resolve_arguments(&mut typed.types, terms)
                    .map_err(|failure| checker.graph.type_diagnostic(source, failure.message()))?
                    .filter(|&arguments| exact_arguments(&typed.types, arguments))
            };
            let indexed = ArgumentKey::new(arguments, nominal);
            for bucket in buckets.clone() {
                typed.index_candidate_arguments(bucket, false, indexed);
            }
            indexed
        } else {
            ArgumentKey::OPEN
        };
        let graph = checker.graph;
        let positive = |implementation: Implementation| {
            !graph.policy_flag(implementation.owner, crate::names::api_policy::NEGATIVE)
        };
        let traits = &checker.typed.traits;
        let mut sole = None;
        let mut multiple = false;
        // Inspect just the first two positive headers. Keep this fixed-depth
        // probe independent of the ordered candidate path below.
        'scan: for bucket in buckets.clone() {
            for group in traits.proof_candidates(bucket, false, indexed.into()) {
                for &index in group {
                    let implementation = traits.implementations[index as usize];
                    if positive(implementation) && sole.replace(implementation).is_some() {
                        multiple = true;
                        break 'scan;
                    }
                }
            }
        }
        if !multiple {
            return Ok(sole);
        }
        let selected = {
            let mut selected = None;
            let mut confirmed = false;
            for bucket in buckets {
                let counts = checker
                    .typed
                    .traits
                    .proof_candidates(bucket, false, indexed.into())
                    .map(<[u32]>::len);
                let mut positions = [0; 4];
                while let Some(index) = checker.typed.traits.next_proof_candidate(
                    bucket,
                    false,
                    indexed.into(),
                    counts,
                    &mut positions,
                ) {
                    let implementation = checker.typed.traits.implementations[index as usize];
                    if !positive(implementation) {
                        continue;
                    }
                    match proof.projection_header(
                        checker,
                        source,
                        terms,
                        goal,
                        implementation,
                        ProjectionHeader {
                            nesting,
                            ..ProjectionHeader::default()
                        },
                    )? {
                        Err(Failure::EscapingTraitBinder) => {
                            *escapes_binder = true;
                            return Ok(None);
                        }
                        Err(Failure::Unresolved) => return Ok(None),
                        Err(_) => {}
                        Ok(_) => {
                            // The nominal or tuple head is considered before
                            // blanket implementations. If every alternative
                            // fails its predicates, the first header is still
                            // the only possible source of inference. Its own
                            // conditions can depend on that inference and are
                            // required again on the selected parent.
                            let Some(previous) = selected else {
                                selected = Some(implementation);
                                continue;
                            };
                            let Some(assumptions) = assumptions else {
                                return Ok(None);
                            };
                            if !proof.projection_candidate_viable(
                                checker,
                                source,
                                terms,
                                assumptions,
                                goal,
                                implementation,
                            )? {
                                continue;
                            }
                            if confirmed
                                || proof.projection_candidate_viable(
                                    checker,
                                    source,
                                    terms,
                                    assumptions,
                                    goal,
                                    previous,
                                )?
                            {
                                return Ok(None);
                            }
                            selected = Some(implementation);
                            confirmed = true;
                        }
                    }
                }
            }
            selected
        };
        Ok(selected)
    }

    fn select(
        &mut self,
        (checker, terms): (&mut Checker<'_>, &mut Terms),
        (source, nesting, declaration, inputs, escapes_binder): (
            Site,
            u32,
            DefId,
            ProjectionInputs,
            &mut bool,
        ),
        (goal, assumptions): (&Goal, Option<&Assumptions>),
        mut scope: HeaderScope<'_>,
        fixed: Option<Application>,
        aliases: Option<&mut regions::BodyAliases<'_>>,
    ) -> Result<Option<(SelectedImpl, Term)>> {
        if matches!(scope.kind, ProjectionScope::Opened)
            && matches!(checker.syntax(source), Syntax::Qualified(..))
            && terms.variable_class(terms.find_root(goal.subject)) == Some(Class::Any)
        {
            // A written projection can refine a constrained Self. A bare
            // hole supplies no receiver evidence for selecting an impl.
            return Ok(None);
        }
        checker.spend_trait_work(source)?;
        let open_lifetimes = nesting == 0
            && matches!(
                scope.kind,
                ProjectionScope::Opened | ProjectionScope::LifetimeField
            );
        let callable_header = scope.kind.is_callable();
        let result_contracts = checker.typed.traits.results()?;
        let header_receiver = callable_header
            && (checker.has_scoped_header_receiver(declaration)
                || matches!(scope.kind, ProjectionScope::InheritedCallable));
        let header_outlives = callable_header
            && scope.projected_source.is_none()
            && (!result_contracts.header_outlives(declaration).is_empty() || header_receiver);
        let direct_result_contract = header_outlives && (scope.caller_proves || header_receiver);
        let retain_equalities = checker.inspect_traits
            && (direct_result_contract
                || header_outlives
                    && goal
                        .subject
                        .concrete()
                        .is_some_and(|ty| checker.typed.types.has_regions(ty))
                || open_lifetimes
                    && goal.lifetimes != List::EMPTY
                    && (inputs == ProjectionInputs::Fixed
                        || result_contracts.has_result_contract(declaration)));
        let shape_only = fixed.is_none() && inputs == ProjectionInputs::Fixed;
        let request = ProjectionHeader {
            nesting,
            commit: true,
            retain_equalities,
            shape_only,
            witness: scope
                .unit
                .as_ref()
                .filter(|_| !shape_only)
                .map(|regions| regions.next),
            assumptions: None,
        };
        let cache_key = HeaderKey::for_selection(checker, goal, request, scope.kind, fixed);
        let Some((implementation, mut applied, mut equalities, alias)) = self.select_local_header(
            (checker, terms),
            (source, declaration, goal),
            request,
            (&mut scope, cache_key),
            (aliases, assumptions),
            escapes_binder,
        )?
        else {
            return Ok(None);
        };
        let owner = implementation.owner;
        let witness = request.witness.filter(|_| implementation.universals != 0);
        let mut regions = scope.unit;
        let resolved_alias = match alias {
            AliasSelection::CallerPremise(alias) | AliasSelection::Captured(alias) => Some(alias),
            _ => None,
        };
        if retain_equalities && inputs == ProjectionInputs::Infer {
            let results = checker.typed.traits.results()?;
            if !results.where_contract(declaration).is_empty() {
                Self::original(checker, declaration, implementation.application);
            }
        }
        let original = if let Some(alias) = resolved_alias {
            Some(alias.original)
        } else if scope.projected_source.is_some() {
            scope.projected_source
        } else if checker.inspect_traits && (inputs == ProjectionInputs::Infer || open_lifetimes) {
            // Keep the completed input identity before instantiating the
            // output shape. Checking the parent's premises can wait.
            let application = if let AliasSelection::Quantified(alias) = alias {
                Some(alias.application)
            } else if let Some(fixed) = fixed {
                Some(fixed)
            } else {
                goal.resolve(&mut checker.typed.types, terms)
                    .map_err(|failure| checker.error(source, failure.message()))?
            };
            application.map(|application| Self::original(checker, declaration, application))
        } else {
            None
        };
        let definition = checker
            .typed
            .traits
            .results()?
            .find_definition(owner, declaration)
            .ok_or_else(|| {
                checker.error(
                    source,
                    "implementation is missing a required associated type",
                )
            })?;
        let template = checker.complete_selected_type(source, definition)?;
        if let Some(unit) = regions.as_deref_mut() {
            self.retain_alias_result_opening(
                (checker, source, terms),
                unit,
                (scope.kind, alias),
                (template, original),
                implementation,
                &applied,
            )?;
        }
        let projected = checker.typed.types.contains_projection(template);
        let captured_comparison = if scope.signature_comparison == SignatureComparison::Captured
            && !projected
            && scope.projected_source.is_none()
            && let Some(unit) = regions.as_deref_mut()
        {
            self.retain_captured_header(
                checker,
                terms,
                (source, goal),
                (implementation, &mut applied, template),
                unit,
            )?
        } else {
            false
        };
        if captured_comparison {
            equalities.clear();
        }
        // The generic call will prove this exact parent, with the same
        // arguments, after inference. The scope-independent result can
        // consume the matched header without proving its premises twice.
        let caller_proves = captured_comparison
            || callable_header
                && scope.caller_proves
                && !projected
                && !checker.typed.types.has_regions(template);
        if let Some(regions) = regions.as_deref_mut()
            && witness.is_some()
            && !captured_comparison
        {
            // When the invocation owns the parent proof, no consumer needs
            // the private slots from this preliminary shape match.
            if !caller_proves {
                if nesting == 0 {
                    self.proof
                        .publish_witnesses(source, regions, &mut checker.typed.regions);
                } else {
                    self.proof.publish_scoped_witnesses(
                        source,
                        regions,
                        &mut checker.typed.regions,
                    );
                }
            }
            if callable_header
                && let Some(index) = scope.publish
                && original.is_some()
                && applied.lifetimes.iter().all(
                    |region| !matches!(region, Region::Bound { depth, .. } if *depth < nesting),
                )
            {
                self.retain_callable_result_header(
                    (checker, terms),
                    (source, declaration, goal),
                    regions,
                    (index, implementation, &applied, template),
                    (
                        projected,
                        header_outlives,
                        direct_result_contract,
                        caller_proves,
                    ),
                    (scope.result_input, scope.signature_comparison),
                )?;
            }
        }
        self.instantiate_selected_projection(
            (checker, terms),
            (source, nesting, inputs),
            (goal, assumptions),
            SelectedProjection {
                implementation,
                applied,
                equalities,
                alias,
                resolved_alias,
                original,
                template,
                projected,
                caller_proves,
            },
            (regions, witness),
            ProjectionOptions {
                shape_only,
                open_lifetimes,
                retain_equalities,
            },
        )
        .map(Some)
    }

    fn instantiate_selected_projection(
        &mut self,
        (checker, terms): (&mut Checker<'_>, &mut Terms),
        (source, nesting, inputs): (Site, u32, ProjectionInputs),
        (goal, assumptions): (&Goal, Option<&Assumptions>),
        SelectedProjection {
            implementation,
            mut applied,
            equalities,
            alias,
            resolved_alias,
            original,
            template,
            projected,
            caller_proves,
        }: SelectedProjection,
        (mut regions, witness): (Option<&mut RegionUnit>, Option<NonZeroU32>),
        ProjectionOptions {
            shape_only,
            open_lifetimes,
            retain_equalities,
        }: ProjectionOptions,
    ) -> Result<(SelectedImpl, Term)> {
        let owner = implementation.owner;
        let alias_reborrow = matches!(alias, AliasSelection::Reborrow);
        let proved_alias = matches!(alias, AliasSelection::CallerPremise(_));
        let open_result = alias_reborrow
            || !shape_only
                && open_lifetimes
                && Self::uses_impl_lifetimes(checker, implementation, template);
        let retain_opened_result = checker.inspect_traits
            && open_result
            && regions.is_some()
            && checker.typed.types.has_regions(template);
        let known = (projected || retain_opened_result)
            && complete_projection_arguments(checker, source, terms, &mut applied.arguments)?;
        let pending_result = (projected && !known).then_some(template);
        let mut selected = SelectedImpl {
            owner,
            original,
            pending_result,
            result_lifetimes: List::EMPTY,
            applied,
            equalities,
            caller_proves: caller_proves || proved_alias,
            alias_reborrow: alias_reborrow || proved_alias,
            separate_alias_input: false,
        };
        // Keep the matched substitutions for the result while giving the
        // parent premises their own impl slots. Opening does not depend on
        // whether the type and const arguments have finished inferring.
        let opened = if let Some(regions) = regions.as_deref_mut().filter(|_| open_result) {
            if alias_reborrow {
                self.retain_alias_header_matches(checker, goal, implementation, &selected.applied);
            }
            let opened = self.proof.open_projection_lifetimes(
                checker,
                source,
                &selected.applied.lifetimes,
                witness.ok_or(Missing("witness"))?,
                regions,
            )?;
            let subject = implementation.application.subject;
            let subject_has_regions = checker.typed.types.has_regions(subject);
            let retain_nominal = checker.inspect_traits
                && subject_has_regions
                && matches!(checker.typed.types.get(subject), Shape::Aggregate(..));
            if inputs == ProjectionInputs::Fixed && subject_has_regions {
                self.proof.instantiate(
                    (checker, source, terms),
                    implementation.application,
                    Some(owner),
                    &opened,
                    &selected.applied.arguments,
                )?;
            } else if retain_nominal {
                // Keep the opened Self separately from the result. Its
                // regions may survive only in the selected parent's proof.
                let subject = self.proof.rebase_projection_subject(
                    &mut checker.typed.types,
                    subject,
                    &opened,
                );
                substitute_type(
                    checker,
                    source,
                    terms,
                    subject,
                    Some(owner),
                    &[],
                    &selected.applied.arguments,
                )?;
            }
            if retain_equalities && (retain_nominal || inputs == ProjectionInputs::Fixed) {
                let trait_count = if inputs == ProjectionInputs::Fixed {
                    checker.typed.types.region_lists.get(goal.lifetimes).len()
                } else {
                    0
                };
                Self::order_header_equations(
                    &mut selected.equalities,
                    &mut self.proof.equalities,
                    trait_count,
                );
            }
            let matched = std::mem::replace(&mut selected.applied.lifetimes, opened);
            if retain_opened_result && known {
                Self::instantiate_result(
                    checker,
                    terms,
                    (source, nesting),
                    &selected,
                    template,
                    assumptions,
                )?;
            }
            Some(std::mem::replace(&mut selected.applied.lifetimes, matched))
        } else {
            None
        };
        let result = if let Some(alias) = resolved_alias {
            alias.result.into()
        } else if let Some(template) = pending_result {
            let preview = if checker.for_lowir {
                self.partial_projection_result(
                    checker,
                    (source, nesting),
                    terms,
                    assumptions,
                    &selected,
                    template,
                )?
            } else {
                None
            };
            preview.unwrap_or_else(|| terms.variable(Class::Any))
        } else {
            let result = Self::instantiate_result(
                checker,
                terms,
                (source, nesting),
                &selected,
                template,
                assumptions,
            )?;
            self.normalize_local_result(
                checker,
                source,
                (assumptions, regions),
                (nesting, false),
                result,
            )?
        };
        if let Some(opened) = opened {
            if pending_result.is_some() {
                selected.result_lifetimes = checker
                    .typed
                    .types
                    .region_lists
                    .intern(&selected.applied.lifetimes);
            }
            selected.applied.lifetimes = opened;
            if selected.equalities.is_empty() {
                selected.equalities = std::mem::take(&mut self.proof.equalities);
            } else {
                selected.equalities.append(&mut self.proof.equalities);
            }
        }
        Ok((selected, result))
    }

    fn retain_callable_result_header(
        &mut self,
        (checker, terms): (&mut Checker<'_>, &mut Terms),
        (source, declaration, goal): (Site, DefId, &Goal),
        regions: &mut RegionUnit,
        (index, implementation, applied, template): (u32, Implementation, &HeaderMatch, TypeId),
        (projected, header_outlives, direct_result_contract, caller_proves): (
            bool,
            bool,
            bool,
            bool,
        ),
        (result_input, comparison): (bool, SignatureComparison),
    ) -> Result<()> {
        let headers = self.callable_headers.get_or_insert_with(Box::default);
        let types = &checker.typed.types;
        let retain_result =
            !projected && types.has_regions(template) && !types.has_parameters(template);
        let early_result = retain_result && (!header_outlives || direct_result_contract);
        let early_header = early_result || result_input && !header_outlives;
        let inherited = caller_proves
            && headers.inherited.is_some_and(|row| {
                let (site, member, application, owner) = row;
                site == source
                    && member == declaration
                    && owner == implementation.owner
                    && goal.subject.concrete() == Some(application.subject)
                    && goal.lifetimes == application.lifetimes
                    && goal.arguments.iter().copied().eq(types
                        .arguments
                        .get(application.arguments)
                        .iter()
                        .copied())
            });
        if early_header && !inherited {
            // Form an independent result in the quantified header's
            // scope before coercions consume the result of the match.
            headers.quantify(
                (checker, source, terms),
                &mut self.proof,
                regions,
                implementation,
                (
                    &applied.arguments,
                    (comparison == SignatureComparison::Closed).then_some(goal.lifetimes),
                ),
            )?;
            if retain_result {
                self.proof.rebase_projection_subject(
                    &mut checker.typed.types,
                    template,
                    &headers.lifetimes,
                );
            }
        }
        if inherited {
            headers.inherited = None;
        } else if !early_header || direct_result_contract {
            headers.pending.push((
                index,
                implementation,
                early_result.then_some(template),
                comparison == SignatureComparison::Closed,
            ));
        }
        Ok(())
    }

    pub(in crate::names::types) fn retain_callable_headers(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        source: Site,
        regions: &mut RegionUnit,
    ) -> Result<()> {
        let Some(headers) = &mut self.callable_headers else {
            return Ok(());
        };
        // Publish the quantified header after retaining the original
        // projection graph. Only the invocation's trait proof can bind its
        // own witnesses to the caller.
        let mut pending = std::mem::take(&mut headers.pending);
        for (index, implementation, quantified_result, comparison) in pending.drain(..) {
            let request = &mut self.requests[index as usize];
            let Some(Selected::Implemented(selected)) = &mut request.selected else {
                unreachable!();
            };
            if quantified_result.is_none() {
                headers.quantify(
                    (checker, source, terms),
                    &mut self.proof,
                    regions,
                    implementation,
                    (
                        &selected.applied.arguments,
                        comparison.then_some(request.goal.lifetimes),
                    ),
                )?;
            }
            let results = checker.typed.traits.results()?;
            let inherited = matches!(request.scope, ProjectionScope::InheritedCallable);
            if request.projected_source.is_none()
                && (!results.header_outlives(request.declaration).is_empty()
                    || checker.has_scoped_header_receiver(request.declaration)
                    || inherited)
            {
                let start = regions.next;
                let opened = self.proof.open_projection_lifetimes(
                    checker,
                    source,
                    &selected.applied.lifetimes,
                    start,
                    regions,
                )?;
                self.proof.instantiate(
                    (checker, source, terms),
                    implementation.application,
                    Some(implementation.owner),
                    &opened,
                    &selected.applied.arguments,
                )?;
                if let Some(template) = quantified_result {
                    self.proof.rebase_projection_subject(
                        &mut checker.typed.types,
                        template,
                        &opened,
                    );
                }
                selected.equalities.append(&mut self.proof.equalities);
                if inherited {
                    // Only the result witness was opened. Complete the
                    // selected parent with separate impl slots at proof time.
                    continue;
                }
                if selected.pending_result.is_some() {
                    selected.result_lifetimes = checker
                        .typed
                        .types
                        .region_lists
                        .intern(&selected.applied.lifetimes);
                }
                selected.applied.lifetimes = opened;
            }
        }
        headers.pending = pending;
        Ok(())
    }

    fn order_header_equations(
        matched: &mut [(Region, Region)],
        opened: &mut [(Region, Region)],
        trait_count: usize,
    ) {
        // Publish trait inputs before the structural header equations.
        // The opened witnesses then follow their original input order
        // through Self and the other header arguments.
        if opened.len() > 1 && matched.len() <= 8 {
            opened.sort_by_key(|(region, _)| {
                matched
                    .iter()
                    .position(|(actual, _)| actual == region)
                    .unwrap_or(usize::MAX)
            });
        } else if opened.len() > 1 {
            let mut order =
                HashMap::with_capacity_and_hasher(matched.len(), crate::fasthash::Build);
            for (index, &(actual, _)) in matched.iter().enumerate() {
                order.entry(actual).or_insert(index);
            }
            opened.sort_by_key(|(region, _)| order.get(region).copied().unwrap_or(usize::MAX));
        }
        matched.rotate_right(trait_count);
    }

    fn match_projection_header(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        (source, goal): (Site, &Goal),
        mut request: ProjectionHeader,
        (cache_key, capture, assumptions, open_alias_member): (
            Option<HeaderKey>,
            Option<CaptureScope<'_, '_>>,
            Option<&Assumptions>,
            Option<DefId>,
        ),
        escapes_binder: &mut bool,
    ) -> Result<Option<ProjectionHeaderMatch>> {
        if let Some(last) = cache_key.and_then(|key| self.matched_header(key)) {
            let applied = HeaderMatch {
                arguments: Vec::new(),
                lifetimes: checker
                    .typed
                    .types
                    .region_lists
                    .get(last.lifetimes)
                    .to_vec(),
            };
            let matched = (last.implementation, applied, last.equalities.clone());
            self.proof.equalities.clear();
            return Ok(Some(matched));
        }
        let assumptions = assumptions.filter(|_| {
            let subject = terms.find_root(goal.subject);
            checker.for_lowir
                && !checker.inspect_traits
                && (subject.concrete().is_none()
                    && (checker.graph.has_source_sysroot()
                        || terms.is_aggregate_reference(&checker.typed.types, subject))
                    || !goal.arguments.is_empty()
                        && matches!(
                            terms.shape(&checker.typed.types, subject),
                            Some(Shape::Tuple(..) | Shape::Aggregate(..))
                        ))
        });
        let Some(implementation) = Self::compatible_implementation(
            (&mut self.proof, self.resolve_unbound_impls, assumptions),
            checker,
            terms,
            (source, request.nesting),
            goal,
            escapes_binder,
        )?
        else {
            return Ok(None);
        };
        if let Some(member) = open_alias_member
            && !Self::preview_open_alias(checker, implementation, member)?
        {
            return Ok(None);
        }
        request.witness = request.witness.filter(|_| implementation.universals != 0);
        let captured = if let Some(capture) = capture {
            self.match_captured_header(
                checker,
                terms,
                (source, goal),
                implementation,
                request,
                capture,
            )?
        } else {
            None
        };
        let applied = match if let Some(captured) = captured {
            Ok(captured)
        } else {
            self.proof
                .projection_header(checker, source, terms, goal, implementation, request)?
        } {
            Ok(applied) => applied,
            Err(failure) => {
                *escapes_binder = failure == Failure::EscapingTraitBinder;
                return Ok(None);
            }
        };
        let equalities = std::mem::take(&mut self.proof.equalities);
        if let Some(key) = cache_key
            && let Some(base) = request.witness
            && applied.arguments.is_empty()
            && applied
                .lifetimes
                .iter()
                .all(|region| !matches!(region, Region::Pending(id) if *id >= base))
        {
            // These inputs are already fixed in this body. Reuse only the
            // header equations that introduce no new inference variables.
            // Premises and independently opened witnesses stay per use.
            let lifetimes = checker.typed.types.region_lists.intern(&applied.lifetimes);
            let empty = || MatchedHeader {
                key,
                implementation,
                lifetimes,
                equalities: Vec::new(),
            };
            let stored: &mut MatchedHeader = match key {
                HeaderKey::Field(_) => self.field_header.get_or_insert_with(|| Box::new(empty())),
                HeaderKey::Callable(..) => {
                    let cache = self.callable_headers.get_or_insert_with(Box::default);
                    let index = cache.next;
                    cache.next ^= 1;
                    cache.matches[index].get_or_insert_with(empty)
                }
            };
            stored.update(key, implementation, lifetimes, &equalities);
        }
        Ok(Some((implementation, applied, equalities)))
    }

    fn matched_header(&self, key: HeaderKey) -> Option<&MatchedHeader> {
        match key {
            HeaderKey::Field(_) => self
                .field_header
                .as_deref()
                .filter(|header| header.key == key),
            HeaderKey::Callable(..) => self
                .callable_headers
                .as_ref()?
                .matches
                .iter()
                .flatten()
                .find(|header| header.key == key),
        }
    }

    fn uses_impl_lifetimes(
        checker: &Checker<'_>,
        implementation: Implementation,
        template: TypeId,
    ) -> bool {
        implementation.universals != 0
            && (checker.typed.types.has_regions(template)
                || checker.inspect_traits && {
                    // Executable proofs can consume a matched region directly
                    // when the result erases its lifetime. Inspection retains
                    // the impl-side slots of the premise itself.
                    checker
                        .owner_predicates(implementation.owner)
                        .iter()
                        .any(|&(_, predicate)| match predicate {
                            Predicate::Region(..) | Predicate::Type(..) | Predicate::ForAll(_) => {
                                true
                            }
                            Predicate::Trait(application) => {
                                application.has_regions(&checker.typed.types)
                            }
                            Predicate::ProjectionEq(left, right) => {
                                checker.typed.types.has_regions(left)
                                    || checker.typed.types.has_regions(right)
                            }
                            Predicate::Capability(ty, ..) | Predicate::WellFormed(ty) => {
                                checker.typed.types.has_regions(ty)
                            }
                        })
                })
    }

    fn original(checker: &mut Checker<'_>, member: DefId, application: Application) -> TypeId {
        checker.typed.types.intern(application.projection(member))
    }

    fn normalize_local_result(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        scope: (Option<&Assumptions>, Option<&mut RegionUnit>),
        (nesting, require_selection): (u32, bool),
        result: Term,
    ) -> Result<Term> {
        let ((Some(assumptions), Some(regions)), Some(ty)) = (scope, result.concrete()) else {
            return Ok(result);
        };
        if !checker.for_lowir || !checker.typed.types.contains_projection(ty) {
            return Ok(result);
        }
        // The selected member can itself name a projection with generic
        // inputs. Normalize it in the caller scope that checks its premises,
        // under the request's binders.
        let proof = self.result_proof.get_or_insert_with(Box::default);
        let witness = regions.next;
        let ty = proof.under_binders(nesting, |proof| {
            if require_selection {
                proof.normalize_required_projection(
                    checker,
                    source,
                    assumptions,
                    ty,
                    (witness, nesting),
                )
            } else {
                proof.normalize_required_type(
                    checker,
                    source,
                    assumptions,
                    ty,
                    (witness, None, nesting),
                )
            }
        })?;
        if nesting == 0 {
            proof.publish_witnesses(source, regions, &mut checker.typed.regions);
        } else {
            let bound = |region| matches!(region, Region::Bound { depth, .. } if depth < nesting);
            if proof
                .equalities
                .iter()
                .any(|&(a, b)| a != b && (bound(a) || bound(b)))
            {
                return Err(checker.error(source, OUTLIVES));
            }
            proof.publish_scoped_witnesses(source, regions, &mut checker.typed.regions);
        }
        checker.typed.regions.extend(
            proof
                .equalities
                .drain(..)
                .map(|(left, right)| RegionFact::equality(regions.root, source, left, right)),
        );
        checker.typed.contracts.uses.extend(proof.requirements.drain(..)
            .filter(|&predicate| !matches!(predicate, Predicate::Region(left, right) if left == right))
            .map(|predicate| (regions.root, source, predicate)));
        Ok(ty.into())
    }

    pub(in crate::names::types) fn record_projected_item(&mut self, item: Term, site: Site) {
        if let Some(uses) = &mut self.uses
            && uses.deferred_calls.contains_key(&site)
        {
            uses.projected_items.insert(item, site);
        }
    }

    pub(in crate::names::types) fn has_projected_items(&self) -> bool {
        self.uses
            .as_ref()
            .is_some_and(|uses| !uses.projected_items.is_empty() && !uses.deferred_calls.is_empty())
    }

    pub(in crate::names::types) fn projected_item_site(&self, item: Term) -> Option<Site> {
        let uses = self.uses.as_ref()?;
        let site = *uses.projected_items.get(&item)?;
        uses.deferred_calls.contains_key(&site).then_some(site)
    }

    pub(in crate::names::types) fn has_call_projections(&self, site: Site) -> bool {
        self.uses
            .as_ref()
            .is_some_and(|uses| uses.deferred_calls.contains_key(&site))
    }

    pub(in crate::names::types) fn call_result_needs_input_proof(
        &self,
        types: &Types,
        terms: &Terms,
        site: Site,
        open_result: bool,
    ) -> bool {
        let Some(call) = self
            .uses
            .as_ref()
            .and_then(|uses| uses.deferred_calls.get(&site))
        else {
            return false;
        };
        open_result
            || std::iter::once(call.first)
                .chain(call.rest.iter().copied())
                .any(|index| {
                    let request = &self.requests[index as usize];
                    let subject = terms.find_root(request.goal.subject);
                    if request.selected.is_some() {
                        return false;
                    }
                    if subject.concrete().is_some() {
                        // A known tuple shape can hide open projected
                        // fields. Let the receiver's premises determine
                        // the trait arguments before splitting the tuple.
                        return !call.rest.is_empty() && request.goal.arguments.iter().any(|arg|
                            matches!(*arg, Argument::Type(ty) if terms.find_root(ty).concrete().is_none()));
                    }
                    // SliceIndex can depend on a numeric input directly (1)
                    // or through a range (1..). Prove it before a later argument
                    // like unwrap_or(&[]) constrains the projected element type.
                    let numeric = |ty| {
                        matches!(
                            terms.variable_class(ty),
                            Some(Class::Integer | Class::Float)
                        )
                    };
                    if let Some(Shape::Aggregate(_, _, _, args)) = terms.shape(types, subject) {
                        return terms.item_arguments(types, subject, args).iter().any(
                            |arg| matches!(*arg, Argument::Type(t) if numeric(terms.find_root(t))),
                        );
                    }
                    numeric(subject)
                })
    }

    // A field of a collected item can be the first use that needs
    // the shape of a mapped result. The collection's element variable
    // may have become the representative after the map was selected.
    pub(in crate::names::types) fn field_projection(
        &self,
        terms: &Terms,
        owner: Term,
        end: usize,
    ) -> Option<usize> {
        self.requests[..end].iter().rposition(|request| {
            matches!(request.selected, Some(Selected::Implemented(_)))
                && terms.find_root(request.result) == owner
        })
    }

    pub(in crate::names::types) fn take_call_projections(
        &mut self,
        site: Site,
    ) -> Option<impl Iterator<Item = u32> + use<>> {
        let call = self.uses.as_mut()?.deferred_calls.remove(&site)?;
        Some(std::iter::once(call.first).chain(call.rest))
    }

    pub(in crate::names::types) fn call_projection_subject(
        &self,
        types: &mut Types,
        terms: &mut Terms,
        index: u32,
    ) -> std::result::Result<Option<(TypeId, u32)>, Failure> {
        let request = &self.requests[index as usize];
        if request.selected.is_some() {
            return Ok(None);
        }
        Ok(terms
            .finish_known(types, request.goal.subject)?
            .map(|ty| (ty, request.nesting)))
    }

    pub(in crate::names::types) fn is_iterator_result(&self, graph: &Graph, index: u32) -> bool {
        let definition = self.requests[index as usize].goal.definition;
        graph.role(crate::names::source_bindings::Role::Iterator) == Some(definition)
            || graph.iteration_trait(definition).is_some()
    }

    pub(in crate::names::types) fn advance_call_result(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        assumptions: &Assumptions,
        regions: &mut RegionUnit,
        (index, eager, preview_selected): (u32, bool, bool),
        closure_source: &dyn Fn(ClosureId) -> Option<Site>,
    ) -> Result<Option<ProjectionProof>> {
        let request = &self.requests[index as usize];
        let executable = checker.for_lowir && !checker.inspect_traits;
        let known_inputs = executable
            && (request.selected.is_none()
                || Self::needs_result_proof(
                    &checker.typed.types,
                    terms,
                    request.selected.as_ref(),
                    request.result,
                ))
            && request
                .goal
                .resolve(&mut checker.typed.types, terms)
                .map_err(|failure| checker.error(request.site, failure.message()))?
                .is_some();
        // A known Self head can reveal the result shape while a trait
        // argument still contains inference variables. Fixed inputs use
        // the header probe that preserves the caller's bindings.
        let ready_receiver = !eager
            && !known_inputs
            && executable
            && request.selected.is_none()
            && match request.inputs {
                ProjectionInputs::Infer => terms
                    .shape(&checker.typed.types, terms.find_root(request.goal.subject))
                    .is_some(),
                ProjectionInputs::Fixed => {
                    Self::fixed_projection_head(&checker.typed.types, terms, request.goal.subject)
                }
            };
        // An equation also needs the result shape of a header that is
        // already selected but still has open inputs. Preview its inferred
        // arguments before the equation relates the two results.
        let preview = preview_selected
            && executable
            && request.nesting <= 1
            && Self::needs_result_proof(
                &checker.typed.types,
                terms,
                request.selected.as_ref(),
                request.result,
            );
        if !eager && !known_inputs && !ready_receiver && !preview {
            return Ok(None);
        }
        let mut requests = std::mem::take(&mut self.requests);
        let request = &mut requests[index as usize];
        let result = (|| {
            self.select_pending_request(checker, terms, assumptions, request, regions)?;
            if !known_inputs
                && executable
                && request.nesting <= 1
                && Self::needs_result_proof(
                    &checker.typed.types,
                    terms,
                    request.selected.as_ref(),
                    request.result,
                )
                && let Some(Selected::Implemented(selected)) = &request.selected
            {
                let closure_argument =
                    Self::has_closure_argument(&checker.typed.types, terms, &selected.applied);
                Self::preview_inferred_result(
                    checker,
                    terms,
                    assumptions,
                    (request.site, request.nesting),
                    (selected.owner, &selected.applied),
                    (request.result, closure_argument),
                )?;
            }
            if known_inputs
                && !checker.inspect_traits
                && Self::needs_result_proof(
                    &checker.typed.types,
                    terms,
                    request.selected.as_ref(),
                    request.result,
                )
                && let Some(proof) = self.complete(
                    checker,
                    terms,
                    assumptions,
                    request,
                    regions,
                    closure_source,
                )?
            {
                // Inputs determine the implementation. Its premises can
                // now infer the remaining arguments used by the result.
                request.selected = Some(Selected::Published);
                return Ok(Some(proof));
            }
            Ok(None)
        })();
        self.requests = requests;
        result
    }

    fn select_pending_request(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        assumptions: &Assumptions,
        request: &mut Request,
        regions: &mut RegionUnit,
    ) -> Result<bool> {
        if request.selected.is_some() {
            return Ok(false);
        }
        let Some((mut selected, result)) = self.select_request(
            (checker, terms),
            Some(assumptions),
            (
                request.site,
                request.nesting,
                request.declaration,
                request.inputs,
                &mut request.lifetimes.escapes_binder,
            ),
            &request.goal,
            HeaderScope {
                unit: (!matches!(request.scope, ProjectionScope::Unscoped)).then_some(regions),
                kind: request.scope,
                publish: None,
                caller_proves: request.caller_proves,
                projected_source: request.projected_source,
                result_input: false,
                annotation: None,
                signature_comparison: SignatureComparison::None,
            },
            None,
        )?
        else {
            return Ok(false);
        };
        let result =
            Self::separate_alias_input(terms, request.scope, &request.goal, &mut selected, result);
        let sites = self.sites(request)?;
        if let Err(failure) = terms.relate(
            &checker.typed.types,
            result,
            request.result,
            Relation::Equal,
            true,
        ) {
            let compared = terms
                .find_root(result)
                .concrete()
                .zip(terms.find_root(request.result).concrete());
            let types = &checker.typed.types;
            // A callable premise can constrain the result before its
            // receiver is known. Once selection completes, both spellings
            // of the result must denote the same type in this body.
            let equal = if failure == Failure::Mismatch
                && checker.graph.has_source_sysroot()
                && let Some((left, right)) = compared.filter(|&(left, right)| {
                    [left, right]
                        .into_iter()
                        .all(|ty| types.contains_projection(ty) && !types.has_regions(ty))
                }) {
                self.proof.check_projection_equality(
                    checker,
                    request.site,
                    assumptions,
                    (left, right),
                    None,
                )? && self.proof.equalities.is_empty()
                    && self.proof.requirements.is_empty()
            } else {
                false
            };
            if !equal {
                let source = sites.initializer.unwrap_or(request.site);
                let diagnostic = if checker.for_lowir
                    && failure == Failure::Mismatch
                    && matches!(
                        checker.syntax(source),
                        Syntax::Path(..) | Syntax::Qualified(..)
                    ) {
                    regions::tail_call_operand(checker.graph, regions.root, source)
                        .unwrap_or(source)
                } else {
                    source
                };
                return Err(checker.error(diagnostic, failure.message()));
            }
        }
        let equalities = match &mut selected {
            Selected::Known(_) | Selected::PendingBuiltin | Selected::Published => None,
            Selected::Assumed { equalities, .. } => Some(equalities),
            Selected::Implemented(selection) => Some(&mut selection.equalities),
        };
        if let Some(equalities) = equalities {
            equalities.extend(terms.region_pairs.iter().copied());
        }
        request.selected = Some(selected);
        Ok(true)
    }

    pub(in crate::names::types) fn finish(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        assumptions: &mut Assumptions,
        regions: &mut RegionUnit,
        (stalled, closure_source, pause_for_children): (
            &mut Option<StalledProjection>,
            &dyn Fn(ClosureId) -> Option<Site>,
            bool,
        ),
    ) -> Result<Vec<ProjectionProof>> {
        let mut completed = self.take_family_proofs();
        let mut pending = std::mem::take(&mut self.requests);
        let mut retry = Vec::new();
        let mut defaulted = false;
        let mut retried_partial = false;
        while !pending.is_empty() || self.has_pending_families() {
            let mut progress =
                self.complete_families(checker, terms, assumptions, regions, &mut completed)?;
            let mut partial = false;
            for mut request in pending.drain(..) {
                if matches!(request.selected, Some(Selected::Published)) {
                    continue;
                }
                if checker.for_lowir && request.selected.is_none() {
                    progress |=
                        Self::prepare_opaque_projection(checker, terms, assumptions, &request)?;
                }
                progress |= self.select_pending_request(
                    checker,
                    terms,
                    assumptions,
                    &mut request,
                    regions,
                )?;
                if let Some(mut proof) = self.complete(
                    checker,
                    terms,
                    assumptions,
                    &mut request,
                    regions,
                    closure_source,
                )? {
                    Self::retain_lifetime_field_inputs(&checker.typed.types, &request, &mut proof);
                    completed.push(proof);
                    progress = true;
                } else {
                    partial |= request.selected.is_some();
                    retry.push(request);
                }
            }
            std::mem::swap(&mut pending, &mut retry);
            if pending.is_empty() && !self.has_pending_families() {
                break;
            }
            if progress || partial && !retried_partial {
                retried_partial = !progress;
                continue;
            }
            if !self.resolve_unbound_impls
                && checker.metadata_work.is_some()
                && pending.iter().any(|request| {
                    let subject = terms.root(request.goal.subject);
                    terms.shape(&checker.typed.types, subject).is_none()
                        && checker.has_pending_impl_buckets(request.goal.definition)
                })
            {
                self.resolve_unbound_impls = true;
                continue;
            }
            // A map's Item equation can supply the outer constructor
            // of a parked callback result. Let the child fill its open
            // arguments once, before defaulting or reporting ambiguity.
            if pause_for_children && !pending.is_empty() {
                self.requests = pending;
                return Ok(completed);
            }
            if defaulted {
                if let Some(site) = self.unresolved_family() {
                    return Err(checker.error(site, UNRESOLVED));
                }
                let first = &pending[0];
                let ready = first
                    .goal
                    .resolve(&mut checker.typed.types, terms)
                    .map_err(|failure| checker.error(first.site, failure.message()))?
                    .is_some();
                if first.lifetimes.escapes_binder {
                    return Err(checker.error(first.site, Failure::EscapingTraitBinder.message()));
                }
                if checker.for_lowir && !ready {
                    // The body can trace these terms back to a suspended child.
                    *stalled = Some((first.site, first.goal.clone(), first.result));
                }
                let sites = self.sites(first)?;
                return Err(match (ready, first.selected.is_some()) {
                    (true, true) if checker.graph.def(first.goal.definition).site.is_some() => {
                        sites.unresolved(checker, first.site, UNSATISFIED)
                    }
                    (true, _) => sites.unresolved(
                        checker,
                        first.site,
                        "associated type requires an unambiguous validated implementation",
                    ),
                    (false, _) => sites.unresolved(checker, first.site, UNRESOLVED),
                });
            }
            defaulted = true;
            self.default_family_inputs(checker, terms)?;
            for request in &pending {
                Self::default_goal_inputs(checker, terms, request.site, &request.goal, &[])?;
            }
        }
        self.resolve_unbound_impls = false;
        // Publish the alias application with the body inference terms that
        // established it, before deferred callables consume its components.
        for (site, term) in self.alias_applications.drain(..) {
            terms
                .finish_known(&mut checker.typed.types, term)
                .map_err(|failure| checker.error(site, failure.message()))?;
        }
        self.requests = if pending.capacity() >= retry.capacity() {
            pending
        } else {
            retry
        };
        if let Some(comparisons) = &mut self.annotation_comparisons {
            comparisons.finish(checker, regions)?;
        }
        self.check_callable_families(checker, terms, &mut completed)?;
        Ok(completed)
    }

    fn complete(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        assumptions: &Assumptions,
        request: &mut Request,
        regions: &mut RegionUnit,
        closure_source: &dyn Fn(ClosureId) -> Option<Site>,
    ) -> Result<Option<ProjectionProof>> {
        let sites = self.sites(request)?;
        if matches!(request.selected, Some(Selected::PendingBuiltin)) {
            let Some(application) = request
                .goal
                .resolve(&mut checker.typed.types, terms)
                .map_err(|failure| checker.error(request.site, failure.message()))?
            else {
                return Ok(None);
            };
            request.selected = Some(Selected::Known(application));
        }
        let selected = match &mut request.selected {
            None => return Ok(None),
            Some(Selected::Known(application)) => {
                return Ok(Some(ProjectionProof {
                    site: request.site,
                    operand: sites.operand,
                    nesting: request.nesting,
                    application: *application,
                    family_arguments: List::EMPTY,
                    family_scope: None,
                    family_requirements: 0..0,
                    equalities: Vec::new(),
                    requirements: Vec::new(),
                }));
            }
            Some(Selected::Assumed {
                application,
                equalities,
                quantified_result,
            }) => {
                if request.written
                    && let Some(result) = *quantified_result
                {
                    let original = Self::original(checker, request.declaration, *application);
                    checker
                        .typed
                        .retain_normalized_node(request.site, original, result);
                }
                return Ok(Some(ProjectionProof {
                    site: request.site,
                    operand: sites.operand,
                    nesting: request.nesting,
                    application: *application,
                    family_arguments: List::EMPTY,
                    family_scope: None,
                    family_requirements: 0..0,
                    equalities: std::mem::take(equalities),
                    requirements: Vec::new(),
                }));
            }
            Some(Selected::Implemented(selected)) => selected,
            Some(Selected::PendingBuiltin | Selected::Published) => unreachable!(),
        };
        let site = request.site;
        if selected.separate_alias_input {
            Self::refine_alias_input(
                checker,
                terms,
                (sites.initializer.unwrap_or(site), request.nesting),
                (request.goal.subject, request.result),
            )?;
        }
        let mut application = match selected.original {
            Some(original) if request.projected_source.is_none() => {
                Some(checker.projection_goal(original).1)
            }
            _ => request
                .goal
                .resolve(&mut checker.typed.types, terms)
                .map_err(|failure| checker.error(site, failure.message()))?,
        };
        if !self.prove_projection_parent(
            (checker, terms),
            assumptions,
            regions,
            (selected, application),
            (request.scope, request.nesting),
            (site, sites, closure_source),
        )? {
            return Ok(None);
        }
        if application.is_none() {
            application = request
                .goal
                .resolve(&mut checker.typed.types, terms)
                .map_err(|failure| checker.error(site, failure.message()))?;
        }
        let Some(application) = application else {
            return Ok(None);
        };
        let inherited = matches!(request.scope, ProjectionScope::InheritedCallable);
        if (selected.pending_result.is_some() || inherited)
            && !complete_projection_arguments(
                checker,
                site,
                terms,
                &mut selected.applied.arguments,
            )?
        {
            return if inherited {
                Err(sites.unresolved(checker, site, UNSATISFIED))
            } else {
                Ok(None)
            };
        }
        let mut equalities = std::mem::take(&mut selected.equalities);
        equalities.append(&mut self.proof.equalities);
        if selected.separate_alias_input {
            Self::check_alias_input(
                checker,
                terms,
                (sites.initializer.unwrap_or(site), request.nesting),
                (application.subject, request.result),
                &mut equalities,
            )?;
        }
        if inherited {
            let lifetimes = self.proof.open_projection_lifetimes(
                checker,
                site,
                &selected.applied.lifetimes,
                regions.next,
                regions,
            )?;
            equalities.append(&mut self.proof.equalities);
            let typed = &mut checker.typed;
            let lifetimes = typed.types.region_lists.intern(&lifetimes);
            let arguments = typed.types.arguments.intern(&selected.applied.arguments);
            typed
                .traits
                .uses
                .push((site, selected.owner, lifetimes, arguments));
        }
        self.complete_pending_projection_result(
            (checker, terms),
            assumptions,
            regions,
            selected,
            (site, request.nesting, request.result, sites.initializer),
            &mut equalities,
        )?;
        let within_binder =
            |region| matches!(region, Region::Bound { depth, .. } if depth < request.nesting);
        if equalities
            .iter()
            .any(|&(a, b)| a != b && (within_binder(a) || within_binder(b)))
        {
            return Err(checker.error(site, OUTLIVES));
        }
        if request.scope.is_callable() && request.projected_source.is_none() {
            self.retain_header_outlives(
                checker,
                terms,
                request.declaration,
                request.result,
                application,
                site,
            )?;
        }
        if checker.inspect_traits && (request.written || request.inputs == ProjectionInputs::Infer)
        {
            // Inference through an alias still completes a projection
            // application. Only an explicitly written projection owns a
            // normalized-node row.
            let original = selected
                .original
                .unwrap_or_else(|| Self::original(checker, request.declaration, application));
            if request.written
                && let Some(result) = terms
                    .finish_known(&mut checker.typed.types, request.result)
                    .map_err(|failure| checker.error(site, failure.message()))?
            {
                checker.typed.retain_normalized_node(site, original, result);
            }
        }
        Ok(Some(ProjectionProof {
            site,
            operand: sites.operand,
            nesting: request.nesting,
            application,
            family_arguments: List::EMPTY,
            family_scope: None,
            family_requirements: 0..0,
            equalities,
            requirements: std::mem::take(&mut self.proof.requirements),
        }))
    }

    fn prove_projection_parent(
        &mut self,
        (checker, terms): (&mut Checker<'_>, &mut Terms),
        assumptions: &Assumptions,
        regions: &mut RegionUnit,
        (selected, application): (&mut SelectedImpl, Option<Application>),
        (scope, nesting): (ProjectionScope, u32),
        (site, sites, closure_source): (Site, UseSites, &dyn Fn(ClosureId) -> Option<Site>),
    ) -> Result<bool> {
        let key = application
            .filter(|application| {
                checker.status.aggregate_properties_ready
                    && selected.applied.lifetimes.is_empty()
                    && selected.equalities.is_empty()
                    && checker.closed_trait(*application)
                    && selected
                        .applied
                        .arguments
                        .iter()
                        .all(|argument| match *argument {
                            Argument::Type(ty) => terms.root(ty).concrete().is_some(),
                            Argument::Const(value) => {
                                !matches!(terms.const_root(value), ConstArgument::Infer(_))
                            }
                        })
            })
            .map(|application| (application, selected.owner));
        // Local requests share an immutable caller environment. A completed
        // parent with no region effects can serve distinct member demands.
        if selected.caller_proves || key.is_some_and(|key| self.proven.contains(&key)) {
            self.proof.requirements.clear();
            self.proof.equalities.clear();
        } else {
            checker.spend_trait_work(site)?;
            // Other terms and projection requests can allocate body regions
            // between selecting this header and completing its premises.
            let witness = (!matches!(scope, ProjectionScope::Unscoped)).then_some(regions.next);
            let status = self.proof.complete_projection_header(
                (checker, site, terms),
                assumptions,
                selected.owner,
                &mut selected.applied,
                (witness, nesting),
            )?;
            if nesting == 0 {
                self.proof
                    .publish_witnesses(site, regions, &mut checker.typed.regions);
            } else {
                self.proof
                    .publish_scoped_witnesses(site, regions, &mut checker.typed.regions);
            }
            match status {
                Conditions::Complete => {}
                Conditions::Pending => return Ok(false),
                Conditions::Rejected(Some(failure))
                    if failure.requires_sized() && matches!(scope, ProjectionScope::Alias) =>
                {
                    let message = alias_size_failure(checker, site, application);
                    return Err(sites.unresolved(checker, site, message));
                }
                Conditions::RejectedClosure {
                    closure,
                    lifetime: true,
                } if checker.for_lowir => {
                    let source = closure_source(closure)
                        .or_else(|| {
                            checker
                                .typed
                                .closure_body(closure.symbol())
                                .map(|body| body.source)
                        })
                        .unwrap_or(site);
                    return Err(checker.error(source, OUTLIVES));
                }
                Conditions::RejectedClosure { .. } if checker.for_lowir => {
                    return Err(sites.unresolved(checker, site, MISSING_VALIDATED_IMPLEMENTATION));
                }
                _ => {
                    let message = if checker.graph.def(selected.owner).site.is_none() {
                        MISSING_VALIDATED_IMPLEMENTATION
                    } else {
                        UNSATISFIED
                    };
                    return Err(sites.unresolved(checker, site, message));
                }
            }
            if let Some(key) = key
                && self.proof.requirements.is_empty()
                && self.proof.equalities.is_empty()
                && witness.is_none_or(|witness| witness == regions.next)
            {
                self.proven.insert(key);
            }
        }
        Ok(true)
    }

    fn complete_pending_projection_result(
        &mut self,
        (checker, terms): (&mut Checker<'_>, &mut Terms),
        assumptions: &Assumptions,
        regions: &mut RegionUnit,
        selected: &mut SelectedImpl,
        (site, nesting, expected, initializer): (Site, u32, Term, Option<Site>),
        equalities: &mut Vec<(Region, Region)>,
    ) -> Result<()> {
        if let Some(template) = selected.pending_result.take() {
            if selected.result_lifetimes != List::EMPTY {
                // The completed parent consumed the opened regions. The
                // coercion still uses the lifetimes from the original match.
                selected.applied.lifetimes.clear();
                selected.applied.lifetimes.extend_from_slice(
                    checker
                        .typed
                        .types
                        .region_lists
                        .get(selected.result_lifetimes),
                );
            }
            let result = Self::instantiate_result(
                checker,
                terms,
                (site, nesting),
                selected,
                template,
                Some(assumptions),
            )?;
            let result = self.normalize_local_result(
                checker,
                site,
                (Some(assumptions), Some(regions)),
                (nesting, false),
                result,
            )?;
            terms
                .relate(
                    &checker.typed.types,
                    result,
                    expected,
                    Relation::Equal,
                    true,
                )
                .map_err(|failure| checker.error(initializer.unwrap_or(site), failure.message()))?;
            equalities.extend(terms.region_pairs.iter().copied());
        }
        Ok(())
    }

    fn retain_header_outlives(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        member: DefId,
        result: Term,
        application: Application,
        source: Site,
    ) -> Result<()> {
        let results = checker.typed.traits.results()?;
        let requirements = results.header_outlives(member);
        if requirements.is_empty() {
            return Ok(());
        }
        let Some(result) = terms
            .finish_known(&mut checker.typed.types, result)
            .map_err(|failure| checker.error(source, failure.message()))?
        else {
            return Ok(());
        };
        let lifetimes = checker.typed.types.region_lists.get(application.lifetimes);
        self.proof.requirements.extend(
            requirements
                .iter()
                .map(|&region| Predicate::Type(result, replace_region(region, lifetimes))),
        );
        Ok(())
    }
}

fn pending_integer_range(
    graph: &Graph,
    types: &Types,
    terms: &mut Terms,
    subject: Term,
) -> Option<Term> {
    let (range, _) = graph.range.as_deref()?;
    let root = terms.root(subject);
    let Shape::Aggregate(def, _, _, args) = terms.shape(types, root)? else {
        return None;
    };
    if root.concrete().is_some() || def != range.definition {
        return None;
    }
    let [Argument::Type(element)] = *terms.deferred_arguments(args) else {
        return None;
    };
    let element = terms.root(element);
    (terms.variable_class(element) == Some(Class::Integer)).then_some(element)
}
