use super::{
    Application, Body, NominalApplications, Predicate, Reference, Region, RegionFact, Term, TypeId,
};
use crate::fasthash::{HashMap, HashSet};
use crate::names::types::FactResult;
use crate::names::types::declarations::generics::Argument;
use crate::names::types::declarations::generics::rebase_callable_goal;
use crate::names::types::regions::universal_alias_index;
use crate::names::types::store::{self, Shape};
use crate::names::{DefId, Site};
use crate::source::Missing;

#[derive(Default)]
pub(super) struct CallableScopes {
    written: HashSet<Application>,
    walk: NominalApplications,
    seen: HashSet<Region>,
    found: Vec<Region>,
    slots: store::Lists<Region>,
    completed: HashMap<TypeId, store::List>,
    explicit: Option<Box<ExplicitProjections>>,
    argument_slots: HashMap<Region, Region>,
}

#[derive(Default)]
struct ExplicitProjections {
    projections: HashMap<Site, TypeId>,
    calls: HashSet<Site>,
    inherited: Vec<TypeId>,
}

impl CallableScopes {
    pub(super) fn quantified(&mut self, slots: store::List) -> &HashSet<Region> {
        self.seen.clear();
        self.seen.extend(self.slots.get(slots).iter().copied());
        &self.seen
    }
}

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn capture_quantified_type_arguments(
        &mut self,
        call: Site,
        explicit: &[Site],
        actuals: &mut [Argument],
    ) {
        let mut changed = false;
        for (actual, &source) in actuals.iter_mut().zip(explicit) {
            let Argument::Type(term) = *actual else {
                continue;
            };
            let Some((member, application, selected)) = self
                .scratch
                .local_projections
                .pending
                .as_ref()
                .and_then(|work| work.quantified_argument(term))
            else {
                continue;
            };
            let types = &self.checker.typed.types;
            if !application.has_regions(types) || !types.has_regions(selected) {
                continue;
            }
            let Some(result) =
                self.retain_quantified_argument_slots(source, member, application, selected)
            else {
                continue;
            };
            self.open_dispatch_aliases(call);
            *actual = self.alias_callable_type(result, &mut false).into();
            changed = true;
        }
        if changed {
            self.scratch.substitutions.reset();
        }
    }

    fn retain_quantified_argument_slots(
        &mut self,
        source: Site,
        member: DefId,
        application: Application,
        selected: TypeId,
    ) -> Option<TypeId> {
        let typed = &mut self.checker.typed;
        let work = &mut self.scratch.trait_work;
        let scopes = work.callable_scopes.get_or_insert_with(Box::default);
        let regions = &mut self.regions;
        let slots =
            std::cell::RefCell::new((&mut scopes.argument_slots, &mut typed.regions, regions));
        let map = |region, nesting| {
            let Region::Bound { depth, index } = region else {
                return region;
            };
            if depth != nesting || index >= work.universal_count {
                return region;
            }
            let (map, facts, unit) = &mut *slots.borrow_mut();
            *map.entry(Region::Bound { depth: 0, index })
                .or_insert_with(|| {
                    use super::RegionOrigin::Inference;
                    // The written application anchors the independent trait
                    // premise match and the associated result comparison.
                    let anchor = unit.fresh(facts, source, Inference);
                    let premise = unit.fresh(facts, source, Inference);
                    let result = unit.fresh(facts, source, Inference);
                    facts.push(RegionFact::equality(
                        unit.root,
                        source,
                        anchor,
                        Region::Bound { depth: 0, index },
                    ));
                    facts.push(RegionFact::equality(unit.root, source, anchor, premise));
                    facts.push(RegionFact::equality(unit.root, source, anchor, result));
                    result
                })
        };
        let substitute = &mut self.scratch.substitutions;
        substitute.reset();
        let applied = substitute.application(&mut typed.types, application, &map);
        if applied != application {
            typed.types.intern(Shape::Projection(
                member,
                applied.subject,
                applied.lifetimes,
                applied.arguments,
            ));
            substitute.rewrite(&mut typed.types, selected, 0, &map);
        }
        scopes.argument_slots.clear();
        (applied != application).then_some(selected)
    }

    pub(super) fn prepare_inherited_projection_arguments(
        &mut self,
        owner: DefId,
    ) -> super::Result<()> {
        let Some(arguments) = self
            .checker
            .body_regions
            .projection_arguments
            .as_mut()
            .and_then(|arguments| arguments.remove(&self.regions.root))
        else {
            return Ok(());
        };
        let mut assumptions = super::Assumptions::default();
        assumptions.extend(self.checker, owner, self.regions.root)?;

        // The enclosing premises and shorthand selection are shared by
        // every spelling of the same projection in this body.
        let mut resolved = HashMap::default();
        let mut explicit = Box::<ExplicitProjections>::default();
        let mut scopes = Box::<CallableScopes>::default();
        let mut regions: Vec<_> = (0..self.scratch.trait_work.universal_count)
            .map(|index| Region::Bound { depth: 0, index })
            .collect();
        for (call, site) in arguments {
            let Some(key) = self.checker.written_projection_parameter(site) else {
                continue;
            };
            let Some(ty) = *resolved.entry(key).or_insert_with(|| {
                self.checker
                    .inherited_argument_projection(key.0, key.1, &assumptions)
            }) else {
                continue;
            };
            explicit.projections.insert(site, ty);
            explicit.calls.insert(call);
            let (member, goal) = self.checker.projection_goal(ty);
            if scopes.written.insert(goal) {
                explicit.inherited.push(ty);
            }
            // The written proof and the caller's applied argument each
            // open the outer lifetimes in their own scope.
            self.open_written_projection_regions(site, ty, |slot, fresh| {
                regions[slot] = fresh;
            });
            let substitute = &mut self.scratch.substitutions;
            substitute.reset();
            let applied = goal.substitute_regions(
                &mut self.checker.typed.types,
                substitute,
                &super::Substitution {
                    arguments: &regions,
                    captures: &[],
                    remove_binder: false,
                },
            );
            for &region in &self
                .scratch
                .region_types
                .summary(&self.checker.typed, ty)
                .free
            {
                if let Region::Bound { depth: 0, index } = region
                    && let Some(slot) = regions.get_mut(index as usize)
                {
                    *slot = region;
                }
            }
            self.checker.retain_formal_result_scope(member, applied);
            self.checker
                .retain_member_reference_template(member, applied, substitute)?;
        }
        if !explicit.projections.is_empty() {
            scopes.explicit = Some(explicit);
            self.scratch.trait_work.callable_scopes = Some(scopes);
        }
        Ok(())
    }

    fn open_written_projection_regions(
        &mut self,
        source: Site,
        ty: TypeId,
        mut fresh_slot: impl FnMut(usize, Region),
    ) {
        let free = &self
            .scratch
            .region_types
            .summary(&self.checker.typed, ty)
            .free;
        for &region in free {
            if let Region::Bound { depth: 0, index } = region
                && index < self.scratch.trait_work.universal_count
            {
                let fresh = self.regions.fresh(
                    &mut self.checker.typed.regions,
                    source,
                    super::RegionOrigin::Inference,
                );
                self.checker.typed.regions.push(RegionFact::equality(
                    self.regions.root,
                    source,
                    fresh,
                    region,
                ));
                fresh_slot(index as usize, fresh);
            }
        }
    }

    fn explicit_projections(&self) -> Option<&ExplicitProjections> {
        self.scratch
            .trait_work
            .callable_scopes
            .as_ref()?
            .explicit
            .as_deref()
    }

    pub(in crate::names::types::body) fn planned_projection_argument(
        &mut self,
        site: Site,
    ) -> Option<TypeId> {
        let ty = *self.explicit_projections()?.projections.get(&site)?;
        self.open_written_projection_regions(site, ty, |_, _| {});
        self.checker.typed.retain_normalized_node(site, ty, ty);
        self.retain_captured_projection_use(site, ty.into());
        Some(ty)
    }

    pub(in crate::names::types::body) fn has_explicit_projection_arguments(&self) -> bool {
        self.explicit_projections().is_some()
    }

    pub(in crate::names::types::body) fn explicit_projection_call(&self, site: Site) -> bool {
        self.explicit_projections()
            .is_some_and(|explicit| explicit.calls.contains(&site))
    }

    pub(super) fn retain_inherited_projection_templates(&mut self) -> FactResult<()> {
        let Some(explicit) = self
            .scratch
            .trait_work
            .callable_scopes
            .as_ref()
            .and_then(|scopes| scopes.explicit.as_ref())
        else {
            return Ok(());
        };
        for &ty in &explicit.inherited {
            let (member, goal) = self.checker.projection_goal(ty);
            self.scratch.substitutions.reset();
            let goal = goal.substitute_regions(
                &mut self.checker.typed.types,
                &mut self.scratch.substitutions,
                &super::Substitution {
                    arguments: &self.scratch.trait_work.universal_aliases,
                    captures: &[],
                    remove_binder: false,
                },
            );
            self.checker.retain_member_reference_template(
                member,
                goal,
                &mut self.scratch.substitutions,
            )?;
        }
        Ok(())
    }

    pub(super) fn retain_inherited_projection_captures(&mut self) -> FactResult<()> {
        let count = self
            .explicit_projections()
            .map_or(0, |explicit| explicit.inherited.len());
        for index in 0..count {
            let ty = self
                .explicit_projections()
                .ok_or(Missing("explicit projections"))?
                .inherited[index];
            self.retain_captured_projection_use(self.regions.root, ty.into());
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn retain_captured_reference_input(
        &mut self,
        site: Site,
        from: Reference,
        to: Reference,
    ) -> FactResult<bool> {
        let captured = matches!(from.region, Region::Bound { depth: 0, .. })
            && self.scratch.trait_work.universal_alias(from.region) == to.region
            && self.scoped_reference_capture(to)?;
        if captured {
            self.checker.typed.regions.push(RegionFact::equality(
                self.regions.root,
                site,
                to.region,
                to.region,
            ));
        }
        Ok(captured)
    }

    pub(in crate::names::types::body) fn retain_captured_reference_result(
        &mut self,
        site: Site,
        (actual, from): (Term, Option<Shape<Term>>),
        (expected, to): (Term, Option<Shape<Term>>),
    ) -> FactResult<()> {
        if self.checker.inspect_traits
            && self
                .return_type
                .is_some_and(|result| self.scratch.terms.find_root(result) == expected)
            && let (Some(from), Some(to)) = (Reference::from_shape(from), Reference::from_shape(to))
            && matches!(to.region, Region::Bound { depth: 0, .. })
            && self.scratch.trait_work.universal_alias(to.region) == from.region
            && self.scoped_reference_capture(from)?
        {
            // The result crosses back into the written signature's scope.
            self.retain_captured_projection_use(site, actual);
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn scoped_reference_capture(
        &mut self,
        reference: Reference,
    ) -> FactResult<bool> {
        if self.scratch.trait_work.callable_scopes.is_none()
            || !self.scratch.trait_work.is_universal_alias(reference.region)
        {
            return Ok(false);
        }
        let Some(referent) = self.scratch.terms.root(reference.referent).concrete() else {
            return Ok(false);
        };
        let slots = self.captured_projection_aliases(referent);
        Ok(self
            .scratch
            .trait_work
            .callable_scopes
            .as_ref()
            .ok_or(Missing("callable scopes"))?
            .slots
            .get(slots)
            .contains(&reference.region))
    }

    pub(super) fn prepare_callable_scopes(
        &mut self,
        owner: DefId,
        parameters: store::List,
    ) -> bool {
        let crate_data = &self.checker.typed;
        let types = &crate_data.types;
        let callable = |ty| {
            matches!(types.get(ty), Shape::Function { .. })
                && types.contains_projection(ty)
                && types.has_regions(ty)
        };
        let inputs = types.lists.get(parameters);
        if !inputs.iter().copied().any(callable) {
            return false;
        }
        let mut scopes = self
            .scratch
            .trait_work
            .callable_scopes
            .take()
            .unwrap_or_default();
        scopes
            .written
            .extend(self.checker.owner_predicates(owner).iter().filter_map(
                |&(site, row)| match row {
                    Predicate::Trait(goal) if !self.checker.has_erased_binder(site) => Some(goal),
                    _ => None,
                },
            ));
        if let Some(&(definition, _)) = crate_data.traits.method_traits.get(&owner) {
            scopes
                .written
                .insert(crate_data.traits.identities[&definition]);
        }
        if scopes.written.is_empty() {
            return false;
        }
        self.scratch.trait_work.callable_scopes = Some(scopes);
        let count = inputs.len();
        for index in 0..count {
            let types = &self.checker.typed.types;
            let ty = types.lists.get(parameters)[index];
            if matches!(types.get(ty), Shape::Function { .. })
                && self.captured_projection_aliases(ty) != store::List::EMPTY
            {
                return true;
            }
        }
        if !self.has_explicit_projection_arguments() {
            self.scratch.trait_work.callable_scopes = None;
        }
        false
    }

    pub(super) fn captured_projection_aliases(&mut self, ty: TypeId) -> store::List {
        let types = &self.checker.typed.types;
        if !types.contains_projection(ty) || !types.has_regions(ty) {
            return store::List::EMPTY;
        }
        let work = &mut self.scratch.trait_work;
        let Some(scopes) = &mut work.callable_scopes else {
            return store::List::EMPTY;
        };
        if let Some(&slots) = scopes.completed.get(&ty) {
            return slots;
        }
        let checkpoint = types.checkpoint();
        let aliases = &work.universal_aliases;
        scopes.found.clear();
        scopes.seen.clear();
        scopes.walk.start([ty]);
        let mut complete = true;
        while let Some((projection, nesting)) =
            scopes.walk.next_projection(&self.checker.typed.types)
        {
            let (_, goal) = self.checker.projection_goal(projection);
            let Some(goal) = rebase_callable_goal(
                &mut self.checker.typed.types,
                &mut self.scratch.substitutions,
                goal,
                nesting,
            ) else {
                continue;
            };
            if !(scopes.written.contains(&goal) || work.assumptions.contains(goal)) {
                complete = false;
                continue;
            }
            let free = &self
                .scratch
                .region_types
                .summary(&self.checker.typed, projection)
                .free;
            for &region in free {
                let alias = match region {
                    Region::Bound { depth, index } if depth == nesting => {
                        aliases.get(index as usize).copied()
                    }
                    pending if universal_alias_index(aliases, pending).is_some() => Some(pending),
                    _ => None,
                };
                if let Some(alias) = alias
                    && scopes.seen.insert(alias)
                {
                    scopes.found.push(alias);
                }
            }
        }
        let types = &mut self.checker.typed.types;
        types.rewind(checkpoint);
        let slots = scopes.slots.intern(&scopes.found);
        // A local premise can make an unresolved parent available later.
        if complete && slots != store::List::EMPTY && scopes.completed.len() < 128 {
            scopes.completed.insert(ty, slots);
        }
        slots
    }

    pub(in crate::names::types::body) fn retain_captured_projection_use(
        &mut self,
        site: Site,
        term: Term,
    ) {
        if self.scratch.trait_work.callable_scopes.is_none() {
            return;
        }
        let Some(ty) = self.scratch.terms.root(term).concrete() else {
            return;
        };
        let slots = self.captured_projection_aliases(ty);
        let Some(scopes) = &self.scratch.trait_work.callable_scopes else {
            return;
        };
        self.checker.typed.regions.extend(
            scopes
                .slots
                .get(slots)
                .iter()
                .copied()
                .map(|alias| RegionFact::equality(self.regions.root, site, alias, alias)),
        );
    }

    pub(in crate::names::types::body) fn retain_captured_callable_use(
        &mut self,
        site: Site,
        term: Term,
    ) {
        if self.scratch.trait_work.callable_scopes.is_none() {
            return;
        }
        let (
            term,
            Some(Shape::Function {
                parameters, result, ..
            }),
        ) = self.shape(term)
        else {
            return;
        };
        let count = self
            .scratch
            .terms
            .list_len(&self.checker.typed.types, term, parameters);
        for index in 0..count {
            let input =
                self.scratch
                    .terms
                    .list_child(&self.checker.typed.types, term, parameters, index);
            self.retain_captured_projection_use(site, input);
        }
        self.retain_captured_projection_use(site, result);
    }
}
