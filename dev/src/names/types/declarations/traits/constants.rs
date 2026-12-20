use crate::names::types::FactResult;
use crate::source::output_index;
use std::num::NonZeroU32;

use super::generics::NominalApplications;
use super::receivers::{MethodSet, Owner};
use super::{
    Annotation, Application, Argument, Assumptions, Binder, Checker, DefId, Dispatch, Evidence,
    HashMap, HashSet, Implementation, Initializer, InitializerKind, ItemKind, List, Missing,
    NameId, NodeId, OwnerKind, Predicate, Region, RegionUnit, Result, Shape, Site, Term, Terms,
    TraitProof, TraitTable, TypeEnvironment, TypeId, TypedCrate, Types, Visibility, generics,
    receivers, regions, store, terms,
};

#[derive(Default)]
pub(in crate::names::types) struct AssociatedConstants {
    owners: HashMap<DefId, Owner>,
    declarations: HashMap<(DefId, NameId), DefId>,
    trait_members: HashMap<DefId, Vec<(DefId, bool)>>,
    implementations: HashMap<DefId, ImplConstants>,
    invalid_overrides: Vec<DefId>,
    missing_members: Vec<DefId>,
    early_conformance: HashSet<DefId>,
    value_region_scratch: Option<Box<ValueRegionScratch>>,
    early_result_formation: Option<Box<HashSet<DefId>>>,
    scoped_initializers: Option<Box<HashSet<DefId>>>,
    scoped_types: Option<Box<ScopedConstantTypes>>,
    scoped_targets: Option<Box<HashSet<(DefId, TypeId)>>>,
    pub(in crate::names::types) type_formation_uses: Vec<(Site, DefId, List, List)>,
    inherent: HashMap<(DefId, NameId), MethodSet>,
    names: HashSet<NameId>,
    uses: HashMap<Site, (ConstantUse, List)>,
    imported_uses: Vec<ImportedConstantUse>,
    // Symbolic initializer dependencies use the enclosing declaration slots.
    evaluation_uses: Option<Box<HashMap<Site, ConstantUse>>>,
    replay_scopes: Option<Box<ReplayScopes>>,
    // Actual evaluation can prove an independent application for a symbolic path.
    pub(in crate::names::types) concrete_dependencies: Option<Box<HashSet<Site>>>,
    selections: store::Lists<ConstantDispatch>,
    pub(in crate::names::types) compile_time_roots: HashSet<Site>,
    pub(in crate::names::types) dependencies: HashMap<Site, Vec<Site>>,
    pub(in crate::names::types) parameter_uses: HashMap<Site, Vec<(Site, DefId)>>,
    pub(in crate::names::types) dispatches: HashSet<(ConstantUse, ConstantUse)>,
    pub(in crate::names::types) binders: HashMap<DefId, Binder>,
    pub(in crate::names::types) pattern_selections: Option<Box<PatternSelections>>,
    pub(in crate::names::types) inspection_uses: Vec<Site>,
}

#[derive(Default)]
struct ReplayScopes {
    sites: HashMap<Site, (Site, Site)>,
    expressions: Vec<Site>,
}

#[derive(Default)]
struct ValueRegionScratch {
    lifetimes: Vec<Region>,
    substitute: regions::substitute::Substituter,
}

#[derive(Default)]
struct ScopedConstantTypes {
    ordered: Vec<ScopedConstantType>,
    seen: HashSet<ScopedConstantType>,
    receiver_demands: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ScopedConstantType {
    Projection(DefId, TypeId, List),
    Receiver(TypeId, NonZeroU32),
}

#[derive(Default)]
pub(in crate::names::types) struct PatternSelections {
    pub(in crate::names::types) sites: HashMap<Site, (u32, Option<TypeId>)>,
    pub(in crate::names::types) bodies: Vec<PatternBody>,
}

pub(in crate::names::types) struct PatternBody {
    pub(in crate::names::types) root: Site,
    pub(in crate::names::types) next: NonZeroU32,
    pub(in crate::names::types) first_alias: Option<NonZeroU32>,
    pub(in crate::names::types) universals: u32,
    pub(in crate::names::types) assumptions: Assumptions,
}

struct ImplConstants {
    dispatches: Vec<Dispatch>,
    implementation: Option<NonZeroU32>,
    value_region_base: Option<NonZeroU32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::names::types) struct ConstantUse {
    pub(in crate::names::types) declaration: DefId,
    pub(in crate::names::types) lifetimes: List,
    pub(in crate::names::types) arguments: List,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::names::types) enum ConstantOperand {
    Local(Site),
    Imported(u32),
}

#[derive(Clone, Copy)]
pub(in crate::names::types) struct ImportedConstantUse {
    pub(in crate::names::types) ty: TypeId,
    pub(in crate::names::types) declared: ConstantUse,
    pub(in crate::names::types) selected: Option<ConstantDispatch>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::names::types) struct ConstantDispatch {
    pub(in crate::names::types) selected: ConstantUse,
    pub(in crate::names::types) implementation: Option<ConstantImpl>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::names::types) struct ConstantImpl {
    pub(in crate::names::types) owner: DefId,
    pub(in crate::names::types) arguments: List,
    pub(in crate::names::types) lifetimes: List,
    pub(in crate::names::types) trait_arguments: List,
    pub(in crate::names::types) trait_lifetimes: List,
}

impl ConstantImpl {
    pub(in crate::names::types) fn member(self, declaration: DefId) -> ConstantUse {
        ConstantUse {
            declaration,
            lifetimes: self.trait_lifetimes,
            arguments: self.trait_arguments,
        }
    }
}

impl ConstantUse {
    pub(in crate::names::types) fn has_regions(self, types: &Types) -> bool {
        types
            .region_lists
            .get(self.lifetimes)
            .iter()
            .any(|&region| region != Region::Static)
            || types
                .arguments
                .get(self.arguments)
                .iter()
                .any(|arg| matches!(arg, Argument::Type(ty) if ty.may_have_regions(types)))
    }

