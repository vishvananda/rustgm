use super::{
    Annotation, Application, Argument, Assumptions, Capability, CapabilityCause, Checker, DefId,
    Formation, GenericKind, Goal, HashMap, LIFETIME_CONTRACT, List, Missing, NominalApplications,
    NonZeroU32, Predicate, Proof, Region, RegionOrigin, Result, Shape, Site, Substitute, Term,
    Terms, TraitProof, TypeEnvironment, TypeId, TypedCrate, Types, closed_type,
    nominal_requirement, open_family_slot, open_family_slot_after, projections, regions,
};
use crate::names::types::FactResult;
use crate::names::types::declarations::generics::substitute::{DeferredFamily, Scratch};
use projections::FamilyDemand;
use regions::quantified::Id as QuantifierId;

pub(super) type SignatureQuantifiers = HashMap<(TypeId, QuantifierId), QuantifierId>;

impl Annotation<'_, '_> {
    pub(in crate::names::types::declarations::traits) fn lower_family_arguments(
        &mut self,
        site: Site,
        member: Site,
        def: DefId,
    ) -> Result<(List, List)> {
        use super::generics::split_arguments;
        let (lifetimes, written) = split_arguments(self.checker, member)?;
        let own_regions = self.checker.family_own_regions(def)? as usize;
        let parameters = self.checker.generics.range(def);
        if written.len() > parameters.len() || lifetimes.len() > own_regions {
            return Err(self.checker.error(site, "too many generic arguments"));
        }
        if written.len() != parameters.len() || lifetimes.len() != own_regions {
            return Err(self
                .checker
                .error(site, "missing required generic argument"));
        }
        let mut regions = Vec::with_capacity(lifetimes.len());
        for source in lifetimes {
            regions.push(self.lifetime_with_origin(
                source,
                Some(source),
                RegionOrigin::Annotation,
            )?);
        }
        let mut arguments = Vec::with_capacity(written.len());
        for (slot, source) in parameters.zip(written) {
            let parameter = self.checker.generics.parameters[slot];
            let argument = match parameter.kind {
                GenericKind::Type => {
                    let term = self.lower(source, 0)?;
                    let Some(ty) = term.concrete() else {
                        return Err(self.checker.error(
                            source,
                            "associated family argument requires completed inference",
                        ));
                    };
                    ty.into()
                }
                GenericKind::Const => self.generic_const_argument(source, parameter.def)?,
                GenericKind::Lifetime => unreachable!(),
            };
            arguments.push(argument);
        }
        let types = &mut self.checker.typed.types;
        let regions = types.region_lists.intern(&regions);
        let arguments = types.arguments.intern(&arguments);
        Ok((regions, arguments))
    }

    pub(in crate::names::types::declarations::traits) fn written_family_projection(
        &mut self,
        site: Site,
        member: Site,
        def: DefId,
        goal: Goal,
    ) -> Result<Term> {
        let family = self.lower_family_arguments(member, member, def)?;
        let nesting = u32::try_from(self.frames.len().saturating_sub(1))?;
        if self.local_projections.is_some() && self.regions.is_some() {
            let args = self.checker.typed.types.arguments.get(family.1).to_vec();
            return self.apply_deferred_family_projection(FamilyDemand {
                site,
                nesting,
                member: def,
                goal,
                template: None,
                scope: None,
                family: Box::new(DeferredFamily {
                    regions: family.0,
                    arguments: args,
                }),
            });
        }
        self.apply_family_projection(site, def, &goal, family, nesting, true)
    }

    pub(in crate::names::types::declarations::traits) fn apply_deferred_family_projection(
        &mut self,
        mut demand: FamilyDemand,
    ) -> Result<Term> {
        if let (Some(work), Some(regions), Some(assumptions)) = (
            &mut self.local_projections,
            self.regions.as_deref_mut(),
            self.projection_assumptions,
        ) {
            demand.scope = work.demand_family_scope();
            return work.pending().lower_family(
                self.checker,
                self.terms,
                assumptions,
                regions,
                demand,
            );
        }
        let FamilyDemand {
            site,
            nesting,
            member,
            goal,
            family,
            template,
            ..
        } = demand;
        let family = family
            .resolve(&mut self.checker.typed.types, self.terms)
            .map_err(|failure| self.checker.error(site, failure.message()))?
            .ok_or_else(|| {
                self.checker
                    .error(site, "associated family arguments remain unresolved")
            })?;
        self.apply_family_projection(site, member, &goal, family, nesting, template.is_none())
    }

