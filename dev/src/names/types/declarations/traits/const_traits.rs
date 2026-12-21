use super::{
    Application, Assumptions, Checker, DefId, Evidence, Goal, Graph, HashMap, HashSet,
    Implementation, List, Missing, NonZeroU32, Outcome, OwnerKind, Predicate, Result, Shape, Site,
    Syntax, Terms, TraitProof, TypeEnvironment, TypeId, TypedCrate, UNSATISFIED, store,
};
use crate::names::api_policy::{CONST_IMPL, CONST_TRAIT, NON_CONST_TRAIT_METHOD};
use crate::names::types::FactResult;
use crate::names::types::declarations::receivers::Owner;
use crate::syntax::BoundConst;

#[derive(Default)]
pub(in crate::names::types) struct ConstQualifications {
    pub(in crate::names::types) bounds: HashMap<DefId, Vec<(Application, BoundConst)>>,
    pub(in crate::names::types) parents: HashMap<DefId, Vec<(Application, BoundConst)>>,
    method_bounds: Option<Box<HashMap<DefId, DefId>>>,
    unconditional_parents: bool,
}

impl ConstQualifications {
    pub(in crate::names::types) fn record_parent(
        &mut self,
        owner: DefId,
        application: Application,
        qualifier: BoundConst,
    ) {
        self.unconditional_parents |= qualifier == BoundConst::Always;
        self.parents
            .entry(owner)
            .or_default()
            .push((application, qualifier));
    }
}

pub(in crate::names::types) fn source_const_bound(graph: &Graph, site: Site) -> BoundConst {
    if let Syntax::Bound(_, _, _, qualifier) = graph.syntax(site) {
        return qualifier;
    }
    BoundConst::None
}

impl TypedCrate {
    pub(in crate::names::types) fn const_callable_bounds(
        &self,
        owner: DefId,
    ) -> impl Iterator<Item = (Application, BoundConst)> + '_ {
        self.traits
            .const_qualifications
            .iter()
            .flat_map(move |qualifications| {
                let parent = qualifications
                    .method_bounds
                    .as_ref()
                    .and_then(|owners| owners.get(&owner))
                    .copied();
                std::iter::once(owner).chain(parent).flat_map(|owner| {
                    qualifications
                        .bounds
                        .get(&owner)
                        .into_iter()
                        .flatten()
                        .copied()
                })
            })
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn check_const_callable_bounds(
        &mut self,
        site: Site,
        item: TypeId,
        (include_conditional, scope): (bool, Option<DefId>),
        work: (&mut TraitProof, &mut Terms),
    ) -> Result<()> {
        let bounds = self.const_callable_requirements(site, item, include_conditional)?;
        self.prove_const_bounds(site, scope, bounds, work)
    }

    fn const_callable_requirements(
        &mut self,
        site: Site,
        item: TypeId,
        include_conditional: bool,
    ) -> Result<Vec<(Application, BoundConst)>> {
        let Shape::Item(owner, _, arguments, lifetimes) = self.typed.types.get(item) else {
            return Ok(Vec::new());
        };
        let types = &self.typed.types;
        let mut bounds: Vec<_> = self
            .typed
            .const_callable_bounds(owner)
            .filter(|&(bound, qualifier)| {
                (include_conditional || qualifier == BoundConst::Always)
                // Opaque result bounds are guarantees of the definition.
                && !matches!(types.get(bound.subject), Shape::Opaque(id, ..) if id.owner == owner)
            })
            .collect();
        if bounds.is_empty() {
            return Ok(bounds);
        }
        let args = types.arguments.get(arguments);
        let bindings: Vec<_> = self
            .typed
            .templates
            .get(&owner)
            .into_iter()
            .flat_map(|template| template.metadata_parameters(&self.typed.templates))
            .filter_map(|&(def, position)| args.get(position as usize).map(|&arg| (def, arg)))
            .collect();
        let lifetimes = types.region_lists.get(lifetimes).to_vec();
        let mut env = TypeEnvironment::new(
            self,
            site,
            (owner, super::super::store::UNIT),
            owner,
            &lifetimes,
            &[],
        );
        env.extra = &bindings;
        for (bound, _) in &mut bounds {
            *bound = env.application(*bound)?;
        }
        Ok(bounds)
    }

