use super::super::Argument;
use super::super::generics::{rebase_callable_goal, rebase_callable_types};
use super::{
    Annotation, Application, Assumptions, CONST_CAPTURE, Checker, Children, DefId, Goal, HashMap,
    HashSet, ItemKind, Missing, NameId, Predicate, ProjectionInputs, ProjectionUse, Region, Result,
    Shape, Site, Syntax, Term, TypeId, Types, UNIT, regions,
};
use crate::names::Kind;
use crate::names::external::CallTrait;

const EXPLICIT_HIGHER_RANKED: &str =
    "associated type requires explicit higher-ranked trait qualification";

#[derive(Default)]
pub(in crate::names::types::declarations) struct Shorthand {
    active: HashSet<Site>,
    selected: HashMap<(DefId, NameId), (DefId, Application)>,
}

impl Checker<'_> {
    pub(in crate::names::types::declarations::traits) fn method_has_self_trait_bound(
        &self,
        method: Site,
        owner: DefId,
    ) -> bool {
        let sized = self.graph.role(crate::names::source_bindings::Role::Sized);
        self.children(method, self.item(method).where_clause)
            .any(|predicate| {
                let Syntax::Where(_, subject, bounds) = self.syntax(predicate) else {
                    return false;
                };
                self.resolved_type(predicate.child(subject)) == Some(owner)
                    && self.children(predicate, bounds).any(|bound| {
                        let Syntax::Bound(false, _, name, _) = self.syntax(bound) else {
                            return false;
                        };
                        self.resolved_type(bound.child(name)).is_some_and(|def| {
                            Some(def) != sized
                                && (self.trait_bound_identity(def)
                                    || self.graph.def(def).kind == Kind::TraitAlias)
                        })
                    })
            })
    }

    pub(in crate::names::types) fn written_projection_parameter(
        &self,
        source: Site,
    ) -> Option<(TypeId, NameId)> {
        let &(parameter, _) = self.associated_types.get(&source)?;
        if self.graph.def(parameter).kind != Kind::Generic {
            return None;
        }
        let Syntax::Path(false, segments) = self.syntax(source) else {
            return None;
        };
        let mut path = self.children(source, segments);
        if path.len() != 2 || !matches!(self.syntax(path.next()?), Syntax::Name) {
            return None;
        }
        let member = path.next()?;
        if !matches!(self.syntax(member), Syntax::Name) {
            return None;
        }
        let name = self.graph.modules.file(member.file).name(member.node);
        let subject = self.typed.definitions[parameter.index()]?;
        Some((subject, name))
    }

    pub(in crate::names::types) fn inherited_argument_projection(
        &self,
        subject: TypeId,
        name: NameId,
        assumptions: &Assumptions,
    ) -> Option<TypeId> {
        if assumptions.has_equations() {
            return None;
        }
        let results = self.typed.traits.results.as_ref()?;
        let mut candidates = assumptions.for_subject(subject).iter().filter_map(|&goal| {
            results
                .declaration(goal.definition, name)
                .map(|member| (member, goal))
        });
        let (member, goal) = candidates.next()?;
        if candidates.next().is_some()
            || !self.inherited_member_outlives(member)
            || !goal.has_regions(&self.typed.types)
        {
            return None;
        }
        let ty = self.typed.types.find_shape(Shape::Projection(
            member,
            subject,
            goal.lifetimes,
            goal.arguments,
        ))?;
        assumptions.implied.iter().any(|&(_, predicate)| {
            matches!(predicate, Predicate::Type(projection, Region::Bound { depth: 0, .. }) if projection == ty)
        }).then_some(ty)
    }
}

