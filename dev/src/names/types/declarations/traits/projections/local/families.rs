use super::super::super::families::ScopedFamilySubstitution;
use super::{
    Application, Argument, Assumptions, BodyProjections, Checker, Class, DefId, Evidence, Failure,
    Goal, HashMap, List, LocalProjections, MISSING_VALIDATED_IMPLEMENTATION, Missing, NonZeroU32,
    Outcome, Predicate, ProjectionProof, Region, RegionFact, RegionOrigin, RegionUnit, Relation,
    Result, Shape, Site, Syntax, Term, Terms, TraitProof, TypeId, TypedCrate, regions, table_slot,
};
use crate::names::types::FactResult;
use crate::names::types::declarations::generics::rebase_callable_goal;
use crate::names::types::declarations::generics::substitute::DeferredFamily;

mod binder_scope;

pub(in crate::names::types::declarations::traits) struct Demand {
    pub(in crate::names::types::declarations::traits) site: Site,
    pub(in crate::names::types::declarations::traits) nesting: u32,
    pub(in crate::names::types::declarations::traits) member: DefId,
    pub(in crate::names::types::declarations::traits) goal: Goal,
    pub(in crate::names::types::declarations::traits) family: Box<DeferredFamily>,
    // A direct written application has no callable template.
    pub(in crate::names::types::declarations::traits) template: Option<TypeId>,
    pub(in crate::names::types::declarations::traits) scope: Option<NonZeroU32>,
}

struct Pending {
    demand: Demand,
    result: Term,
    previous: Option<NonZeroU32>,
}

#[derive(Default)]
pub(super) struct BorrowedResults {
    callables: HashMap<Site, BorrowedCallable>,
    substitute: regions::substitute::Substituter,
    bound: Vec<Option<NonZeroU32>>,
    slots: Vec<u32>,
    arguments: Vec<Region>,
    scoped: Option<Box<ScopedFamilySubstitution>>,
}

enum BorrowedCallable {
    Path,
    Preopened,
    Method(BorrowedMethod),
    Assumed(TypeId, Application),
}

struct BorrowedMethod {
    member: DefId,
    application: Application,
    pending: Option<TypeId>,
    binders: u32,
    family: List,
    invocation: List,
}

#[derive(Default)]
pub(super) struct Requests {
    waiting: Vec<Option<Pending>>,
    waiting_sites: HashMap<Site, NonZeroU32>,
    input_slots: HashMap<Site, std::ops::Range<usize>>,
    ready: Vec<usize>,
    completed: Vec<ProjectionProof>,
    scopes: Vec<binder_scope::Scope>,
    inputs: Vec<Term>,
}

impl Requests {
    pub(super) fn recycle(&mut self, completed: Vec<ProjectionProof>) {
        fn clear<T>(buffer: &mut Vec<T>) {
            if buffer.capacity() <= 64 {
                buffer.clear();
            } else {
                *buffer = Vec::new();
            }
        }

        self.completed = completed;
        clear(&mut self.completed);
        clear(&mut self.waiting);
        self.input_slots.clear();
        if self.waiting_sites.capacity() <= 64 {
            self.waiting_sites.clear();
        } else {
            self.waiting_sites = HashMap::default();
        }
        clear(&mut self.ready);
        clear(&mut self.scopes);
        clear(&mut self.inputs);
    }
}

impl LocalProjections {
    pub(in crate::names::types) fn take_ready_family_invocation(
        &mut self,
        site: Site,
    ) -> Option<ProjectionProof> {
        let completed = &mut self.families.as_mut()?.completed;
        if completed
            .last()
            .is_some_and(|proof| proof.site == site && proof.nesting == 0)
        {
            completed.pop()
        } else {
            None
        }
    }

    pub(in crate::names::types) fn preopen_family_call(&mut self, site: Site) {
        self.borrowed_family_results
            .get_or_insert_with(Box::default)
            .callables
            .insert(site, BorrowedCallable::Preopened);
    }

    pub(in crate::names::types) fn preopened_family_call(&self, site: Site) -> bool {
        self.borrowed_family_results.as_ref().is_some_and(|work| {
            matches!(work.callables.get(&site), Some(BorrowedCallable::Preopened))
        })
    }

    pub(in crate::names::types) fn open_assumed_family_call(
        &mut self,
        source: Site,
        call: Site,
    ) -> bool {
        let Some(work) = &mut self.borrowed_family_results else {
            return false;
        };
        if !matches!(
            work.callables.get(&source),
            Some(BorrowedCallable::Assumed(..))
        ) {
            return false;
        }
        if source != call
            && let Some(proof) = work.callables.remove(&source)
        {
            work.callables.insert(call, proof);
        }
        true
    }

