mod applications;
mod required;
mod signatures;

use super::generics::{NominalApplications, rebase_callable_requirement};
use super::proof::Elaboration;
use super::{
    Annotation, Application, Argument, Assumptions, Binder, Checker, DefId, Goal, HashMap, HashSet,
    Implementation, List, Missing, NodeId, NonZeroU32, Predicate, ProjectionRequirement, Region,
    RegionOrigin, Result, Shape, Site, Substitute, Syntax, Term, Terms, TraitProof,
    TypeEnvironment, TypeId, TypedCrate, Types, closed_type, generics, projections, regions,
};
use crate::names::types::FactResult;
use crate::syntax::items::GenericKind;
use applications::ClosedWork;
pub(super) use applications::ScopedFamilySubstitution;
use regions::{Capability, CapabilityCause, Proof};

const CONTRACT: &str = "associated family definition does not satisfy the declared contract";
const LIFETIME_CONTRACT: &str = "associated family lifetime contract is not satisfied: required lifetime does not outlive its target";

fn open_family_slot(region: Region, depth: u32, binders: u32) -> Region {
    open_family_slot_after(region, depth, binders, 0)
}

pub(super) fn open_family_slot_after(
    region: Region,
    depth: u32,
    binders: u32,
    preceding: u32,
) -> Region {
    match region {
        Region::Bound {
            depth: owner,
            index,
        } if owner == depth && index < binders => Region::binder_slot(preceding, index),
        _ => region,
    }
}

/// Which binder supplies the lifetimes in a family application.
#[derive(Clone, Copy)]
pub(super) enum CallableScope {
    Outer,
    Pointer(u32),
    Input(u32),
    Bound(u32),
}

impl ProjectionRequirement<NodeId> {
    pub(super) fn callable_scope(
        self,
        checker: &Checker<'_>,
        source: Site,
        nesting: u32,
        retained: impl FnOnce() -> bool,
    ) -> CallableScope {
        match self {
            Self::CallableInput => CallableScope::Input(nesting),
            Self::Callable(depth) if retained() => CallableScope::Pointer(depth),
            Self::Bound(bound)
                if nesting != 0
                    && checker
                        .resolved_type(source.child(bound))
                        .is_some_and(|def| {
                            checker.graph.call_trait(def).is_some()
                                || checker.graph.source_call_trait(def)
                        }) =>
            {
                CallableScope::Bound(nesting)
            }
            _ => CallableScope::Outer,
        }
    }
}

impl CallableScope {
    pub(super) fn depth(self) -> u32 {
        match self {
            Self::Outer => 0,
            Self::Bound(n) | Self::Input(n) | Self::Pointer(n) => n,
        }
    }

    pub(super) fn defers(
        self,
        checker: &Checker<'_>,
        projection: TypeId,
        requirement: Predicate,
        opened: &HashSet<Region>,
        walk: &mut Option<regions::types::Walk>,
    ) -> bool {
        match self {
            Self::Input(_) => matches!(requirement, Predicate::Region(..) | Predicate::Type(..)),
            Self::Outer => false,
            _ if opened.is_empty() => false,
            Self::Pointer(_) => {
                callable_trait_condition(&checker.typed, walk, requirement, |region, _| {
                    opened.contains(&region)
                })
            }
            // In for<'a> FnMut(L::Item<'a>), check Self: 'a on the actual
            // receiver at instantiation. Fixed lifetimes and constraints
            // on other types must still hold at the declaration.
            Self::Bound(_) => matches!(requirement, Predicate::Type(ty, region)
                if opened.contains(&region) && checker.projection_goal(projection).1.subject == ty),
        }
    }
}