    pub(in crate::names::types) fn from_application(
        types: &mut Types,
        declaration: DefId,
        application: Application,
    ) -> Self {
        let inputs = types.arguments.get(application.arguments);
        let mut arguments = Vec::with_capacity(1 + inputs.len());
        arguments.push(Argument::Type(application.subject.into()));
        arguments.extend_from_slice(inputs);
        Self {
            declaration,
            lifetimes: application.lifetimes,
            arguments: types.arguments.intern(&arguments),
        }
    }

    pub(in crate::names::types) fn application(
        self,
        typed: &mut TypedCrate,
    ) -> Option<Application> {
        let OwnerKind::Trait(definition) = typed.traits.constant_owner(self.declaration)?.kind
        else {
            return None;
        };
        let args = typed.types.arguments.get(self.arguments);
        let (Argument::Type(subject), rest) = args.split_first()? else {
            return None;
        };
        let subject = subject.concrete()?;
        let arguments = rest.to_vec();
        let arguments = typed.types.arguments.intern(&arguments);
        Some(Application {
            definition,
            subject,
            lifetimes: self.lifetimes,
            arguments,
        })
    }
}

impl TraitTable {
    pub(in crate::names::types) fn constant_impl(&self, owner: DefId) -> Option<Implementation> {
        let index = self
            .constants
            .as_ref()?
            .implementations
            .get(&owner)?
            .implementation?;
        Some(self.implementations[(index.get() - 1) as usize])
    }

    pub(in crate::names::types) fn constant_owner(&self, def: DefId) -> Option<Owner> {
        self.constants.as_ref()?.owners.get(&def).copied()
    }

    pub(in crate::names::types) fn constant_environment(&self, def: DefId) -> Option<DefId> {
        self.constant_owner(def).map(|owner| match owner.kind {
            OwnerKind::Trait(trait_def) => trait_def,
            _ => owner.self_def,
        })
    }
}

impl AssociatedConstants {
    pub(in crate::names::types) fn record_replay_scope(
        &mut self,
        site: Site,
        body: Site,
        blame: Site,
        expression: bool,
    ) {
        let scopes = self.replay_scopes.get_or_insert_with(Box::default);
        if scopes.sites.insert(site, (body, blame)).is_none() && expression {
            scopes.expressions.push(site);
        }
    }

    pub(in crate::names::types) fn replay_scope(&self, site: Site) -> Option<(Site, Site)> {
        self.replay_scopes.as_ref()?.sites.get(&site).copied()
    }

    pub(in crate::names::types) fn replay_bodies(&self) -> impl Iterator<Item = Site> + '_ {
        self.replay_scopes
            .iter()
            .flat_map(|scopes| scopes.sites.values().map(|&(body, _)| body))
    }

    pub(in crate::names::types) fn replay_expressions(&self) -> &[Site] {
        self.replay_scopes
            .as_ref()
            .map_or(&[], |scopes| &scopes.expressions)
    }

    pub(super) fn has_scoped_value(&self, owner: DefId, declaration: DefId) -> bool {
        self.selected(owner, declaration)
            .is_some_and(|member| self.has_scoped_initializer(member))
    }

    pub(in crate::names::types) fn has_scoped_initializer(&self, member: DefId) -> bool {
        self.scoped_initializers
            .as_ref()
            .is_some_and(|members| members.contains(&member))
    }

    pub(in crate::names::types) fn record_pattern_selections(
        &mut self,
        unit: &RegionUnit,
        universals: u32,
        assumptions: Assumptions,
        sites: impl Iterator<Item = (Site, Option<TypeId>)>,
    ) -> FactResult<()> {
        let selections = self.pattern_selections.get_or_insert_with(Box::default);
        let body = output_index(selections.bodies.len())?;
        selections.bodies.push(PatternBody {
            root: unit.root,
            next: unit.next,
            first_alias: None,
            universals,
            assumptions,
        });
        selections
            .sites
            .extend(sites.map(|(site, ty)| (site, (body, ty))));
        Ok(())
    }

    pub(in crate::names::types) fn record_use(
        &mut self,
        site: Site,
        declared: ConstantUse,
        selected: Option<ConstantDispatch>,
        evaluation: ConstantUse,
    ) -> bool {
        let selection = self.selections.intern(selected.as_slice());
        let first = self.uses.insert(site, (declared, selection)).is_none();
        if evaluation != declared {
            self.evaluation_uses
                .get_or_insert_with(Box::default)
                .insert(site, evaluation);
        } else if let Some(uses) = &mut self.evaluation_uses {
            uses.remove(&site);
        }
        first
    }

    pub(in crate::names::types) fn contains_use(&self, site: Site) -> bool {
        self.uses.contains_key(&site)
    }

    pub(in crate::names::types) fn use_at(
        &self,
        site: Site,
    ) -> Option<(ConstantUse, Option<ConstantDispatch>)> {
        let &(declared, selection) = self.uses.get(&site)?;
        let declared = self
            .evaluation_uses
            .as_ref()
            .and_then(|uses| uses.get(&site))
            .copied()
            .unwrap_or(declared);
        Some((declared, self.selections.get(selection).first().copied()))
    }

    pub(in crate::names::types) fn written_use(&self, site: Site) -> Option<ConstantUse> {
        self.uses.get(&site).map(|&(written, _)| written)
    }