    pub(in crate::names::types::declarations::traits) fn lower_family(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        assumptions: &Assumptions,
        regions: &mut RegionUnit,
        demand: Demand,
    ) -> Result<Term> {
        if let Some((ty, proof)) =
            self.prove_family(checker, terms, assumptions, regions, (&demand, true))?
        {
            if let Some(proof) = proof {
                self.families
                    .get_or_insert_with(Box::default)
                    .completed
                    .push(proof);
            }
            return Ok(ty.into());
        }
        let result = terms.variable(Class::Any);
        let work = self.families.get_or_insert_with(Box::default);
        // A callback can determine a type argument of a result such as
        // P::Mapped<T>. Revisit that application at the call boundary,
        // before a subsequent index or field access needs its layout.
        let callable_invocation = checker.for_lowir
            && demand.nesting == 0
            && demand.template.is_some_and(|template| {
                !demand.family.arguments.is_empty() || checker.borrowed_family_projection(template)
            });
        let previous = if checker.inspect_generics || callable_invocation {
            let slot = table_slot(u32::try_from(work.waiting.len())?)?;
            work.waiting_sites.insert(demand.site, slot)
        } else {
            None
        };
        if demand.template.is_some() && demand.nesting <= 1 && !demand.family.arguments.is_empty() {
            let index = work.waiting.len();
            terms.observe_family(result, index);
            work.input_slots
                .entry(demand.site)
                .or_insert(index..index)
                .end = index + 1;
        }
        work.waiting.push(Some(Pending {
            demand,
            result,
            previous,
        }));
        Ok(result)
    }

    pub(in crate::names::types) fn advance_call_families(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        assumptions: &Assumptions,
        regions: &mut RegionUnit,
        site: Site,
    ) -> Result<()> {
        let Some(work) = &mut self.families else {
            return Ok(());
        };
        let mut next = work.waiting_sites.remove(&site);
        if next.is_none() {
            return Ok(());
        }
        let mut work = self.families.take().ok_or(Missing("families entry"))?;
        while let Some(slot) = next {
            let index = (slot.get() - 1) as usize;
            work.ready.push(index);
            next = work.waiting[index]
                .as_ref()
                .ok_or(Missing("pending result"))?
                .previous;
        }
        for index in work.ready.drain(..).rev() {
            let request = work.waiting[index]
                .as_ref()
                .ok_or(Missing("pending result"))?;
            if self.complete_family_request(
                checker,
                terms,
                assumptions,
                regions,
                request,
                &mut work.completed,
            )? {
                work.waiting[index] = None;
            } else if checker.for_lowir {
                self.preview_family_result(checker, terms, assumptions, request)?;
            }
        }
        // Keep older pending indices stable and reuse completed tail slots.
        while work.waiting.last().is_some_and(Option::is_none) {
            work.waiting.pop();
        }
        self.families = Some(work);
        Ok(())
    }

    /// A family or a nested projection may have a declared bound
    /// outside the body's indexed premises. Consult that bound before
    /// a blanket impl header can claim the receiver.
    pub(super) fn bound_receiver(
        checker: &Checker<'_>,
        terms: &Terms,
        goal: &Goal,
    ) -> Result<bool> {
        let Some(subject) = terms.find_root(goal.subject).concrete() else {
            return Ok(false);
        };
        let Shape::Projection(member, parent, ..) = checker.typed.types.get(subject) else {
            return Ok(false);
        };
        Ok((checker.family(member).is_some()
            || checker.for_lowir
                && matches!(checker.typed.types.get(parent), Shape::Projection(..)))
            && !checker
                .typed
                .traits
                .results()?
                .written_contract(member)
                .is_empty())
    }

    pub(super) fn take_family_proofs(&mut self) -> Vec<ProjectionProof> {
        self.families
            .as_mut()
            .map_or_else(Vec::new, |work| std::mem::take(&mut work.completed))
    }

    pub(in crate::names::types) fn has_pending_families(&self) -> bool {
        self.families
            .as_ref()
            .is_some_and(|work| !work.waiting.is_empty())
    }

    pub(super) fn unresolved_family(&self) -> Option<Site> {
        self.families
            .as_ref()?
            .waiting
            .iter()
            .flatten()
            .next()
            .map(|request| request.demand.site)
    }

    pub(super) fn default_family_inputs(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
    ) -> Result<()> {
        let Some(work) = &self.families else {
            return Ok(());
        };
        for Pending { demand, .. } in work.waiting.iter().flatten() {
            Self::default_goal_inputs(
                checker,
                terms,
                demand.site,
                &demand.goal,
                &demand.family.arguments,
            )?;
        }
        Ok(())
    }

    pub(super) fn default_goal_inputs(
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        site: Site,
        goal: &Goal,
        family: &[Argument],
    ) -> Result<()> {
        for argument in std::iter::once(Argument::Type(goal.subject))
            .chain(goal.arguments.iter().chain(family).copied())
        {
            if let Argument::Type(term) = argument
                && let Err(failure) = terms.finish(&mut checker.typed.types, term)
                && failure != Failure::Unresolved
            {
                return Err(checker.error(site, failure.message()));
            }
        }
        Ok(())
    }