    fn prove_const_bounds(
        &mut self,
        site: Site,
        scope: Option<DefId>,
        mut pending: Vec<(Application, BoundConst)>,
        (proof, terms): (&mut TraitProof, &mut Terms),
    ) -> Result<()> {
        let mut seen = HashSet::default();
        let mut assumptions = None;
        while let Some((bound, qualifier)) = pending.pop() {
            if !seen.insert((bound, qualifier)) {
                continue;
            }
            if let Some(owner) = scope
                && self.has_const_premise(site, owner, bound, qualifier, (proof, terms))?
            {
                continue;
            }
            if matches!(self.typed.types.get(bound.subject), Shape::Opaque(..))
                && self.has_opaque_const_premise(site, bound, qualifier)?
            {
                continue;
            }
            let types = &self.typed.types;
            if self
                .constant_language
                .as_ref()
                .is_some_and(|language| language.destruct == Some(bound.definition))
                && bound.arguments == List::EMPTY
                && bound.lifetimes == List::EMPTY
            {
                if let Shape::Pattern(subject, _) = types.get(bound.subject) {
                    // The validity predicate refines values without changing
                    // which storage the base type owns.
                    pending.push((Application { subject, ..bound }, qualifier));
                    continue;
                }
                if types.well_formed(bound.subject)
                    && let Shape::Array(subject, _)
                    | Shape::DependentArray(subject, _)
                    | Shape::Slice(subject) = types.get(bound.subject)
                {
                    // Sequence destruction uses the element's constraint even
                    // when an individual array value has no elements.
                    pending.push((Application { subject, ..bound }, qualifier));
                    continue;
                }
                let shape = types.get(bound.subject);
                let no_owned_children = matches!(
                    shape,
                    Shape::Item(..)
                        | Shape::Function { .. }
                        | Shape::Reference(..)
                        | Shape::Pointer(..)
                );
                if types.well_formed(bound.subject)
                    && (no_owned_children
                        || !types.has_parameters(bound.subject)
                            && !types.contains_projection(bound.subject)
                            && !types.needs_drop(bound.subject))
                {
                    // Callable items and indirections own no values, even
                    // when their signatures or pointees use open types.
                    continue;
                }
                let storage = match shape {
                    Shape::Closure(_, _, _, env) => types.get(env),
                    shape => shape,
                };
                if let Shape::Tuple(fields) = storage {
                    pending.extend(
                        types
                            .lists
                            .get(fields)
                            .iter()
                            .rev()
                            .map(|&subject| (Application { subject, ..bound }, qualifier)),
                    );
                    continue;
                }
                if let Shape::Aggregate(_, nominal, ..) = shape
                    && types.well_formed(bound.subject)
                {
                    self.prepare_storage_use(bound.subject)?;
                    if let Some(method) = self.typed.custom_drop(bound.subject) {
                        // A const implementation in a dependency grants no
                        // permission to run its destructor in a client.
                        if self.graph.has_source_sysroot()
                            && !self.graph.permits_const_destruct(scope, site)
                        {
                            return Err(self.error(site, UNSATISFIED));
                        }
                        let item = self
                            .typed
                            .const_drop_item(bound.subject, method)
                            .ok_or_else(|| self.error(site, UNSATISFIED))?;
                        let requirements = self.const_callable_requirements(site, item, true)?;
                        pending.extend(requirements.into_iter().map(|(bound, written)| {
                            (
                                bound,
                                if written == BoundConst::Always {
                                    written
                                } else {
                                    qualifier
                                },
                            )
                        }));
                    }
                    let aggregates = &self.typed.aggregates;
                    if aggregates.manually_drop_nominal.map(NonZeroU32::get) != Some(nominal + 1)
                        && !aggregates.nominals[nominal as usize].is_union
                    {
                        pending.extend(aggregates.variants(nominal).iter().rev().flat_map(
                            |variant| {
                                variant.fields.clone().rev().map(|field| {
                                    (
                                        Application {
                                            subject: aggregates.field_type(bound.subject, field),
                                            ..bound
                                        },
                                        qualifier,
                                    )
                                })
                            },
                        ));
                    }
                    continue;
                }
            }
            let projected = bound.contains_projection(&self.typed.types);
            if assumptions.is_none() && (scope.is_some() || projected) {
                let mut premises = Assumptions::default();
                if let Some(owner) = scope {
                    premises.extend(self, owner, site)?;
                }
                assumptions = Some(premises);
            }
            if projected {
                // A const premise can name the selected associated type
                // while the called signature still carries its projection.
                proof.start_application_normalization();
                let normalized = proof.normalize_application(
                    self,
                    site,
                    assumptions.as_ref().ok_or(Missing("assumptions entry"))?,
                    bound,
                )?;
                if bound != normalized
                    && proof.requirements.is_empty()
                    && proof.equalities.is_empty()
                {
                    pending.push((normalized, qualifier));
                    continue;
                }
            }
            terms.reset();
            let goal = Goal::from_application(&self.typed.types, bound);
            let chosen = if let Some(owner) = scope {
                let assumptions = assumptions.as_ref().ok_or(Missing("assumptions entry"))?;
                if self.inherit_unconditional_const_parents(site, owner, bound, assumptions)? {
                    continue;
                }
                proof.prove(self, site, terms, assumptions, &goal, None)?
            } else {
                proof.select_callable_instance(self, site, terms, &goal)?
            };
            if matches!(chosen, Outcome::Proven(Evidence::Builtin))
                && self.graph.source_call_trait(bound.definition)
                && self.const_builtin_callable(
                    site,
                    bound.subject,
                    qualifier,
                    &mut pending,
                    terms,
                )?
            {
                continue;
            }
            if matches!(chosen, Outcome::Proven(Evidence::Builtin))
                && self.graph.role(crate::names::source_bindings::Role::Clone)
                    == Some(bound.definition)
            {
                if matches!(self.typed.types.get(bound.subject), Shape::Pattern(..)) {
                    continue;
                }
                if let Some(fields) = self.source_product_trait_fields(bound) {
                    pending.extend(
                        self.typed
                            .types
                            .lists
                            .get(fields)
                            .iter()
                            .rev()
                            .map(|&subject| (Application { subject, ..bound }, qualifier)),
                    );
                    continue;
                }
            }
            let Outcome::Proven(Evidence::Implemented {
                implementation,
                arguments,
                lifetimes,
            }) = chosen
            else {
                return Err(self.error(site, UNSATISFIED));
            };
            if !self.graph.policy_flag(implementation.owner, CONST_IMPL) {
                return Err(self.error(site, UNSATISFIED));
            }
            self.const_impl_requirements(
                site,
                implementation.owner,
                (arguments, lifetimes),
                qualifier,
                &mut pending,
            )?;
        }
        Ok(())
    }