    pub(in crate::names::types) fn uses(&self) -> impl Iterator<Item = (Site, ConstantUse)> + '_ {
        self.uses
            .iter()
            .map(|(&site, &(declared, _))| (site, declared))
    }

    pub(in crate::names::types) fn reserve(
        checker: &mut Checker<'_>,
        members: &[(Owner, DefId)],
        owners: &[Owner],
    ) -> FactResult<()> {
        if members.is_empty() && (owners.is_empty() || checker.typed.traits.constants.is_none()) {
            return Ok(());
        }
        let mut constants = checker.typed.traits.constants.take().unwrap_or_default();
        for &(owner, def) in members {
            let name = checker.graph.def(def).name;
            constants.record_owner(def, name, owner);
            if let OwnerKind::Trait(trait_def) = owner.kind {
                let source = checker
                    .graph
                    .def(def)
                    .site
                    .ok_or(Missing("associated constant declaration"))?;
                let default = matches!(checker.item(source).kind, ItemKind::Const(_, Some(_)));
                constants
                    .trait_members
                    .entry(trait_def)
                    .or_default()
                    .push((def, default));
            }
        }
        constants.register_implementations(checker, members, owners);
        checker.typed.traits.constants = Some(constants);
        Ok(())
    }

    pub(in crate::names::types) fn complete_inherent(
        checker: &mut Checker<'_>,
        owner: DefId,
        members: &[(NameId, DefId)],
    ) -> FactResult<()> {
        let target = checker.typed.definition_type(owner)?;
        let nominal = receivers::inherent_head(
            checker.graph,
            &checker.typed.types,
            checker.typed.types.get(target),
        )
        .ok_or(Missing("inherent receiver head"))?;
        let closed = receivers::closed_shape(&checker.typed.types, target);
        let constants = checker.typed.traits.constants_mut()?;
        for &(name, def) in members {
            constants
                .inherent
                .entry((nominal, name))
                .or_default()
                .insert(def, closed);
        }
        Ok(())
    }

    fn register_implementations(
        &mut self,
        checker: &Checker<'_>,
        members: &[(Owner, DefId)],
        owners: &[Owner],
    ) {
        let mut overrides = HashMap::default();
        for &(owner, def) in members {
            if let OwnerKind::TraitImpl(trait_def) = owner.kind {
                if let Some(declaration) = self.declaration(trait_def, checker.graph.def(def).name)
                {
                    overrides.insert((owner.self_def, declaration), def);
                } else {
                    self.invalid_overrides.push(def);
                }
            }
        }
        for &owner in owners {
            let OwnerKind::TraitImpl(trait_def) = owner.kind else {
                continue;
            };
            if checker
                .graph
                .policy_flag(owner.self_def, crate::names::api_policy::NEGATIVE)
            {
                continue;
            }
            let Some(declarations) = self.trait_members.get(&trait_def) else {
                continue;
            };
            let owner = owner.self_def;
            let mut choices = Vec::with_capacity(declarations.len());
            for &(declaration, default) in declarations {
                if let Some(selected) = overrides
                    .get(&(owner, declaration))
                    .copied()
                    .or(default.then_some(declaration))
                {
                    choices.push(Dispatch {
                        declaration,
                        selected,
                    });
                } else {
                    self.missing_members.push(owner);
                    break;
                }
            }
            self.record_implementation(owner, choices);
        }
    }

    pub(in crate::names::types) fn record_owner(
        &mut self,
        def: DefId,
        name: NameId,
        owner: Owner,
    ) -> bool {
        self.names.insert(name);
        if let OwnerKind::Trait(trait_def) = owner.kind
            && self
                .declarations
                .insert((trait_def, name), def)
                .is_some_and(|old| old != def)
        {
            return false;
        }
        self.owners.insert(def, owner).is_none_or(|old| {
            old.self_def == owner.self_def && old.kind == owner.kind && old.unsafe_ == owner.unsafe_
        })
    }

    pub(in crate::names::types) fn trait_members(&self, trait_def: DefId) -> &[(DefId, bool)] {
        self.trait_members
            .get(&trait_def)
            .map_or(&[], Vec::as_slice)
    }

    pub(in crate::names::types) fn import_trait_members(
        &mut self,
        trait_def: DefId,
        members: Vec<(DefId, bool)>,
    ) {
        self.trait_members.insert(trait_def, members);
    }

    pub(in crate::names::types) fn import_inherent(
        &mut self,
        types: &Types,
        nominal: DefId,
        name: NameId,
        member: DefId,
        target: TypeId,
    ) {
        let closed = receivers::closed_shape(types, target);
        self.inherent
            .entry((nominal, name))
            .or_default()
            .insert(member, closed);
    }

    pub(in crate::names::types) fn record_implementation(
        &mut self,
        owner: DefId,
        dispatches: Vec<Dispatch>,
    ) -> bool {
        self.implementations
            .insert(
                owner,
                ImplConstants {
                    dispatches,
                    implementation: None,
                    value_region_base: None,
                },
            )
            .is_none()
    }

    pub(in crate::names::types) fn import_use(
        &mut self,
        ty: TypeId,
        (declared, selected): (ConstantUse, Option<ConstantDispatch>),
    ) -> FactResult<u32> {
        let index = output_index(self.imported_uses.len())?;
        self.imported_uses.push(ImportedConstantUse {
            ty,
            declared,
            selected,
        });
        Ok(index)
    }

    pub(in crate::names::types) fn imported_use(&self, index: u32) -> ImportedConstantUse {
        self.imported_uses[index as usize]
    }

    pub(in crate::names::types) fn trait_names(
        &self,
    ) -> impl Iterator<Item = (DefId, NameId)> + '_ {
        self.declarations.keys().copied()
    }

    pub(in crate::names::types) fn has_name(&self, name: NameId) -> bool {
        self.names.contains(&name)
    }

    pub(in crate::names::types) fn declaration(
        &self,
        trait_def: DefId,
        name: NameId,
    ) -> Option<DefId> {
        self.declarations.get(&(trait_def, name)).copied()
    }

    pub(in crate::names::types) fn inherent(
        &self,
        nominal: DefId,
        name: NameId,
    ) -> Option<&MethodSet> {
        self.inherent.get(&(nominal, name))
    }

    pub(in crate::names::types) fn implementations(&self, owner: DefId) -> &[Dispatch] {
        self.implementations
            .get(&owner)
            .map_or(&[], |entry| entry.dispatches.as_slice())
    }

    pub(super) fn register_header(&mut self, owner: DefId, index: u32) {
        if let Some(entry) = self.implementations.get_mut(&owner) {
            entry.implementation = NonZeroU32::new(index + 1);
        }
    }

    pub(in crate::names::types) fn selected(
        &self,
        implementation: DefId,
        declaration: DefId,
    ) -> Option<DefId> {
        let choices = self.implementations(implementation);
        let index = choices
            .binary_search_by_key(&declaration, |choice| choice.declaration)
            .ok()?;
        Some(choices[index].selected)
    }
}