    pub(super) fn complete_families(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        assumptions: &Assumptions,
        regions: &mut RegionUnit,
        completed: &mut Vec<ProjectionProof>,
    ) -> Result<bool> {
        let Some(mut work) = self.families.take() else {
            return Ok(false);
        };
        work.waiting_sites.clear();
        work.input_slots.clear();
        let mut progress = false;
        let mut index = 0;
        while index < work.waiting.len() {
            let Some(request) = &work.waiting[index] else {
                work.waiting.swap_remove(index);
                continue;
            };
            if self.complete_family_request(
                checker,
                terms,
                assumptions,
                regions,
                request,
                completed,
            )? {
                work.waiting.swap_remove(index);
                progress = true;
            } else {
                index += 1;
            }
        }
        self.families = Some(work);
        Ok(progress)
    }

    // Earlier arguments can determine a later closure's input types.
    // Only visit the pending applications from this particular call.
    pub(in crate::names::types) fn infer_family_inputs(
        &self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        (site, callee): (Site, Site),
    ) -> Result<()> {
        let Some(work) = &self.families else {
            return Ok(());
        };
        for key in [callee, site] {
            let Some(indices) = work.input_slots.get(&key) else {
                continue;
            };
            for index in indices.clone() {
                let Some(Some(request)) = work.waiting.get(index) else {
                    continue;
                };
                if request.demand.site != key {
                    continue;
                }
                let result = terms.find_root(request.result);
                if result.concrete().is_some() {
                    Self::infer_open_family_arguments(checker, terms, request)?;
                } else if let Some(other) = terms.family_producer(result)
                    && other < index
                    && let Some(Some(previous)) = work.waiting.get(other)
                    && terms.find_root(previous.result) == result
                    && terms.variable_class(result) == Some(Class::Any)
                {
                    Self::infer_shared_family_inputs(
                        checker,
                        terms,
                        &request.demand,
                        &previous.demand,
                    )?;
                }
            }
        }
        Ok(())
    }

    // The output of an earlier call can itself be pending. If the same
    // abstract parent supplied both applications, carry a partially known
    // argument (e.g. Vec<_>) into the callback. Keep both proof requests.
    fn infer_shared_family_inputs(
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        current: &Demand,
        previous: &Demand,
    ) -> Result<()> {
        if current.site == previous.site
            || current.member != previous.member
            || current.nesting != previous.nesting
            || current.family.regions != previous.family.regions
        {
            return Ok(());
        }
        let Some(parent) = current
            .goal
            .resolve(&mut checker.typed.types, terms)
            .map_err(|failure| checker.error(current.site, failure.message()))?
        else {
            return Ok(());
        };
        if !checker.typed.types.has_parameters(parent.subject)
            || !matches!(
                checker.typed.types.get(parent.subject),
                Shape::Parameter(..) | Shape::Projection(..)
            )
            || previous
                .goal
                .resolve(&mut checker.typed.types, terms)
                .map_err(|failure| checker.error(previous.site, failure.message()))?
                != Some(parent)
        {
            return Ok(());
        }
        if current.scope != previous.scope {
            // Distinct call signatures can bind unrelated lifetimes in
            // the same slots. Only transfer inputs closed over both.
            let types = &checker.typed.types;
            if current.family.regions != List::EMPTY
                || parent.lifetimes != List::EMPTY
                || types.has_regions(parent.subject)
                || parent.arguments != List::EMPTY
            {
                return Ok(());
            }
            for &argument in current
                .family
                .arguments
                .iter()
                .chain(&previous.family.arguments)
            {
                if let Argument::Type(ty) = argument
                    && terms
                        .has_free_bound_regions(types, ty)
                        .map_err(|failure| checker.error(current.site, failure.message()))?
                {
                    return Ok(());
                }
            }
        }
        Self::relate_family_inputs(checker, terms, current, &previous.family.arguments)
    }