    fn const_builtin_callable(
        &mut self,
        site: Site,
        subject: TypeId,
        qualifier: BoundConst,
        pending: &mut Vec<(Application, BoundConst)>,
        terms: &mut Terms,
    ) -> Result<bool> {
        let typed = &self.typed;
        Ok(match typed.types.get(subject) {
            Shape::Item(def, _, arguments, lifetimes) => {
                if let Some(&(definition, _)) = typed.traits.method_traits.get(&def) {
                    if !self.graph.policy_flag(definition, CONST_TRAIT)
                        || self.graph.policy_flag(def, NON_CONST_TRAIT_METHOD)
                    {
                        return Ok(false);
                    }
                    // A trait method item invokes the selected impl. Its
                    // const callable proof therefore needs that trait's
                    // qualification for the actual receiver.
                    let goal = self.trait_callable_goal(definition, arguments, lifetimes);
                    let Some(application) = goal
                        .resolve(&mut self.typed.types, terms)
                        .map_err(|failure| self.error(site, failure.message()))?
                    else {
                        return Ok(false);
                    };
                    pending.push((application, qualifier));
                } else if !typed.aggregates.constructors.contains_key(&def)
                    && !typed.imported_const_functions.contains(&def)
                    && !typed
                        .const_methods
                        .as_ref()
                        .is_some_and(|methods| methods.contains(&def))
                    && !self
                        .graph
                        .def(def)
                        .site
                        .is_some_and(|site| self.graph.is_const_function(site))
                {
                    return Ok(false);
                }
                let bounds = self.const_callable_requirements(site, subject, true)?;
                pending.extend(bounds.into_iter().map(|(bound, written)| {
                    (
                        bound,
                        if written == BoundConst::Always {
                            written
                        } else {
                            qualifier
                        },
                    )
                }));
                true
            }
            Shape::Closure(id, ..) => {
                typed.is_const_closure(id.symbol())
                    || typed.imported_const_functions.contains(&id.symbol())
            }
            _ => false,
        })
    }