    pub(in crate::names::types::declarations::traits) fn apply_family_projection(
        &mut self,
        site: Site,
        def: DefId,
        goal: &Goal,
        family: (List, List),
        nesting: u32,
        written: bool,
    ) -> Result<Term> {
        let goal = goal
            .resolve(&mut self.checker.typed.types, self.terms)
            .map_err(|failure| self.checker.error(site, failure.message()))?
            .ok_or_else(|| {
                self.checker
                    .error(site, "associated projection inputs remain unresolved")
            })?;
        let projection = self.checker.family_projection(def, goal, family);
        if written
            && self.checker.inspect_generics
            && self.signature_source.is_some()
            && self.frames.len() == 1
            && let Some(owner) = self.projection_owner
        {
            let declared_method = self
                .checker
                .typed
                .traits
                .method_traits
                .get(&owner)
                .is_some_and(|&(definition, _)| definition == goal.definition);
            if declared_method {
                self.checker
                    .retain_family_signature_quantifiers(site, projection, def)?;
            }
            if declared_method || self.projection_parent.is_none() {
                let close = declared_method
                    && goal.subject
                        == self.checker.typed.traits.identities[&goal.definition].subject;
                self.checker.retain_signature_family_arguments(
                    family.1,
                    self.frames[0].next,
                    close,
                )?;
            }
            if declared_method
                && matches!(
                    self.frames[0].mode,
                    super::super::super::LifetimeMode::Predicate
                )
                && self.checker.borrowed_family_projection(projection)
            {
                self.checker
                    .retain_scoped_family_body_type(projection, self.frames[0].next)?;
            }
        }
        let result = if self.checker.closed_family_application(goal, family) {
            self.checker
                .normalize_closed_family(site, projection, (def, goal))?
        } else if self.projection_owner.is_some() || self.projection_alias.is_some() {
            self.retain_projection_application(site, projection, nesting, written)?;
            let owner = self.projection_parent.or(self.projection_owner);
            if let Some(owner) = owner
                && self.checker.matches_family_owner(owner, goal, nesting)
            {
                let signature_binders = (written
                    && self.checker.inspect_generics
                    && self.signature_source.is_some()
                    && nesting == 0
                    && matches!(
                        self.frames[0].mode,
                        super::super::super::LifetimeMode::Output
                    ))
                .then(|| self.frames[0].next);
                self.checker
                    .instantiate_own_family(site, def, owner, family, (nesting, signature_binders))?
                    .unwrap_or(projection)
            } else if written
                && (self.checker.inspect_generics || self.checker.for_lowir)
                && nesting == 0
                && self.signature_source.is_none()
                && self.projection_alias.is_none()
                && owner.is_some_and(|def| {
                    matches!(
                        self.checker.graph.def(def).kind,
                        crate::names::Kind::Struct | crate::names::Kind::Enum
                    )
                })
                && goal.has_concrete_inputs(&self.checker.typed.types)
            {
                self.checker
                    .scoped_erased_family_view(site, def, goal, self.frames[0].next)?
                    .unwrap_or(projection)
            } else if self.checker.for_lowir
                || self.checker.inspect_generics
                    && self.checker.closed_trait(goal)
                    && self.signature_source.is_some()
                    && self.projection_parent.is_none()
            {
                self.normalize_scoped_callable(site, projection, def, goal, written)?
            } else {
                projection
            }
        } else {
            return Err(self.checker.error(
                site,
                "associated family projection requires a scoped application proof",
            ));
        };
        if written && self.checker.inspect_traits {
            self.checker
                .typed
                .retain_normalized_node(site, projection, result);
        }
        Ok(result.into())
    }
}

#[derive(Default)]
pub(super) struct ClosedWork {
    solver: TraitProof,
    terms: Terms,
    proof: Proof,
    applications: NominalApplications,
}