    // A caller may supply an argument whose type is the very same open
    // family application as a parameter. Reuse its type arguments only
    // while the parent and member are rigid and identical. A normalized
    // output cannot determine its inputs, e.g. Value<T> = () for all T.
    fn infer_open_family_arguments(
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        request: &Pending,
    ) -> Result<()> {
        let demand = &request.demand;
        if demand.template.is_none() || demand.nesting > 1 || demand.family.arguments.is_empty() {
            return Ok(());
        }
        let Some(actual) = terms.find_root(request.result).concrete() else {
            return Ok(());
        };
        let Shape::Projection(member, subject, lifetimes, inputs) = checker.typed.types.get(actual)
        else {
            return Ok(());
        };
        if member != demand.member
            || !checker.typed.types.has_parameters(subject)
            || !matches!(
                checker.typed.types.get(subject),
                Shape::Parameter(..) | Shape::Projection(..)
            )
        {
            return Ok(());
        }
        let Some(parent) = demand
            .goal
            .resolve(&mut checker.typed.types, terms)
            .map_err(|failure| checker.error(demand.site, failure.message()))?
        else {
            return Ok(());
        };
        let types = &checker.typed.types;
        let (own, arguments) = types.arguments.family_arguments(inputs);
        if parent.subject != subject
            || parent.lifetimes != lifetimes
            || parent.arguments != types.arguments.trait_arguments(inputs)
            || own != demand.family.regions
        {
            return Ok(());
        }
        Self::relate_family_inputs(checker, terms, demand, types.arguments.get(arguments))
    }

    fn relate_family_inputs(
        checker: &Checker<'_>,
        terms: &mut Terms,
        demand: &Demand,
        actual: &[Argument],
    ) -> Result<()> {
        let types = &checker.typed.types;
        for (&formal, &provided) in demand.family.arguments.iter().zip(actual) {
            if let (Argument::Type(formal), Argument::Type(provided)) = (formal, provided)
                && terms.find_root(formal).concrete().is_none()
            {
                terms
                    .relate(types, formal, provided, Relation::Equal, true)
                    .map_err(|failure| checker.error(demand.site, failure.message()))?;
            }
        }
        Ok(())
    }

    fn complete_family_request(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        assumptions: &Assumptions,
        regions: &mut RegionUnit,
        request: &Pending,
        completed: &mut Vec<ProjectionProof>,
    ) -> Result<bool> {
        let site = request.demand.site;
        Self::infer_open_family_arguments(checker, terms, request)?;
        let scope = (checker.inspect_generics && checker.has_region_free_projected_method(site))
            .then(|| regions::scoped_proofs::Position::body(&checker.typed, regions.next.get()))
            .transpose()?;
        let Some((ty, proof)) = self.prove_family(
            checker,
            terms,
            assumptions,
            regions,
            (&request.demand, false),
        )?
        else {
            return Ok(false);
        };
        terms
            .relate(
                &checker.typed.types,
                request.result,
                ty.into(),
                Relation::Equal,
                true,
            )
            .map_err(|failure| checker.error(site, failure.message()))?;
        if let Some(mut proof) = proof {
            proof.equalities.extend(terms.region_pairs.iter().copied());
            completed.push(proof);
        } else {
            checker.typed.regions.extend(
                terms
                    .region_pairs
                    .iter()
                    .map(|&(left, right)| RegionFact::equality(regions.root, site, left, right)),
            );
            if let Some(start) = scope {
                checker.typed.retain_dispatch_proof(
                    regions.root,
                    site,
                    start,
                    regions.next.get(),
                )?;
            }
        }
        Ok(true)
    }

    // The receiver can still contain an untyped literal when a field or
    // method needs the shape of its borrowed result. Preview a unique
    // implementation without binding any of the receiver's inputs. The
    // pending request still checks the implementation and all its bounds.
    // A result that already has an annotation can in turn determine the
    // receiver's arguments through this implementation's template.
    fn preview_family_result(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        assumptions: &Assumptions,
        request: &Pending,
    ) -> Result<()> {
        use super::ProjectionHeader;
        use crate::names::types::declarations::generics::substitute::Substitute;
        let demand = &request.demand;
        let site = demand.site;
        let goal = &demand.goal;
        if demand.nesting != 0
            || demand.template.is_none()
            || !demand.family.arguments.is_empty()
            || !matches!(
                terms.shape(&checker.typed.types, terms.find_root(goal.subject)),
                Some(Shape::Aggregate(..))
            )
        {
            return Ok(());
        }
        let Some(implementation) = Self::compatible_implementation(
            (
                &mut self.proof,
                self.resolve_unbound_impls,
                Some(assumptions),
            ),
            checker,
            terms,
            (site, 0),
            goal,
            &mut false,
        )?
        else {
            return Ok(());
        };
        let Ok(mut matched) = self.proof.projection_header(
            checker,
            site,
            terms,
            goal,
            implementation,
            ProjectionHeader {
                commit: true,
                shape_only: true,
                assumptions: Some(assumptions),
                ..ProjectionHeader::default()
            },
        )?
        else {
            return Ok(());
        };
        let owner = implementation.owner;
        let (_, template) = checker.selected_family_template(site, owner, demand.member)?;
        let types = &mut checker.typed.types;
        if !matches!(types.get(template), Shape::Aggregate(..))
            || types.contains_projection(template)
        {
            return Ok(());
        }
        matched
            .lifetimes
            .extend_from_slice(types.region_lists.get(demand.family.regions));
        let generics = &checker.generics;
        let part = Substitute::new(types, terms, checker.graph, site, |def| {
            generics.argument(owner, &matched.arguments, def)
        })
        .with_family_lifetimes(&matched.lifetimes)
        .apply(template)?;
        terms
            .relate(types, part, request.result, Relation::Equal, true)
            .map_err(|failure| checker.error(site, failure.message()))?;
        Ok(())
    }