impl Annotation<'_, '_> {
    pub(in crate::names::types::declarations) fn shorthand_trait_projection(
        &mut self,
        site: Site,
        qualified: Option<(Site, Site)>,
        depth: usize,
    ) -> Result<Option<Term>> {
        if !(self.checker.for_lowir || self.checker.inspect_traits) {
            return Ok(None);
        }
        let (prefix, member, parameter) = if let Some((prefix, member)) = qualified {
            (prefix, member, self.checker.resolved_type(prefix))
        } else {
            let Syntax::Path(false, segments) = self.checker.syntax(site) else {
                return Ok(None);
            };
            let mut path = self.checker.children(site, segments);
            if path.len() != 2 {
                return Ok(None);
            }
            let parameter = self
                .checker
                .associated_types
                .get(&site)
                .map(|&(def, _)| def);
            (
                path.next().ok_or(Missing("path component"))?,
                path.next().ok_or(Missing("path component"))?,
                parameter,
            )
        };
        let Some(parameter) = parameter else {
            if qualified.is_none()
                && let Some(&member_def) = self.checker.references.get(&site)
                && let Some((owner, goal)) =
                    self.checker
                        .typed
                        .traits
                        .results
                        .as_ref()
                        .and_then(|results| {
                            let owner =
                                results.impl_owner(self.checker.graph.def(member_def).scope)?;
                            Some((owner, results.impl_application(owner)?))
                        })
                && matches!(self.checker.syntax(prefix), Syntax::Name)
            {
                let file = self.checker.graph.modules.file(site.file);
                if file.name(prefix.node) == self.checker.graph.def(owner).name {
                    if self.checker.inspect_source_types() {
                        self.push_type_fact(prefix, goal.subject.into())?;
                    }
                    // The resolver already found the impl's alias. Validate
                    // the trait lookup before using that definition directly.
                    let name = self.checker.graph.def(member_def).name;
                    let selected = self.impl_shorthand(site, owner, name, goal, true)?;
                    let assumed = self
                        .projection_assumptions
                        .is_some_and(|scope| scope.contains(goal))
                        && !goal.has_runtime_inputs(&self.checker.typed);
                    // A method's Self trait bound can keep Self::Member
                    // abstract across the signature and its where clauses.
                    let bound = self.checker.for_lowir
                        && self.checker.graph.has_source_sysroot()
                        && matches!(
                            self.projection_requirement,
                            super::ProjectionRequirement::Written
                                | super::ProjectionRequirement::Bound(_)
                                | super::ProjectionRequirement::ContainingType(_)
                        )
                        && self.signature_source.is_some_and(|method| {
                            self.checker.method_has_self_trait_bound(method, owner)
                        });
                    if let Some((declaration, _)) = selected
                        && (self.checker.family(declaration).is_some() || assumed || bound)
                    {
                        // An in-scope premise can leave this result abstract.
                        let nesting = u32::try_from(self.frames.len().saturating_sub(1))?;
                        let mut found = selected;
                        self.rebase_shorthand(&mut found, nesting);
                        return self.apply_shorthand(site, member, found, nesting).map(Some);
                    }
                    if self.checker.for_lowir
                        && self.checker.graph.has_source_sysroot()
                        && self.frames.len() > 1
                        && let Some((declaration, _)) = selected
                        && self
                            .checker
                            .typed
                            .traits
                            .results()?
                            .find_definition(owner, declaration)
                            == Some(member_def)
                        && let Some(result) = self.checker.typed.definitions[member_def.index()]
                        && self.checker.typed.types.has_regions(result)
                    {
                        // The alias uses the impl's lifetime scope. A nested
                        // callable predicate must keep those captures outside.
                        self.inherit_type_lifetimes(self.checker.graph.def(member_def).site);
                        let nesting = u32::try_from(self.frames.len() - 1)?;
                        self.substitutions.reset();
                        let result = self.substitutions.rewrite(
                            &mut self.checker.typed.types,
                            result,
                            0,
                            &|region, inner| match region {
                                Region::Bound { depth, .. } if depth >= inner => {
                                    regions::substitute::shift(region, nesting)
                                }
                                _ => region,
                            },
                        );
                        return Ok(Some(result.into()));
                    }
                    if (self.projection_parent == Some(owner)
                        && self.signature_source.is_some()
                        && (self.checker.inspect_traits
                            || !goal.has_runtime_inputs(&self.checker.typed))
                        || (self.checker.inspect_traits || self.checker.constants.inspect)
                            && self.projection_owner.is_some_and(|def| {
                                self.checker.typed.traits.constant_owner(def).is_some()
                            }))
                        && let Some((member, goal)) = selected
                        && self
                            .checker
                            .typed
                            .traits
                            .results()?
                            .find_definition(owner, member)
                            == Some(member_def)
                        && let Some(result) = self.checker.typed.definitions[member_def.index()]
                    {
                        // Keep both shapes. A method's own premises can
                        // still make the written projection rigid.
                        let mut application = Some((member, goal));
                        self.rebase_shorthand(
                            &mut application,
                            u32::try_from(self.frames.len().saturating_sub(1))?,
                        );
                        let (_, goal) = application.ok_or(Missing("application"))?;
                        let types = &mut self.checker.typed.types;
                        let original = types.intern(goal.projection(member));
                        self.checker
                            .typed
                            .retain_normalized_node(site, original, result);
                    }
                }
            }
            return Ok(None);
        };
        self.lower_shorthand_projection(site, prefix, member, parameter, depth)
    }