    fn opaque_const_bounds(
        &self,
        opaque: TypeId,
    ) -> FactResult<impl Iterator<Item = (usize, BoundConst)> + '_> {
        let Shape::Opaque(id, ..) = self.typed.types.get(opaque) else {
            unreachable!()
        };
        let declaration = self
            .typed
            .opaque_returns
            .as_ref()
            .ok_or(Missing("opaque return table"))?
            .get(id);
        let bounds = self
            .typed
            .traits
            .const_qualifications
            .as_ref()
            .and_then(|qualifications| qualifications.bounds.get(&id.owner));
        Ok(declaration
            .bounds
            .iter()
            .enumerate()
            .filter_map(move |(index, &(_, predicate))| {
                let Predicate::Trait(application) = predicate else {
                    return None;
                };
                bounds?.iter().find_map(|&(bound, qualifier)| {
                    (bound == application).then_some((index, qualifier))
                })
            }))
    }

    fn has_opaque_const_premise(
        &mut self,
        site: Site,
        goal: Application,
        qualifier: BoundConst,
    ) -> Result<bool> {
        let indices: Vec<_> = self
            .opaque_const_bounds(goal.subject)?
            .filter_map(|(index, written)| {
                (written == BoundConst::Always || written == qualifier).then_some(index)
            })
            .collect();
        if indices.is_empty() {
            return Ok(false);
        }
        let predicates = self.opaque_predicates(site, goal.subject, goal.subject)?;
        let work = indices
            .into_iter()
            .filter_map(|index| match predicates[index].1 {
                Predicate::Trait(application) => Some(application),
                _ => None,
            })
            .collect();
        self.const_premises_imply(site, goal, work, (None, None))
    }

    pub(in crate::names::types) fn check_opaque_const_bounds(
        &mut self,
        site: Site,
        owner: DefId,
        opaque: TypeId,
        predicates: &[(Site, Predicate)],
        work: (&mut TraitProof, &mut Terms),
    ) -> Result<()> {
        let pending = self
            .opaque_const_bounds(opaque)?
            .filter_map(|(index, qualifier)| {
                let Predicate::Trait(application) = predicates[index].1 else {
                    return None;
                };
                Some((application, qualifier))
            })
            .collect();
        self.prove_const_bounds(site, Some(owner), pending, work)
    }

    pub(in crate::names::types) fn check_const_trait_call(
        &mut self,
        site: Site,
        scope: Option<DefId>,
        application: Application,
        work: (&mut TraitProof, &mut Terms),
    ) -> Result<()> {
        self.prove_const_bounds(
            site,
            scope,
            vec![(application, BoundConst::Conditional)],
            work,
        )
    }

    fn const_impl_requirements(
        &mut self,
        site: Site,
        owner: DefId,
        (arguments, lifetimes): (List, List),
        qualifier: BoundConst,
        pending: &mut Vec<(Application, BoundConst)>,
    ) -> Result<()> {
        let Some(requirements) = self
            .typed
            .traits
            .const_qualifications
            .as_ref()
            .and_then(|qualifications| qualifications.bounds.get(&owner))
            .cloned()
        else {
            return Ok(());
        };
        let types = &self.typed.types;
        let args = types.arguments.get(arguments).to_vec();
        let regions = types.region_lists.get(lifetimes).to_vec();
        let mut env =
            TypeEnvironment::new(self, site, (owner, store::UNIT), owner, &regions, &args);
        for (required, written) in requirements {
            let qualifier = if written == BoundConst::Always {
                written
            } else {
                qualifier
            };
            pending.push((env.application(required)?, qualifier));
        }
        Ok(())
    }

    pub(in crate::names::types) fn check_const_impl_requirements(
        &mut self,
        site: Site,
        owner: DefId,
        captures: (List, List),
        work: (&mut TraitProof, &mut Terms),
    ) -> Result<()> {
        let mut pending = Vec::new();
        self.const_impl_requirements(site, owner, captures, BoundConst::Conditional, &mut pending)?;
        self.prove_const_bounds(site, None, pending, work)
    }

    pub(super) fn check_const_supertraits(
        &mut self,
        site: Site,
        implementation: Implementation,
        work: (&mut TraitProof, &mut Terms),
    ) -> Result<()> {
        let application = implementation.application;
        let Some(qualifications) = &self.typed.traits.const_qualifications else {
            return Ok(());
        };
        let Some(parents) = qualifications.parents.get(&application.definition).cloned() else {
            return Ok(());
        };
        let constant = self.graph.policy_flag(implementation.owner, CONST_IMPL);
        let types = &self.typed.types;
        let arguments = types.arguments.get(application.arguments).to_vec();
        let lifetimes = types.region_lists.get(application.lifetimes).to_vec();
        let self_def = self.typed.traits.schemas[&application.definition].self_def;
        let mut env = TypeEnvironment::new(
            self,
            site,
            (self_def, application.subject),
            application.definition,
            &lifetimes,
            &arguments,
        );
        let mut pending = Vec::with_capacity(parents.len());
        for (parent, qualifier) in parents {
            if constant || matches!(qualifier, BoundConst::Always) {
                pending.push((env.application(parent)?, qualifier));
            }
        }
        self.prove_const_bounds(site, Some(implementation.owner), pending, work)
    }

    pub(in crate::names::types) fn record_const_bound(
        &mut self,
        owner: Option<DefId>,
        site: Site,
        qualifier: BoundConst,
        application: Application,
        supertrait: bool,
    ) -> Result<()> {
        if matches!(qualifier, BoundConst::None) {
            return Ok(());
        }
        if !self.graph.policy_flag(application.definition, CONST_TRAIT) {
            return Err(self.error(site, "const qualification requires a const trait"));
        }
        if let Some(owner) = owner {
            let qualifications = self
                .typed
                .traits
                .const_qualifications
                .get_or_insert_with(Box::default);
            if supertrait {
                qualifications.record_parent(owner, application, qualifier);
            } else {
                qualifications
                    .bounds
                    .entry(owner)
                    .or_default()
                    .push((application, qualifier));
            }
        }
        Ok(())
    }

    pub(in crate::names::types::declarations) fn record_const_method(
        &mut self,
        method: DefId,
        owner: Owner,
        predicate_owner: DefId,
        source: Site,
    ) -> Result<()> {
        let exempt = self.graph.policy_flag(method, NON_CONST_TRAIT_METHOD);
        let constant = match owner.kind {
            OwnerKind::Trait(def) => {
                let const_trait = self.graph.policy_flag(def, CONST_TRAIT);
                if exempt && !const_trait {
                    return Err(self.error(
                        source,
                        "non-const trait method marker requires a const trait",
                    ));
                }
                const_trait && !exempt
            }
            OwnerKind::TraitImpl(def)
                if !exempt && self.graph.policy_flag(predicate_owner, CONST_IMPL) =>
            {
                let name = self.graph.def(method).name;
                self.typed
                    .traits
                    .method_names
                    .get(&(def, name))
                    .is_none_or(|&declared| {
                        !self.graph.policy_flag(declared, NON_CONST_TRAIT_METHOD)
                    })
            }
            OwnerKind::Inherent if !exempt => self.graph.policy_flag(predicate_owner, CONST_IMPL),
            _ if exempt => {
                return Err(self.error(
                    source,
                    "non-const trait method marker requires a const trait declaration",
                ));
            }
            _ => false,
        };
        if constant
            && matches!(self.graph.item_kind_at(source),Some(crate::syntax::items::ItemKind::Function {qualifiers,..}) if qualifiers.constant)
        {
            return Err(self.error(
                source,
                "a method of a const trait or const impl is already const",
            ));
        }
        if constant {
            self.typed
                .const_methods
                .get_or_insert_with(Box::default)
                .insert(method);
        }
        if owner.kind == OwnerKind::Inherent
            && let Some(qualifications) = &mut self.typed.traits.const_qualifications
            && qualifications.bounds.contains_key(&predicate_owner)
        {
            // Methods share the local impl premises. Imported signatures
            // already carry the applied bounds in their predicate rows.
            qualifications
                .method_bounds
                .get_or_insert_with(Box::default)
                .insert(method, predicate_owner);
        }
        Ok(())
    }

    pub(in crate::names::types::declarations) fn record_const_drop_method(
        &mut self,
        method: DefId,
        owner: DefId,
    ) {
        if self.graph.policy_flag(owner, CONST_IMPL) {
            self.typed
                .const_methods
                .get_or_insert_with(Box::default)
                .insert(method);
            if let Some(qualifications) = &mut self.typed.traits.const_qualifications
                && qualifications.bounds.contains_key(&owner)
            {
                qualifications
                    .method_bounds
                    .get_or_insert_with(Box::default)
                    .insert(method, owner);
            }
        }
    }

    fn has_const_premise(
        &mut self,
        site: Site,
        owner: DefId,
        goal: Application,
        qualifier: BoundConst,
        work: (&mut TraitProof, &mut Terms),
    ) -> Result<bool> {
        let (proof, terms) = work;
        let mut assumptions = None;
        let mut goal = goal;
        loop {
            if self.has_direct_const_premise(site, owner, goal, qualifier, (proof, terms))? {
                return Ok(true);
            }
            if !matches!(self.typed.types.get(goal.subject), Shape::Projection(..)) {
                return Ok(false);
            }
            let (member, parent) = self.projection_goal(goal.subject);
            if self.family(member).is_some() {
                return Ok(false);
            }
            let result_bounds = self.qualified_result_bounds(member)?;
            if result_bounds.is_empty() {
                return Ok(false);
            }
            let predicates = self.apply_result_const_bounds(site, parent, result_bounds, None)?;
            let candidates = predicates
                .into_iter()
                .filter_map(|(application, written)| {
                    (written == BoundConst::Always || written == qualifier).then_some(application)
                })
                .collect();
            if assumptions.is_none() {
                let mut scope = Assumptions::default();
                scope.extend(self, owner, site)?;
                assumptions = Some(scope);
            }
            let scope = assumptions.as_mut().ok_or(Missing("assumptions entry"))?;
            scope.extend_projection_contracts(self, site, goal.subject)?;
            let self_view = self.scoped_method_self(owner);
            if !self.const_premises_imply(site, goal, candidates, (Some(scope), self_view))? {
                return Ok(false);
            }
            // The qualified result contract is usable when its enclosing
            // trait is const. Each iteration removes one projection layer.
            goal = parent;
        }
    }

    fn qualified_result_bounds(&self, member: DefId) -> FactResult<Vec<(Application, BoundConst)>> {
        let Some(qualifications) = &self.typed.traits.const_qualifications else {
            return Ok(Vec::new());
        };
        if self.graph.def(member).site.is_none() {
            return Ok(qualifications
                .bounds
                .get(&member)
                .cloned()
                .unwrap_or_default());
        }
        let definition = self.typed.types.declaring_trait(member);
        if !qualifications.bounds.contains_key(&definition) {
            return Ok(Vec::new());
        }
        Ok(self
            .typed
            .traits
            .results()?
            .written_contract(member)
            .iter()
            .filter_map(|&(site, predicate)| {
                let Predicate::Trait(application) = predicate else {
                    return None;
                };
                let written = source_const_bound(self.graph, site);
                (written != BoundConst::None).then_some((application, written))
            })
            .collect())
    }

    fn apply_result_const_bounds(
        &mut self,
        site: Site,
        parent: Application,
        bounds: Vec<(Application, BoundConst)>,
        selected: Option<(DefId, TypeId)>,
    ) -> Result<Vec<(Application, BoundConst)>> {
        let types = &self.typed.types;
        let arguments = types.arguments.get(parent.arguments).to_vec();
        let lifetimes = types.region_lists.get(parent.lifetimes).to_vec();
        let self_def = self.typed.traits.schemas[&parent.definition].self_def;
        let selected = selected.map(|(member, ty)| (member, ty.into()));
        let mut env = TypeEnvironment::new(
            self,
            site,
            (self_def, parent.subject),
            parent.definition,
            &lifetimes,
            &arguments,
        );
        env.extra = selected.as_slice();
        env.replace_associated = selected.is_some();
        bounds
            .into_iter()
            .map(|(application, qualifier)| Ok((env.application(application)?, qualifier)))
            .collect()
    }

    pub(super) fn check_const_result_bounds(
        &mut self,
        site: Site,
        implementation: Implementation,
        member: DefId,
        ty: TypeId,
        work: (&mut TraitProof, &mut Terms),
    ) -> Result<()> {
        let mut bounds = self.qualified_result_bounds(member)?;
        if !self.graph.policy_flag(implementation.owner, CONST_IMPL) {
            bounds.retain(|&(_, qualifier)| qualifier == BoundConst::Always);
        }
        if bounds.is_empty() {
            return Ok(());
        }
        let pending = self.apply_result_const_bounds(
            site,
            implementation.application,
            bounds,
            Some((member, ty)),
        )?;
        self.prove_const_bounds(site, Some(implementation.owner), pending, work)
    }

    fn has_direct_const_premise(
        &mut self,
        site: Site,
        owner: DefId,
        goal: Application,
        qualifier: BoundConst,
        (proof, terms): (&mut TraitProof, &mut Terms),
    ) -> Result<bool> {
        let enough = |written| written == BoundConst::Always || written == qualifier;
        let parent = self
            .typed
            .associated
            .method_predicate_owner(owner)
            .or_else(|| {
                self.typed
                    .traits
                    .const_qualifications
                    .as_ref()?
                    .method_bounds
                    .as_ref()?
                    .get(&owner)
                    .copied()
            });
        let mut work = Vec::new();
        if let Some(qualifications) = self.typed.traits.const_qualifications.as_ref() {
            for scope in std::iter::once(owner).chain(parent) {
                if let Some(bounds) = qualifications.bounds.get(&scope) {
                    work.extend(
                        bounds
                            .iter()
                            .filter_map(|&(bound, written)| enough(written).then_some(bound)),
                    );
                }
            }
        }
        let self_view = self.scoped_method_self(owner);
        if qualifier == BoundConst::Conditional
            && let Some(&(definition, _)) = self.typed.traits.method_traits.get(&owner)
        {
            let mut identity = self.typed.traits.identities[&definition];
            if let Some((_, subject)) = self_view {
                identity.subject = subject;
            }
            work.push(identity);
        }
        if self.const_premises_imply(site, goal, work, (None, self_view))? {
            return Ok(true);
        }
        let mut ranked = Vec::new();
        if let Some(qualifications) = &self.typed.traits.const_qualifications {
            for scope in std::iter::once(owner).chain(parent) {
                let Some(bounds) = qualifications.bounds.get(&scope) else {
                    continue;
                };
                ranked.extend(self.owner_predicates(scope).iter().copied().filter(
                    |&(_, predicate)| {
                        let Predicate::ForAll(id) = predicate else {
                            return false;
                        };
                        let Predicate::Trait(application) = self.typed.quantified(id).predicate
                        else {
                            return false;
                        };
                        bounds
                            .iter()
                            .any(|&(bound, written)| application == bound && enough(written))
                    },
                ));
            }
        }
        if ranked.is_empty() {
            return Ok(false);
        }
        // The ordinary predicate retains the binder of the qualified
        // application. Instantiate only premises with a const qualification.
        let mut premises = Assumptions::default();
        premises.extend_predicates(self, site, &ranked)?;
        let mut goal = Goal::from_application(&self.typed.types, goal);
        goal.assumption_only = true;
        terms.reset();
        Ok(matches!(
            proof.prove(self, site, terms, &premises, &goal, None)?,
            Outcome::Proven(Evidence::Assumed(_))
        ) && proof.requirements.is_empty()
            && proof.equalities.is_empty())
    }

    fn const_premises_imply(
        &mut self,
        site: Site,
        goal: Application,
        mut work: Vec<Application>,
        (equations, self_view): (Option<&Assumptions>, Option<(DefId, TypeId)>),
    ) -> Result<bool> {
        let mut seen = HashSet::default();
        let mut scoped_goal = None;
        while let Some(mut application) = work.pop() {
            if application == goal {
                return Ok(true);
            }
            if application.definition == goal.definition
                && application.subject == goal.subject
                && application.contains_projection(&self.typed.types)
                && let Some(scope) = equations.filter(|scope| scope.has_equations())
                && scope.normalize_application_equations(self, site, application)? == goal
            {
                return Ok(true);
            }
            if application.definition == goal.definition
                && application.lifetimes == goal.lifetimes
                && let Some(view) = self_view
            {
                // A sized Self view changes capability facts, while its
                // associated types still belong to the same receiver.
                let mut env = TypeEnvironment::new(self, site, view, view.0, &[], &[]);
                let scoped = if let Some(scoped) = scoped_goal {
                    scoped
                } else {
                    let scoped = env.application(goal)?;
                    scoped_goal = Some(scoped);
                    scoped
                };
                application = env.application(application)?;
                if application == scoped {
                    return Ok(true);
                }
            }
            if !seen.insert(application) {
                continue;
            }
            // A const proof of the starting trait also proves its qualified parents.
            self.inherit_const_parents(site, application, false, &mut work)?;
        }
        Ok(false)
    }

    fn inherit_unconditional_const_parents(
        &mut self,
        site: Site,
        owner: DefId,
        goal: Application,
        assumptions: &Assumptions,
    ) -> Result<bool> {
        if !self
            .typed
            .traits
            .const_qualifications
            .as_ref()
            .is_some_and(|qualifications| qualifications.unconditional_parents)
        {
            return Ok(false);
        }
        let mut parents = Vec::new();
        for &application in assumptions.for_subject(goal.subject) {
            // An ordinary trait premise still guarantees its unconditional
            // const supertraits. Conditional ones need a const premise.
            self.inherit_const_parents(site, application, true, &mut parents)?;
        }
        let self_view = self.scoped_method_self(owner);
        self.const_premises_imply(site, goal, parents, (Some(assumptions), self_view))
    }

    fn inherit_const_parents(
        &mut self,
        site: Site,
        application: Application,
        unconditional: bool,
        output: &mut Vec<Application>,
    ) -> Result<()> {
        let Some(parents) = self
            .typed
            .traits
            .const_qualifications
            .as_ref()
            .and_then(|qualifications| qualifications.parents.get(&application.definition))
        else {
            return Ok(());
        };
        let parents: Vec<_> = parents
            .iter()
            .filter_map(|&(parent, qualifier)| {
                (!unconditional || qualifier == BoundConst::Always).then_some(parent)
            })
            .collect();
        if parents.is_empty() {
            return Ok(());
        }
        let types = &self.typed.types;
        let arguments = types.arguments.get(application.arguments).to_vec();
        let lifetimes = types.region_lists.get(application.lifetimes).to_vec();
        let self_def = self.typed.traits.schemas[&application.definition].self_def;
        let mut env = TypeEnvironment::new(
            self,
            site,
            (self_def, application.subject),
            application.definition,
            &lifetimes,
            &arguments,
        );
        for parent in parents {
            output.push(env.application(parent)?);
        }
        Ok(())
    }
}