impl Checker<'_> {
    pub(super) fn queue_scoped_constant_projection(
        &mut self,
        member: DefId,
        formal: TypeId,
        lifetimes: List,
    ) -> FactResult<()> {
        self.queue_scoped_constant_type(ScopedConstantType::Projection(member, formal, lifetimes))?;
        Ok(())
    }

    pub(super) fn queue_scoped_constant_nominal(
        &mut self,
        nominal: TypeId,
        base: NonZeroU32,
    ) -> FactResult<()> {
        self.queue_scoped_constant_type(ScopedConstantType::Receiver(nominal, base))?;
        Ok(())
    }

    pub(in crate::names::types::declarations) fn scoped_constant_receiver_demands(&self) -> usize {
        self.typed
            .traits
            .constants
            .as_ref()
            .and_then(|constants| constants.scoped_types.as_deref())
            .map_or(0, |queued| queued.receiver_demands)
    }

    pub(in crate::names::types::declarations) fn retain_scoped_constant_target(
        &mut self,
        definition: DefId,
        target: TypeId,
    ) -> FactResult<()> {
        self.typed
            .traits
            .constants_mut()?
            .scoped_targets
            .get_or_insert_with(Box::default)
            .insert((definition, target));
        Ok(())
    }

    pub(in crate::names::types) fn has_scoped_constant_target(
        &self,
        method: DefId,
        target: TypeId,
    ) -> bool {
        let traits = &self.typed.traits;
        traits
            .constants
            .as_ref()
            .and_then(|constants| constants.scoped_targets.as_deref())
            .is_some_and(|targets| {
                traits
                    .method_traits
                    .get(&method)
                    .is_some_and(|&(definition, _)| targets.contains(&(definition, target)))
            })
    }

    fn queue_scoped_constant_type(&mut self, ty: ScopedConstantType) -> FactResult<()> {
        let queued = self
            .typed
            .traits
            .constants_mut()?
            .scoped_types
            .get_or_insert_with(Box::default);
        queued.receiver_demands += usize::from(matches!(ty, ScopedConstantType::Receiver(..)));
        if queued.seen.insert(ty) {
            queued.ordered.push(ty);
        }
        Ok(())
    }

    pub(in crate::names::types) fn finish_scoped_constant_types(&mut self) -> FactResult<()> {
        let Some(queued) = self
            .typed
            .traits
            .constants
            .as_mut()
            .and_then(|constants| constants.scoped_types.take())
        else {
            return Ok(());
        };
        let types = &mut self.typed.types;
        for ty in queued.ordered {
            match ty {
                ScopedConstantType::Projection(member, formal, lifetimes) => {
                    types.intern(Shape::Projection(member, formal, lifetimes, List::EMPTY));
                }
                ScopedConstantType::Receiver(receiver, base) => {
                    open_constant_nominal_receiver(types, receiver, base)?;
                }
            }
        }
        Ok(())
    }

    pub(in crate::names::types) fn retain_scoped_constant_initializer(
        &mut self,
        source: Site,
        selected: DefId,
        owner: DefId,
        lifetimes: List,
    ) -> Result<()> {
        let Some(ty) = self.typed.definitions[selected.index()] else {
            return Ok(());
        };
        let types = &self.typed.types;
        if !matches!(types.get(ty), Shape::Aggregate(_, _, regions, arguments)
            if regions != List::EMPTY && arguments != List::EMPTY)
            || types.has_parameters(ty)
        {
            return Ok(());
        }
        if self.mark_scoped_constant_initializer(selected)? {
            self.instantiate_selected_type(source, owner, ty, List::EMPTY, (lifetimes, false))?;
        }
        Ok(())
    }

    pub(in crate::names::types) fn mark_scoped_constant_initializer(
        &mut self,
        selected: DefId,
    ) -> FactResult<bool> {
        let constants = self.typed.traits.constants_mut()?;
        Ok(constants
            .scoped_initializers
            .get_or_insert_with(Box::default)
            .insert(selected))
    }

    pub(in crate::names::types) fn record_early_constant_result_formation(
        &mut self,
        def: DefId,
        applied: TypeId,
    ) -> FactResult<()> {
        let typed = &mut self.typed;
        if typed.definitions[def.index()] == Some(applied)
            && !typed.types.has_regions(applied)
            && !typed.types.has_parameters(applied)
        {
            typed
                .traits
                .constants_mut()?
                .early_result_formation
                .get_or_insert_with(Box::default)
                .insert(def);
        }
        Ok(())
    }

    pub(in crate::names::types) fn check_early_constant_override(
        &mut self,
        declaration: DefId,
        selected: DefId,
        owner: DefId,
        scopes: Option<(List, NonZeroU32)>,
    ) -> Result<()> {
        if self.status.aggregate_properties_ready
            || declaration == selected
            || self.graph.def(selected).site.is_none()
            || self
                .typed
                .traits
                .constants()?
                .early_conformance
                .contains(&selected)
        {
            return Ok(());
        }
        let implementation = self
            .typed
            .traits
            .constant_impl(owner)
            .ok_or(Missing("implementation of an associated constant"))?;
        let source = self.graph.def(selected).source_site()?;
        let written = self.require_associated_constant_type(selected, source)?;
        let mut formation = ConstantFormation::default();
        let actual = formation.normalize_override(self, owner, selected, written)?;
        let expected =
            self.constant_type_in_trait(source, declaration, implementation.application, owner)?;
        Terms::default()
            .relate(
                &self.typed.types,
                actual.into(),
                expected.into(),
                terms::Relation::Equal,
                true,
            )
            .map_err(|error| self.error(source, error.message()))?;
        let types = &self.typed.types;
        if actual != written && !types.has_regions(actual) && !types.has_parameters(actual) {
            // The initializer can use the proved declaration type even when
            // this demand is what first causes the declaration to be typed.
            let ItemKind::Const(annotation, Some(_)) = self.item(source).kind else {
                unreachable!();
            };
            let annotation = source.child(annotation);
            if self.inspect_traits {
                if let Some(scopes) = scopes {
                    formation.retain_override_projection_inputs(self, written, scopes)?;
                }
                let original = self
                    .typed
                    .normalized_node(annotation)
                    .map_or(written, |(original, _)| original);
                self.typed
                    .retain_normalized_node(annotation, original, actual);
            }
            self.note_header_type_publication();
            self.typed.definitions[selected.index()] = Some(actual);
            let index = self
                .typed
                .initializers
                .binary_search_by_key(&selected, |init| init.def)
                .map_err(|_| Missing("associated constant initializer"))?;
            self.typed.initializers[index].ty = actual;
        }
        self.typed
            .traits
            .constants_mut()?
            .early_conformance
            .insert(selected);
        Ok(())
    }

    pub(in crate::names::types) fn retain_constant_value_header(
        &mut self,
        site: Site,
        application: Application,
        implementation: Implementation,
        unit: &RegionUnit,
    ) -> Result<Option<NonZeroU32>> {
        if implementation.universals == 0 {
            return Ok(None);
        }
        let constants = self.typed.traits.constants()?;
        if let Some(cached) = constants.implementations[&implementation.owner].value_region_base {
            return Ok(Some(cached));
        }
        if !self.closed_trait(application) {
            return Ok(None);
        }
        let base = unit.next;
        let end = base
            .checked_add(implementation.universals)
            .filter(|end| end.get() as usize <= regions::LIMIT)
            .ok_or_else(|| self.error(site, "region contract work budget exhausted"))?;
        self.note_header_type_publication();
        let typed = &mut self.typed;
        let constants = typed.traits.constants_mut()?;
        let scratch = constants
            .value_region_scratch
            .get_or_insert_with(Box::default);
        // Record the selected header in the value's own lifetime scope. Its
        // template is independent of the arguments that supplied this proof.
        // Each caller still discharges the original selection's obligations.
        scratch.lifetimes.clear();
        scratch.lifetimes.extend(Region::pending_between(base, end));
        scratch.substitute.reset();
        implementation.application.substitute_regions(
            &mut typed.types,
            &mut scratch.substitute,
            &regions::substitute::Substitution {
                arguments: &scratch.lifetimes,
                captures: &[],
                remove_binder: false,
            },
        );
        constants
            .implementations
            .get_mut(&implementation.owner)
            .ok_or(Missing("associated constant selection"))?
            .value_region_base = Some(base);
        Ok(Some(base))
    }

    pub(in crate::names::types) fn release_constant_value_scratch(&mut self) {
        if let Some(constants) = &mut self.typed.traits.constants {
            constants.value_region_scratch = None;
            constants.scoped_targets = None;
        }
    }

    pub(in crate::names::types) fn associated_constant_type(
        &mut self,
        def: DefId,
        source: Site,
        (annotation, value): (NodeId, Option<NodeId>),
        owner: Owner,
        (terms, facts): (&mut Terms, &mut Vec<(Site, Term)>),
    ) -> Result<()> {
        let item = self.item(source);
        if !matches!(owner.kind, OwnerKind::Inherent)
            && !matches!(item.visibility, Visibility::Private)
        {
            return Err(self.error(source, "trait constants require inherited visibility"));
        }
        if value.is_none() && !matches!(owner.kind, OwnerKind::Trait(_)) {
            return Err(self.error(source, "item requires a definition"));
        }
        let binder = self
            .typed
            .traits
            .constants()?
            .binders
            .get(&owner.self_def)
            .cloned()
            .unwrap_or_else(Binder::static_elision);
        let mut lower = Annotation::new(self, terms, facts, None, None);
        lower.frames.push(binder);
        lower.projection_owner = Some(def);
        lower.projection_parent = Some(match owner.kind {
            OwnerKind::Trait(definition) => definition,
            _ => owner.self_def,
        });
        let ty = lower.lower(source.child(annotation), 0)?.resolved_type()?;
        let binder = lower.frames.pop().ok_or(Missing("active frame"))?;
        self.publish_type_facts(facts)?;
        if !self.typed.types.well_formed(ty) || value.is_some() && !self.typed.types.sized(ty) {
            return Err(self.error(
                source,
                "constant and static types must be well-formed and sized",
            ));
        }
        self.typed.definitions[def.index()] = Some(ty);
        if binder.next != 0 {
            self.typed.contracts.arities.insert(def, binder.next);
        }
        if let Some(value) = value {
            let value = source.child(value);
            if binder.next != 0 {
                self.body_binders.insert(value, binder);
            }
            let reserved = if self.status.reserved_initializers {
                Some(
                    self.typed
                        .initializers
                        .binary_search_by_key(&def, |init| init.def)
                        .map_err(|_| Missing("associated constant initializer"))?,
                )
            } else {
                None
            };
            self.save_initializer(
                reserved,
                Initializer {
                    def,
                    source,
                    ty,
                    value,
                    kind: InitializerKind::Const,
                    facts: 0,
                },
            );
        }
        Ok(())
    }

    pub(in crate::names::types) fn require_associated_constant_type(
        &mut self,
        def: DefId,
        site: Site,
    ) -> Result<TypeId> {
        if let Some(ty) = self.typed.definitions[def.index()] {
            return Ok(ty);
        }
        let owner = self
            .typed
            .traits
            .constant_owner(def)
            .ok_or(Missing("owner of an associated constant"))?;
        let source = self.graph.def(def).source_site()?;
        let ItemKind::Const(annotation, value) = self.item(source).kind else {
            unreachable!();
        };
        self.start_const_query(
            site,
            source,
            super::super::super::constants::QueryKind::AssociatedDeclaration,
        )?;
        self.note_header_type_publication();
        let mut terms = Terms::default();
        let mut facts = Vec::new();
        let mut dependencies = Vec::new();
        self.alias_dependencies(source.child(annotation), &mut Vec::new(), &mut dependencies);
        for dependency in dependencies {
            self.complete_alias(dependency, &mut terms, &mut facts)?;
        }
        self.associated_constant_type(
            def,
            source,
            (annotation, value),
            owner,
            (&mut terms, &mut facts),
        )?;
        self.finish_const_query(source);
        Ok(self.typed.definition_type(def)?)
    }

    pub(in crate::names::types) fn validate_constant_members(&mut self) -> Result<()> {
        let Some(constants) = &mut self.typed.traits.constants else {
            return Ok(());
        };
        let invalid = std::mem::take(&mut constants.invalid_overrides);
        let missing = std::mem::take(&mut constants.missing_members);
        if let Some(&def) = invalid.first() {
            return Err(self.error(
                self.graph.def(def).source_site()?,
                "implementation constant is not a member of the trait",
            ));
        }
        if let Some(&owner) = missing.first() {
            return Err(self.error(
                self.graph.def(owner).source_site()?,
                "implementation is missing a required associated constant",
            ));
        }
        Ok(())
    }

    fn constant_type_in_trait(
        &mut self,
        source: Site,
        declaration: DefId,
        goal: Application,
        owner: DefId,
    ) -> Result<TypeId> {
        let ty = self.require_associated_constant_type(declaration, source)?;
        let mut expected =
            [self.apply_trait_constant_type(source, ty, goal, Some((owner, None)))?];
        self.normalize_owned_signature_results(source, owner, &mut expected, false)?;
        // Selecting Self::Input can leave an ordinary projection on its
        // now concrete type, such as <Provider as Source>::Item.
        if self.typed.types.contains_projection(expected[0]) {
            self.normalize_closed_result_graph(
                source,
                &mut expected,
                None,
                super::projections::MISSING_IMPLEMENTATION,
            )?;
        }
        Ok(expected[0])
    }

    pub(in crate::names::types) fn apply_trait_constant_type(
        &mut self,
        source: Site,
        ty: TypeId,
        goal: Application,
        selection: Option<(DefId, Option<(List, List)>)>,
    ) -> Result<TypeId> {
        if !self.typed.types.has_parameters(ty) && !self.typed.types.has_regions(ty) {
            return Ok(ty);
        }
        let identity = self.typed.traits.schemas[&goal.definition];
        let args = self.typed.types.arguments.get(goal.arguments).to_vec();
        let lifetimes = self.typed.types.region_lists.get(goal.lifetimes).to_vec();
        let has_projection = self.typed.types.contains_projection(ty);

        let mut environment = TypeEnvironment::new(
            self,
            source,
            (identity.self_def, goal.subject),
            goal.definition,
            &lifetimes,
            &args,
        );
        let Some((owner, capture)) = selection.filter(|_| has_projection) else {
            return environment.ty(ty);
        };
        let written = if environment.checker.inspect_traits {
            // Retain the applied declaration before demanding definitions
            // needed to compute its normal form.
            Some(environment.ty(ty)?)
        } else {
            None
        };
        let extra = environment
            .checker
            .selected_result_types(source, [(ty, 0)], owner, capture)?;
        if extra.is_empty() {
            return match written {
                Some(written) => Ok(written),
                None => environment.ty(ty),
            };
        }
        environment.extra = &extra;
        environment.replace_associated = true;
        environment.ty(ty)
    }

    pub(in crate::names::types) fn constant_argument_outlives(
        &mut self,
        source: Site,
        goal: Application,
    ) -> Result<Vec<Predicate>> {
        if goal.arguments == List::EMPTY {
            return Ok(Vec::new());
        }
        let types = &self.typed.types;
        let owner = self.typed.traits.schemas[&goal.definition].self_def;
        let requirements: Vec<_> = self
            .owner_predicates(goal.definition)
            .iter()
            .filter_map(|&(_, predicate)| match predicate {
                Predicate::Type(ty, _)
                    if matches!(types.get(ty), Shape::Parameter(def, _) if def != owner) =>
                {
                    Some(predicate)
                }
                _ => None,
            })
            .collect();
        if requirements.is_empty() {
            return Ok(requirements);
        }
        let arguments = types.arguments.get(goal.arguments).to_vec();
        let lifetimes = types.region_lists.get(goal.lifetimes).to_vec();
        let mut environment = TypeEnvironment::new(
            self,
            source,
            (owner, goal.subject),
            goal.definition,
            &lifetimes,
            &arguments,
        );
        requirements
            .into_iter()
            .map(|predicate| environment.predicate(predicate))
            .collect()
    }
}