    pub(in crate::names::types::declarations) fn lower_shorthand_projection(
        &mut self,
        site: Site,
        prefix: Site,
        member: Site,
        parameter: DefId,
        depth: usize,
    ) -> Result<Option<Term>> {
        let kind = self.checker.graph.def(parameter).kind;
        if !matches!(kind, Kind::Generic | Kind::SelfType) {
            if matches!(kind, Kind::Trait)
                || matches!(self.checker.syntax(site), Syntax::Qualified(..))
                    && kind == Kind::Primitive
                    && !self.checker.features.traits.inherent_associated_types
            {
                return Err(self.checker.error(
                    site,
                    "shorthand associated types require a bounded parameter or trait Self",
                ));
            }
            return Ok(None);
        }
        let name_site = match self.checker.syntax(member) {
            Syntax::Name => member,
            Syntax::Applied(name, ..) => member.child(name),
            _ => {
                return Err(self
                    .checker
                    .error(member, "expected an associated type name"));
            }
        };
        if self.elision.reject_const_captures {
            if kind == Kind::Generic {
                return Err(self.checker.error(prefix, CONST_CAPTURE));
            }
            self.checker.check_const_self_capture(prefix, parameter)?;
        }
        let Some(subject) = self.checker.typed.definitions[parameter.index()] else {
            return Ok(None);
        };
        if kind == Kind::SelfType {
            self.checker.check_self_arguments(prefix)?;
        }
        if self.checker.inspect_source_types() {
            self.push_type_fact(prefix, subject.into())?;
        }
        let name = self
            .checker
            .graph
            .modules
            .file(name_site.file)
            .name(name_site.node);
        let nesting = u32::try_from(self.frames.len().saturating_sub(1))?;
        if kind == Kind::SelfType {
            let published = self
                .checker
                .typed
                .traits
                .results
                .as_ref()
                .and_then(|results| results.impl_application(parameter));
            // The forming application identifies impl Self's members. Its
            // predicates are still private to header elaboration.
            let goal = if published.is_none() && self.projection_owner == Some(parameter) {
                self.checker.active_impl_application(parameter)?
            } else {
                published
            };
            if let Some(goal) = goal {
                let mut found =
                    self.impl_shorthand(site, parameter, name, goal, published.is_some())?;
                self.rebase_shorthand(&mut found, nesting);
                return self.apply_shorthand(site, member, found, nesting).map(Some);
            }
        }
        if let Some(assumptions) = self.projection_assumptions {
            let mut found = None;
            for &goal in assumptions.for_subject(subject) {
                if assumptions.written_bound(goal) {
                    self.consider_shorthand(site, name, goal, &mut found)?;
                }
            }
            let mut higher_ranked = None;
            let mut unused_binder = None;
            for (goal, binders) in
                assumptions.quantified_receivers(&self.checker.typed.types, subject)
            {
                // The index returns the receiver in caller coordinates.
                if let Some(goal) = rebase_callable_goal(
                    &mut self.checker.typed.types,
                    &mut self.substitutions,
                    Application {
                        subject: UNIT,
                        ..goal
                    },
                    1,
                ) {
                    let goal = Application { subject, ..goal };
                    let prior = found;
                    self.consider_shorthand(site, name, goal, &mut found)?;
                    if prior.is_none()
                        && let Some(found) = found
                    {
                        unused_binder = Some((found, binders));
                    }
                } else {
                    let mut candidate = None;
                    self.consider_shorthand(site, name, goal, &mut candidate)?;
                    if let Some((member, goal)) = candidate {
                        let candidate = (member, goal, binders);
                        if higher_ranked
                            .replace(candidate)
                            .is_some_and(|previous| previous != candidate)
                        {
                            return Err(self
                                .checker
                                .error(site, "ambiguous shorthand associated type"));
                        }
                    }
                }
            }
            if let Some((member, goal, binders)) = higher_ranked {
                if found.is_some() {
                    return Err(self
                        .checker
                        .error(site, "ambiguous shorthand associated type"));
                }
                if self.regions.is_none() || nesting != 0 {
                    return Err(self.checker.error(site, EXPLICIT_HIGHER_RANKED));
                }
                let arguments = (0..binders)
                    .map(|_| self.lifetime(site, None))
                    .collect::<Result<Vec<_>>>()?;
                self.substitutions.reset();
                let goal = Application {
                    subject: UNIT,
                    ..goal
                }
                .substitute_regions(
                    &mut self.checker.typed.types,
                    &mut self.substitutions,
                    &regions::substitute::Substitution {
                        arguments: &arguments,
                        captures: &[],
                        remove_binder: true,
                    },
                );
                found = Some((member, Application { subject, ..goal }));
            } else if self.projection_site.is_some()
                && nesting == 0
                && let Some((candidate, binders)) = unused_binder
                && Some(candidate) == found
            {
                for _ in 0..binders {
                    self.lifetime(site, None)?;
                }
            }
            self.rebase_shorthand(&mut found, nesting);
            return self.apply_shorthand(site, member, found, nesting).map(Some);
        }
        let Some(owner) = self.projection_owner else {
            return self.apply_shorthand(site, member, None, nesting).map(Some);
        };
        if self.projections.generic_default {
            return Err(self.checker.error(
                site,
                "generic defaults require explicit trait qualification",
            ));
        }
        let found = self.declaration_shorthand(site, (parameter, name), (owner, subject), depth)?;
        self.apply_shorthand(site, member, found, nesting).map(Some)
    }

