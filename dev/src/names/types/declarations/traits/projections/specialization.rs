use super::{
    Application, Assumptions, Checker, DefId, DeferredProjection, Evidence, Goal, List, NonZeroU32,
    Region, Relation, Result, Shape, Site, Substitute, Terms, TypeId, regions,
};

#[derive(Default)]
pub(super) struct CallableAliasWork {
    starts: Vec<NonZeroU32>,
    substitute: regions::substitute::Substituter,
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
                .executable_projection(site, projection, member, goal)?
                .ok_or_else(|| {
                    self.error(
                        site,
                        "associated type requires an unambiguous validated implementation",
                    )
                })?;
            let selected = self.normalize_projected_storage(site, selected)?;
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
        self.normalize_storage(site, ty, 0, false)
    }

    pub(in crate::names::types) fn normalize_invariant_storage(
        &mut self,
        site: Site,
        ty: TypeId,
    ) -> Result<TypeId> {
        self.normalize_storage(site, ty, 0, true)
    }

    fn normalize_storage(
        &mut self,
        site: Site,
        ty: TypeId,
        depth: u32,
        invariant: bool,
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
        if depth == 64 {
            return Err(self.error(site, "associated type normalization work budget exhausted"));
        }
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
                self.executable_projection(site, projection, request.member, application)?
            } else if invariant
                && !self.typed.types.has_regions(projection)
                && self.family(request.member).is_none()
            {
                self.invariant_projection(site, request.member, application)?
            } else {
                None
            };
            let result = match selected {
                Some(selected) => self.normalize_storage(site, selected, depth + 1, invariant)?,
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

    pub(super) fn executable_projection(
        &mut self,
        site: Site,
        projection: TypeId,
        member: DefId,
        goal: Application,
    ) -> Result<Option<TypeId>> {
        self.selected_projection_view(site, projection, (member, goal), 0)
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
        let opaques = self.collect_projection_opaques(goal);
        let evidence = (|| {
            for opaque in &opaques {
                work.assumptions
                    .extend_opaque_contract(self, site, *opaque)?;
            }
            work.solver.check_application(
                self,
                site,
                &mut work.terms,
                &work.assumptions,
                goal,
                &mut work.regions,
            )
        })();
        if !opaques.is_empty() {
            work.assumptions.clear();
        }
        self.typed.traits.results_mut()?.projections.scratch = Some(work);
        evidence
    }

    fn collect_projection_opaques(&self, goal: Application) -> Vec<TypeId> {
        let types = &self.typed.types;
        let push_args = |pending: &mut Vec<TypeId>, args: List| {
            for &arg in types.arguments.get(args) {
                if let super::super::super::generics::Argument::Type(inner) = arg
                    && let Some(inner) = inner.concrete()
                {
                    pending.push(inner);
                }
            }
        };
        let mut pending = vec![goal.subject];
        push_args(&mut pending, goal.arguments);
        let mut opaques = Vec::new();
        while let Some(ty) = pending.pop() {
            match types.get(ty) {
                Shape::Opaque(..) => {
                    if !opaques.contains(&ty) {
                        opaques.push(ty);
                    }
                }
                Shape::Reference(_, _, inner)
                | Shape::Pointer(_, inner)
                | Shape::Slice(inner)
                | Shape::Array(inner, _)
                | Shape::DependentArray(inner, _)
                | Shape::Pattern(inner, _) => pending.push(inner),
                Shape::Tuple(items) => pending.extend_from_slice(types.lists.get(items)),
                Shape::Aggregate(_, _, _, args) | Shape::Future(_, _, args) => {
                    push_args(&mut pending, args);
                }
                Shape::Projection(_, base, _, args) => {
                    pending.push(base);
                    push_args(&mut pending, args);
                }
                _ => {}
            }
        }
        opaques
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
