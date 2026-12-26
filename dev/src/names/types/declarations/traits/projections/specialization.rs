use super::{
    Application, Argument, Assumptions, Checker, DefId, DeferredProjection, Evidence, Goal,
    HashSet, List, NonZeroU32, Region, Relation, Result, Shape, Site, Substitute, Term, Terms,
    TypeId, regions,
};
use crate::names::types::declarations::opaque::HiddenSubstitution;
use crate::names::types::declarations::traits::OpaqueOverrideMode;
use crate::names::types::store::{Child, OpaqueId};

#[derive(Clone, Copy, PartialEq, Eq)]
enum StorageNormalization {
    Invariant,
    Source,
    Executable,
}

#[derive(Default)]
pub(super) struct CallableAliasWork {
    starts: Vec<NonZeroU32>,
    substitute: regions::substitute::Substituter,
}

#[derive(Default)]
pub(super) struct OpaqueWalk {
    pending: Vec<TypeId>,
    visited: HashSet<TypeId>,
    opaques: Vec<TypeId>,
}

impl Checker<'_> {
    pub(super) fn normalize_associated_callable_result(
        &mut self,
        source: Site,
        member: DefId,
        goal: Application,
        binders: impl Iterator<Item = u32>,
    ) -> Result<Option<TypeId>> {
        let mut work = self
            .typed
            .traits
            .results_mut()?
            .projections
            .scratch
            .take()
            .unwrap_or_default();
        work.regions.start(0, 0, &[]);
        work.assumptions.clear();
        let bounds = self.typed.types.checkpoint();
        let revision = self.type_publication_revision();
        let binder_work = work.callable_alias.get_or_insert_with(Box::default);
        let starts = &mut binder_work.starts;
        starts.clear();
        starts.push(NonZeroU32::MIN);
        for count in binders {
            for _ in 0..count {
                work.regions.open_projection_binder();
            }
            starts.push(work.regions.declaration_witness_base());
        }
        let first = work.regions.declaration_witness_base();
        binder_work.substitute.reset();
        let opened =
            binder_work
                .substitute
                .application(&mut self.typed.types, goal, &|region, inner| {
                    if let Region::Bound { depth, index } = region
                        && let Some(depth) = depth.checked_sub(inner)
                        && let Some(frame) = starts.len().checked_sub(depth as usize + 2)
                        && let Some(id) = starts[frame].checked_add(index)
                        && id < starts[frame + 1]
                    {
                        return Region::Pending(id);
                    }
                    region
                });
        let result = (|| {
            let Some(Evidence::Implemented {
                implementation,
                arguments,
                lifetimes,
            }) = work.solver.check_declaration_application_at(
                (self, source, &mut work.terms),
                &work.assumptions,
                opened,
                &mut work.regions,
                (true, 1),
            )?
            else {
                return Ok(None);
            };
            if !work
                .regions
                .unconditional_capabilities_hold(&self.typed.types)
                || !work.regions.outlives_satisfiable(self.graph, source)?
            {
                return Ok(None);
            }
            let selected = self.selected_associated_result(
                source,
                member,
                implementation.owner,
                arguments,
                lifetimes,
            )?;
            let rebase = work.rebase.get_or_insert_with(Box::default);
            rebase.prepare(first, work.solver.equalities.iter().copied());
            let escaping_witness = std::cell::Cell::new(false);
            let result =
                rebase.rewrite_type_with(&mut self.typed.types, selected, &|region, inner| {
                    if let Region::Pending(id) = region {
                        if id < first {
                            let frame = starts.partition_point(|&start| start <= id) - 1;
                            let Some(depth) = u32::try_from(starts.len() - frame - 2)
                                .ok()
                                .and_then(|outer| inner.checked_add(outer))
                            else {
                                escaping_witness.set(true);
                                return region;
                            };
                            return Region::Bound {
                                depth,
                                index: id.get() - starts[frame].get(),
                            };
                        }
                        escaping_witness.set(true);
                    }
                    region
                });
            Ok((!escaping_witness.get()).then_some(result))
        })();
        if !matches!(result, Ok(Some(_))) && revision == self.type_publication_revision() {
            self.typed.types.rewind(bounds);
        }
        self.typed.traits.results_mut()?.projections.scratch = Some(work);
        result
    }

    pub(in crate::names::types) fn finish_executable_projections(
        &mut self,
        site: Site,
        terms: &mut Terms,
        pending: Vec<DeferredProjection>,
    ) -> Result<()> {
        for DeferredProjection {
            member,
            subject,
            regions,
            arguments,
            result,
            family,
            ..
        } in pending
        {
            let goal = Goal {
                definition: self.typed.types.declaring_trait(member),
                assumption_only: false,
                origin: None,
                subject,
                lifetimes: regions,
                arguments,
            };
            let goal = goal
                .resolve(&mut self.typed.types, terms)
                .map_err(|failure| self.error(site, failure.message()))?
                .ok_or_else(|| self.error(site, "projection inputs require completed inference"))?;
            let projection =
                self.resolve_storage_projection(site, terms, member, goal, family.as_deref())?;
            let selected = self
                .executable_projection_storage(site, projection, (member, goal), (0, true))?
                .ok_or_else(|| {
                    self.error(
                        site,
                        "associated type requires an unambiguous validated implementation",
                    )
                })?;
            let selected =
                self.normalize_storage(site, selected, 0, StorageNormalization::Executable)?;
            if self.typed.types.contains_opaque(projection)
                && !self.typed.types.contains_projection(selected)
            {
                self.typed
                    .types
                    .reveal_projection_storage(projection, selected);
            }
            terms
                .relate(
                    &self.typed.types,
                    result,
                    selected.into(),
                    Relation::Equal,
                    false,
                )
                .map_err(|failure| self.error(site, failure.message()))?;
        }
        Ok(())
    }

    pub(in crate::names::types) fn normalize_projected_storage(
        &mut self,
        site: Site,
        ty: TypeId,
    ) -> Result<TypeId> {
        let mode = if self.typed.template_type_count != 0 {
            StorageNormalization::Executable
        } else {
            StorageNormalization::Source
        };
        self.normalize_storage(site, ty, 0, mode)
    }

    pub(in crate::names::types) fn normalize_invariant_storage(
        &mut self,
        site: Site,
        ty: TypeId,
    ) -> Result<TypeId> {
        self.normalize_storage(site, ty, 0, StorageNormalization::Invariant)
    }

    fn normalize_storage(
        &mut self,
        site: Site,
        ty: TypeId,
        depth: u32,
        mode: StorageNormalization,
    ) -> Result<TypeId> {
        if !self.typed.types.contains_projection(ty) {
            return Ok(ty);
        }
        let storage = &mut self.typed.traits.results_mut()?.projections.storage_types;
        match storage.entry(ty) {
            std::collections::hash_map::Entry::Occupied(entry) => {
                return (*entry.get())
                    .ok_or_else(|| self.error(site, "cycle in associated type normalization"));
            }
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(None);
            }
        }
        if depth >= 64 {
            return Err(self.error(site, "associated type normalization work budget exhausted"));
        }
        let invariant = mode == StorageNormalization::Invariant;
        let reveal_opaques = mode == StorageNormalization::Executable;
        let mut terms = Terms::default();
        let mut pending = Vec::new();
        let root = Substitute::new(&mut self.typed.types, &mut terms, self.graph, site, |_| {
            None
        })
        .collect_projections(&mut pending)
        .apply(ty)?;
        for request in pending {
            let goal = Goal {
                definition: self.typed.types.declaring_trait(request.member),
                assumption_only: false,
                origin: None,
                subject: request.subject,
                lifetimes: request.regions,
                arguments: request.arguments,
            };
            let application = goal
                .resolve(&mut self.typed.types, &mut terms)
                .map_err(|failure| self.error(site, failure.message()))?
                .ok_or(crate::source::Missing(
                    "canonical projection after storage substitution",
                ))?;
            let projection = self.resolve_storage_projection(
                site,
                &mut terms,
                request.member,
                application,
                request.family.as_deref(),
            )?;
            // A concrete adapter can contain the associated storage of
            // an opaque receiver already selected during instantiation.
            let selected = if let Some(storage) = self.typed.types.revealed(projection) {
                Some(storage)
            } else if application.has_concrete_inputs(&self.typed.types) {
                self.executable_projection_storage(
                    site,
                    projection,
                    (request.member, application),
                    (depth, reveal_opaques),
                )?
            } else if invariant
                && !self.typed.types.has_regions(projection)
                && self.family(request.member).is_none()
            {
                self.invariant_projection(site, request.member, application)?
            } else {
                None
            };
            let result = match selected {
                Some(selected) => {
                    let normalized = self.normalize_storage(site, selected, depth + 1, mode)?;
                    if reveal_opaques
                        && self.typed.types.contains_opaque(projection)
                        && !self.typed.types.contains_projection(normalized)
                    {
                        self.typed
                            .types
                            .reveal_projection_storage(projection, normalized);
                    }
                    normalized
                }
                None => projection,
            };
            terms
                .relate(
                    &self.typed.types,
                    request.result,
                    result.into(),
                    Relation::Equal,
                    false,
                )
                .map_err(|failure| self.error(site, failure.message()))?;
        }
        let result = terms
            .finish(&mut self.typed.types, root)
            .map_err(|failure| self.error(site, failure.message()))?;
        let complete = !self.typed.types.contains_projection(result);
        let storage = &mut self.typed.traits.results_mut()?.projections.storage_types;
        if complete {
            storage.insert(ty, Some(result));
            self.typed.types.publication_revision += 1;
        } else {
            storage.remove(&ty);
        }
        Ok(result)
    }

    fn invariant_projection(
        &mut self,
        site: Site,
        member: DefId,
        goal: Application,
    ) -> Result<Option<TypeId>> {
        let mut work = self
            .typed
            .traits
            .results_mut()?
            .projections
            .scratch
            .take()
            .unwrap_or_default();
        work.regions.start(0, 0, &[]);
        work.assumptions.clear();
        let result = (|| {
            let Some(Evidence::Implemented {
                implementation,
                arguments,
                lifetimes,
            }) = work.solver.check_application(
                self,
                site,
                &mut work.terms,
                &work.assumptions,
                goal,
                &mut work.regions,
            )?
            else {
                return Ok(None);
            };
            if !self.final_associated_type(member, implementation.owner)
                || !work
                    .regions
                    .unconditional_capabilities_hold(&self.typed.types)
                || !work.regions.outlives_satisfiable(self.graph, site)?
            {
                return Ok(None);
            }
            self.selected_associated_result(
                site,
                member,
                implementation.owner,
                arguments,
                lifetimes,
            )
            .map(Some)
        })();
        self.typed.traits.results_mut()?.projections.scratch = Some(work);
        result
    }

    fn executable_projection_storage(
        &mut self,
        site: Site,
        projection: TypeId,
        (member, goal): (DefId, Application),
        (depth, reveal_opaques): (u32, bool),
    ) -> Result<Option<TypeId>> {
        if reveal_opaques && let Some(storage) = self.typed.types.revealed(projection) {
            return Ok(Some(storage));
        }
        if let Some(result) = self.selected_projection_view(site, projection, (member, goal), 0)? {
            return Ok(Some(result));
        }
        if !reveal_opaques {
            return Ok(None);
        }
        self.revealed_opaque_projection(site, projection, (member, goal), depth)
    }

    fn revealed_opaque_projection(
        &mut self,
        site: Site,
        projection: TypeId,
        (member, goal): (DefId, Application),
        depth: u32,
    ) -> Result<Option<TypeId>> {
        if depth >= 64 {
            return Err(self.error(site, "associated type normalization work budget exhausted"));
        }
        if !self.goal_has_opaque(goal) {
            return Ok(None);
        }
        // When the projection subject itself is a concrete opaque, peel outer
        // opaque layers first so nested opaque identities inside a wrapper
        // stay intact whenever an impl matches the wrapper directly.
        if matches!(self.typed.types.get(goal.subject), Shape::Opaque(..))
            && !self.typed.types.has_parameters(goal.subject)
            && let Some(hidden) = self.reveal_storage_opaque(site, goal.subject, depth + 1)?
            && hidden != goal.subject
        {
            let revealed_goal = Application {
                subject: hidden,
                ..goal
            };
            let revealed_projection = self.retarget_projection_subject(projection, member, hidden);
            if let Some(result) = self.selected_projection_view(
                site,
                revealed_projection,
                (member, revealed_goal),
                0,
            )? {
                self.cache_executable_projection(projection, result)?;
                return Ok(Some(result));
            }
            if let Some(result) = self.deep_revealed_opaque_projection(
                site,
                revealed_projection,
                (member, revealed_goal),
                depth + 1,
            )? {
                self.cache_executable_projection(projection, result)?;
                return Ok(Some(result));
            }
            return Ok(None);
        }
        if let Some(result) =
            self.deep_revealed_opaque_projection(site, projection, (member, goal), depth)?
        {
            self.cache_executable_projection(projection, result)?;
            return Ok(Some(result));
        }
        Ok(None)
    }

    fn deep_revealed_opaque_projection(
        &mut self,
        site: Site,
        projection: TypeId,
        (member, goal): (DefId, Application),
        depth: u32,
    ) -> Result<Option<TypeId>> {
        if depth >= 64 {
            return Err(self.error(site, "associated type normalization work budget exhausted"));
        }
        let mut walk = None;
        if !self.collect_projection_opaques(site, goal, &mut walk)? {
            return Ok(None);
        }
        let Some(walk) = walk else {
            return Ok(None);
        };
        let mut replacements = Vec::new();
        for ty in walk.opaques {
            if self.typed.types.has_parameters(ty) {
                continue;
            }
            if let Some(hidden) = self.reveal_storage_opaque(site, ty, depth + 1)?
                && hidden != ty
            {
                replacements.push((ty, Term::from(hidden)));
            }
        }
        if replacements.is_empty() {
            return Ok(None);
        }
        replacements.sort_unstable_by_key(|&(ty, _)| ty.index());
        replacements.dedup_by_key(|(ty, _)| ty.index());
        let mut terms = Terms::default();
        let mut substitute =
            Substitute::new(&mut self.typed.types, &mut terms, self.graph, site, |_| {
                None
            })
            .with_defining_opaque_applications(&replacements);
        let revealed_projection = substitute.apply(projection)?;
        let revealed_projection = substitute.finish_term(revealed_projection)?;
        if revealed_projection == projection {
            return Ok(None);
        }
        let (_, revealed_goal) = self.projection_goal(revealed_projection);
        if let Some(result) =
            self.selected_projection_view(site, revealed_projection, (member, revealed_goal), 0)?
        {
            return Ok(Some(result));
        }
        self.revealed_opaque_projection(
            site,
            revealed_projection,
            (member, revealed_goal),
            depth + 1,
        )
    }

    fn reveal_storage_opaque(
        &mut self,
        site: Site,
        opaque: TypeId,
        depth: u32,
    ) -> Result<Option<TypeId>> {
        if depth >= 64 {
            return Err(self.error(site, "associated type normalization work budget exhausted"));
        }
        let mut current = opaque;
        let mut seen = HashSet::default();
        while matches!(self.typed.types.get(current), Shape::Opaque(..))
            && !self.typed.types.has_parameters(current)
        {
            if !seen.insert(current) {
                return Err(self.error(site, "cycle in opaque return types"));
            }
            if let Some(revealed) = self.typed.types.revealed(current) {
                current = revealed;
                continue;
            }
            self.spend_trait_work(site)?;
            let Some(hidden) = self.storage_opaque_hidden(site, current, depth)? else {
                break;
            };
            let hidden = if self.typed.types.contains_projection(hidden) {
                self.normalize_storage(site, hidden, depth + 1, StorageNormalization::Executable)?
            } else {
                hidden
            };
            current = hidden;
        }
        Ok((current != opaque).then_some(current))
    }

    fn storage_opaque_hidden(
        &mut self,
        site: Site,
        opaque: TypeId,
        depth: u32,
    ) -> Result<Option<TypeId>> {
        let Shape::Opaque(id, _, regions, arguments) = self.typed.types.get(opaque) else {
            return Ok(None);
        };
        let Some(returns) = self.typed.opaque_returns.as_ref() else {
            return Ok(None);
        };
        let declaration = returns.get(id);
        let trait_result = declaration.trait_result;
        let template = declaration.hidden;
        let parent = declaration.parent;
        let mut terms = Terms::default();
        let mut hidden_sub = HiddenSubstitution::default();
        if trait_result {
            return self.storage_opaque_override(
                site,
                (opaque, id, regions, arguments),
                (parent, template, depth),
                (&mut terms, &mut hidden_sub),
            );
        }
        let Some(template) = template else {
            return Ok(None);
        };
        self.instantiate_hidden_type(
            site,
            id,
            (regions, arguments),
            template,
            (&mut terms, &mut hidden_sub),
            true,
        )
        .map(Some)
    }

    fn storage_opaque_override(
        &mut self,
        site: Site,
        (opaque, id, regions, arguments): (TypeId, OpaqueId, List, List),
        (parent, template, depth): (Option<DefId>, Option<TypeId>, u32),
        (terms, scratch): (&mut Terms, &mut HiddenSubstitution),
    ) -> Result<Option<TypeId>> {
        let Some(definition) = parent else {
            return Ok(None);
        };
        let own = self.generics.range(id.owner).len();
        let Some(&Argument::Type(subject)) = self.typed.types.arguments.get(arguments).last()
        else {
            return Ok(None);
        };
        let mut subject = subject.resolved_type()?;
        if matches!(self.typed.types.get(subject), Shape::Opaque(..))
            && !self.typed.types.has_parameters(subject)
            && let Some(revealed) = self.reveal_storage_opaque(site, subject, depth + 1)?
        {
            subject = revealed;
        }
        let trait_arguments = {
            let inputs = self.typed.types.arguments.get(arguments);
            if inputs.len() <= own {
                return Ok(None);
            }
            let slice = &inputs[own..inputs.len() - 1];
            if slice.is_empty() {
                List::EMPTY
            } else {
                let slice = slice.to_vec();
                self.typed.types.arguments.intern(&slice)
            }
        };
        let lifetimes = self.storage_opaque_trait_lifetimes(id, definition, regions);
        let application = Application {
            definition,
            subject,
            lifetimes,
            arguments: trait_arguments,
        };
        let Some(Evidence::Implemented {
            implementation,
            arguments: impl_arguments,
            lifetimes,
        }) = self.select_projection_view(site, application, 0)?
        else {
            return Ok(None);
        };
        if let Some(selected) = self.apply_opaque_override(
            site,
            id,
            opaque.into(),
            (implementation, impl_arguments, lifetimes),
            (terms, &mut scratch.substitute, OpaqueOverrideMode::Storage),
        )? {
            return Ok(selected.concrete());
        }
        if let Some(template) = template
            && self
                .typed
                .traits
                .dispatched_method(implementation, id.owner)?
                == id.owner
        {
            return self
                .instantiate_hidden_type(
                    site,
                    id,
                    (regions, arguments),
                    template,
                    (terms, scratch),
                    true,
                )
                .map(Some);
        }
        Ok(None)
    }

    fn storage_opaque_trait_lifetimes(
        &mut self,
        id: OpaqueId,
        definition: DefId,
        regions: List,
    ) -> List {
        let Some(identity) = self.typed.traits.identities.get(&definition) else {
            return List::EMPTY;
        };
        let parent_count = self.typed.types.region_lists.get(identity.lifetimes).len();
        if parent_count == 0 {
            return List::EMPTY;
        }
        let Some(returns) = self.typed.opaque_returns.as_ref() else {
            return List::EMPTY;
        };
        let trait_regions: Vec<_> = returns
            .get(id)
            .iter_region_arguments(self.typed.types.region_lists.get(regions))
            .take(parent_count)
            .collect();
        self.typed.types.region_lists.intern(&trait_regions)
    }

    fn goal_has_opaque(&self, goal: Application) -> bool {
        let types = &self.typed.types;
        types.contains_opaque(goal.subject)
            || types.arguments.get(goal.arguments).iter().any(|argument| {
                matches!(
                    *argument,
                    Argument::Type(ty) if ty.concrete().is_some_and(|id| types.contains_opaque(id))
                )
            })
    }

    fn retarget_projection_subject(
        &mut self,
        projection: TypeId,
        member: DefId,
        subject: TypeId,
    ) -> TypeId {
        let Shape::Projection(_, _, lifetimes, inputs) = self.typed.types.get(projection) else {
            return projection;
        };
        self.typed
            .types
            .intern(Shape::Projection(member, subject, lifetimes, inputs))
    }

    fn cache_executable_projection(&mut self, projection: TypeId, result: TypeId) -> Result<()> {
        self.typed
            .traits
            .results_mut()?
            .projections
            .executable_normalized
            .insert(projection, result);
        self.typed.types.publication_revision += 1;
        Ok(())
    }

    pub(super) fn selected_projection_view(
        &mut self,
        site: Site,
        projection: TypeId,
        (member, goal): (DefId, Application),
        body_binders: u32,
    ) -> Result<Option<TypeId>> {
        let results = self.typed.traits.results()?;
        if let Some(&ty) = results
            .projections
            .executable_normalized
            .get(&projection)
            .or_else(|| results.projections.normalized.get(&projection))
        {
            return Ok(Some(ty));
        }
        if let Some(result) = self.typed.types.object_associated_result(member, goal) {
            return Ok(Some(result));
        }
        if matches!(self.typed.types.get(goal.subject), Shape::Object(..))
            && let Some(result) = Assumptions::default().object_projection_equation(
                self,
                site,
                projection,
                goal,
                body_binders,
            )?
        {
            return Ok(Some(result));
        }
        if let Some(result) = self.builtin_projection(site, member, goal)? {
            return Ok(Some(result));
        }
        if let Some(result) = self.opaque_projection_result(site, projection, goal.subject)? {
            // The public opaque interface declares this associated storage.
            self.typed
                .traits
                .results_mut()?
                .projections
                .executable_normalized
                .insert(projection, result);
            self.typed.types.publication_revision += 1;
            return Ok(Some(result));
        }
        // The typed caller has already checked the declaration and its
        // region obligations. Specialization needs the selected storage.
        let evidence = self.select_projection_view(site, goal, 0)?;
        if let Some(Evidence::BuiltinIterator { item, cursor }) = evidence {
            return Ok(self.builtin_iteration_member(member, item, cursor));
        }
        let Some(Evidence::Implemented {
            implementation,
            arguments,
            lifetimes,
        }) = evidence
        else {
            return Ok(None);
        };
        let result = if self.family(member).is_some() {
            let Shape::Projection(_, _, _, inputs) = self.typed.types.get(projection) else {
                unreachable!()
            };
            let selection = (implementation.owner, arguments, lifetimes);
            let template = self.selected_family_template(site, implementation.owner, member)?;
            if body_binders != 0 {
                self.instantiate_signature_family(site, selection, template, inputs, body_binders)?
            } else {
                self.instantiate_family_template(site, selection, template, inputs)?
            }
        } else {
            self.selected_associated_result(
                site,
                member,
                implementation.owner,
                arguments,
                lifetimes,
            )?
        };
        self.typed
            .traits
            .results_mut()?
            .projections
            .executable_normalized
            .insert(projection, result);
        self.typed.types.publication_revision += 1;
        Ok(Some(result))
    }

    pub(in crate::names::types::declarations::traits) fn scoped_erased_family_view(
        &mut self,
        site: Site,
        member: DefId,
        goal: Application,
        binders: u32,
    ) -> Result<Option<TypeId>> {
        // Keep the written application for validation in the nominal's
        // environment. Only an independent selected template can supply
        // a field shape before its scoped obligations are checked.
        let Some(Evidence::Implemented { implementation, .. }) =
            self.select_projection_view(site, goal, binders)?
        else {
            return Ok(None);
        };
        let (_, ty) = self.selected_family_template(site, implementation.owner, member)?;
        let types = &self.typed.types;
        Ok(
            (!types.has_regions(ty) && !types.has_parameters(ty) && !types.contains_projection(ty))
                .then_some(ty),
        )
    }

    fn select_projection_view(
        &mut self,
        site: Site,
        goal: Application,
        binders: u32,
    ) -> Result<Option<Evidence>> {
        let mut work = self
            .typed
            .traits
            .results_mut()?
            .projections
            .scratch
            .take()
            .unwrap_or_default();
        work.regions.start(binders, 0, &[]);
        let mut extended = false;
        let evidence = (|| {
            let work_ref = &mut *work;
            if self.collect_projection_opaques(site, goal, &mut work_ref.opaque_walk)? {
                extended = true;
                if let Some(walk) = &work_ref.opaque_walk {
                    for &opaque in &walk.opaques {
                        work_ref
                            .assumptions
                            .extend_opaque_contract(self, site, opaque)?;
                    }
                }
            }
            work_ref.solver.check_application(
                self,
                site,
                &mut work_ref.terms,
                &work_ref.assumptions,
                goal,
                &mut work_ref.regions,
            )
        })();
        if extended {
            work.assumptions.clear();
        }
        self.typed.traits.results_mut()?.projections.scratch = Some(work);
        evidence
    }

    fn collect_projection_opaques(
        &mut self,
        site: Site,
        goal: Application,
        scratch: &mut Option<Box<OpaqueWalk>>,
    ) -> Result<bool> {
        let types = &self.typed.types;
        let mut any_opaque = types.contains_opaque(goal.subject);
        if !any_opaque {
            types.for_each_type_argument(goal.arguments, |inner| {
                any_opaque |= types.contains_opaque(inner);
            });
        }
        if !any_opaque {
            return Ok(false);
        }
        let walk = scratch.get_or_insert_with(Box::default);
        walk.pending.clear();
        walk.visited.clear();
        walk.opaques.clear();
        if types.contains_opaque(goal.subject) {
            walk.pending.push(goal.subject);
        }
        types.for_each_type_argument(goal.arguments, |inner| {
            if types.contains_opaque(inner) {
                walk.pending.push(inner);
            }
        });
        while let Some(ty) = walk.pending.pop() {
            self.spend_trait_work(site)?;
            if !walk.visited.insert(ty) {
                continue;
            }
            let types = &self.typed.types;
            let push = |child: TypeId, pending: &mut Vec<TypeId>| {
                if types.contains_opaque(child) {
                    pending.push(child);
                }
            };
            types.for_each_child(ty, |child| match child {
                Child::Direct(inner) | Child::Pattern(inner) => push(inner, &mut walk.pending),
                Child::Opaque(args) => {
                    walk.opaques.push(ty);
                    types.for_each_type_argument(args, |inner| push(inner, &mut walk.pending));
                }
                Child::Future(args) => {
                    types.for_each_type_argument(args, |inner| push(inner, &mut walk.pending));
                }
                Child::Projection(base, args) => {
                    push(base, &mut walk.pending);
                    types.for_each_type_argument(args, |inner| push(inner, &mut walk.pending));
                }
                Child::Function(..)
                | Child::Object(_)
                | Child::Item(..)
                | Child::Closure(..)
                | Child::Generator(..)
                | Child::Coroutine(_) => {}
            });
        }
        if walk.visited.capacity() > 1024 {
            walk.visited = HashSet::default();
        }
        Ok(!walk.opaques.is_empty())
    }

    fn resolve_storage_projection(
        &mut self,
        site: Site,
        terms: &mut Terms,
        member: DefId,
        goal: Application,
        family: Option<&crate::names::types::declarations::generics::substitute::DeferredFamily>,
    ) -> Result<TypeId> {
        let family = match family {
            Some(family) => family
                .resolve(&mut self.typed.types, terms)
                .map_err(|failure| self.error(site, failure.message()))?
                .ok_or_else(|| self.error(site, "associated family arguments remain unresolved"))?,
            None => (List::EMPTY, List::EMPTY),
        };
        Ok(self.family_projection(member, goal, family))
    }
}