pub(super) fn callable_trait_condition(
    typed: &TypedCrate,
    walk: &mut Option<regions::types::Walk>,
    predicate: Predicate,
    uses_local: impl Fn(Region, u32) -> bool + Copy,
) -> bool {
    let (predicate, frames) = match predicate {
        Predicate::ForAll(id) => (typed.quantified(id).predicate, 1),
        predicate => (predicate, 0),
    };
    let local = |region| uses_local(region, frames);
    match predicate {
        Predicate::Trait(goal) => goal.uses_region(
            typed,
            walk.get_or_insert_with(regions::types::Walk::default),
            local,
        ),
        Predicate::ProjectionEq(left, right) => [left, right].into_iter().any(|ty| {
            typed.types.has_regions(ty)
                && walk
                    .get_or_insert_with(regions::types::Walk::default)
                    .summary(typed, ty)
                    .free
                    .iter()
                    .copied()
                    .any(local)
        }),
        _ => false,
    }
}

#[derive(Default)]
pub(in crate::names::types) struct Families {
    pub(in crate::names::types) members: HashMap<DefId, Family>,
    static_requirements: bool,
    closed_work: Option<Box<ClosedWork>>,
    signature_views: Option<Box<ScopedFamilySubstitution>>,
    signature_slots: Option<Box<signatures::Slots>>,
    signature_quantifiers: Option<Box<applications::SignatureQuantifiers>>,
    pending_definition_contracts: Vec<DefId>,
    pending_closed: Vec<(Site, TypeId)>,
}

pub(in crate::names::types) struct Family {
    pub(in crate::names::types) parent: DefId,
    pub(in crate::names::types) captures: u32,
    pub(in crate::names::types) regions: u32,
    pub(in crate::names::types) predicates: Vec<(Site, Predicate)>,
}

impl Families {
    pub(in crate::names::types) fn import(&mut self, member: DefId, family: Family) -> bool {
        self.static_requirements |= family.predicates.iter().any(|&(_, predicate)| {
            matches!(
                predicate,
                Predicate::Region(Region::Bound { depth: 0, .. }, Region::Static)
            )
        });
        self.members.insert(member, family).is_none()
    }

    pub(super) fn reserve(&mut self, member: DefId, parent: DefId) {
        self.members.insert(
            member,
            Family {
                parent,
                captures: 0,
                regions: 0,
                predicates: Vec::new(),
            },
        );
    }

    pub(super) fn release_normalization_work(&mut self) {
        self.closed_work = None;
        self.signature_views = None;
        self.signature_slots = None;
        self.signature_quantifiers = None;
    }
}

pub(super) fn check_parameters(
    checker: &mut Checker<'_>,
    declaration: DefId,
    definition: DefId,
    imported_regions: u32,
) -> Result<()> {
    let defined = checker.graph.def(definition).source_site()?;
    let Some(declared) = checker.graph.def(declaration).site else {
        return check_imported_parameters(
            checker,
            defined,
            declaration,
            definition,
            imported_regions,
        );
    };
    let expected = checker.item(declared).generics;
    let actual = checker.item(defined).generics;
    if checker.children(declared, expected).len() == 0
        && checker.children(defined, actual).len() == 0
    {
        return Ok(());
    }
    let written = |site, generics| {
        checker
            .children(site, generics)
            .filter_map(|site| checker.graph.unwrapped(site))
            .map(|site| {
                let Syntax::Generic(id) = checker.syntax(site) else {
                    unreachable!()
                };
                let generic =
                    &checker.graph.modules.file(site.file).arena.items.generics[id as usize];
                (generic.kind, checker.bindings[&site])
            })
            .collect::<Vec<_>>()
    };
    let expected = written(declared, expected);
    let actual = written(defined, actual);
    if expected.len() != actual.len() {
        return Err(checker.error(
            defined,
            "associated family generic parameter arity mismatch",
        ));
    }
    for ((expected, lhs), (actual, rhs)) in expected.into_iter().zip(actual) {
        match (expected, actual) {
            (GenericKind::Lifetime, GenericKind::Lifetime)
            | (GenericKind::Type, GenericKind::Type) => {}
            (GenericKind::Const, GenericKind::Const) => {
                if checker.const_parameter_type(lhs)? != checker.const_parameter_type(rhs)? {
                    return Err(
                        checker.error(defined, "associated family const parameter type mismatch")
                    );
                }
            }
            _ => {
                return Err(
                    checker.error(defined, "associated family generic parameter kind mismatch")
                );
            }
        }
    }
    Ok(())
}

