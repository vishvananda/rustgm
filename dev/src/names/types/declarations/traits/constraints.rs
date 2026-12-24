use super::{
    Annotation, Application, Checker, DefId, HashSet, LifetimeMode, Missing, NameId, Predicate,
    ProjectionRequirement, Region, RegionOrigin, Result, Shape, Site, Syntax, TypeEnvironment,
    TypeId, UNSATISFIED,
};
use crate::names::types::FactResult;

type TraitPathArguments = ((Vec<Site>, Vec<Site>), Vec<Site>);

impl Annotation<'_, '_> {
    pub(super) fn trait_path_arguments(&self, site: Site) -> Result<TraitPathArguments> {
        let (lifetimes, mut arguments) =
            super::super::generics::split_arguments(self.checker, site)?;
        let mut constraints = Vec::new();
        arguments.retain(|&argument| {
            if matches!(self.checker.syntax(argument), Syntax::Constraint(..)) {
                constraints.push(argument);
                false
            } else {
                true
            }
        });
        Ok(((lifetimes, arguments), constraints))
    }

    pub(in crate::names::types::declarations) fn lower_trait_constraints(
        &mut self,
        constraints: Vec<Site>,
        application: Application,
    ) -> Result<()> {
        self.lower_member_constraints(constraints, &[application], application.subject)
    }

    pub(super) fn lower_member_constraints(
        &mut self,
        constraints: Vec<Site>,
        applications: &[Application],
        subject: TypeId,
    ) -> Result<()> {
        // Form the independent right sides of a nested equality group
        // before publishing the applied member constraints.
        let defer = self.checker.inspect_traits
            && constraints.len() > 1
            && matches!(self.checker.typed.types.get(subject), Shape::Projection(..))
            && constraints.iter().all(|&site| {
                matches!(self.checker.syntax(site), Syntax::Constraint(_, Some(_), _))
            });
        let mut equations = Vec::new();
        for site in constraints {
            self.checker.spend_trait_work(site)?;
            let Syntax::Constraint(name, equality, bounds) = self.checker.syntax(site) else {
                unreachable!()
            };
            let (name, name_id) = self.constraint_name(site.child(name))?;
            let mut found = None;
            for &application in applications {
                if let Some(candidate) = self.constraint_member(site, application, name_id)?
                    && found.replace(candidate).is_some_and(|old| old != candidate)
                {
                    return Err(self
                        .checker
                        .error(site, "ambiguous associated type constraint"));
                }
            }
            let (member, parent) = found.ok_or_else(|| {
                self.checker
                    .error(site, "associated type is not a member of the trait")
            })?;
            let projection = if self.checker.family(member).is_some() {
                let requirement = self.projection_requirement;
                self.projection_requirement = ProjectionRequirement::ContainingType(site);
                let family = self.lower_family_arguments(site, name, member);
                self.projection_requirement = requirement;
                let family = family?;
                let projection = self.checker.family_projection(member, parent, family);
                let nesting = u32::try_from(self.frames.len().saturating_sub(1))?;
                let defining_result = equality.is_some()
                    && matches!(
                        self.checker.typed.types.get(parent.subject),
                        Shape::Opaque(id, ..) if self.projection_owner == Some(id.owner)
                    );
                // The equation in a return contract checks its family inputs
                // when the defining body proves the hidden result.
                if !defining_result {
                    let written = equality.is_some() && self.signature_source.is_some();
                    self.retain_projection_application(site, projection, nesting, written)?;
                }
                self.checker.typed.types.get(projection)
            } else {
                parent.projection(member)
            };
            if let Some(equality) = equality {
                let result_site = site.child(equality);
                let result = self.lower_constraint_value(site, result_site, (parent, None))?;
                if self.checker.typed.types.get(result) == projection {
                    return Err(self
                        .checker
                        .error(result_site, "cycle in associated type normalization"));
                }
                if defer {
                    equations.push((site, projection, result));
                } else {
                    self.retain_member_equation(site, projection, result);
                }
            } else {
                let projection = self.checker.typed.types.intern(projection);
                for bound in self.checker.children(site, bounds) {
                    if let Syntax::Bound(true, None, name, _) = self.checker.syntax(bound)
                        && self.checker.capability(bound.child(name))
                            == Some(super::super::generics::SIZED)
                    {
                        return Err(self.checker.error(
                            bound,
                            "relaxed Sized bounds require a declared type parameter",
                        ));
                    }
                }
                self.lower_outlives(
                    site,
                    bounds,
                    Predicate::Type(projection, Region::Static),
                    (false, self.checker.typed.types.has_regions(projection)),
                    None,
                )?;
            }
        }
        for (site, projection, result) in equations {
            self.retain_member_equation(site, projection, result);
        }
        Ok(())
    }