    // Match a family against its caller's premise outside the callback
    // binders. A lifetime introduced by the callback cannot be rebased
    // and still needs the ordinary proof.
    fn has_captured_parent(
        checker: &mut Checker<'_>,
        assumptions: &Assumptions,
        application: Application,
        nesting: u32,
    ) -> bool {
        nesting != 0
            && checker.for_lowir
            && assumptions.has_trait(application.definition)
            && application.has_regions(&checker.typed.types)
            && rebase_callable_goal(
                &mut checker.typed.types,
                &mut regions::substitute::Substituter::default(),
                application,
                nesting,
            )
            .is_some_and(|parent| assumptions.contains(parent))
    }

    fn prove_family(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        assumptions: &Assumptions,
        regions: &mut RegionUnit,
        (demand, prepare_borrowed_scope): (&Demand, bool),
    ) -> Result<Option<(TypeId, Option<ProjectionProof>)>> {
        let Demand {
            site,
            nesting,
            member,
            goal,
            family,
            template,
            scope,
        } = demand;
        let (site, nesting, member) = (*site, *nesting, *member);
        let written = template.is_none();
        let Some(application) = goal
            .resolve(&mut checker.typed.types, terms)
            .map_err(|failure| checker.error(site, failure.message()))?
        else {
            return Ok(None);
        };
        let Some(family) = family
            .resolve(&mut checker.typed.types, terms)
            .map_err(|failure| checker.error(site, failure.message()))?
        else {
            return Ok(None);
        };
        checker.spend_trait_work(site)?;
        let projection = checker.family_projection(member, application, family);
        if checker.closed_family_application(application, family) {
            let result =
                checker.normalize_closed_family(site, projection, (member, application))?;
            if checker.inspect_traits && written {
                checker
                    .typed
                    .retain_normalized_node(site, projection, result);
            }
            return Ok(Some((result, None)));
        }
        let captured_parent = Self::has_captured_parent(checker, assumptions, application, nesting);
        let (evidence, mut requirements, mut equalities) = if captured_parent {
            (Evidence::Assumed(application), Vec::new(), Vec::new())
        } else {
            let outcome =
                self.proof
                    .prove(checker, site, terms, assumptions, goal, Some(regions.next))?;
            let Outcome::Proven(evidence) = outcome else {
                return match outcome {
                    Outcome::Missing => Err(checker.error(site, MISSING_VALIDATED_IMPLEMENTATION)),
                    _ => Ok(None),
                };
            };
            self.proof
                .publish_witnesses(site, regions, &mut checker.typed.regions);
            (
                evidence,
                std::mem::take(&mut self.proof.requirements),
                std::mem::take(&mut self.proof.equalities),
            )
        };
        let family_start = requirements.len();
        checker.family_application_requirements(site, projection, &mut requirements)?;
        // A callable can carry an application whose prerequisite uses a
        // lifetime introduced by invocation. Keep the application in its
        // signature until opening the binder supplies that lifetime.
        let (deferred, proven) = if checker.for_lowir && scope.is_some() && nesting != 0 {
            let concrete = matches!(evidence, Evidence::Implemented { .. })
                && application.has_concrete_inputs(&checker.typed.types);
            defer_callable_traits(
                checker,
                site,
                &mut requirements,
                (family_start, nesting),
                concrete,
            )?
        } else {
            (false, true)
        };
        let family_requirements = if checker.for_lowir && written && scope.is_some() {
            u32::try_from(family_start)?..u32::try_from(requirements.len())?
        } else {
            0..0
        };
        let borrowed_binders = Self::borrowed_result_binders(
            checker,
            (site, member),
            (prepare_borrowed_scope, written, nesting),
            (application, &evidence),
            &requirements,
            &equalities,
        );
        let mut published = false;
        let result = if deferred && !proven {
            projection
        } else {
            match evidence {
                Evidence::Implemented {
                    implementation,
                    arguments,
                    lifetimes,
                } => {
                    let selection = (implementation.owner, arguments, lifetimes);
                    let template = checker.selected_family_template(site, selection.0, member)?;
                    if let Some(binders) = borrowed_binders
                        && self.preopened_family_call(site)
                    {
                        published = self
                            .borrowed_family_results
                            .as_mut()
                            .ok_or(Missing("borrowed family results"))?
                            .retain_selected(
                                checker,
                                regions,
                                (site, binders),
                                application,
                                selection,
                                (template, family),
                            )?;
                    }
                    let scoped_invocation = nesting == 0
                        && self.borrowed_family_results.as_ref().is_some_and(|work| {
                            matches!(work.callables.get(&site),
                            Some(BorrowedCallable::Method(method)) if method.member == member
                                && method.application == application && method.pending.is_none())
                        });
                    let inputs = checker
                        .typed
                        .types
                        .arguments
                        .with_family(application.arguments, family);
                    if published || scoped_invocation {
                        self.borrowed_family_results
                            .as_mut()
                            .ok_or(Missing("borrowed family results"))?
                            .instantiate(checker, site, selection, template, inputs)?
                    } else {
                        checker.instantiate_family_template(site, selection, template, inputs)?
                    }
                }
                Evidence::Assumed(parent) => {
                    let matched = checker.family_projection(member, parent, family);
                    assumptions
                        .equation_result(&checker.typed.types, matched)
                        .unwrap_or(matched)
                }
                Evidence::Builtin if checker.async_closure_projection(member, application) => {
                    let Some(result) = self.proof.async_closure_result(
                        (checker, site, terms),
                        assumptions,
                        member,
                        application,
                        family.0,
                    )?
                    else {
                        return Ok(None);
                    };
                    result
                }
                Evidence::Builtin
                | Evidence::BuiltinOperator(_)
                | Evidence::BuiltinIterator { .. } => {
                    return Err(checker.error(site, MISSING_VALIDATED_IMPLEMENTATION));
                }
            }
        };
        let mut roots = [result];
        if !deferred || proven {
            assumptions.normalize_equations(checker, site, &mut roots, nesting)?;
        }
        if nesting == 0 && matches!(evidence, Evidence::Implemented { .. }) {
            roots[0] = self.complete_family_result(
                checker,
                site,
                assumptions,
                regions,
                roots[0],
                (&mut requirements, &mut equalities),
            )?;
        }
        if checker.inspect_traits && written {
            checker
                .typed
                .retain_normalized_node(site, projection, roots[0]);
        }
        if checker.inspect_generics
            && roots[0] == projection
            && matches!(evidence, Evidence::Assumed(parent) if parent == application)
            && requirements.is_empty()
            && equalities.is_empty()
            && let Some(template) = *template
            && self.retain_assumed_family(
                checker,
                regions,
                (site, template, application),
                (nesting, family.0, prepare_borrowed_scope),
            )?
        {
            return Ok(Some((projection, None)));
        }
        if let Some(binders) = borrowed_binders
            && !checker.typed.types.contains_projection(roots[0])
        {
            self.record_borrowed_result(
                checker,
                regions,
                (site, member, application),
                (roots[0], published, binders, family.0),
            )?;
            return Ok(Some((roots[0], None)));
        }
        if nesting == 0
            && let Some(work) = &mut self.borrowed_family_results
            && let Some(BorrowedCallable::Method(method)) = work.callables.get_mut(&site)
            && method.member == member
            && method.application == application
        {
            method.invocation = family.0;
        }
        Ok(Some((
            roots[0],
            Some(ProjectionProof {
                site,
                operand: None,
                nesting,
                application,
                family_arguments: family.1,
                family_scope: *scope,
                family_requirements,
                equalities,
                requirements,
            }),
        )))
    }