fn check_imported_parameters(
    checker: &mut Checker<'_>,
    site: Site,
    declaration: DefId,
    definition: DefId,
    regions: u32,
) -> Result<()> {
    let expected = checker.generics.range(declaration);
    let actual = checker.generics.range(definition);
    let binder = checker.nominal_binder(site, checker.item(site).generics)?;
    if regions != binder.next || expected.len() != actual.len() {
        return Err(checker.error(site, "associated family generic parameter arity mismatch"));
    }
    for (expected, actual) in expected.zip(actual) {
        let lhs = checker.generics.parameters[expected];
        let rhs = checker.generics.parameters[actual];
        match (lhs.kind, rhs.kind) {
            (GenericKind::Type, GenericKind::Type) => {}
            (GenericKind::Const, GenericKind::Const) => {
                if checker.const_parameter_type(lhs.def)?
                    != checker.const_parameter_type(rhs.def)?
                {
                    return Err(
                        checker.error(site, "associated family const parameter type mismatch")
                    );
                }
            }
            _ => {
                return Err(
                    checker.error(site, "associated family generic parameter kind mismatch")
                );
            }
        }
    }
    Ok(())
}

impl Checker<'_> {
    pub(in crate::names::types::declarations) fn retain_static_family_signature(
        &mut self,
        method: DefId,
        signature: TypeId,
    ) -> FactResult<()> {
        let types = &self.typed.types;
        if !types.contains_projection(signature)
            || self
                .typed
                .traits
                .results
                .as_ref()
                .and_then(|results| results.families.as_ref())
                .is_none_or(|families| !families.static_requirements)
            || !self.typed.traits.method_traits.contains_key(&method)
            || self.static_family_signature(signature).is_some()
        {
            return Ok(());
        }
        let shape = types.get(signature);
        let Shape::Function {
            binders,
            parameters,
            result,
            ..
        } = shape
        else {
            unreachable!()
        };
        if binders == 0 {
            return Ok(());
        }
        let mut walk = NominalApplications::default();
        walk.start(types.lists.get(parameters).iter().copied().chain([result]));
        let mut static_slots = Vec::new();
        while let Some((projection, depth)) = walk.next_projection(types) {
            let Shape::Projection(member, _, parent, arguments) = types.get(projection) else {
                unreachable!()
            };
            let Some(family) = self.family(member) else {
                continue;
            };
            let (lifetimes, _) = types.arguments.family_arguments(arguments);
            let parent = types.region_lists.get(parent);
            let lifetimes = types.region_lists.get(lifetimes);
            for &(_, predicate) in &family.predicates {
                if let Predicate::Region(Region::Bound { depth: 0, index }, Region::Static) =
                    predicate
                {
                    let index = index as usize;
                    let argument = if index < parent.len() {
                        parent.get(index)
                    } else {
                        lifetimes.get(index - parent.len())
                    };
                    if let Some(&Region::Bound {
                        depth: owner,
                        index,
                    }) = argument
                        && owner == depth
                        && index < binders
                    {
                        static_slots.resize(binders as usize, false);
                        static_slots[index as usize] = true;
                    }
                }
            }
        }
        if !static_slots.is_empty() && static_slots.into_iter().all(|slot| slot) {
            // The written family applications can only form with static
            // arguments in these slots. Retain the fully restricted view.
            let restricted = regions::substitute::Substituter::default().map_signature(
                &mut self.typed.types,
                shape,
                0,
                &|region, depth| match region {
                    Region::Bound {
                        depth: owner,
                        index,
                    } if owner == depth && index < binders => Region::Static,
                    _ => region,
                },
                regions::substitute::SignatureOrder::Inputs,
            );
            self.record_static_family_signature(signature, restricted)?;
        }
        Ok(())
    }

    pub(in crate::names::types) fn family(&self, def: DefId) -> Option<&Family> {
        self.typed
            .traits
            .results
            .as_ref()?
            .families
            .as_ref()?
            .members
            .get(&def)
    }

    fn require_family(&self, def: DefId) -> FactResult<&Family> {
        self.family(def).ok_or(Missing("associated type family"))
    }

    pub(super) fn retain_declared_family_premises(&mut self) -> Result<()> {
        let Some(results) = self.typed.traits.results.as_ref() else {
            return Ok(());
        };
        let Some(families) = results.families.as_ref() else {
            return Ok(());
        };
        let mut members: Vec<_> = families
            .members
            .iter()
            .filter_map(|(&def, family)| {
                if self.graph.def(def).site.is_none()
                    || !self.typed.traits.schemas.contains_key(&family.parent)
                {
                    return None;
                }
                let inputs = family
                    .predicates
                    .iter()
                    .any(|&(_, predicate)| matches!(predicate, Predicate::Trait(_)));
                let outputs = self.inspect_generics
                    && family.regions != 0
                    && results.written_contract(def).iter().any(|&(_, predicate)| {
                        matches!(predicate, Predicate::Type(..) | Predicate::Trait(_))
                    });
                (inputs || outputs).then_some((def, inputs, outputs))
            })
            .collect();
        members.sort_unstable();
        let mut trace = Elaboration::default();
        let mut assumptions = Assumptions::default();
        let mut written = Vec::new();
        let mut substitute = regions::substitute::Substituter::default();
        for (member, inputs, outputs) in members {
            if inputs {
                written.clear();
                written.extend_from_slice(&self.require_family(member)?.predicates);
                assumptions.clear();
                let source = self.graph.def(member).source_site()?;
                assumptions.extend_member(self, member, source, &written, &mut trace)?;
            }
            if outputs {
                self.retain_declared_family_result(member, &mut substitute)?;
            }
        }
        Ok(())
    }

    fn retain_declared_family_result(
        &mut self,
        member: DefId,
        substitute: &mut regions::substitute::Substituter,
    ) -> FactResult<()> {
        let binders = self.require_family(member)?.regions;
        let typed = &mut self.typed;
        let contract = typed.traits.results()?.written_contract(member);
        let projection = typed.definition_type(member)?;
        let open = |region, depth| open_family_slot(region, depth, binders);
        substitute.reset();
        // The declaration's result contract is checked in its own lifetime
        // environment even if no implementation or body uses the member.
        substitute.rewrite(&mut typed.types, projection, 0, &open);
        for &(_, predicate) in contract {
            match predicate {
                Predicate::Trait(goal) => {
                    substitute.application(&mut typed.types, goal, &open);
                }
                Predicate::ProjectionEq(left, right) => {
                    substitute.rewrite(&mut typed.types, left, 0, &open);
                    substitute.rewrite(&mut typed.types, right, 0, &open);
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn family_layout(&self, def: DefId) -> Result<(Binder, Binder)> {
        let parent = self.require_family(def)?.parent;
        let site = self.graph.def(parent).source_site()?;
        let mut binder = self.nominal_binder(site, self.item(site).generics)?;
        if let Some(&count) = self.typed.contracts.arities.get(&parent) {
            binder.next = count;
        }
        let site = self.graph.def(def).source_site()?;
        let family = self.nominal_binder(site, self.item(site).generics)?;
        Ok((binder, family))
    }

    fn family_own_regions(&self, def: DefId) -> Result<u32> {
        if self.graph.def(def).site.is_none() {
            let family = self.require_family(def)?;
            return Ok(family.regions - family.captures);
        }
        self.family_layout(def).map(|(_, own)| own.next)
    }

    pub(super) fn family_binder(&mut self, def: DefId, mut parent: Binder) -> Result<Binder> {
        let site = self.graph.def(def).source_site()?;
        let family = self.nominal_binder(site, self.item(site).generics)?;
        let captures = parent.next;
        for (name, mut lifetime) in family.names {
            lifetime.index = lifetime.index.map(|slot| captures + slot);
            parent.names.insert(name, lifetime);
        }
        parent.next += family.next;
        let member = self
            .typed
            .traits
            .results_mut()?
            .families
            .as_mut()
            .ok_or(Missing("associated type families"))?
            .members
            .get_mut(&def)
            .ok_or(Missing("associated type family member"))?;
        member.captures = captures;
        member.regions = parent.next;
        Ok(parent)
    }

    pub(super) fn formal_family_arguments(&mut self, def: DefId) -> Result<(List, List)> {
        if self.family(def).is_none() {
            return Ok((List::EMPTY, List::EMPTY));
        }
        self.complete_parameter_declarations(def)?;
        let (parent, family) = self.family_layout(def)?;
        let regions: Vec<_> = (parent.next..parent.next + family.next)
            .map(|index| Region::Bound { depth: 0, index })
            .collect();
        let arguments = self.rigid_arguments(def)?;
        let types = &mut self.typed.types;
        let regions = types.region_lists.intern(&regions);
        let arguments = types.arguments.intern(&arguments);
        Ok((regions, arguments))
    }

    pub(super) fn publish_family_contract(
        &mut self,
        member: DefId,
        predicates: Vec<(Site, Predicate)>,
    ) -> FactResult<()> {
        self.note_header_type_publication();
        let families = self.typed.traits.families_mut()?;
        families.static_requirements |= self.inspect_generics
            && predicates.iter().any(|&(_, predicate)| {
                matches!(
                    predicate,
                    Predicate::Region(Region::Bound { depth: 0, .. }, Region::Static)
                )
            });
        families
            .members
            .get_mut(&member)
            .ok_or(Missing("associated type family"))?
            .predicates = predicates;
        Ok(())
    }

    pub(in crate::names::types::declarations) fn lower_family_definition(
        &mut self,
        terms: &mut Terms,
        facts: &mut Vec<(Site, Term)>,
        parent: DefId,
        def: DefId,
        value: Site,
    ) -> Result<TypeId> {
        let (binder, _) = self.family_layout(def)?;
        let binder = self.family_binder(def, binder)?;
        let site = self.graph.def(def).source_site()?;
        let item = self.item(site).clone();
        let defer_contract = self.inspect_generics
            && self
                .resolved_type(value)
                .is_some_and(|def| self.graph.def(def).kind == crate::names::Kind::Primitive)
            && self
                .children(site, item.where_clause)
                .any(|clause| matches!(self.syntax(clause), Syntax::Where(Some(_), ..)));
        if defer_contract {
            // A primitive result has no dependency on its own where
            // clauses. Form the quantified contract during header checking.
            self.typed
                .traits
                .results_mut()?
                .families
                .as_mut()
                .ok_or(Missing("associated type families"))?
                .pending_definition_contracts
                .push(def);
        }
        let mut lower = Annotation::new(self, terms, facts, None, None);
        lower.frames.push(binder);
        lower.projection_owner = Some(def);
        lower.projection_parent = Some(parent);
        if !defer_contract {
            lower.lower_family_definition_contract(def, site, &item)?;
        }
        lower.frames[0].mode = super::super::LifetimeMode::Output;
        let ty = lower.lower(value, 0)?.resolved_type()?;
        let erased = lower.erased_binders != 0;
        let lifetimes = lower.written_lifetimes != 0;
        if erased {
            self.record_erased_binder(value);
        }
        if lifetimes {
            self.generics.record_lifetime_type(value);
        }
        self.publish_type_facts(facts)?;
        Ok(ty)
    }

    pub(super) fn complete_family_definition_contracts(&mut self) -> Result<()> {
        let Some(families) = self
            .typed
            .traits
            .results
            .as_mut()
            .and_then(|results| results.families.as_mut())
        else {
            return Ok(());
        };
        let pending = std::mem::take(&mut families.pending_definition_contracts);
        if pending.is_empty() {
            return Ok(());
        }
        let mut terms = Terms::default();
        let mut facts = Vec::new();
        for def in pending {
            let parent = self.require_family(def)?.parent;
            let (binder, _) = self.family_layout(def)?;
            let binder = self.family_binder(def, binder)?;
            let site = self.graph.def(def).source_site()?;
            let item = self.item(site).clone();
            let mut lower = Annotation::new(self, &mut terms, &mut facts, None, None);
            lower.frames.push(binder);
            lower.projection_owner = Some(def);
            lower.projection_parent = Some(parent);
            lower.lower_family_definition_contract(def, site, &item)?;
            self.publish_type_facts(&mut facts)?;
        }
        Ok(())
    }
}

impl Annotation<'_, '_> {
    fn lower_family_definition_contract(
        &mut self,
        def: DefId,
        site: Site,
        item: &crate::syntax::items::Item,
    ) -> Result<()> {
        self.frames[0].mode = super::super::LifetimeMode::Predicate;
        self.lower_predicates(site, item.generics, item.where_clause)?;
        self.checker
            .publish_family_contract(def, std::mem::take(&mut self.predicates))?;
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Formation {
    assumptions: Assumptions,
    proof: Proof,
    walk: regions::types::Walk,
    declared_inputs: Vec<(Site, Predicate)>,
    defined_inputs: Vec<(Site, Predicate)>,
    outputs: Vec<Predicate>,
    captures: Vec<Region>,
    applications: NominalApplications,
    substitute: regions::substitute::Substituter,
}

impl Formation {
    pub(super) fn check(
        &mut self,
        checker: &mut Checker<'_>,
        implementation: Implementation,
        declaration: DefId,
        definition: DefId,
        (solver, terms): (&mut TraitProof, &mut Terms),
    ) -> Result<()> {
        let site = checker.graph.def(definition).source_site()?;
        self.defined_inputs.clear();
        let universals = checker
            .family(definition)
            .map_or(implementation.universals, |family| {
                self.defined_inputs.extend_from_slice(&family.predicates);
                family.regions
            });
        self.prepare_contract(checker, implementation, declaration, definition, universals)?;
        let source = checker.graph.def(implementation.owner).source_site()?;
        let result = checker.typed.definition_type(definition)?;
        self.check_captures(checker, implementation, result, site)?;
        if self.declared_inputs.is_empty() && self.defined_inputs.is_empty()
            && checker.typed.types.well_formed(result)
            && !checker.typed.types.has_regions(result)
            && !checker.typed.types.has_generic_aggregates()
            && self.outputs.iter().all(|predicate| {
                matches!(*predicate, Predicate::Capability(ty, cap, _) if cap.holds(&checker.typed.types, ty))
            })
        {
            return Ok(());
        }
        for reverse in [false, true] {
            self.proof.start(universals, 0, &[]);
            self.assumptions.clear();
            self.assumptions
                .extend(checker, implementation.owner, source)?;
            let (assumed, required) = if reverse {
                (&self.defined_inputs, &self.declared_inputs)
            } else {
                (&self.declared_inputs, &self.defined_inputs)
            };
            self.assumptions.extend_predicates(checker, site, assumed)?;
            for &(site, predicate) in &self.assumptions.implied {
                self.proof.predicate(&checker.typed, predicate, true, site);
            }
            if let Some(&inputs) = checker
                .typed
                .associated
                .header_inputs
                .get(&implementation.owner)
            {
                self.proof
                    .assume_input_formation(&checker.typed, inputs, site);
            }
            for &(_, predicate) in required {
                Self::require(
                    checker,
                    site,
                    predicate,
                    &self.assumptions,
                    (&mut self.proof, solver, terms),
                )?;
            }
            self.proof
                .prove_capabilities(&checker.typed, checker.graph, site, [])
                .map_err(|_| checker.error(site, CONTRACT))?;
            self.proof.check_formation_outlives_with(
                &checker.typed,
                checker.graph,
                site,
                |_, _| LIFETIME_CONTRACT,
            )?;
        }
        self.check_storage(checker, site, result, (solver, terms))
    }

    fn prepare_contract(
        &mut self,
        checker: &mut Checker<'_>,
        implementation: Implementation,
        declaration: DefId,
        definition: DefId,
        universals: u32,
    ) -> Result<()> {
        let site = checker.graph.def(definition).source_site()?;
        let goal = implementation.application;
        let captures = implementation.universals;
        let types = &checker.typed.types;
        let mut regions = types.region_lists.get(goal.lifetimes).to_vec();
        regions.extend((captures..universals).map(|index| Region::Bound { depth: 0, index }));
        let arguments = types.arguments.get(goal.arguments).to_vec();
        let expected = checker.rigid_arguments(declaration)?;
        let actual = checker.rigid_arguments(definition)?;
        let schema = checker.typed.traits.schemas[&goal.definition];
        for (&expected, &actual) in expected.iter().zip(&actual) {
            if let (Argument::Type(expected), Argument::Type(actual)) = (expected, actual) {
                let types = &checker.typed.types;
                let expected = expected.resolved_type()?;
                let actual = actual.resolved_type()?;
                if [Capability::Sized, Capability::Copy, Capability::Clone]
                    .iter()
                    .any(|&capability| {
                        capability.holds(types, expected) != capability.holds(types, actual)
                    })
                {
                    return Err(checker.error(site, CONTRACT));
                }
            }
        }
        let mut env = TypeEnvironment::new(
            checker,
            site,
            (schema.self_def, goal.subject),
            goal.definition,
            &regions,
            &arguments,
        );
        env.inherited = Some((declaration, &actual));
        self.declared_inputs.clear();
        let count = env
            .checker
            .family(declaration)
            .map_or(0, |family| family.predicates.len());
        for index in 0..count {
            let (source, predicate) = env.checker.require_family(declaration)?.predicates[index];
            self.declared_inputs
                .push((source, env.predicate(predicate)?));
        }
        let formal = env.checker.typed.definition_type(declaration)?;
        let result = env.checker.typed.definition_type(definition)?;
        let replacement = [(declaration, result.into())];
        env.replace_associated = true;
        env.extra = &replacement;
        let contracts = env.checker.typed.traits.results()?;
        self.outputs.clear();
        self.outputs
            .extend(contracts.contract(&env.checker.typed.types, declaration, formal));
        for predicate in &mut self.outputs {
            *predicate = env.predicate(*predicate)?;
        }
        Ok(())
    }

    fn check_captures(
        &mut self,
        checker: &Checker<'_>,
        implementation: Implementation,
        result: TypeId,
        site: Site,
    ) -> Result<()> {
        let typed = &checker.typed;
        let outer = implementation.universals;
        if outer == 0 || !typed.types.has_regions(result) {
            return Ok(());
        }
        let summary = self.walk.summary(typed, result);
        self.captures.clear();
        self.captures.extend(summary.free.iter().copied().filter(
            |region| matches!(region, Region::Bound { depth: 0, index } if *index < outer),
        ));
        if !self.captures.is_empty() {
            let goal = implementation.application;
            let mut inputs = HashSet::default();
            inputs.extend(typed.types.region_lists.get(goal.lifetimes).iter().copied());
            let args = typed.types.arguments.get(goal.arguments);
            for ty in std::iter::once(goal.subject).chain(args.iter().filter_map(|arg| match arg {
                Argument::Type(ty) => ty.concrete(),
                Argument::Const(_) => None,
            })) {
                inputs.extend(self.walk.summary(typed, ty).free.iter().copied());
            }
            if self.captures.iter().any(|region| !inputs.contains(region)) {
                return Err(checker.error(site, "associated type uses an impl lifetime not constrained by Self or the trait arguments"));
            }
        }
        if self.walk.exhausted {
            return Err(checker.error(site, "associated type lifetime work budget exhausted"));
        }
        Ok(())
    }

    fn check_storage(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        result: TypeId,
        (solver, terms): (&mut TraitProof, &mut Terms),
    ) -> Result<()> {
        let mut result = result;
        if checker.typed.types.contains_projection(result) {
            self.assumptions.normalize_equations(
                checker,
                site,
                std::slice::from_mut(&mut result),
                0,
            )?;
        }
        if !checker.typed.types.well_formed(result) {
            return Err(checker.error(site, "associated type definition must be well-formed"));
        }
        self.proof.well_formed(&checker.typed, result, false, site);
        self.applications.start([result]);
        while let Some((ty, depth)) = self.applications.next(&checker.typed.types) {
            for predicate in checker.nominal_requirements(site, ty, false)? {
                let predicate = nominal_requirement(
                    &mut checker.typed.types,
                    &mut self.substitute,
                    predicate,
                    depth,
                );
                if let Some(predicate) = predicate {
                    Self::require(
                        checker,
                        site,
                        predicate,
                        &self.assumptions,
                        (&mut self.proof, solver, terms),
                    )?;
                }
            }
        }
        for &predicate in &self.outputs {
            Self::require(
                checker,
                site,
                predicate,
                &self.assumptions,
                (&mut self.proof, solver, terms),
            )?;
        }
        self.proof
            .prove_capabilities(&checker.typed, checker.graph, site, [])
            .map_err(|_| checker.error(site, CONTRACT))?;
        self.proof
            .check_formation_outlives_with(&checker.typed, checker.graph, site, |_, _| {
                LIFETIME_CONTRACT
            })
    }

    fn require(
        checker: &mut Checker<'_>,
        site: Site,
        predicate: Predicate,
        assumptions: &Assumptions,
        (proof, solver, terms): (&mut Proof, &mut TraitProof, &mut Terms),
    ) -> Result<()> {
        if matches!(
            predicate,
            Predicate::Trait(_) | Predicate::ProjectionEq(..) | Predicate::ForAll(_)
        ) {
            if !solver.prove_type_requirement(
                checker,
                site,
                terms,
                assumptions,
                predicate,
                proof,
            )? {
                return Err(checker.error(site, CONTRACT));
            }
        } else if !matches!(predicate, Predicate::Capability(ty, cap, _) if cap.holds(&checker.typed.types, ty))
        {
            let predicate = match predicate {
                Predicate::Capability(mut ty, cap, _) => {
                    assumptions.normalize_equations(
                        checker,
                        site,
                        std::slice::from_mut(&mut ty),
                        0,
                    )?;
                    if cap.holds(&checker.typed.types, ty) {
                        return Ok(());
                    }
                    Predicate::Capability(ty, cap, CapabilityCause::TraitResult)
                }
                predicate => predicate,
            };
            proof.predicate(&checker.typed, predicate, false, site);
        }
        Ok(())
    }
}

fn nominal_requirement(
    types: &mut Types,
    substitute: &mut regions::substitute::Substituter,
    predicate: Predicate,
    depth: u32,
) -> Option<Predicate> {
    if depth == 0 || matches!(predicate, Predicate::Capability(..)) {
        Some(predicate)
    } else {
        rebase_callable_requirement(types, substitute, predicate, depth)
    }
}