    pub(super) fn constraint_name(&self, mut name: Site) -> FactResult<(Site, NameId)> {
        if let Syntax::Path(false, parts) = self.checker.syntax(name) {
            name = self
                .checker
                .children(name, parts)
                .next()
                .ok_or(Missing("constraint name"))?;
        }
        let name_site = match self.checker.syntax(name) {
            Syntax::Applied(base, ..) => name.child(base),
            _ => name,
        };
        Ok((
            name,
            self.checker
                .graph
                .modules
                .file(name_site.file)
                .name(name_site.node),
        ))
    }

    fn lower_constraint_value(
        &mut self,
        site: Site,
        result_site: Site,
        projection: (Application, Option<Shape<TypeId>>),
    ) -> Result<TypeId> {
        self.checker.typed.traits.results_mut()?.has_equations = true;
        let before = self.erased_binders;
        let outer = self.projection_equality.replace(projection);
        let requirement = self.projection_requirement;
        if self
            .frames
            .last()
            .is_some_and(|frame| matches!(frame.mode, LifetimeMode::Predicate))
        {
            self.projection_requirement = ProjectionRequirement::Bound(site);
        }
        let result = self.lower(result_site, 0);
        self.projection_equality = outer;
        self.projection_requirement = requirement;
        let result = result?.resolved_type()?;
        if self.erased_binders != before {
            self.checker.record_erased_binder(site);
        }
        Ok(result)
    }

    fn retain_member_equation(&mut self, site: Site, projection: Shape<TypeId>, result: TypeId) {
        let projection = self.checker.typed.types.intern(projection);
        self.predicates
            .push((site, Predicate::ProjectionEq(projection, result)));
    }