pub(super) fn open_constant_nominal_receiver(
    types: &mut Types,
    receiver: TypeId,
    base: NonZeroU32,
) -> FactResult<()> {
    let Shape::Aggregate(def, nominal, regions, List::EMPTY) = types.get(receiver) else {
        unreachable!();
    };
    let written = types.region_lists.get(regions);
    let mut inline = [Region::Static; 4];
    let mut overflow;
    let regions = if let Some(slots) = inline.get_mut(..written.len()) {
        slots
    } else {
        overflow = vec![Region::Static; written.len()];
        &mut overflow
    };
    for (slot, &region) in regions.iter_mut().zip(written) {
        *slot = match region {
            Region::Bound { depth: 0, index } => Region::Pending(
                base.checked_add(index)
                    .ok_or(Missing("representable lifetime slot"))?,
            ),
            other => other,
        };
    }
    types.aggregate(def, nominal, regions);
    Ok(())
}

#[derive(Default)]
pub(in crate::names::types) struct ConstantFormation {
    assumptions: Assumptions,
    proof: regions::Proof,
    terms: Terms,
    solver: TraitProof,
    applications: NominalApplications,
    substitute: regions::substitute::Substituter,
}

impl ConstantFormation {
    fn retain_override_projection_inputs(
        &mut self,
        checker: &mut Checker<'_>,
        written: TypeId,
        (selection, value_base): (List, NonZeroU32),
    ) -> FactResult<()> {
        if !checker.typed.types.has_regions(written) {
            return Ok(());
        }
        // The scalar normal form erases the selected projection inputs.
        // Keep their shapes in the selection and value scopes after checking
        // the written override under its declaration's own premises.
        let types = &mut checker.typed.types;
        let mut lifetimes = types.region_lists.get(selection).to_vec();
        self.retain_projection_inputs(types, written, &lifetimes)?;
        for (index, lifetime) in lifetimes.iter_mut().enumerate() {
            *lifetime = Region::Pending(
                value_base
                    .checked_add(output_index(index)?)
                    .ok_or(Missing("representable lifetime slot"))?,
            );
        }
        self.retain_projection_inputs(types, written, &lifetimes)?;
        Ok(())
    }