    pub(super) fn rebase_shorthand(
        &mut self,
        found: &mut Option<(DefId, Application)>,
        nesting: u32,
    ) {
        let Some((member, goal)) = found else { return };
        if nesting == 0 || !goal.has_regions(&self.checker.typed.types) {
            return;
        }
        let types = &mut self.checker.typed.types;
        let ty = types.intern(Shape::Projection(
            *member,
            goal.subject,
            goal.lifetimes,
            goal.arguments,
        ));
        self.substitutions.reset();
        let ty = self
            .substitutions
            .rewrite(types, ty, 0, &|region, inner| match region {
                Region::Bound { depth, .. } if depth >= inner => {
                    regions::substitute::shift(region, nesting)
                }
                _ => region,
            });
        *goal = self.checker.projection_goal(ty).1;
    }

    fn apply_shorthand(
        &mut self,
        site: Site,
        written: Site,
        found: Option<(DefId, Application)>,
        nesting: u32,
    ) -> Result<Term> {
        let (member, goal) = found.ok_or_else(|| {
            self.checker.error(
                site,
                "no associated type in the parameter's declared bounds",
            )
        })?;
        if self.checker.family(member).is_some() {
            let goal = Goal::from_application(&self.checker.typed.types, goal);
            return self.written_family_projection(site, written, member, goal);
        }
        if !matches!(self.checker.syntax(written), Syntax::Name) {
            return Err(self.checker.error(
                written,
                "associated type arguments require advanced generic relationships",
            ));
        }
        // Before core is available a call-trait premise stores its result
        // alongside the argument list in one signature. F::Output can
        // name it only when the application has no late-bound lifetimes.
        if self.checker.for_lowir
            && self
                .checker
                .graph
                .call_traits
                .as_deref()
                .is_some_and(|headers| headers.output == member)
        {
            let types = &mut self.checker.typed.types;
            let [Argument::Type(ty)] = types.arguments.get(goal.arguments) else {
                return Err(Missing("callable shorthand argument").into());
            };
            if let Some(ty) = ty.concrete()
                && let Shape::Function {
                    binders: 0, result, ..
                } = types.get(ty)
                && let Some([result]) =
                    rebase_callable_types(types, &mut self.substitutions, [result], 1)
            {
                return Ok(result.into());
            }
            return Err(self.checker.error(site, EXPLICIT_HIGHER_RANKED));
        }
        if self.projection_equality.is_some_and(|(active, receiver)| {
            let matches = |types: &Types, candidate: Application| match receiver {
                Some(shape) => {
                    types.get(candidate.subject) == shape
                        && candidate
                            == Application {
                                subject: candidate.subject,
                                ..active
                            }
                }
                None => candidate == active,
            };
            matches(&self.checker.typed.types, goal)
                || nesting != 0
                    && active.definition == goal.definition
                    && rebase_callable_goal(
                        &mut self.checker.typed.types,
                        &mut self.substitutions,
                        goal,
                        nesting,
                    )
                    .is_some_and(|candidate| matches(&self.checker.typed.types, candidate))
        }) {
            return Err(self
                .checker
                .error(site, "cycle in associated type normalization"));
        }
        let goal = Goal::from_application(&self.checker.typed.types, goal);
        self.apply_projection(
            site,
            (member, goal),
            nesting,
            ProjectionUse::Written {
                subject: None,
                arguments: None,
            },
            ProjectionInputs::Infer,
        )
    }