    fn record_borrowed_result(
        &mut self,
        checker: &mut Checker<'_>,
        regions: &mut RegionUnit,
        (site, member, application): (Site, DefId, Application),
        (result, published, binders, family): (TypeId, bool, u32, List),
    ) -> FactResult<()> {
        let borrowed = self
            .borrowed_family_results
            .get_or_insert_with(Box::default);
        let callable = if matches!(
            checker.syntax(site),
            Syntax::MethodCall(..) | Syntax::GenericMethodCall(..)
        ) {
            BorrowedCallable::Method(BorrowedMethod {
                member,
                application,
                pending: (!published).then_some(result),
                binders,
                family,
                invocation: List::EMPTY,
            })
        } else {
            borrowed.retain(checker, regions, site, result, binders, family)?;
            BorrowedCallable::Path
        };
        borrowed.callables.insert(site, callable);

        Ok(())
    }

    fn complete_family_result(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        assumptions: &Assumptions,
        regions: &mut RegionUnit,
        result: TypeId,
        (requirements, equalities): (&mut Vec<Predicate>, &mut Vec<(Region, Region)>),
    ) -> Result<TypeId> {
        if !checker.for_lowir || !checker.typed.types.contains_projection(result) {
            return Ok(result);
        }
        let result = self.proof.normalize_required_type(
            checker,
            site,
            assumptions,
            result,
            (regions.next, None, 0),
        )?;
        self.proof
            .publish_witnesses(site, regions, &mut checker.typed.regions);
        requirements.append(&mut self.proof.requirements);
        equalities.append(&mut self.proof.equalities);
        Ok(result)
    }