    fn retain_projection_inputs(
        &mut self,
        types: &mut Types,
        written: TypeId,
        lifetimes: &[Region],
    ) -> FactResult<()> {
        let env = regions::substitute::Substitution {
            arguments: lifetimes,
            captures: &[],
            remove_binder: false,
        };
        self.substitute.reset();
        self.applications.start([written]);
        while let Some((projection, depth)) = self.applications.next_projection(types) {
            let Shape::Projection(_, subject, _, arguments) = types.get(projection) else {
                unreachable!();
            };
            self.substitute.apply(types, subject, depth, &env);
            for index in 0..types.arguments.get(arguments).len() {
                if let Argument::Type(ty) = types.arguments.get(arguments)[index] {
                    self.substitute.apply(
                        types,
                        ty.concrete().ok_or(Missing("concrete trait argument"))?,
                        depth,
                        &env,
                    );
                }
            }
        }
        Ok(())
    }

    fn normalize_override(
        &mut self,
        checker: &mut Checker<'_>,
        owner: DefId,
        def: DefId,
        ty: TypeId,
    ) -> Result<TypeId> {
        if !checker.typed.types.contains_projection(ty) {
            return Ok(ty);
        }
        let declaration = checker.graph.def(def).source_site()?;
        let ItemKind::Const(annotation, _) = checker.item(declaration).kind else {
            unreachable!()
        };
        let source = declaration.child(annotation);
        self.start(checker, owner, def, source)?;
        let result = self.solver.normalize_declaration_type(
            checker,
            source,
            &self.assumptions,
            ty,
            &mut self.proof,
        )?;
        self.proof
            .prove_capabilities(&checker.typed, checker.graph, source, [])?;
        self.proof.check_outlives(
            checker.graph,
            source,
            super::projections::ASSOCIATED_LIFETIME,
        )?;
        Ok(result)
    }