    fn impl_shorthand(
        &mut self,
        site: Site,
        owner: DefId,
        name: NameId,
        goal: Application,
        published: bool,
    ) -> Result<Option<(DefId, Application)>> {
        let key = (owner, name);
        if let Some(&selected) = self
            .shorthand
            .as_ref()
            .and_then(|work| work.selected.get(&key))
        {
            return Ok(Some(selected));
        }
        // Use the implemented trait's hierarchy for impl Self names.
        let mut found = None;
        self.checker.require_trait_environment(goal.definition)?;
        let self_type = self.checker.typed.traits.identities[&goal.definition].subject;
        let inherits = self
            .checker
            .typed
            .traits
            .supertraits
            .contains_key(&goal.definition)
            || self
                .checker
                .owner_predicates(goal.definition)
                .iter()
                .any(|&(site, p)| {
                    matches!(p, Predicate::Trait(parent) if parent.subject == self_type)
                        && !self.checker.indirect_self_bound(site)
                });
        if !inherits {
            self.consider_shorthand(site, name, goal, &mut found)?;
            return Ok(found);
        }
        if published && let Some(bounds) = self.checker.impl_shorthand_bounds(owner) {
            for &candidate in bounds {
                self.consider_shorthand(site, name, candidate, &mut found)?;
            }
        } else {
            let mut assumptions = Assumptions::default();
            assumptions.extend_predicates(self.checker, site, &[(site, Predicate::Trait(goal))])?;
            let bounds: Vec<_> = assumptions
                .for_subject(goal.subject)
                .iter()
                .copied()
                .filter(|&candidate| assumptions.written_bound(candidate))
                .collect();
            for &candidate in &bounds {
                self.consider_shorthand(site, name, candidate, &mut found)?;
            }
            if published {
                self.checker
                    .typed
                    .traits
                    .results_mut()?
                    .projections
                    .impl_shorthand_bounds
                    .get_or_insert_with(Box::default)
                    .insert(owner, bounds.into());
            }
        }
        if let Some(selected) = found {
            self.shorthand
                .get_or_insert_with(Box::default)
                .selected
                .insert(key, selected);
        }
        Ok(found)
    }