    fn borrowed_result_binders(
        checker: &Checker<'_>,
        (site, member): (Site, DefId),
        (prepare_borrowed_scope, written, nesting): (bool, bool, u32),
        (application, evidence): (Application, &Evidence),
        requirements: &[Predicate],
        equalities: &[(Region, Region)],
    ) -> Option<u32> {
        // A closed parent already outlives every bound slot in its family
        // arguments. Other requirements still need ordinary projection proof.
        if prepare_borrowed_scope
            && checker.inspect_generics
            && !written
            && nesting == 1
            && matches!(evidence, Evidence::Implemented { .. })
            && checker.closed_trait(application)
            && equalities.is_empty()
            && requirements.iter().all(|&predicate| {
                matches!(predicate, Predicate::Type(ty, Region::Bound { depth: 0, .. })
                    if ty == application.subject)
            })
        {
            checker
                .references
                .get(&site)
                .and_then(|&method| checker.borrowed_family_method(method))
                .and_then(|(result_member, binders)| (result_member == member).then_some(binders))
        } else {
            None
        }
    }

    pub(in crate::names::types) fn finish_borrowed_family_call(
        &mut self,
        checker: &mut Checker<'_>,
        regions: &mut RegionUnit,
        site: Site,
    ) -> FactResult<()> {
        if let Some(work) = self.borrowed_family_results.as_mut()
            && let Some(BorrowedCallable::Method(method)) = work.callables.remove(&site)
        {
            if let Some(result) = method.pending {
                work.retain(
                    checker,
                    regions,
                    site,
                    result,
                    method.binders,
                    method.family,
                )?;
            }
            let typed = &mut checker.typed;
            typed.regions.extend(
                typed
                    .types
                    .region_lists
                    .get(method.invocation)
                    .iter()
                    .copied()
                    .filter(|region| matches!(region, Region::Pending(_)))
                    .map(|region| RegionFact::equality(regions.root, site, region, region)),
            );
        }

        Ok(())
    }

    pub(in crate::names::types) fn checked_borrowed_family_path(&mut self, site: Site) -> bool {
        self.borrowed_family_results.as_mut().is_some_and(|work| {
            matches!(work.callables.get(&site), Some(BorrowedCallable::Path))
                && work.callables.remove(&site).is_some()
        })
    }

    fn retain_assumed_family(
        &mut self,
        checker: &mut Checker<'_>,
        regions: &mut RegionUnit,
        (site, template, application): (Site, TypeId, Application),
        (nesting, family, preparing): (u32, List, bool),
    ) -> FactResult<bool> {
        use regions::scoped_proofs::Position;
        if nesting == 1
            && preparing
            && let Some((result, binders)) = checker
                .references
                .get(&site)
                .and_then(|&method| checker.borrowed_family_result(method))
            && result == template
        {
            // The caller premise gives a symbolic result for every slot.
            // Retain its binder without exposing any implementation shape.
            let work = self
                .borrowed_family_results
                .get_or_insert_with(Box::default);
            let start = work.open_slots(&mut checker.typed, regions, site, binders, family)?;
            work.retain_scope(&mut checker.typed, regions, site, start, binders)?;
            work.callables
                .insert(site, BorrowedCallable::Assumed(template, application));
            return Ok(true);
        }
        if nesting != 0 || !self.borrowed_family_results.as_mut().is_some_and(|work| {
            matches!(work.callables.get(&site), Some(BorrowedCallable::Assumed(selected, parent))
                    if *selected == template && *parent == application)
                && work.callables.remove(&site).is_some()
        }) {
            return Ok(false);
        }
        let typed = &mut checker.typed;
        let start = Position::body(typed, regions.next.get())?;
        typed.regions.extend(
            typed
                .types
                .region_lists
                .get(family)
                .iter()
                .copied()
                .filter(|region| matches!(region, Region::Pending(_)))
                .map(|region| RegionFact::equality(regions.root, site, region, region)),
        );
        typed.retain_dispatch_proof(regions.root, site, start, regions.next.get())?;
        Ok(true)
    }
}

impl BorrowedResults {
    pub(super) fn recycle(&mut self) -> bool {
        if self
            .callables
            .capacity()
            .max(self.bound.capacity())
            .max(self.arguments.capacity())
            > 64
            || self.scoped.as_ref().is_some_and(|work| !work.reusable())
        {
            return false;
        }
        self.callables.clear();
        true
    }

    fn instantiate(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        selection: (DefId, List, List),
        template: (DefId, TypeId),
        inputs: List,
    ) -> Result<TypeId> {
        self.scoped.get_or_insert_with(Box::default).instantiate(
            checker,
            site,
            selection,
            template,
            (inputs, 0),
        )
    }