    pub(in crate::names::types) fn check(&mut self, checker: &mut Checker<'_>) -> Result<()> {
        const LIFETIME: &str = "associated constant type has an unsatisfied lifetime requirement: required lifetime does not outlive its target";
        let early_results = checker
            .typed
            .traits
            .constants_mut()?
            .early_result_formation
            .take();
        for index in 0..checker.typed.associated.members.len() {
            let def = checker.typed.associated.members[index].def;
            let Some(owner) = checker.typed.traits.constant_environment(def) else {
                continue;
            };
            let source = checker.graph.def(def).source_site()?;
            let ty = checker.typed.definition_type(def)?;
            let evidence_site = match checker.item(source).kind {
                ItemKind::Const(_, Some(value))
                    if checker.inspect_traits
                        && !early_results
                            .as_ref()
                            .is_some_and(|results| results.contains(&def)) =>
                {
                    Some(source.child(value))
                }
                _ => None,
            };
            self.start(checker, owner, def, source)?;
            self.proof.well_formed(&checker.typed, ty, false, source);
            self.applications.start([ty]);
            while let Some((ty, depth)) = self.applications.next(&checker.typed.types) {
                for predicate in checker.nominal_requirements(source, ty, false)? {
                    if matches!(predicate, Predicate::Trait(_) | Predicate::ProjectionEq(..)) {
                        if let Some(requirement) = generics::rebase_callable_requirement(
                            &mut checker.typed.types,
                            &mut self.substitute,
                            predicate,
                            depth,
                        ) {
                            self.check_type_requirement(
                                checker,
                                source,
                                requirement,
                                evidence_site,
                            )?;
                        }
                    } else if depth == 0 || matches!(predicate, Predicate::Capability(..)) {
                        self.proof
                            .predicate(&checker.typed, predicate, false, source);
                    }
                }
            }
            self.proof
                .prove_capabilities(&checker.typed, checker.graph, source, [])?;
            // A projected element in a borrowed constant can outlive
            // the borrow through the projection's inputs. Demand the
            // member's own outlives clauses only if those inputs fail.
            let outlives = self.proof.check_formation_outlives_with(
                &checker.typed,
                checker.graph,
                source,
                |_, _| LIFETIME,
            );
            if outlives.is_err()
                && super::results::ProjectionOutlives::default().add_premises(
                    checker,
                    source,
                    &self.assumptions,
                    &mut self.proof,
                )?
            {
                self.proof.check_formation_outlives_with(
                    &checker.typed,
                    checker.graph,
                    source,
                    |_, _| LIFETIME,
                )?;
            } else {
                outlives?;
            }
        }
        Ok(())
    }