    pub(super) fn declaration_shorthand(
        &mut self,
        site: Site,
        key: (DefId, NameId),
        (owner, subject): (DefId, TypeId),
        depth: usize,
    ) -> Result<Option<(DefId, Application)>> {
        let Some(results) = &self.checker.typed.traits.results else {
            return Ok(None);
        };
        let source = self.checker.graph.def(owner).source_site()?;
        let parent = self
            .projection_parent
            .or_else(|| self.checker.typed.associated.method_predicate_owner(owner));
        if !results.projections.shorthand_bounds.contains_key(&owner) {
            let mut bounds = HashMap::default();
            self.shorthand_paths(source, &mut bounds);
            if let Some(parent) = parent {
                self.shorthand_paths(self.checker.graph.def(parent).source_site()?, &mut bounds);
            }
            self.checker
                .typed
                .traits
                .results_mut()?
                .projections
                .shorthand_bounds
                .insert(owner, bounds);
        }
        let work = self.shorthand.get_or_insert_with(Box::default);
        if let Some(&selected) = work.selected.get(&key) {
            return Ok(Some(selected));
        }
        let (parameter, name) = key;
        let mut paths = self
            .checker
            .typed
            .traits
            .results()?
            .projections
            .shorthand_bounds[&owner]
            .get(&parameter)
            .cloned()
            .unwrap_or_default();
        let kind = self.checker.graph.def(parameter).kind;
        if kind == Kind::SelfType
            && let ItemKind::Trait { bounds, .. } = self.checker.item(source).kind
            && self.checker.trait_environment_is_active(owner)?
            && !self.checker.typed.traits.supertraits.contains_key(&owner)
        {
            // Resolve written siblings while the trait's own supertraits
            // are being formed. The normal path filter and cycle guard
            // apply without publishing a partial declaration environment.
            paths.extend(self.checker.children(source, bounds));
        }
        let mut seeds = Vec::with_capacity(paths.len() + 1);
        for bound in paths {
            if let Syntax::Where(Some(binders), _, bounds) = self.checker.syntax(bound) {
                let children: Vec<_> = self.checker.children(bound, bounds).collect();
                for child in children {
                    self.shorthand_seed(
                        site,
                        (subject, name),
                        child,
                        Some((bound, binders)),
                        depth,
                        &mut seeds,
                    )?;
                }
            } else {
                self.shorthand_seed(site, (subject, name), bound, None, depth, &mut seeds)?;
            }
        }
        let cacheable = seeds.iter().all(|&(_, predicate)| {
            matches!(predicate, Predicate::Trait(goal) if !goal.has_regions(&self.checker.typed.types))
        });
        let mut direct = None;
        if kind == Kind::SelfType {
            let parent = parent.unwrap_or(owner);
            if let Some(&goal) = self.checker.typed.traits.identities.get(&parent) {
                if self.checker.trait_environment_is_active(parent)? {
                    self.consider_shorthand(site, name, goal, &mut direct)?;
                    if let Some(supers) = self.checker.typed.traits.supertraits.get(&parent) {
                        seeds.extend(
                            supers
                                .iter()
                                .map(|&(site, goal)| (site, Predicate::Trait(goal))),
                        );
                    }
                } else {
                    seeds.push((source, Predicate::Trait(goal)));
                }
            } else {
                return Err(self.checker.error(
                    site,
                    "shorthand Self associated type requires a prepared trait owner",
                ));
            }
        }
        let mut assumptions = Assumptions::default();
        assumptions.extend_predicates(self.checker, site, &seeds)?;
        let mut found = direct;
        for &goal in assumptions.for_subject(subject) {
            if assumptions.written_bound(goal) {
                self.consider_shorthand(site, name, goal, &mut found)?;
            }
        }
        if let Some(selected) = found
            && cacheable
            && !selected.1.has_regions(&self.checker.typed.types)
        {
            self.shorthand
                .as_mut()
                .ok_or(Missing("shorthand projections"))?
                .selected
                .insert(key, selected);
        }
        Ok(found)
    }