    fn retain_selected(
        &mut self,
        checker: &mut Checker<'_>,
        regions: &mut RegionUnit,
        (site, binders): (Site, u32),
        application: Application,
        selection: (DefId, List, List),
        (template, family): ((DefId, TypeId), (List, List)),
    ) -> Result<bool> {
        let types = &checker.typed.types;
        if types.contains_projection(template.1)
            || [selection.1, family.1].into_iter().any(|args| {
                types.arguments.get(args).iter().any(|&argument| {
                    matches!(argument,
                Argument::Type(ty) if ty.may_contain_projection(types))
                })
            })
        {
            return Ok(false);
        }
        // Use the selected family's template in the proof's own lifetime
        // environment before instantiating the bound result for the item.
        let start = self.open_slots(&mut checker.typed, regions, site, binders, family.0)?;
        let types = &mut checker.typed.types;
        self.arguments.clear();
        self.arguments.extend(
            types
                .region_lists
                .get(family.0)
                .iter()
                .copied()
                .map(|region| match region {
                    Region::Bound { depth: 0, index } if index < binders => {
                        self.bound[index as usize].map_or(region, Region::Pending)
                    }
                    _ => region,
                }),
        );
        let witness = types.region_lists.intern(&self.arguments);
        let inputs = types
            .arguments
            .with_family(application.arguments, (witness, family.1));
        self.instantiate(checker, site, selection, template, inputs)?;
        self.retain_scope(&mut checker.typed, regions, site, start, binders)?;
        Ok(true)
    }

    fn retain(
        &mut self,
        checker: &mut Checker<'_>,
        regions: &mut RegionUnit,
        site: Site,
        result: TypeId,
        binders: u32,
        family: List,
    ) -> FactResult<()> {
        let typed = &mut checker.typed;
        let start = self.open_slots(typed, regions, site, binders, family)?;
        self.substitute.reset();
        self.substitute
            .rewrite(&mut typed.types, result, 0, &|region, depth| match region {
                Region::Bound {
                    depth: binder,
                    index,
                } if depth == binder && index < binders => {
                    self.bound[index as usize].map_or(region, Region::Pending)
                }
                _ => region,
            });
        self.retain_scope(typed, regions, site, start, binders)?;

        Ok(())
    }

    fn open_slots(
        &mut self,
        typed: &mut TypedCrate,
        regions: &mut RegionUnit,
        site: Site,
        binders: u32,
        family: List,
    ) -> FactResult<regions::scoped_proofs::Position> {
        let start = regions::scoped_proofs::Position::body(typed, regions.next.get())?;
        self.bound.clear();
        self.bound.resize(binders as usize, None);
        self.slots.clear();
        // Introduce each used slot on its first occurrence in the application.
        // The scope records the original indices when that order is sparse.
        for &region in typed.types.region_lists.get(family) {
            if let Region::Bound { depth: 0, index } = region
                && let Some(slot) = self.bound.get_mut(index as usize)
                && slot.is_none()
            {
                *slot = Some(regions.next);
                self.slots.push(index);
                regions.fresh(
                    &mut typed.regions,
                    site,
                    RegionOrigin::QuantifiedUniversal(1),
                );
            }
        }
        Ok(start)
    }

    fn retain_scope(
        &self,
        typed: &mut TypedCrate,
        regions: &RegionUnit,
        site: Site,
        start: regions::scoped_proofs::Position,
        binders: u32,
    ) -> FactResult<()> {
        let proof = typed.contracts.dispatch_proofs.len();
        typed.retain_dispatch_proof(regions.root, site, start, regions.next.get())?;
        typed
            .contracts
            .scoped_proofs
            .get_or_insert_with(Box::default)
            .push_binder(proof, binders, &self.slots)?;

        Ok(())
    }
}

fn defer_callable_traits(
    checker: &mut Checker<'_>,
    site: Site,
    requirements: &mut Vec<Predicate>,
    (family_start, nesting): (usize, u32),
    concrete: bool,
) -> Result<(bool, bool)> {
    let mut walk = None;
    let mut index = 0;
    let count = requirements.len();
    let mut proven = Ok(concrete);
    requirements.retain(|&predicate| {
        let family = index >= family_start;
        index += 1;
        let defer = family
            && super::super::super::families::callable_trait_condition(
                &checker.typed,
                &mut walk,
                predicate,
                |region, frames| {
                    matches!(region, Region::Bound { depth, .. }
                    if depth >= frames && depth - frames < nesting)
                },
            );
        // Selection already proved the parent and its requirements remain in
        // this scope. Only the deferred clauses need an independent proof
        // before the selected family result can replace the application.
        if defer && matches!(proven, Ok(true)) {
            proven = TraitProof::prove_bound_family_requirement(checker, site, predicate);
        }
        !defer
    });
    proven.map(|proven| (requirements.len() != count, proven))
}