    fn check_type_requirement(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        requirement: Predicate,
        evidence_site: Option<Site>,
    ) -> Result<()> {
        match requirement {
            Predicate::Trait(goal) => {
                let Some(evidence) = self.solver.check_application(
                    checker,
                    source,
                    &mut self.terms,
                    &self.assumptions,
                    goal,
                    &mut self.proof,
                )?
                else {
                    return Err(checker.error(
                        source,
                        "nominal type argument must implement its declared trait",
                    ));
                };
                if let Some(site) = evidence_site
                    && let Evidence::Implemented {
                        implementation,
                        arguments,
                        lifetimes,
                    } = evidence
                {
                    checker
                        .typed
                        .traits
                        .constants_mut()?
                        .type_formation_uses
                        .push((site, implementation.owner, lifetimes, arguments));
                }
            }
            Predicate::ProjectionEq(left, right) => {
                if !self.solver.prove_projection_equality(
                    checker,
                    source,
                    &self.assumptions,
                    (left, right),
                    &mut self.proof,
                )? {
                    return Err(checker.error(
                        source,
                        "nominal type argument must satisfy its associated type equality",
                    ));
                }
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    fn start(
        &mut self,
        checker: &mut Checker<'_>,
        owner: DefId,
        def: DefId,
        source: Site,
    ) -> Result<()> {
        self.assumptions.clear();
        self.assumptions.extend(checker, owner, source)?;
        let arity = checker
            .typed
            .contracts
            .arities
            .get(&def)
            .copied()
            .unwrap_or(0);
        self.proof.start(arity, 0, &[]);
        for &(site, predicate) in &self.assumptions.implied {
            self.proof.predicate(&checker.typed, predicate, true, site);
        }
        if let Some(&inputs) = checker.typed.associated.header_inputs.get(&owner) {
            self.proof
                .assume_input_formation(&checker.typed, inputs, source);
        }
        Ok(())
    }

    pub(in crate::names::types) fn conformance(&mut self, checker: &mut Checker<'_>) -> Result<()> {
        checker.typed.traits.constants_mut()?.early_conformance = HashSet::default();
        for index in 0..checker.typed.traits.implementations.len() {
            let implementation = checker.typed.traits.implementations[index];
            let owner = implementation.owner;
            if checker.graph.def(owner).site.is_none() {
                continue;
            }
            let constants = checker.typed.traits.constants()?;
            let count = constants.implementations(owner).len();
            for index in 0..count {
                let choice = checker.typed.traits.constants()?.implementations(owner)[index];
                if choice.declaration == choice.selected {
                    continue;
                }
                let source = checker.graph.def(choice.selected).source_site()?;
                let actual = checker.typed.definition_type(choice.selected)?;
                let actual = self.normalize_override(checker, owner, choice.selected, actual)?;
                let expected = checker.constant_type_in_trait(
                    source,
                    choice.declaration,
                    implementation.application,
                    owner,
                )?;
                let types = &checker.typed.types;
                if actual == expected
                    && !types.has_regions(actual)
                    && !types.has_parameters(actual)
                    && !types.contains_projection(actual)
                {
                    // Formation has already checked the member. Equal closed
                    // types have no remaining override lifetime equations.
                    continue;
                }
                self.terms.reset();
                self.terms
                    .relate(
                        &checker.typed.types,
                        actual.into(),
                        expected.into(),
                        terms::Relation::Equal,
                        true,
                    )
                    .map_err(|error| checker.error(source, error.message()))?;
                self.start(checker, owner, choice.selected, source)?;
                self.proof
                    .well_formed(&checker.typed, expected, true, source);
                self.proof
                    .compare_with_free(&checker.typed, actual, expected, source, None);
                self.proof.check_outlives(checker.graph, source, "implementation constant type does not satisfy trait: required lifetime does not outlive its target")?;
            }
        }
        Ok(())
    }
}