    fn shorthand_seed(
        &mut self,
        site: Site,
        (subject, name): (TypeId, NameId),
        bound: Site,
        outer: Option<(Site, Children)>,
        depth: usize,
        seeds: &mut Vec<(Site, Predicate)>,
    ) -> Result<()> {
        let Syntax::Bound(false, binder, path, _) = self.checker.syntax(bound) else {
            return Ok(());
        };
        let path = bound.child(path);
        let Some(definition) = self.checker.resolved_type(path) else {
            return Ok(());
        };
        let alias = self.checker.graph.def(definition).kind == Kind::TraitAlias;
        if outer.is_some() && binder.is_some()
            || !alias
                && self.builtin_output_owner(definition, name).is_none()
                && (!self.checker.typed.traits.schemas.contains_key(&definition)
                    || !self.trait_can_supply_shorthand(site, definition, name)?)
        {
            return Ok(());
        }
        let binder = outer.or_else(|| binder.map(|binder| (bound, binder)));
        let scoped = binder.is_some();
        let binder = binder
            .map(|(source, bounds)| self.checker.nominal_binder(source, bounds))
            .transpose()?;
        if depth >= 256
            || !self
                .shorthand
                .as_mut()
                .ok_or(Missing("shorthand projections"))?
                .active
                .insert(path)
        {
            return Err(self
                .checker
                .error(site, "cycle in associated type normalization"));
        }
        if let Some(mut binder) = binder {
            binder.mode = super::super::super::LifetimeMode::Predicate;
            self.frames.push(binder);
        }
        let start = self.predicates.len();
        let result = if alias {
            self.lower_trait_alias_bound(path, subject, definition, None)
                .map(|()| None)
        } else if let Some(output) = self.source_call_bound_output(path, definition) {
            // F::Output in a declaration must refer to the same application
            // as F: Fn(T) -> U. The source trait takes the tuple (T,), with
            // the result supplied by a separate projection equation.
            let previous = std::mem::replace(
                &mut self.quantifier_frame,
                if scoped { self.frames.len() } else { 0 },
            );
            let lowered = self.lower_call_trait_bound(
                (bound, path),
                subject,
                (definition, Some(output)),
                None,
                false,
            );
            self.quantifier_frame = previous;
            lowered.map(|()| None)
        } else {
            self.trait_application(path, subject, definition).map(Some)
        };
        if scoped {
            self.frames.pop();
        }
        self.shorthand
            .as_mut()
            .ok_or(Missing("shorthand projections"))?
            .active
            .remove(&path);
        let mut push = |lower: &mut Self, goal| {
            let goal = rebase_callable_goal(
                &mut lower.checker.typed.types,
                &mut lower.substitutions,
                goal,
                u32::from(scoped),
            )
            .ok_or_else(|| lower.checker.error(site, EXPLICIT_HIGHER_RANKED))?;
            seeds.push((path, Predicate::Trait(goal)));
            Ok(())
        };
        if let Some(goal) = result? {
            return push(self, goal);
        }
        for (_, predicate) in self.predicates.split_off(start) {
            if let Predicate::Trait(goal) = predicate
                && goal.subject == subject
                && self
                    .checker
                    .typed
                    .traits
                    .schemas
                    .contains_key(&goal.definition)
            {
                push(self, goal)?;
            }
        }
        Ok(())
    }

    fn trait_can_supply_shorthand(
        &mut self,
        site: Site,
        definition: DefId,
        name: NameId,
    ) -> Result<bool> {
        let checker = &*self.checker;
        let results = checker.typed.traits.results()?;
        if results.declaration(definition, name).is_some() {
            return Ok(true);
        }
        if let Some(source) = checker.graph.def(definition).site {
            let item = checker.item(source);
            let ItemKind::Trait { bounds, .. } = item.kind else {
                unreachable!();
            };
            if checker.children(source, bounds).len() == 0
                && checker.children(source, item.where_clause).len() == 0
            {
                return Ok(false);
            }
        } else if checker
            .typed
            .traits
            .supertraits
            .get(&definition)
            .is_none_or(Vec::is_empty)
        {
            return Ok(false);
        }
        let key = (definition, name);
        if let Some(available) = results
            .projections
            .shorthand_inheritance
            .as_ref()
            .and_then(|cache| cache.get(&key))
        {
            return Ok(*available);
        }
        let available = self.search_shorthand_inheritance(site, definition, name)?;
        let results = self.checker.typed.traits.results_mut()?;
        results
            .projections
            .shorthand_inheritance
            .get_or_insert_with(Box::default)
            .insert(key, available);
        Ok(available)
    }