impl Checker<'_> {
    fn retain_signature_family_arguments(
        &mut self,
        arguments: List,
        binders: u32,
        close: bool,
    ) -> FactResult<()> {
        if !self.has_regional_family_arguments(arguments)? {
            return Ok(());
        }
        let typed = &mut self.typed;
        let views = &mut typed.traits.families_mut()?.signature_views;
        let rebase = &mut views.get_or_insert_with(Box::default).rebase;
        let argument = |types: &Types, index| match types.arguments.get(arguments)[index] {
            Argument::Type(ty) => ty.concrete().filter(|&ty| types.has_regions(ty)),
            Argument::Const(_) => None,
        };
        let count = typed.types.arguments.get(arguments).len();
        // Open the whole application in one scope, leaving the local
        // binders of its callable arguments intact.
        rebase.reset();
        for index in 0..count {
            if let Some(ty) = argument(&typed.types, index) {
                rebase.rewrite(&mut typed.types, ty, 0, &|region, depth| {
                    open_family_slot(region, depth, binders)
                });
            }
        }
        if close {
            for index in 0..count {
                let Some(ty) = argument(&typed.types, index) else {
                    continue;
                };
                rebase.retain_static_callable_shape(&mut typed.types, ty, binders);
            }
        }
        Ok(())
    }

    fn retain_family_signature_quantifiers(
        &mut self,
        site: Site,
        projection: TypeId,
        member: DefId,
    ) -> Result<()> {
        let quantified_outlives = |typed: &TypedCrate, predicate| {
            matches!(predicate, Predicate::ForAll(id)
                if matches!(typed.quantified(id).predicate, Predicate::Type(..) | Predicate::Region(..)))
        };
        if self.typed.contracts.quantifiers.get().is_none()
            || !self
                .require_family(member)?
                .predicates
                .iter()
                .any(|&(_, predicate)| quantified_outlives(&self.typed, predicate))
        {
            return Ok(());
        }
        // The written application owns these substituted clauses before
        // the signature is published. Defer proof to header validation.
        self.with_family_application(
            site,
            projection,
            |_, _, _| Ok(true),
            |env, member, _| {
                let count = env.checker.require_family(member)?.predicates.len();
                for index in 0..count {
                    let predicate = env.checker.require_family(member)?.predicates[index].1;
                    if let Predicate::ForAll(id) = predicate
                        && quantified_outlives(&env.checker.typed, predicate)
                        && env
                            .checker
                            .signature_family_quantifier(projection, id)
                            .is_none()
                    {
                        let Predicate::ForAll(applied) = env.predicate(predicate)? else {
                            unreachable!();
                        };
                        env.checker.note_header_type_publication();
                        env.checker
                            .typed
                            .traits
                            .families_mut()?
                            .signature_quantifiers
                            .get_or_insert_with(Box::default)
                            .insert((projection, id), applied);
                    }
                }
                Ok(())
            },
        )
    }

    fn signature_family_quantifier(
        &self,
        projection: TypeId,
        id: QuantifierId,
    ) -> Option<Predicate> {
        self.typed
            .traits
            .results
            .as_ref()?
            .families
            .as_ref()?
            .signature_quantifiers
            .as_ref()?
            .get(&(projection, id))
            .copied()
            .map(Predicate::ForAll)
    }

    pub(in crate::names::types) fn has_associated_families(&self) -> bool {
        self.typed
            .traits
            .results
            .as_ref()
            .is_some_and(|results| results.families.is_some())
    }

    pub(in crate::names::types) fn family_projection(
        &mut self,
        member: DefId,
        goal: Application,
        family: (List, List),
    ) -> TypeId {
        let types = &mut self.typed.types;
        let inputs = types.arguments.with_family(goal.arguments, family);
        types.intern(Shape::Projection(
            member,
            goal.subject,
            goal.lifetimes,
            inputs,
        ))
    }

    pub(in crate::names::types::declarations::traits) fn closed_family_application(
        &self,
        goal: Application,
        (regions, arguments): (List, List),
    ) -> bool {
        let types = &self.typed.types;
        // An opaque parent is resolved from its published contract even
        // when every input lifetime and type argument is closed.
        !matches!(types.get(goal.subject), Shape::Opaque(..))
            && self.closed_trait(goal)
            && types
                .region_lists
                .get(regions)
                .iter()
                .all(|&region| region == Region::Static)
            && types
                .arguments
                .get(arguments)
                .iter()
                .all(|argument| match *argument {
                    Argument::Type(ty) => ty
                        .concrete()
                        .is_some_and(|ty| closed_type(types, ty, false)),
                    Argument::Const(value) => value.is_closed(),
                })
    }

    pub(in crate::names::types::declarations::traits) fn matches_family_owner(
        &mut self,
        owner: DefId,
        goal: Application,
        nesting: u32,
    ) -> bool {
        let Some(expected) = self
            .typed
            .traits
            .results
            .as_ref()
            .and_then(|results| results.impl_application(owner))
        else {
            return false;
        };
        let types = &mut self.typed.types;
        super::generics::rebase_callable_goal(
            types,
            &mut regions::substitute::Substituter::default(),
            goal,
            nesting,
        ) == Some(expected)
    }

    pub(in crate::names::types::declarations::traits) fn instantiate_own_family(
        &mut self,
        site: Site,
        member: DefId,
        owner: DefId,
        (regions, arguments): (List, List),
        (nesting, signature_binders): (u32, Option<u32>),
    ) -> Result<Option<TypeId>> {
        let Some(definition) = self.typed.traits.results()?.find_definition(owner, member) else {
            return Ok(None);
        };
        if self.generics.alias_is_active(definition) {
            return Err(self.error(site, "cycle in associated type normalization"));
        }
        let result = self.complete_selected_type(site, definition)?;
        let captures = self.family(definition).map_or(0, |family| family.captures);
        if let Some(binders) = signature_binders
            && self.has_regional_family_arguments(arguments)?
            && let Some(selected) = self.forwarded_signature_application(
                owner,
                (member, definition, result),
                (regions, arguments),
                binders,
            )?
        {
            return Ok(Some(selected));
        }
        let mut lifetimes: Vec<_> = (0..captures)
            .map(|index| Region::Bound {
                depth: nesting,
                index,
            })
            .collect();
        lifetimes.extend_from_slice(self.typed.types.region_lists.get(regions));
        let family_arguments = self.typed.types.arguments.get(arguments).to_vec();
        let parent = self.rigid_arguments(owner)?;
        let self_type = self.typed.definitions[owner.index()]
            .ok_or(Missing("type of a resolved definition"))?;
        let mut env =
            TypeEnvironment::new(self, site, (owner, self_type), owner, &lifetimes, &parent);
        env.inherited = Some((definition, &family_arguments));
        env.ty(result).map(Some)
    }

    pub(in crate::names::types::declarations::traits) fn has_regional_family_arguments(
        &self,
        arguments: List,
    ) -> FactResult<bool> {
        let types = &self.typed.types;
        for &argument in types.arguments.get(arguments) {
            if let Argument::Type(ty) = argument
                && types.has_regions(ty.concrete().ok_or(Missing("concrete family argument"))?)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn forwarded_signature_application(
        &mut self,
        owner: DefId,
        (member, definition, template): (DefId, DefId, TypeId),
        (regions, arguments): (List, List),
        binders: u32,
    ) -> FactResult<Option<TypeId>> {
        let types = &self.typed.types;
        let Some(application) = self
            .typed
            .traits
            .results
            .as_ref()
            .and_then(|results| results.impl_application(owner))
        else {
            return Ok(None);
        };
        let Some(definition_family) = self.family(definition) else {
            return Ok(None);
        };
        let Shape::Reference(mutable, Region::Bound { depth: 0, index }, referent) =
            types.get(application.subject)
        else {
            return Ok(None);
        };
        let Shape::Projection(target, subject, lifetimes, inputs) = types.get(template) else {
            return Ok(None);
        };
        if (target, subject, lifetimes) != (member, referent, application.lifetimes)
            || types.arguments.get(inputs) != types.arguments.get(application.arguments)
            || binders <= index
            || !types
                .region_lists
                .get(regions)
                .iter()
                .any(|region| matches!(region, Region::Bound { depth: 0, .. }))
        {
            return Ok(None);
        }
        let (formal_regions, formal_arguments) = types.arguments.family_arguments(inputs);
        let identity_regions = (definition_family.captures..definition_family.regions)
            .map(|index| Region::Bound { depth: 0, index });
        if !types
            .region_lists
            .get(formal_regions)
            .iter()
            .copied()
            .eq(identity_regions)
        {
            return Ok(None);
        }
        let arguments_to_match = types.arguments.get(formal_arguments);
        let rigid = self.rigid_argument_iter(definition);
        if rigid.len() != arguments_to_match.len() {
            return Ok(None);
        }
        for (expected, &actual) in rigid.zip(arguments_to_match) {
            if expected? != actual {
                return Ok(None);
            }
        }

        let crate_data = &mut self.typed;
        let views = &mut crate_data.traits.families_mut()?.signature_views;
        let rebase = &mut views.get_or_insert_with(Box::default).rebase;
        let types = &mut crate_data.types;
        let open = |region, depth| open_family_slot(region, depth, binders);
        types.intern(Shape::Reference(
            mutable,
            open(Region::Bound { depth: 0, index }, 0),
            referent,
        ));
        rebase.reset();
        let opened_arguments = rebase.arguments(types, arguments, 0, &open);
        types.intern(Shape::Reference(mutable, Region::Static, referent));
        let witness =
            open_family_slot_after(Region::Bound { depth: 0, index }, 0, binders, binders);
        types.intern(Shape::Reference(mutable, witness, referent));

        // The body's output and the symbolic output share substitutions for
        // the family's inputs. The second open belongs to signature proof.
        let opened = rebase.application(
            types,
            Application {
                subject: referent,
                ..application
            },
            &open,
        );
        let opened_regions = rebase.regions(types, regions, 0, &open);
        let opened_inputs = types
            .arguments
            .with_family(opened.arguments, (opened_regions, opened_arguments));
        types.intern(Shape::Projection(
            member,
            opened.subject,
            opened.lifetimes,
            opened_inputs,
        ));
        let inputs = types
            .arguments
            .with_family(application.arguments, (regions, arguments));
        let selected = types.intern(Shape::Projection(member, referent, lifetimes, inputs));
        rebase.reset();
        rebase.arguments(types, arguments, 0, &|region, depth| {
            open_family_slot_after(region, depth, binders, binders)
        });
        Ok(Some(selected))
    }

    pub(in crate::names::types::declarations::traits) fn family_application_requirements(
        &mut self,
        site: Site,
        projection: TypeId,
        predicates: &mut Vec<Predicate>,
    ) -> Result<()> {
        self.with_family_application(
            site,
            projection,
            |checker, member, arguments| {
                Ok(!checker.require_family(member)?.predicates.is_empty()
                    || arguments
                        .iter()
                        .any(|argument| matches!(argument, Argument::Type(_))))
            },
            |env, member, family_arguments| {
                for index in 0..env.checker.require_family(member)?.predicates.len() {
                    let predicate = env.checker.require_family(member)?.predicates[index].1;
                    let applied = if let Predicate::ForAll(id) = predicate
                        && let Some(applied) =
                            env.checker.signature_family_quantifier(projection, id)
                    {
                        applied
                    } else {
                        env.predicate(predicate)?
                    };
                    if !matches!(applied, Predicate::Capability(ty, capability, _)
                    if capability.holds(&env.checker.typed.types, ty))
                    {
                        predicates.push(applied);
                    }
                }
                for (slot, argument) in env.checker.generics.range(member).zip(family_arguments) {
                    if let Argument::Type(ty) = *argument {
                        let ty = ty.concrete().ok_or(Missing("concrete family argument"))?;
                        predicates.push(Predicate::WellFormed(ty));
                        if env.checker.generics.parameters[slot].sized
                            && !env.checker.typed.types.sized(ty)
                        {
                            predicates.push(Predicate::Capability(
                                ty,
                                Capability::Sized,
                                CapabilityCause::Argument,
                            ));
                        }
                    }
                }
                Ok(())
            },
        )
    }

    pub(in crate::names::types::declarations::traits) fn family_result_predicates(
        &mut self,
        site: Site,
        projection: TypeId,
        predicates: &mut Vec<(Site, Predicate)>,
    ) -> Result<()> {
        self.with_family_application(
            site,
            projection,
            |checker, member, _| {
                Ok(!checker
                    .typed
                    .traits
                    .results()?
                    .written_contract(member)
                    .is_empty())
            },
            |env, member, _| {
                let count = env
                    .checker
                    .typed
                    .traits
                    .results()?
                    .written_contract(member)
                    .len();
                for index in 0..count {
                    let predicate =
                        env.checker.typed.traits.results()?.written_contract(member)[index].1;
                    predicates.push((site, env.predicate(predicate)?));
                }
                Ok(())
            },
        )
    }

    fn with_family_application(
        &mut self,
        site: Site,
        projection: TypeId,
        needs_environment: impl FnOnce(&Self, DefId, &[Argument]) -> FactResult<bool>,
        apply: impl FnOnce(&mut TypeEnvironment<'_, '_, '_>, DefId, &[Argument]) -> Result<()>,
    ) -> Result<()> {
        let (member, goal) = self.projection_goal(projection);
        let Shape::Projection(_, _, _, inputs) = self.typed.types.get(projection) else {
            unreachable!();
        };
        self.require_written_result_contract(member)?;
        let types = &self.typed.types;
        let (family_regions, family_arguments) = types.arguments.family_arguments(inputs);
        let family_arguments = types.arguments.get(family_arguments);
        if !needs_environment(self, member, family_arguments)? {
            return Ok(());
        }
        let family_arguments = family_arguments.to_vec();
        let mut trait_regions = types.region_lists.get(goal.lifetimes).to_vec();
        trait_regions.extend_from_slice(types.region_lists.get(family_regions));
        let trait_arguments = types.arguments.get(goal.arguments).to_vec();
        let schema = self.typed.traits.schemas[&goal.definition];
        let mut env = TypeEnvironment::new(
            self,
            site,
            (schema.self_def, goal.subject),
            goal.definition,
            &trait_regions,
            &trait_arguments,
        );
        env.inherited = Some((member, &family_arguments));
        apply(&mut env, member, &family_arguments)
    }

    pub(in crate::names::types::declarations::traits) fn normalize_closed_family(
        &mut self,
        site: Site,
        projection: TypeId,
        (member, goal): (DefId, Application),
    ) -> Result<TypeId> {
        if let Some(result) = self.closed_projection_result(projection) {
            return Ok(result);
        }
        let Shape::Projection(_, _, _, inputs) = self.typed.types.get(projection) else {
            unreachable!();
        };
        let result = self.instantiate_closed_family(site, member, goal, inputs)?;
        if self.status.aggregate_properties_ready {
            self.check_closed_family(site, member, goal, inputs)?;
        } else {
            self.typed
                .traits
                .results_mut()?
                .families
                .as_mut()
                .ok_or(Missing("associated type families"))?
                .pending_closed
                .push((site, projection));
        }
        self.note_header_type_publication();
        self.retain_closed_projection_result(projection, result)?;
        Ok(result)
    }

    pub(in crate::names::types::declarations::traits) fn validate_closed_families(
        &mut self,
    ) -> Result<()> {
        let Some(families) = self
            .typed
            .traits
            .results
            .as_mut()
            .and_then(|results| results.families.as_mut())
        else {
            return Ok(());
        };
        for (site, projection) in std::mem::take(&mut families.pending_closed) {
            let (member, goal) = self.projection_goal(projection);
            let Shape::Projection(_, _, _, inputs) = self.typed.types.get(projection) else {
                unreachable!();
            };
            self.check_closed_family(site, member, goal, inputs)?;
        }
        Ok(())
    }

    fn check_closed_family(
        &mut self,
        site: Site,
        member: DefId,
        goal: Application,
        family: List,
    ) -> Result<()> {
        let mut work = self
            .typed
            .traits
            .results_mut()?
            .families
            .as_mut()
            .ok_or(Missing("associated type families"))?
            .closed_work
            .take()
            .unwrap_or_default();
        let result = work.check(self, site, member, goal, family);
        self.typed
            .traits
            .results_mut()?
            .families
            .as_mut()
            .ok_or(Missing("associated type families"))?
            .closed_work = Some(work);
        result
    }

    fn instantiate_closed_family(
        &mut self,
        site: Site,
        member: DefId,
        goal: Application,
        family: List,
    ) -> Result<TypeId> {
        let (_, owner, selected_lifetimes, selected_arguments) = self
            .select_projection_parent(site, goal, projections::MISSING_IMPLEMENTATION)?
            .at(site);
        self.instantiate_selected_family(
            site,
            member,
            (owner, selected_arguments, selected_lifetimes),
            family,
        )
    }

    pub(in crate::names::types::declarations::traits) fn instantiate_selected_family(
        &mut self,
        site: Site,
        member: DefId,
        selection: (DefId, List, List),
        family: List,
    ) -> Result<TypeId> {
        let template = self.selected_family_template(site, selection.0, member)?;
        self.instantiate_family_template(site, selection, template, family)
    }

    pub(in crate::names::types::declarations::traits) fn selected_family_template(
        &mut self,
        site: Site,
        owner: DefId,
        member: DefId,
    ) -> Result<(DefId, TypeId)> {
        let definition = self
            .typed
            .traits
            .results()?
            .find_definition(owner, member)
            .ok_or_else(|| {
                self.error(site, "implementation is missing a required associated type")
            })?;
        let mut result = self.complete_selected_type(site, definition)?;
        // Apply the definition's equalities before substituting a concrete
        // argument for X. Otherwise a tuple containing X::Out can keep an
        // unsized element even when the family requires X::Out = u8.
        if !self.typed.types.well_formed(result) && self.typed.types.contains_projection(result) {
            let mut equations = Assumptions::default();
            let family = self.require_family(definition)?;
            for &(_, predicate) in self
                .owner_predicates(owner)
                .iter()
                .chain(&family.predicates)
            {
                if let Predicate::ProjectionEq(left, right) = predicate {
                    equations.record_equation(left, right);
                }
            }
            equations.normalize_equations(self, site, std::slice::from_mut(&mut result), 0)?;
        }
        Ok((definition, result))
    }

    pub(in crate::names::types::declarations::traits) fn instantiate_family_template(
        &mut self,
        site: Site,
        (owner, selected_arguments, selected_lifetimes): (DefId, List, List),
        (definition, result): (DefId, TypeId),
        family: List,
    ) -> Result<TypeId> {
        let types = &self.typed.types;
        let (family_regions, family_arguments) = types.arguments.family_arguments(family);
        let mut regions = types.region_lists.get(selected_lifetimes).to_vec();
        regions.extend_from_slice(types.region_lists.get(family_regions));
        let arguments = types.arguments.get(selected_arguments).to_vec();
        let family_arguments = types.arguments.get(family_arguments).to_vec();
        let self_type = self.typed.definitions[owner.index()]
            .ok_or(Missing("type of a resolved definition"))?;
        let mut env =
            TypeEnvironment::new(self, site, (owner, self_type), owner, &regions, &arguments);
        env.inherited = Some((definition, &family_arguments));
        env.ty(result)
    }

    pub(in crate::names::types::declarations::traits) fn instantiate_signature_family(
        &mut self,
        site: Site,
        selection: (DefId, List, List),
        template: (DefId, TypeId),
        inputs: List,
        binders: u32,
    ) -> Result<TypeId> {
        let work = &mut self
            .typed
            .traits
            .results_mut()?
            .families
            .as_mut()
            .ok_or(Missing("associated type families"))?
            .signature_views;
        let mut scratch = work.take().unwrap_or_default();
        let result = scratch
            .instantiate(self, site, selection, template, (inputs, binders))
            .and_then(|_| scratch.instantiate(self, site, selection, template, (inputs, 0)));
        self.typed
            .traits
            .results_mut()?
            .families
            .as_mut()
            .ok_or(Missing("associated type families"))?
            .signature_views = scratch.reusable().then_some(scratch);
        result
    }

    pub(in crate::names::types::declarations::traits) fn retain_scoped_family_body_type(
        &mut self,
        ty: TypeId,
        binders: u32,
    ) -> FactResult<()> {
        let typed = &mut self.typed;
        let views = &mut typed.traits.families_mut()?.signature_views;
        let work = views.get_or_insert_with(Box::default);
        work.rebase.reset();
        work.rebase
            .rewrite(&mut typed.types, ty, 0, &|region, depth| {
                open_family_slot(region, depth, binders)
            });
        Ok(())
    }

    pub(in crate::names::types::declarations::traits) fn retain_forwarded_family_parent(
        &mut self,
        parent: TypeId,
        binders: u32,
    ) -> FactResult<()> {
        let types = &mut self.typed.types;
        let Shape::Reference(mutable, Region::Bound { depth: 0, index }, referent) =
            types.get(parent)
        else {
            unreachable!();
        };
        // The written reference parent, lookup, and selected witness each
        // use their own view of the receiver before the result is formed.
        let slot = NonZeroU32::MIN
            .checked_add(index)
            .ok_or(Missing("representable lifetime slot"))?;
        for region in [
            Region::Pending(slot),
            Region::Static,
            Region::Pending(
                slot.checked_add(binders)
                    .ok_or(Missing("representable lifetime slot"))?,
            ),
        ] {
            types.intern(Shape::Reference(mutable, region, referent));
        }
        Ok(())
    }
}

#[derive(Default)]
pub(in crate::names::types::declarations::traits) struct ScopedFamilySubstitution {
    regions: Vec<Region>,
    arguments: Vec<Argument>,
    family_arguments: Vec<Argument>,
    scratch: Scratch,
    terms: Terms,
    rebase: regions::substitute::Substituter,
}

impl ScopedFamilySubstitution {
    pub(in crate::names::types::declarations::traits) fn reusable(&self) -> bool {
        self.regions
            .capacity()
            .max(self.arguments.capacity())
            .max(self.family_arguments.capacity())
            <= 64
    }

    pub(in crate::names::types::declarations::traits) fn instantiate(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        (owner, arguments, lifetimes): (DefId, List, List),
        (definition, result): (DefId, TypeId),
        (family, body_binders): (List, u32),
    ) -> Result<TypeId> {
        let types = &mut checker.typed.types;
        let (family_regions, family_arguments) = types.arguments.family_arguments(family);
        self.regions.clear();
        self.regions
            .extend_from_slice(types.region_lists.get(lifetimes));
        self.regions
            .extend_from_slice(types.region_lists.get(family_regions));
        self.arguments.clear();
        self.arguments
            .extend_from_slice(types.arguments.get(arguments));
        self.family_arguments.clear();
        self.family_arguments
            .extend_from_slice(types.arguments.get(family_arguments));
        if body_binders != 0 {
            let open = |region, depth| open_family_slot(region, depth, body_binders);
            for region in &mut self.regions {
                *region = open(*region, 0);
            }
            self.rebase.reset();
            for argument in &mut self.family_arguments {
                if let Argument::Type(ty) = *argument {
                    *argument = self
                        .rebase
                        .rewrite(types, ty.resolved_type()?, 0, &open)
                        .into();
                }
            }
        }
        let self_type = checker.typed.definitions[owner.index()]
            .ok_or(Missing("type of a resolved definition"))?;
        let generics = &checker.generics;
        let arguments = &self.arguments;
        let family_arguments = &self.family_arguments;
        // Open lifetimes and type captures in one pass. Intermediate
        // shapes would contain witness slots paired with formal types.
        let applied = Substitute::new(types, &mut self.terms, checker.graph, site, |parameter| {
            if parameter == owner {
                Some(self_type.into())
            } else {
                generics
                    .argument(owner, arguments, parameter)
                    .or_else(|| generics.argument(definition, family_arguments, parameter))
            }
        })
        .with_family_lifetimes(&self.regions)
        .apply_reusing(result, &mut self.scratch);
        self.terms.reset();
        Ok(applied?.resolved_type()?)
    }
}

impl ClosedWork {
    fn check(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        member: DefId,
        goal: Application,
        family: List,
    ) -> Result<()> {
        checker.require_written_result_contract(member)?;
        let types = &checker.typed.types;
        let (family_regions, family_arguments) = types.arguments.family_arguments(family);
        let family_arguments = types.arguments.get(family_arguments).to_vec();
        let mut trait_regions = types.region_lists.get(goal.lifetimes).to_vec();
        trait_regions.extend_from_slice(types.region_lists.get(family_regions));
        let trait_arguments = types.arguments.get(goal.arguments).to_vec();
        let schema = checker.typed.traits.schemas[&goal.definition];
        self.proof.start(0, 0, &[]);
        let assumptions = Assumptions::default();
        let mut env = TypeEnvironment::new(
            checker,
            site,
            (schema.self_def, goal.subject),
            goal.definition,
            &trait_regions,
            &trait_arguments,
        );
        env.inherited = Some((member, &family_arguments));
        for index in 0..env.checker.require_family(member)?.predicates.len() {
            let predicate = env.checker.require_family(member)?.predicates[index].1;
            let predicate = env.predicate(predicate)?;
            Formation::require(
                env.checker,
                site,
                predicate,
                &assumptions,
                (&mut self.proof, &mut self.solver, &mut self.terms),
            )?;
        }
        self.check_arguments(env.checker, site, member, &family_arguments, &assumptions)?;
        self.proof
            .prove_capabilities(&env.checker.typed, env.checker.graph, site, [])?;
        self.proof
            .check_outlives(env.checker.graph, site, LIFETIME_CONTRACT)
    }

    fn check_arguments(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        member: DefId,
        arguments: &[Argument],
        assumptions: &Assumptions,
    ) -> Result<()> {
        for (slot, &argument) in checker.generics.range(member).zip(arguments) {
            let Argument::Type(ty) = argument else {
                continue;
            };
            let ty = ty.resolved_type()?;
            if checker.generics.parameters[slot].sized && !checker.typed.types.sized(ty) {
                return Err(checker.error(site, "generic argument must be sized"));
            }
            if !checker.typed.types.well_formed(ty) {
                return Err(checker.error(site, "associated family argument must be well-formed"));
            }
            self.proof.well_formed(&checker.typed, ty, false, site);
            self.applications.start([ty]);
            let mut substitute = regions::substitute::Substituter::default();
            while let Some((nominal, depth)) = self.applications.next(&checker.typed.types) {
                for predicate in checker.nominal_requirements(site, nominal, false)? {
                    if let Some(predicate) = nominal_requirement(
                        &mut checker.typed.types,
                        &mut substitute,
                        predicate,
                        depth,
                    ) {
                        Formation::require(
                            checker,
                            site,
                            predicate,
                            assumptions,
                            (&mut self.proof, &mut self.solver, &mut self.terms),
                        )?;
                    }
                }
            }
        }
        Ok(())
    }
}