    pub(in crate::names::types::declarations) fn lower_captured_result_equations(
        &mut self,
        bound: Site,
        path: Site,
        receiver: TypeId,
        (subject_binder, subject_lifetime): (bool, bool),
        template: Option<(DefId, TypeId)>,
    ) -> Result<bool> {
        let Some(definition) = self.checker.resolved_type(path) else {
            return Ok(false);
        };
        if !self.checker.trait_bound_identity(definition)
            || self.checker.graph.call_trait(definition).is_some()
        {
            return Ok(false);
        }
        let (arguments, constraints) = self.trait_path_arguments(path)?;
        // Omitted arguments can depend on the substituted Self. Inherited
        // member lookup can likewise require an application of that Self.
        if constraints.is_empty()
            || arguments.1.len() != self.checker.generics.range(definition).len()
        {
            return Ok(false);
        }
        let mut equations = Vec::with_capacity(constraints.len());
        for site in constraints {
            let Syntax::Constraint(name, Some(value), _) = self.checker.syntax(site) else {
                return Ok(false);
            };
            let (name, ident) = self.constraint_name(site.child(name))?;
            let Some(member) = self
                .checker
                .typed
                .traits
                .results
                .as_ref()
                .and_then(|results| results.declaration(definition, ident))
            else {
                return Ok(false);
            };
            if !matches!(self.checker.syntax(name), Syntax::Name)
                || self.checker.family(member).is_some()
            {
                return Ok(false);
            }
            equations.push((site, site.child(value), member, None));
        }
        let before = self.bound_lifetime_state();
        let outer = std::mem::replace(
            &mut self.projection_requirement,
            ProjectionRequirement::Bound(path),
        );
        let goal = self.trait_goal_with_arguments(
            path,
            receiver.into(),
            definition,
            arguments,
            (&[], RegionOrigin::Annotation, false),
        );
        self.projection_requirement = outer;
        let mut application = goal?
            .resolve(&mut self.checker.typed.types, self.terms)
            .map_err(|failure| self.checker.error(path, failure.message()))?
            .ok_or_else(|| self.checker.error(path, UNSATISFIED))?;
        self.record_bound_lifetimes(
            bound,
            application,
            (subject_binder, subject_lifetime),
            before,
        );
        // The left side uses the enclosing projection under the new binder.
        // Keep its shape available to cycle checking while lowering the RHS.
        let types = &mut self.checker.typed.types;
        let shape = types.get(receiver);
        self.substitutions.reset();
        let receiver = self.substitutions.projection_shape(
            types,
            shape,
            0,
            &super::super::quantified::shift_trait_subject,
        );
        self.substitutions.reset();
        for (site, value, _, result) in &mut equations {
            self.checker.spend_trait_work(*site)?;
            *result =
                Some(self.lower_constraint_value(*site, *value, (application, Some(receiver)))?);
        }
        application.subject = self.checker.typed.types.intern(receiver);
        self.predicates.push((bound, Predicate::Trait(application)));
        self.retain_trait_predicate_template(template);
        for (site, value, member, result) in equations {
            let result = result.ok_or(Missing("result type"))?;
            let projection = application.projection(member);
            if self.checker.typed.types.get(result) == projection {
                return Err(self
                    .checker
                    .error(value, "cycle in associated type normalization"));
            }
            self.retain_member_equation(site, projection, result);
        }
        Ok(true)
    }

    fn constraint_member(
        &mut self,
        site: Site,
        application: Application,
        name: NameId,
    ) -> Result<Option<(DefId, Application)>> {
        let lookup = |checker: &Checker<'_>, trait_def| {
            checker
                .typed
                .traits
                .results
                .as_ref()?
                .declaration(trait_def, name)
        };
        if let Some(member) = lookup(self.checker, application.definition) {
            return Ok(Some((member, application)));
        }
        let mut pending = vec![application];
        let mut seen = HashSet::from_iter([application]);
        let mut found = None;
        while let Some(goal) = pending.pop() {
            self.checker.spend_trait_work(site)?;
            self.checker.require_trait_environment(goal.definition)?;
            let mut parents: Vec<Application> = self
                .checker
                .typed
                .traits
                .supertraits
                .get(&goal.definition)
                .into_iter()
                .flatten()
                .map(|&(_, parent)| parent)
                .collect();
            if let Some(&identity) = self.checker.typed.traits.identities.get(&goal.definition) {
                for &(clause_site, predicate) in self.checker.owner_predicates(goal.definition) {
                    if let Predicate::Trait(parent) = predicate
                        && parent.subject == identity.subject
                        && !self.checker.indirect_self_bound(clause_site)
                    {
                        parents.push(parent);
                    }
                }
            }
            if parents.is_empty() {
                continue;
            }
            let schema = self.checker.typed.traits.schemas[&goal.definition];
            let types = &self.checker.typed.types;
            let lifetimes = types.region_lists.get(goal.lifetimes).to_vec();
            let arguments = types.arguments.get(goal.arguments).to_vec();
            let mut env = TypeEnvironment::new(
                self.checker,
                site,
                (schema.self_def, goal.subject),
                goal.definition,
                &lifetimes,
                &arguments,
            );
            for parent in parents {
                let parent = env.application(parent)?;
                if seen.insert(parent) {
                    if let Some(member) = lookup(env.checker, parent.definition)
                        && found.replace((member, parent)).is_some()
                    {
                        return Err(env
                            .checker
                            .error(site, "ambiguous associated type constraint"));
                    }
                    pending.push(parent);
                }
            }
        }
        Ok(found)
    }
}