    fn search_shorthand_inheritance(
        &mut self,
        site: Site,
        definition: DefId,
        name: NameId,
    ) -> Result<bool> {
        let mut pending = vec![definition];
        let mut seen = HashSet::default();
        let mut paths = Vec::new();
        while let Some(definition) = pending.pop() {
            if !seen.insert(definition) {
                continue;
            }
            let checker = &mut *self.checker;
            checker.spend_trait_work(site)?;
            let traits = &checker.typed.traits;
            if traits
                .results
                .as_ref()
                .ok_or(Missing("associated type table"))?
                .declaration(definition, name)
                .is_some()
            {
                return Ok(true);
            }
            let Some(schema) = traits.schemas.get(&definition) else {
                continue;
            };
            let owner = schema.self_def;
            let Some(source) = checker.graph.def(definition).site else {
                if let Some(parents) = traits.supertraits.get(&definition) {
                    pending.extend(parents.iter().map(|(_, parent)| parent.definition));
                }
                continue;
            };
            let item = checker.item(source);
            let ItemKind::Trait { bounds, .. } = item.kind else {
                unreachable!();
            };
            let where_clause = item.where_clause;
            self.shorthand_bound_paths(source, bounds, &mut paths);
            for clause in self.checker.children(source, where_clause) {
                if let Syntax::Where(None, subject, bounds) = self.checker.syntax(clause)
                    && self.checker.resolved_type(clause.child(subject)) == Some(owner)
                {
                    self.shorthand_bound_paths(clause, bounds, &mut paths);
                }
            }
            pending.extend(paths.drain(..).filter_map(|path| {
                self.checker
                    .resolved_type(path)
                    .filter(|parent| self.checker.typed.traits.schemas.contains_key(parent))
            }));
        }
        Ok(false)
    }

    fn builtin_output_owner(&self, definition: DefId, name: NameId) -> Option<DefId> {
        let graph = self.checker.graph;
        let headers = graph.call_traits.as_deref()?;
        (self.checker.for_lowir
            && headers.definitions.contains(&definition)
            && graph.def(headers.output).name == name)
            .then_some(headers.definitions[CallTrait::Once as usize])
    }

    fn consider_shorthand(
        &self,
        source: Site,
        name: NameId,
        mut goal: Application,
        found: &mut Option<(DefId, Application)>,
    ) -> Result<()> {
        if let Some(owner) = self.builtin_output_owner(goal.definition, name) {
            goal.definition = owner;
        }
        if let Some(member) = self
            .checker
            .typed
            .traits
            .results
            .as_ref()
            .and_then(|results| results.declaration(goal.definition, name))
        {
            if found.is_some_and(|(_, existing)| existing != goal) {
                return Err(self
                    .checker
                    .error(source, "ambiguous shorthand associated type"));
            }
            *found = Some((member, goal));
        }
        Ok(())
    }

    fn shorthand_paths(&self, source: Site, paths: &mut HashMap<DefId, Vec<Site>>) {
        let item = self.checker.item(source);
        for generic in self
            .checker
            .children(source, item.generics)
            .filter_map(|site| self.checker.graph.unwrapped(site))
        {
            let Some(&parameter) = self.checker.bindings.get(&generic) else {
                continue;
            };
            let Syntax::Generic(id) = self.checker.syntax(generic) else {
                unreachable!()
            };
            let bounds = self
                .checker
                .graph
                .modules
                .file(generic.file)
                .arena
                .items
                .generics[id as usize]
                .bounds;
            if self.checker.children(generic, bounds).len() != 0 {
                paths
                    .entry(parameter)
                    .or_default()
                    .extend(self.checker.children(generic, bounds));
            }
        }
        for clause in self.checker.children(source, item.where_clause) {
            if let Syntax::Where(binder, subject, bounds) = self.checker.syntax(clause)
                && let Some(parameter) = self.checker.resolved_type(clause.child(subject))
            {
                let paths = paths.entry(parameter).or_default();
                if binder.is_some() {
                    paths.push(clause);
                } else {
                    paths.extend(self.checker.children(clause, bounds));
                }
            }
        }
    }

    fn shorthand_bound_paths(&self, site: Site, bounds: Children, paths: &mut Vec<Site>) {
        paths.extend(self.checker.children(site, bounds).filter_map(|bound| {
            match self.checker.syntax(bound) {
                Syntax::Bound(false, None, path, _) => Some(bound.child(path)),
                _ => None,
            }
        }));
    }
}

impl Checker<'_> {
    fn impl_shorthand_bounds(&self, owner: DefId) -> Option<&[Application]> {
        Some(
            self.typed
                .traits
                .results
                .as_ref()?
                .projections
                .impl_shorthand_bounds
                .as_ref()?
                .get(&owner)?,
        )
    }
}
