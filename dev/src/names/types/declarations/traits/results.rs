use super::generics::{NominalApplications, rebase_callable_goal, rebase_callable_requirement};
use super::{
    Annotation, Application, Argument, Assumptions, Checker, Children, DeclarationAliases, DefId,
    Graph, HashMap, HashSet, Implementation, ItemKind, List, Missing, NameId, OwnerKind, Predicate,
    Region, Result, Shape, Site, Syntax, Term, Terms, TraitProof, TypeEnvironment, TypeId,
    TypedCrate, Types, Visibility, generics, receivers, regions,
};
use crate::names::types::FactResult;
use crate::source::output_index;

impl TypedCrate {
    pub(in crate::names::types) fn note_result_equation(&mut self) {
        self.traits
            .results
            .get_or_insert_with(Box::default)
            .has_equations = true;
    }
}

#[derive(Default)]
pub(in crate::names::types) struct AssociatedResults {
    pub(in crate::names::types) families: Option<Box<super::families::Families>>,
    pub(super) has_equations: bool,
    declarations: HashMap<(DefId, NameId), DefId>,
    definitions: HashMap<(DefId, DefId), DefId>,
    members: HashMap<DefId, Vec<(DefId, DefId)>>,
    projection_impls: HashMap<DefId, Vec<u32>>,
    pub(super) projected_headers: HashSet<(DefId, DefId)>,
    impl_applications: HashMap<DefId, Application>,
    trait_scopes: HashMap<crate::names::ScopeId, DefId>,
    written_contracts: HashMap<DefId, Option<Vec<(Site, Predicate)>>>,
    where_contracts: HashMap<DefId, Vec<(Site, Predicate)>>,
    where_outlives: Option<Box<HashMap<DefId, Vec<Region>>>>,
    where_proof_slots: Option<Box<HashMap<DefId, Box<[u32]>>>>,
    inherited_header_equations: Option<Box<HashSet<DefId>>>,
    scopes: HashMap<crate::names::ScopeId, DefId>,
    methods: HashMap<DefId, ProjectedMethod>,
    pub(super) projections: super::projections::ClosedProjections,
    pub(super) dispatch_parents: Option<Box<super::dispatch::Parents>>,
    pub(in crate::names::types) projection_uses: Vec<(Site, DefId, List, List)>,
    pub(in crate::names::types) inherited_projection_uses: Vec<(Site, DefId, List, List)>,
}

struct ProjectedMethod {
    member: Option<DefId>,
    shared_input: bool,
    direct_input: bool,
    callable_input: bool,
}

impl Checker<'_> {
    pub(super) fn prepare_quantified_result_contracts(&mut self) -> Result<()> {
        use super::proof::Elaboration;
        use crate::names::types::regions::quantified::Clause;

        let Some(results) = &self.typed.traits.results else {
            return Ok(());
        };
        if !self.inspect_generics || self.typed.contracts.quantifiers.get().is_none() {
            return Ok(());
        }
        let mut members: Vec<_> = results.bounded_members(&self.typed.types)
            .map(|(_, member)| member)
            .filter(|&member| results.written_contract(member).iter().any(|&(_, predicate)| {
                matches!(predicate, Predicate::ForAll(id) if matches!(self.typed.quantified(id).predicate, Predicate::Trait(..)))
            })).collect();
        members.sort_unstable();
        let mut templates = HashMap::<DefId, Box<[Predicate]>>::default();
        let mut assumptions = Assumptions::default();
        let mut trace = Elaboration::default();
        let mut written = Vec::new();
        let mut implied = Vec::new();
        let mut lifetimes = Vec::new();
        let mut arguments = Vec::new();
        let mut seen = HashSet::default();
        for member in members {
            seen.clear();
            implied.clear();
            let contract = self.typed.traits.results()?.written_contract(member);
            seen.extend(contract.iter().filter_map(|&(_, predicate)| {
                let Predicate::ForAll(id) = predicate else {
                    return None;
                };
                Some(self.typed.quantified(id))
            }));
            let count = contract.len();
            for index in 0..count {
                let (source, predicate) =
                    self.typed.traits.results()?.written_contract(member)[index];
                let Predicate::ForAll(id) = predicate else {
                    continue;
                };
                let Clause {
                    predicate: Predicate::Trait(goal),
                    regions,
                } = self.typed.quantified(id)
                else {
                    continue;
                };
                let Some(&identity) = self.typed.traits.identities.get(&goal.definition) else {
                    continue;
                };
                let template = match templates.entry(goal.definition) {
                    std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::hash_map::Entry::Vacant(entry) => entry.insert(
                        assumptions.result_trait_template(self, source, identity, &mut trace)?,
                    ),
                };
                if template.is_empty() {
                    continue;
                }
                let schema = self.typed.traits.schemas[&goal.definition];
                lifetimes.clear();
                lifetimes.extend_from_slice(self.typed.types.region_lists.get(goal.lifetimes));
                arguments.clear();
                arguments.extend_from_slice(self.typed.types.arguments.get(goal.arguments));
                let mut env = TypeEnvironment::new(
                    self,
                    source,
                    (schema.self_def, goal.subject),
                    goal.definition,
                    &lifetimes,
                    &arguments,
                );
                for &predicate in template.iter() {
                    let predicate = match predicate {
                        Predicate::Type(ty, target) if ty == identity.subject => {
                            Predicate::Type(goal.subject, env.region(target))
                        }
                        _ => env.predicate(predicate)?,
                    };
                    let clause = Clause { regions, predicate };
                    if seen.insert(clause) {
                        implied.push((source, env.checker.typed.intern_quantified(clause)));
                    }
                }
            }
            if !implied.is_empty() {
                let contract = self.typed.traits.results()?.written_contract(member);
                if !self.typed.traits.elaborated.contains_key(&member)
                    && contract
                        .iter()
                        .any(|&(_, predicate)| matches!(predicate, Predicate::Trait(..)))
                {
                    written.clear();
                    written.extend_from_slice(contract);
                    self.retain_formal_member_contract(member, &written, &mut trace)?;
                }
                self.typed
                    .traits
                    .elaborated
                    .entry(member)
                    .or_default()
                    .extend_from_slice(&implied);
            }
        }
        Ok(())
    }

    pub(in crate::names::types::declarations) fn record_callable_result_input(
        &mut self,
        method: DefId,
        shape: Shape<TypeId>,
    ) -> FactResult<()> {
        let Some(member) = self
            .typed
            .traits
            .results
            .as_ref()
            .and_then(|results| results.method(method))
        else {
            return Ok(());
        };
        let Shape::Function {
            parameters, result, ..
        } = shape
        else {
            return Ok(());
        };
        let types = &self.typed.types;
        if !matches!(types.get(result), Shape::Projection(found, ..) if found == member) {
            return Ok(());
        }
        if types.lists.get(parameters).contains(&result) {
            let methods = &mut self.typed.traits.results_mut()?.methods;
            methods
                .get_mut(&method)
                .ok_or(Missing("projected method"))?
                .direct_input = true;
        }
        let (_, target) = self.projection_goal(result);
        let mut walk = NominalApplications::default();
        walk.start(
            types
                .lists
                .get(parameters)
                .iter()
                .copied()
                .filter(|&input| {
                    matches!(types.get(input), Shape::Function { .. })
                        && types.contains_projection(input)
                }),
        );
        let checkpoint = types.checkpoint();
        let mut substitute = regions::substitute::Substituter::default();
        let mut captures = false;
        while let Some((projection, depth)) = walk.next_projection(&self.typed.types) {
            let (found, goal) = self.projection_goal(projection);
            if found == member
                && rebase_callable_goal(&mut self.typed.types, &mut substitute, goal, depth)
                    == Some(target)
            {
                captures = true;
                break;
            }
        }
        self.typed.types.rewind(checkpoint);
        if captures {
            let methods = &mut self.typed.traits.results_mut()?.methods;
            methods
                .get_mut(&method)
                .ok_or(Missing("projected method"))?
                .callable_input = true;
        }
        Ok(())
    }
}

impl AssociatedResults {
    pub(in crate::names::types) fn metadata_members(
        &self,
    ) -> impl Iterator<Item = (DefId, DefId)> + '_ {
        self.declarations
            .iter()
            .map(|(&(owner, _), &member)| (owner, member))
    }

    pub(in crate::names::types) fn take_metadata_contract(
        &mut self,
        member: DefId,
    ) -> Option<Vec<(Site, Predicate)>> {
        self.written_contracts
            .remove(&member)
            .flatten()
            .filter(|predicates| !predicates.is_empty())
    }

    pub(in crate::names::types) fn take_metadata_definitions(
        &mut self,
        owner: DefId,
    ) -> Option<Vec<(DefId, DefId)>> {
        self.members.remove(&owner)
    }

    pub(in crate::names::types) fn import_member(
        &mut self,
        graph: &Graph,
        owner: DefId,
        member: DefId,
        predicates: Vec<(Site, Predicate)>,
    ) -> bool {
        let info = graph.def(member);
        if self
            .declarations
            .insert((owner, info.name), member)
            .is_some()
        {
            return false;
        }
        if graph.def(owner).members == Some(info.scope) {
            self.trait_scopes.insert(info.scope, owner);
        }
        self.written_contracts.insert(member, Some(predicates));
        true
    }

    pub(in crate::names::types) fn import_definition(
        &mut self,
        owner: DefId,
        member: DefId,
        def: DefId,
    ) -> bool {
        if self.definitions.insert((owner, member), def).is_some() {
            return false;
        }
        self.members.entry(owner).or_default().push((member, def));
        true
    }

    pub(super) fn record_library_contract(
        &mut self,
        member: DefId,
        predicates: Vec<(Site, Predicate)>,
    ) {
        self.written_contracts.insert(member, Some(predicates));
    }

    pub(super) fn reserve_library_member(
        &mut self,
        graph: &Graph,
        types: &mut Types,
        definition: DefId,
        member: DefId,
        sized: bool,
    ) {
        let info = graph.def(member);
        self.declarations.insert((definition, info.name), member);
        self.trait_scopes.insert(info.scope, definition);
        types.reserve_projection_member(member, definition, sized, (false, false));
    }

    pub(super) fn record_library_method(&mut self, method: DefId, member: DefId) {
        self.methods.insert(
            method,
            ProjectedMethod {
                member: Some(member),
                shared_input: false,
                direct_input: false,
                callable_input: false,
            },
        );
    }

    pub(in crate::names::types) fn normalized_impl_header(&self, owner: DefId) -> bool {
        self.projections
            .normalized_headers
            .as_ref()
            .is_some_and(|headers| headers.contains(&owner))
    }

    pub(super) fn register_impl(&mut self, owner: DefId, goal: Application, index: Option<u32>) {
        self.impl_applications.insert(owner, goal);
        if let Some(index) = index
            && self.members.contains_key(&owner)
        {
            self.projection_impls
                .entry(goal.definition)
                .or_default()
                .push(index);
        }
    }

    pub(in crate::names::types) fn impl_application(&self, owner: DefId) -> Option<Application> {
        self.impl_applications.get(&owner).copied()
    }

    pub(super) fn projection_impls(&self, definition: DefId) -> &[u32] {
        self.projection_impls
            .get(&definition)
            .map_or(&[], Vec::as_slice)
    }

    pub(in crate::names::types) fn register(
        checker: &mut Checker<'_>,
        members: &[(receivers::Owner, DefId)],
    ) -> Result<()> {
        if members.is_empty() && checker.typed.traits.results.is_none() {
            return Ok(());
        }
        Self::reserve(checker, members)?;
        let typed = &mut checker.typed;
        let results = typed
            .traits
            .results
            .as_mut()
            .ok_or(Missing("associated type table"))?;
        for (&owner, predicates) in &typed.associated.predicates {
            if let Some(&identity) = typed.traits.identities.get(&owner) {
                results.index_where_contracts(
                    (&typed.types, typed.contracts.quantifiers.get()),
                    identity,
                    predicates,
                    checker.erased_binder_sites.as_deref(),
                )?;
            }
        }
        Self::complete(checker, members)
    }

    pub(in crate::names::types) fn reserve(
        checker: &mut Checker<'_>,
        members: &[(receivers::Owner, DefId)],
    ) -> Result<()> {
        let mut results = checker.typed.traits.results.take().unwrap_or_default();
        for &(owner, def) in members {
            if let OwnerKind::Trait(trait_def) = owner.kind {
                let (site, bounds) = Self::validate_member(checker, def, false)?;
                let (mut relaxed_sized, mut explicit_sized) = (false, false);
                let (mut copy, mut clone) = (false, false);
                for bound in checker.children(site, bounds) {
                    let Syntax::Bound(relaxed, None, name, _) = checker.syntax(bound) else {
                        continue;
                    };
                    let name = bound.child(name);
                    let capability = checker.capability(name).or_else(|| {
                        checker
                            .graph
                            .role(crate::names::source_bindings::Role::Copy)
                            .filter(|&copy| checker.resolved_type(name) == Some(copy))
                            .map(|_| generics::COPY)
                    });
                    match (relaxed, capability) {
                        (true, Some(generics::SIZED)) => relaxed_sized = true,
                        (false, Some(generics::SIZED)) => explicit_sized = true,
                        (false, _) if checker.wider_sizing_bound(name) => relaxed_sized = true,
                        (false, Some(generics::COPY)) => copy = checker.for_lowir,
                        (false, Some(generics::CLONE)) => clone = checker.for_lowir,
                        _ => {}
                    }
                }
                let sized = explicit_sized || !relaxed_sized;
                results
                    .declarations
                    .insert((trait_def, checker.graph.def(def).name), def);
                results
                    .trait_scopes
                    .insert(checker.graph.def(def).scope, trait_def);
                checker
                    .typed
                    .types
                    .reserve_projection_member(def, trait_def, sized, (copy, clone));
            }
        }
        for &(owner, def) in members {
            if let OwnerKind::TraitImpl(trait_def) = owner.kind {
                let source = checker.graph.def(def).source_site()?;
                checker.check_default_specialization(def)?;
                let name = checker.graph.def(def).name;
                let Some(&declaration) = results.declarations.get(&(trait_def, name)) else {
                    return Err(
                        checker.error(source, "implementation type is not a member of the trait")
                    );
                };
                Self::validate_member(checker, def, true)?;
                let imported_regions = results
                    .families
                    .as_ref()
                    .and_then(|families| families.members.get(&declaration))
                    .map_or(0, |family| family.regions - family.captures);
                super::families::check_parameters(checker, declaration, def, imported_regions)?;
                results
                    .definitions
                    .insert((owner.self_def, declaration), def);
                results
                    .members
                    .entry(owner.self_def)
                    .or_default()
                    .push((declaration, def));
                results
                    .scopes
                    .insert(checker.graph.def(def).scope, owner.self_def);
            }
        }
        for &(owner, def) in members {
            let parent = match owner.kind {
                OwnerKind::Trait(def) => def,
                OwnerKind::TraitImpl(_) => owner.self_def,
                OwnerKind::Inherent => unreachable!(),
            };
            let source = checker.graph.def(def).source_site()?;
            let item = checker.item(source);
            if checker.children(source, item.generics).len() != 0
                || checker.children(source, item.where_clause).len() != 0
            {
                if matches!(owner.kind, OwnerKind::Trait(_)) {
                    checker.complete_parameter_declarations(def)?;
                }
                results
                    .families
                    .get_or_insert_with(Box::default)
                    .reserve(def, parent);
            }
        }
        checker.typed.traits.results = Some(results);
        Ok(())
    }

    pub(in crate::names::types) fn complete(
        checker: &mut Checker<'_>,
        members: &[(receivers::Owner, DefId)],
    ) -> Result<()> {
        let results = checker.typed.traits.results()?;
        let mut required = HashMap::<DefId, usize>::default();
        for &(definition, _) in results.declarations.keys() {
            *required.entry(definition).or_default() += 1;
        }
        let validate = |owner, definition| {
            if checker
                .graph
                .policy_flag(owner, crate::names::api_policy::NEGATIVE)
            {
                return Ok(());
            }
            if let Some(parent) = checker.typed.traits.specialization_parent(owner) {
                for &(declaration, member) in results.members(owner) {
                    if !results
                        .find_definition(parent.owner, declaration)
                        .is_some_and(|inherited| {
                            checker
                                .graph
                                .policy_flag(inherited, crate::names::api_policy::DEFAULT)
                        })
                    {
                        return Err(checker.error(
                            checker.graph.def(member).source_site()?,
                            "cannot specialize a final associated type",
                        ));
                    }
                }
                return Ok(());
            }
            let Some(site) = checker.graph.def(owner).site else {
                return Ok(());
            };
            if results.members.get(&owner).map(Vec::len) == required.get(&definition).copied() {
                Ok(())
            } else {
                Err(checker.error(site, "implementation is missing a required associated type"))
            }
        };
        for &(owner, application, _) in &checker.typed.traits.headers {
            validate(owner, application.definition)?;
        }
        for implementation in &checker.typed.traits.implementations {
            validate(implementation.owner, implementation.application.definition)?;
        }
        if results.families.is_some() {
            for &(_, member) in members {
                if checker.family(member).is_some() {
                    checker.complete_parameter_declarations(member)?;
                }
            }
        }
        for &(owner, def) in members {
            if let OwnerKind::Trait(definition) = owner.kind {
                checker.require_formal_projection(definition, def)?;
            }
        }
        for &(owner, def) in members {
            if let OwnerKind::Trait(_) = owner.kind {
                checker.require_written_result_contract(def)?;
            }
        }
        Ok(())
    }

    fn validate_member(
        checker: &Checker<'_>,
        def: DefId,
        implementation: bool,
    ) -> Result<(Site, Children)> {
        let source = checker.graph.def(def).source_site()?;
        let item = checker.item(source);
        let ItemKind::TypeAlias(bounds, value) = item.kind else {
            unreachable!();
        };
        if !matches!(item.visibility, Visibility::Private) {
            return Err(checker.error(source, "associated types require inherited visibility"));
        }
        if implementation && (value.is_none() || checker.children(source, bounds).len() != 0) {
            return Err(checker.error(
                source,
                "associated type definitions require a type and cannot declare bounds",
            ));
        }
        if !implementation && value.is_some() {
            return Err(checker.error(
                source,
                "associated type defaults are not supported by the stable profile",
            ));
        }
        Ok((source, bounds))
    }

    fn lower_contract(
        checker: &mut Checker<'_>,
        trait_def: DefId,
        def: DefId,
    ) -> Result<Vec<(Site, Predicate)>> {
        let site = checker.graph.def(def).source_site()?;
        let ItemKind::TypeAlias(bounds, _) = checker.item(site).kind else {
            unreachable!()
        };
        let owner = checker.graph.def(trait_def).source_site()?;
        let binder = checker.nominal_binder(owner, checker.item(owner).generics)?;
        let projection = checker.typed.definition_type(def)?;
        let mut terms = Terms::default();
        let mut facts = Vec::new();
        let mut lower = Annotation::new(checker, &mut terms, &mut facts, None, None);
        if lower.checker.family(def).is_some() {
            lower.frames.push(lower.checker.family_binder(def, binder)?);
            // Projection prerequisites in a family where clause use this
            // family's complete binder and declaration environment.
            lower.projection_owner = Some(def);
            lower.projection_parent = Some(trait_def);
            let item = lower.checker.item(site).clone();
            lower.lower_signature_predicates(site, item.generics, item.where_clause)?;
            let predicates = std::mem::take(&mut lower.predicates);
            lower.checker.publish_family_contract(def, predicates)?;
        } else {
            lower.frames.push(binder);
            lower.projection_owner = Some(trait_def);
        }
        lower.lower_outlives(
            site,
            bounds,
            Predicate::Type(projection, Region::Static),
            (false, false),
            None,
        )?;
        let predicates = lower.predicates;
        if checker.inspect_source_types() {
            checker.publish_type_facts(&mut facts)?;
        }
        Ok(predicates)
    }

    pub(in crate::names::types) fn trait_at(&self, scope: crate::names::ScopeId) -> Option<DefId> {
        self.trait_scopes.get(&scope).copied()
    }

    pub(super) fn find_definition(&self, owner: DefId, declaration: DefId) -> Option<DefId> {
        self.definitions.get(&(owner, declaration)).copied()
    }

    pub(in crate::names::types) fn method(&self, method: DefId) -> Option<DefId> {
        self.methods.get(&method).and_then(|result| result.member)
    }

    pub(in crate::names::types) fn method_shares_result_input(&self, method: DefId) -> bool {
        self.methods
            .get(&method)
            .is_some_and(|result| result.shared_input)
    }

    pub(in crate::names::types) fn method_captures_result_in_callable(
        &self,
        method: DefId,
    ) -> bool {
        self.methods
            .get(&method)
            .is_some_and(|result| result.callable_input && !result.shared_input)
    }

    pub(in crate::names::types) fn method_has_projected_result_input(&self, method: DefId) -> bool {
        self.methods.get(&method).is_some_and(|result| {
            (result.direct_input || result.callable_input) && !result.shared_input
        })
    }

    pub(in crate::names::types) fn record_method_inputs(
        &mut self,
        method: DefId,
        types: &Types,
        self_parameter: Option<DefId>,
        definitions: &[Option<TypeId>],
        predicates: &[(Site, Predicate)],
    ) {
        let projection = self
            .method(method)
            .and_then(|member| definitions[member.index()]);
        if projection.is_none() && self_parameter.is_none() {
            return;
        }
        // The receiver can share an associated type with another input
        // even when the method returns a wrapper rather than that type.
        let parameter = |ty| match types.get(ty) {
            Shape::Projection(_, subject, ..) => match types.get(subject) {
                Shape::Parameter(parameter, _) => Some(parameter),
                _ => None,
            },
            _ => None,
        };
        let shared = predicates.iter().any(|&(_, predicate)| {
            let Predicate::ProjectionEq(left, right) = predicate else { return false };
            projection.is_some_and(|projection| projection == left || projection == right)
                || self_parameter.is_some_and(|owner| {
                    let (left, right) = (parameter(left), parameter(right));
                    matches!((left, right), (Some(a), Some(b)) if a != b && (a == owner || b == owner))
                })
        });
        if shared {
            self.methods
                .entry(method)
                .or_insert(ProjectedMethod {
                    member: None,
                    shared_input: false,
                    direct_input: false,
                    callable_input: false,
                })
                .shared_input = true;
        }
    }

    pub(in crate::names::types) fn impl_owner(
        &self,
        scope: crate::names::ScopeId,
    ) -> Option<DefId> {
        self.scopes.get(&scope).copied()
    }

    pub(in crate::names::types) fn members(&self, owner: DefId) -> &[(DefId, DefId)] {
        self.members.get(&owner).map_or(&[], Vec::as_slice)
    }

    pub(in crate::names::types) fn definition(&self, owner: DefId, declaration: DefId) -> DefId {
        self.definitions[&(owner, declaration)]
    }

    pub(in crate::names::types) fn contract(
        &self,
        types: &Types,
        member: DefId,
        projection: TypeId,
    ) -> impl Iterator<Item = Predicate> + '_ {
        use regions::{Capability, CapabilityCause};
        let written = self.written_contract(member);
        let implicit = (types.sized(projection)
            && !written.iter().any(|&(_, predicate)| {
                matches!(predicate, Predicate::Capability(_, Capability::Sized, _))
            }))
        .then_some(Predicate::Capability(
            projection,
            Capability::Sized,
            CapabilityCause::TraitResult,
        ));
        let written = written.iter().map(|&(_, predicate)| predicate);
        written
            .clone()
            .filter(|predicate| matches!(predicate, Predicate::Capability(..)))
            .chain(implicit)
            .chain(written.filter(|predicate| !matches!(predicate, Predicate::Capability(..))))
    }

    pub(in crate::names::types) fn retained_contract(
        &self,
        types: &Types,
        member: DefId,
        projection: TypeId,
    ) -> impl Iterator<Item = Predicate> + '_ {
        let sized = types.sized(projection);
        self.contract(types, member, projection).chain(
            self.where_contract(member)
                .iter()
                .map(|&(_, predicate)| predicate)
                .filter(move |predicate| {
                    !matches!(predicate, Predicate::Capability(_, regions::Capability::Sized, _)
                    if sized)
                }),
        )
    }

    pub(super) fn declaration(&self, trait_def: DefId, name: NameId) -> Option<DefId> {
        self.declarations.get(&(trait_def, name)).copied()
    }

    pub(in crate::names::types) fn written_contract(&self, member: DefId) -> &[(Site, Predicate)] {
        self.written_contracts
            .get(&member)
            .and_then(Option::as_deref)
            .unwrap_or_default()
    }

    pub(super) fn bounded_members<'a>(
        &'a self,
        types: &'a Types,
    ) -> impl Iterator<Item = (DefId, DefId)> + 'a {
        self.written_contracts
            .iter()
            .filter(|(_, bounds)| bounds.as_ref().is_some_and(|bounds| !bounds.is_empty()))
            .map(move |(&member, _)| (types.declaring_trait(member), member))
    }

    pub(super) fn where_contract(&self, member: DefId) -> &[(Site, Predicate)] {
        self.where_contracts.get(&member).map_or(&[], Vec::as_slice)
    }

    pub(super) fn header_outlives(&self, member: DefId) -> &[Region] {
        self.where_outlives
            .as_deref()
            .and_then(|index| index.get(&member))
            .map_or(&[], Vec::as_slice)
    }

    pub(super) fn proof_where_contract(
        &self,
        member: DefId,
    ) -> impl Iterator<Item = (Site, Predicate)> + '_ {
        let rows = self.where_contract(member);
        let slots = self
            .where_proof_slots
            .as_deref()
            .and_then(|index| index.get(&member));
        let linear = if slots.is_none() { rows } else { &[] };
        linear
            .iter()
            .copied()
            .chain(slots.into_iter().flatten().map(|&slot| rows[slot as usize]))
    }

    pub(in crate::names::types::declarations) fn index_where_contracts(
        &mut self,
        (types, quantifiers): (&Types, Option<&regions::quantified::Arena>),
        identity: Application,
        predicates: &[(Site, Predicate)],
        erased_binders: Option<&HashSet<Site>>,
    ) -> FactResult<()> {
        const WIDE_CONTRACT: usize = 8;
        let mut wide_members = HashSet::default();
        let mut outlives = HashSet::default();
        for &(site, predicate) in predicates {
            if let Some(member) = result_contract_member(types, quantifiers, identity, predicate) {
                let rows = self.where_contracts.entry(member).or_default();
                rows.push((site, predicate));
                if rows.len() == WIDE_CONTRACT || quantified_outlives(quantifiers, predicate) {
                    wide_members.insert(member);
                }
                if let Predicate::Type(ty, region) = predicate
                    && matches!(types.get(ty), Shape::Projection(found, subject, ..)
                        if found == member && subject == identity.subject)
                    && outlives.insert((member, region))
                {
                    self.where_outlives
                        .get_or_insert_with(Box::default)
                        .entry(member)
                        .or_default()
                        .push(region);
                }
            }
        }
        let mut seen = HashSet::default();
        let mut slots = Vec::new();
        for member in wide_members {
            let rows = &self.where_contracts[&member];
            seen.clear();
            slots.clear();
            for (slot, &(site, predicate)) in rows.iter().enumerate() {
                if quantified_outlives(quantifiers, predicate) {
                    // An impl checks this where condition for its selected result.
                    // An opaque caller receives the written result bounds.
                    continue;
                }
                if matches!(predicate, Predicate::ProjectionEq(..))
                    && erased_binders.is_some_and(|sites| sites.contains(&site))
                {
                    // An equality under a deferred binder supplies no proof.
                    continue;
                }
                if seen.insert(predicate) {
                    slots.push(output_index(slot)?);
                }
            }
            if slots.len() != rows.len() {
                // Applied contracts attribute each requirement to the use
                // site. Preserve written rows separately for inspection.
                self.where_proof_slots
                    .get_or_insert_with(Box::default)
                    .insert(member, slots.as_slice().into());
            }
        }
        Ok(())
    }

    pub(super) fn has_explicit_contracts(&self) -> bool {
        !self.written_contracts.is_empty() || !self.where_contracts.is_empty()
    }

    pub(super) fn has_result_contract(&self, member: DefId) -> bool {
        !self.written_contract(member).is_empty() || !self.where_contract(member).is_empty()
    }

    pub(super) fn retain_inherited_header_equation(&mut self, member: DefId) {
        self.inherited_header_equations
            .get_or_insert_with(Box::default)
            .insert(member);
    }

    pub(in crate::names::types) fn release_normalization_work(&mut self) {
        self.projections = super::projections::ClosedProjections::default();
        self.projection_impls = HashMap::default();
        self.impl_applications = HashMap::default();
        self.inherited_header_equations = None;
        self.where_proof_slots = None;
        self.where_outlives = None;
        if let Some(families) = &mut self.families {
            families.release_normalization_work();
        }
    }
}

impl Checker<'_> {
    pub(super) fn prepare_header_result_outlives(&mut self) -> Result<()> {
        let Some(results) = &self.typed.traits.results else {
            return Ok(());
        };
        let mut members = Vec::new();
        for (&member, bounds) in &results.where_contracts {
            let projection = self.typed.definition_type(member)?;
            if bounds.iter().any(|&(site, predicate)| {
                matches!(predicate, Predicate::Trait(goal) if goal.subject == projection)
                    && !self.has_erased_binder(site)
            }) {
                members.push(member);
            }
        }
        members.sort_unstable();
        let mut assumptions = Assumptions::default();
        let mut required = Vec::new();
        let mut inherited = HashMap::<DefId, Box<[Region]>>::default();
        let mut seen = HashSet::default();
        for member in members {
            let projection = self.typed.definition_type(member)?;
            let results = self.typed.traits.results()?;
            required.clear();
            required.extend(results.proof_where_contract(member).filter_map(
                |(site, predicate)| match predicate {
                    Predicate::Trait(goal)
                        if goal.subject == projection && !self.has_erased_binder(site) =>
                    {
                        Some((site, goal))
                    }
                    _ => None,
                },
            ));
            seen.clear();
            seen.extend(results.header_outlives(member));
            for &(site, goal) in &required {
                let Some(&identity) = self.typed.traits.identities.get(&goal.definition) else {
                    continue;
                };
                let template = match inherited.entry(goal.definition) {
                    std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        // Derive Self's lifetime bounds once under the trait's
                        // identity. Each result contract supplies its own arguments.
                        let bounds = self.trait_self_outlives(site, identity, &mut assumptions)?;
                        entry.insert(bounds)
                    }
                };
                let typed = &mut self.typed;
                let results = typed
                    .traits
                    .results
                    .as_mut()
                    .ok_or(Missing("associated type table"))?;
                let lifetimes = typed.types.region_lists.get(goal.lifetimes);
                for &region in template.iter() {
                    let region = super::proof::replace_region(region, lifetimes);
                    if seen.insert(region) {
                        results
                            .where_outlives
                            .get_or_insert_with(Box::default)
                            .entry(member)
                            .or_default()
                            .push(region);
                    }
                }
            }
        }
        Ok(())
    }

    fn trait_self_outlives(
        &mut self,
        source: Site,
        identity: Application,
        assumptions: &mut Assumptions,
    ) -> Result<Box<[Region]>> {
        let checkpoint = self.typed.types.checkpoint();
        let revision = self.type_publication_revision();
        assumptions.clear();
        assumptions.extend_predicates(self, source, &[(source, Predicate::Trait(identity))])?;
        let bounds = assumptions
            .derived
            .iter()
            .filter_map(|&predicate| match predicate {
                Predicate::Type(ty, region) if ty == identity.subject => Some(region),
                _ => None,
            })
            .collect();
        if self.type_publication_revision() == revision {
            self.typed.types.rewind(checkpoint);
        }
        Ok(bounds)
    }

    pub(super) fn has_written_result_bounds(&self, member: DefId) -> bool {
        let Some(source) = self.graph.def(member).site else {
            return false;
        };
        let ItemKind::TypeAlias(bounds, _) = self.item(source).kind else {
            unreachable!();
        };
        self.children(source, bounds).len() != 0
    }

    pub(super) fn require_written_result_contract(&mut self, member: DefId) -> Result<()> {
        let results = self
            .typed
            .traits
            .results
            .as_mut()
            .ok_or(Missing("associated type table"))?;
        if let Some(state) = results.written_contracts.get(&member) {
            if state.is_none() {
                let source = self.graph.def(member).source_site()?;
                return Err(self.error(source, "cycle in associated result contract dependencies"));
            }
            return Ok(());
        }
        if !self.has_written_result_bounds(member) && self.family(member).is_none() {
            return Ok(());
        }
        self.typed
            .traits
            .results
            .as_mut()
            .ok_or(Missing("associated type table"))?
            .written_contracts
            .insert(member, None);
        let trait_def = self.typed.types.declaring_trait(member);
        self.require_formal_projection(trait_def, member)?;
        self.note_header_type_publication();
        let predicates = AssociatedResults::lower_contract(self, trait_def, member)?;
        if predicates
            .iter()
            .any(|&(_, predicate)| matches!(predicate, Predicate::Type(..)))
        {
            self.typed.types.record_projection_outlives(member)?;
        }
        self.typed
            .traits
            .results
            .as_mut()
            .ok_or(Missing("associated type table"))?
            .written_contracts
            .insert(member, Some(predicates));
        Ok(())
    }

    pub(super) fn require_formal_projection(
        &mut self,
        definition: DefId,
        member: DefId,
    ) -> Result<()> {
        if self.typed.definitions[member.index()].is_none() {
            self.require_trait_identity(definition)?;
            self.note_header_type_publication();
            let identity = self.typed.traits.identities[&definition];
            let family = self.formal_family_arguments(member)?;
            let projection = self
                .typed
                .types
                .formal_projection(member, identity, family)?;
            self.typed.definitions[member.index()] = Some(projection);
            if self.inspect_source_types() {
                let source = self.graph.def(member).source_site()?;
                self.record(source, projection, None);
            }
        }
        Ok(())
    }
}

pub(super) fn result_predicate_member(
    types: &Types,
    identity: Application,
    predicate: Predicate,
) -> Option<DefId> {
    result_predicate_member_at(types, identity, predicate, 0)
}

pub(super) fn result_contract_member(
    types: &Types,
    quantifiers: Option<&regions::quantified::Arena>,
    identity: Application,
    predicate: Predicate,
) -> Option<DefId> {
    if let Predicate::ForAll(id) = predicate {
        result_predicate_member_at(
            types,
            identity,
            quantifiers?.clauses[id.0 as usize].predicate,
            1,
        )
    } else {
        result_predicate_member(types, identity, predicate)
    }
}

fn quantified_outlives(
    quantifiers: Option<&regions::quantified::Arena>,
    predicate: Predicate,
) -> bool {
    matches!(predicate, Predicate::ForAll(id)
        if quantifiers.is_some_and(|arena| matches!(arena.clauses[id.0 as usize].predicate, Predicate::Type(..))))
}

fn result_predicate_member_at(
    types: &Types,
    identity: Application,
    predicate: Predicate,
    binder: u32,
) -> Option<DefId> {
    let mut subject = match predicate {
        Predicate::Type(ty, _) | Predicate::Capability(ty, ..) => ty,
        Predicate::Trait(goal) => goal.subject,
        Predicate::ProjectionEq(left, _) => match types.get(left) {
            Shape::Projection(_, subject, ..) => subject,
            _ => return None,
        },
        _ => return None,
    };
    while let Shape::Projection(member, base, lifetimes, arguments) = types.get(subject) {
        if base == identity.subject
            && types.declaring_trait(member) == identity.definition
            && arguments == identity.arguments
            && if binder == 0 {
                lifetimes == identity.lifetimes
            } else {
                let formal = types.region_lists.get(identity.lifetimes);
                let actual = types.region_lists.get(lifetimes);
                formal.len() == actual.len()
                    && formal.iter().zip(actual).all(|(&formal, &actual)| {
                        regions::substitute::shift(formal, binder) == actual
                    })
            }
        {
            return Some(member);
        }
        subject = base;
    }
    None
}

#[derive(Default)]
pub(super) struct ResultFormation {
    applications: NominalApplications,
    projection_premises: Option<Box<Assumptions>>,
    substitute: regions::substitute::Substituter,
    walk: regions::types::Walk,
    input_lifetimes: crate::fasthash::HashSet<Region>,
    requirements: Vec<Predicate>,
    equation_lifetimes: Vec<Region>,
    deferred_quantified_headers: Vec<regions::quantified::Clause>,
    captured_contracts: Vec<(Application, regions::quantified::Clause)>,
    captured_aliases: DeclarationAliases,
    captured_openings: HashMap<(Application, u32), std::num::NonZeroU32>,
    trait_edges: Vec<std::ops::Range<usize>>,
    projected_outlives: Vec<bool>,
    families: Option<Box<super::families::Formation>>,
}

#[derive(Default)]
pub(super) struct ProjectionOutlives {
    demands: Vec<TypeId>,
    premises: Option<Box<Assumptions>>,
}

impl ProjectionOutlives {
    pub(super) fn add_premises(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        proof: &mut regions::Proof,
    ) -> Result<bool> {
        proof.collect_projection_demands(&mut self.demands);
        if self.demands.is_empty() {
            return Ok(false);
        }
        let premises = self.premises.get_or_insert_with(Box::default);
        premises.clear();
        premises.elaborate_projection_contracts(
            checker,
            source,
            self.demands.drain(..),
            0,
            (None, Some(assumptions), None, None),
        )?;
        let mut found = false;
        for &(site, premise) in &premises.implied {
            if matches!(premise, Predicate::Type(..) | Predicate::Region(..)) {
                proof.predicate(&checker.typed, premise, true, site);
                found = true;
            }
        }
        Ok(found)
    }
}

impl ResultFormation {
    pub(super) fn check(
        &mut self,
        checker: &mut Checker<'_>,
        implementation: Implementation,
        assumptions: &Assumptions,
        (solver, terms, proof): (&mut TraitProof, &mut Terms, &mut regions::Proof),
    ) -> Result<()> {
        let owner = implementation.owner;
        self.trait_edges.clear();
        let count = checker.typed.traits.results()?.members(owner).len();
        if count == 0 {
            return Ok(());
        }
        let impl_site = checker.graph.def(owner).source_site()?;
        self.input_lifetimes.clear();
        if let Some(premises) = &mut self.projection_premises {
            premises.clear();
        }
        self.collect_input_lifetimes(&checker.typed, implementation.application);
        for slot in 0..count {
            let (declaration, def) = checker.typed.traits.results()?.members(owner)[slot];
            if checker.family(def).is_some() || checker.family(declaration).is_some() {
                self.families.get_or_insert_with(Box::default).check(
                    checker,
                    implementation,
                    declaration,
                    def,
                    (solver, terms),
                )?;
                continue;
            }
            let site = checker.graph.def(def).source_site()?;
            let ty = checker.typed.definition_type(def)?;
            let application = implementation.application;
            let contracts = checker.typed.traits.results()?;
            let retain_header = !contracts.where_contract(declaration).is_empty()
                || contracts
                    .inherited_header_equations
                    .as_ref()
                    .is_some_and(|members| members.contains(&declaration));
            if checker.inspect_traits
                && (retain_header && !application.has_regions(&checker.typed.types)
                    || application.lifetimes == List::EMPTY
                        && !contracts.header_outlives(declaration).is_empty())
            {
                // Keep the impl's result application before checking the
                // enclosing trait's contract against its selected definition.
                checker
                    .typed
                    .types
                    .intern(application.projection(declaration));
            }
            if checker.typed.types.has_regions(ty)
                && self
                    .walk
                    .summary(&checker.typed, ty)
                    .free
                    .iter()
                    .any(|region| {
                        matches!(region, Region::Bound { depth: 0, .. })
                            && !self.input_lifetimes.contains(region)
                    })
            {
                return Err(checker.error(site, "associated type uses an impl lifetime not constrained by Self or the trait arguments"));
            }
            if self.walk.exhausted {
                return Err(checker.error(site, "associated type lifetime work budget exhausted"));
            }
            // Capture checks use the written lifetimes. Storage uses the
            // normalized result, including non-final tuple elements.
            let mut ty = ty;
            if checker.typed.types.contains_projection(ty) {
                assumptions.normalize_equations(checker, site, std::slice::from_mut(&mut ty), 0)?;
                if checker.typed.types.contains_projection(ty) {
                    ty =
                        solver.normalize_declaration_type(checker, site, assumptions, ty, proof)?;
                }
            }
            if !checker.typed.types.well_formed(ty) {
                return Err(checker.error(site, "associated type definition must be well-formed"));
            }
            if checker.typed.types.contains_projection(ty) {
                let premises = self.projection_premises.get_or_insert_with(Box::default);
                let first = premises.implied.len();
                premises.elaborate_projection_contracts(
                    checker,
                    site,
                    [ty],
                    0,
                    (None, Some(assumptions), None, None),
                )?;
                for &(source, premise) in &premises.implied[first..] {
                    proof.predicate(&checker.typed, premise, true, source);
                }
                if let Shape::Reference(_, region, referent) = checker.typed.types.get(ty) {
                    proof.prove_projection_bound(
                        &checker.typed,
                        checker.graph,
                        site,
                        (referent, region),
                        &mut self.projected_outlives,
                    )?;
                }
            }
            proof.well_formed(&checker.typed, ty, false, impl_site);
            self.applications.start([ty]);
            while let Some((nominal, depth)) = self.applications.next(&checker.typed.types) {
                for predicate in checker.nominal_requirements(site, nominal, false)? {
                    if !matches!(predicate, Predicate::Trait(_) | Predicate::ProjectionEq(..)) {
                        if depth == 0 || matches!(predicate, Predicate::Capability(..)) {
                            if let Predicate::Type(projected, region) = predicate {
                                proof.prove_projection_bound(
                                    &checker.typed,
                                    checker.graph,
                                    site,
                                    (projected, region),
                                    &mut self.projected_outlives,
                                )?;
                            }
                            proof.predicate(&checker.typed, predicate, false, site);
                        }
                        continue;
                    }
                    if let Some(requirement) = rebase_callable_requirement(
                        &mut checker.typed.types,
                        &mut self.substitute,
                        predicate,
                        depth,
                    ) && !solver.prove_type_requirement(
                        checker,
                        site,
                        terms,
                        assumptions,
                        requirement,
                        proof,
                    )? {
                        return Err(checker.error(
                            site,
                            "nominal type argument must implement its declared trait",
                        ));
                    }
                }
            }
            self.check_contract(
                checker,
                implementation,
                declaration,
                ty,
                site,
                assumptions,
                (solver, terms, proof),
            )?;
            checker.check_const_result_bounds(
                site,
                implementation,
                declaration,
                ty,
                (solver, terms),
            )?;
        }
        Ok(())
    }

    fn collect_input_lifetimes(&mut self, crate_data: &TypedCrate, goal: Application) {
        let types = &crate_data.types;
        self.input_lifetimes
            .extend(types.region_lists.get(goal.lifetimes));
        for ty in std::iter::once(goal.subject).chain(
            types
                .arguments
                .get(goal.arguments)
                .iter()
                .filter_map(|arg| match arg {
                    Argument::Type(ty) => ty.concrete(),
                    Argument::Const(_) => None,
                }),
        ) {
            if types.has_regions(ty) {
                self.input_lifetimes
                    .extend(&self.walk.summary(crate_data, ty).free);
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the selected trait result and its proof environment"
    )]
    fn check_contract(
        &mut self,
        checker: &mut Checker<'_>,
        implementation: Implementation,
        declaration: DefId,
        result: TypeId,
        site: Site,
        assumptions: &Assumptions,
        (solver, terms, proof): (&mut TraitProof, &mut Terms, &mut regions::Proof),
    ) -> Result<()> {
        let Implementation {
            owner: implementation_owner,
            application: goal,
            ..
        } = implementation;
        let Some(first_header_index) = self.collect_result_requirements(
            checker,
            declaration,
            result,
            site,
            assumptions,
            (solver, proof),
        )?
        else {
            return Ok(());
        };
        let types = &checker.typed.types;
        let formal = checker.typed.definition_type(declaration)?;
        let retain_header = checker.inspect_traits && !goal.has_regions(types);
        let captured_owner = checker.inspect_generics
            && implementation.universals != 0
            && types
                .region_lists
                .get(goal.lifetimes)
                .iter()
                .any(|region| matches!(region, Region::Bound { .. }));
        let schema = checker.typed.traits.schemas[&goal.definition];
        let lifetimes = types.region_lists.get(goal.lifetimes).to_vec();
        let arguments = types.arguments.get(goal.arguments).to_vec();
        let selected = [(declaration, result.into())];
        let mut environment = TypeEnvironment::new(
            checker,
            site,
            (schema.self_def, goal.subject),
            goal.definition,
            &lifetimes,
            &arguments,
        );
        environment.extra = &selected;
        environment.replace_associated = true;
        let failure = "associated type definition does not satisfy its declared bounds";
        let quantified_equation = retain_header && self.requirements[first_header_index..].iter().any(|predicate| {
            matches!(*predicate, Predicate::ForAll(id)
                if matches!(environment.checker.typed.quantified(id).predicate, Predicate::ProjectionEq(..)))
        });
        for (index, &predicate) in self.requirements.iter().enumerate() {
            if captured_owner
                && index < first_header_index
                && let Predicate::ForAll(id) = predicate
                && let clause = environment.checker.typed.quantified(id)
                && clause.regions != 0
                && matches!(
                    clause.predicate,
                    Predicate::Trait(..) | Predicate::ProjectionEq(..)
                )
                && result_predicate_member_at(
                    &environment.checker.typed.types,
                    environment.checker.typed.traits.identities[&goal.definition],
                    clause.predicate,
                    1,
                ) == Some(declaration)
            {
                let selected = environment.extra;
                let parent = match clause.predicate {
                    Predicate::Trait(parent) => parent,
                    Predicate::ProjectionEq(left, _) => environment.checker.projection_goal(left).1,
                    _ => unreachable!(),
                };
                if matches!(clause.predicate, Predicate::ProjectionEq(..)) {
                    environment.extra = &[];
                }
                let written = environment.quantified_clause(id)?;
                environment.extra = selected;
                environment.checker.typed.intern_quantified(written);
                self.captured_contracts.push((parent, written));
                continue;
            }
            if retain_header && let Predicate::ForAll(id) = predicate {
                let clause = environment.checker.typed.quantified(id);
                let types = &environment.checker.typed.types;
                let identity = environment.checker.typed.traits.identities[&goal.definition];
                if clause.regions != 0
                    && matches!(clause.predicate, Predicate::ProjectionEq(..))
                    && result_predicate_member_at(types, identity, clause.predicate, 1)
                        == Some(declaration)
                {
                    if !Self::check_quantified_result_equation(
                        &mut environment,
                        site,
                        id,
                        assumptions,
                        (solver, proof),
                        (&mut self.substitute, &mut self.equation_lifetimes),
                    )? {
                        return Err(environment.checker.error(site, failure));
                    }
                    continue;
                }
                if quantified_equation
                    && index >= first_header_index
                    && matches!(clause.predicate, Predicate::Trait(required) if required.subject == formal)
                {
                    let selected = std::mem::take(&mut environment.extra);
                    let written = environment.quantified_clause(id)?;
                    environment.extra = selected;
                    environment.checker.typed.intern_quantified(written);
                    let applied = environment.quantified_clause(id)?;
                    let checker = &mut *environment.checker;
                    let start = proof.requirement_count();
                    if !solver.prove_quantified_requirement(
                        checker,
                        site,
                        terms,
                        assumptions,
                        applied,
                        proof,
                    )? {
                        return Err(checker.error(site, failure));
                    }
                    let end = proof.requirement_count();
                    if start != end {
                        proof.relabel_requirements(
                            start,
                            checker.graph.def(implementation_owner).source_site()?,
                        );
                        self.trait_edges.push(start..end);
                    }
                    self.deferred_quantified_headers.push(applied);
                    continue;
                }
            }
            if let Predicate::ProjectionEq(left, right) = predicate {
                let types = &environment.checker.typed.types;
                if retain_header
                    && if index < first_header_index {
                        sibling_result_equation(types, left, right)
                    } else {
                        matches!(types.get(left), Shape::Projection(member, subject, ..)
                            if member == declaration && subject == formal)
                    }
                {
                    // Keep the written applications of the result
                    // equation before substituting the selected result.
                    environment.extra = &[];
                    environment.predicate(predicate)?;
                    environment.extra = &selected;
                }
                if !Self::check_equality(
                    &mut environment,
                    site,
                    (left, right),
                    assumptions,
                    (solver, proof),
                )? {
                    return Err(environment.checker.error(site, failure));
                }
                continue;
            }
            match environment.predicate(predicate)? {
                Predicate::Capability(ty, capability, _) => {
                    let ty = solver.normalize_declaration_type(
                        environment.checker,
                        site,
                        assumptions,
                        ty,
                        proof,
                    )?;
                    Self::require_capability(environment.checker, proof, ty, site, capability);
                }
                Predicate::Type(ty, region) => {
                    let checker = &mut *environment.checker;
                    let ty =
                        solver.normalize_declaration_type(checker, site, assumptions, ty, proof)?;
                    let owner_site = checker.graph.def(implementation_owner).source_site()?;
                    proof.predicate(
                        &checker.typed,
                        Predicate::Type(ty, region),
                        false,
                        owner_site,
                    );
                }
                required @ (Predicate::Trait(_) | Predicate::ForAll(_)) => {
                    let checker = &mut *environment.checker;
                    let start = proof.requirement_count();
                    if !solver.prove_type_requirement(
                        checker,
                        site,
                        terms,
                        assumptions,
                        required,
                        proof,
                    )? {
                        return Err(checker.error(site, failure));
                    }
                    let end = proof.requirement_count();
                    if start != end {
                        let owner_site = checker.graph.def(implementation_owner).source_site()?;
                        proof.relabel_requirements(start, owner_site);
                        self.trait_edges.push(start..end);
                    }
                }
                _ => unreachable!(),
            }
        }
        for clause in self.deferred_quantified_headers.drain(..) {
            environment.checker.typed.intern_quantified(clause);
        }
        if !self.captured_contracts.is_empty() {
            self.check_captured_contracts(
                &mut environment,
                site,
                implementation,
                assumptions,
                (solver, terms, proof),
            )?;
        }
        Ok(())
    }

    fn collect_result_requirements(
        &mut self,
        checker: &mut Checker<'_>,
        declaration: DefId,
        result: TypeId,
        site: Site,
        assumptions: &Assumptions,
        (solver, proof): (&mut TraitProof, &mut regions::Proof),
    ) -> Result<Option<usize>> {
        let types = &checker.typed.types;
        let formal = checker.typed.definition_type(declaration)?;
        let results = checker.typed.traits.results()?;
        let mut written = results.contract(types, declaration, formal).peekable();
        let mut header = results
            .where_contract(declaration)
            .iter()
            .filter_map(|&(site, predicate)| {
                (!matches!(predicate, Predicate::ProjectionEq(..))
                    || !checker.has_erased_binder(site))
                .then_some(predicate)
            })
            .peekable();
        let first_written = written.next();
        let first_header = if first_written.is_none() {
            header.next()
        } else {
            None
        };
        let Some(first) = first_written.or(first_header) else {
            return Ok(None);
        };
        if let Predicate::Capability(subject, capability, _) = first
            && subject == formal
            && written.peek().is_none()
            && header.peek().is_none()
        {
            drop((written, header));
            let result = if capability.holds(&checker.typed.types, result) {
                result
            } else {
                solver.normalize_declaration_type(checker, site, assumptions, result, proof)?
            };
            Self::require_capability(checker, proof, result, site, capability);
            return Ok(None);
        }
        self.requirements.clear();
        self.requirements
            .extend(first_written.into_iter().chain(written));
        let first_header_index = self.requirements.len();
        self.requirements
            .extend(first_header.into_iter().chain(header));
        if !results.projected_headers.is_empty() {
            for index in 0..self.requirements.len() {
                if let Predicate::Trait(goal) = self.requirements[index]
                    && goal.subject == formal
                    && checker
                        .typed
                        .traits
                        .results()?
                        .projected_headers
                        .contains(&(declaration, goal.definition))
                {
                    let parents = Assumptions::inherited_result_bounds(checker, site, goal)?;
                    self.requirements
                        .extend(parents.into_iter().map(|(_, predicate)| predicate));
                }
            }
        }
        Ok(Some(first_header_index))
    }

    fn check_captured_contracts(
        &mut self,
        environment: &mut TypeEnvironment<'_, '_, '_>,
        site: Site,
        implementation: Implementation,
        assumptions: &Assumptions,
        (solver, terms, proof): (&mut TraitProof, &mut Terms, &mut regions::Proof),
    ) -> Result<()> {
        let owner = environment
            .checker
            .graph
            .def(implementation.owner)
            .source_site()?;
        let start = proof.requirement_count();
        self.captured_aliases
            .open(environment.checker, proof, implementation.universals, owner)?;
        self.trait_edges.push(start..proof.requirement_count());
        let aliases = &self.captured_aliases.regions;
        let failure = "associated type definition does not satisfy its declared bounds";
        self.captured_openings.clear();
        for (parent, original) in self.captured_contracts.drain(..) {
            let mut written = original;
            self.substitute.with_reversed_tuples(|substitute| {
                written.substitute_outer(&mut environment.checker.typed.types, substitute, aliases);
            });
            environment.checker.typed.intern_quantified(written);
            let first = *self
                .captured_openings
                .entry((parent, written.regions))
                .or_insert_with(|| {
                    let first = proof.declaration_witness_base();
                    for _ in 0..written.regions {
                        proof.open_projection_binder();
                    }
                    first
                });
            self.equation_lifetimes.clear();
            for slot in 0..written.regions {
                self.equation_lifetimes
                    .push(Region::pending_at(first, slot)?);
            }
            let start = proof.requirement_count();
            if matches!(written.predicate, Predicate::Trait(..)) {
                if !solver.prove_opened_quantified_requirement(
                    environment.checker,
                    site,
                    terms,
                    assumptions,
                    (written, &self.equation_lifetimes),
                    proof,
                )? {
                    return Err(environment.checker.error(site, failure));
                }
            } else {
                let types = &mut environment.checker.typed.types;
                let Predicate::ProjectionEq(left, right) =
                    written.open(types, &mut self.substitute, &self.equation_lifetimes)
                else {
                    unreachable!()
                };
                self.equation_lifetimes.clear();
                self.equation_lifetimes
                    .resize(aliases.len(), Region::Static);
                original.static_instance(types, &mut self.substitute, &self.equation_lifetimes);
                if !solver.prove_captured_declaration_equality(
                    environment.checker,
                    site,
                    assumptions,
                    (left, right),
                    proof,
                )? {
                    return Err(environment.checker.error(site, failure));
                }
            }
            let end = proof.requirement_count();
            if start != end {
                proof.relabel_requirements(start, owner);
                self.trait_edges.push(start..end);
            }
        }
        Ok(())
    }

    fn check_quantified_result_equation(
        environment: &mut TypeEnvironment<'_, '_, '_>,
        site: Site,
        id: regions::quantified::Id,
        assumptions: &Assumptions,
        (solver, proof): (&mut TraitProof, &mut regions::Proof),
        (substitute, lifetimes): (&mut regions::substitute::Substituter, &mut Vec<Region>),
    ) -> Result<bool> {
        let selected = std::mem::take(&mut environment.extra);
        let written = environment.quantified_clause(id)?;
        environment.extra = selected;
        let checker = &mut *environment.checker;
        let typed = &mut checker.typed;
        typed.intern_quantified(written);
        written.retain_declaration_instances(&mut typed.types, substitute, lifetimes);
        for lifetime in lifetimes.iter_mut() {
            *lifetime = proof.open_projection_binder();
        }
        let checkpoint = typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let outcome = environment.quantified_clause(id)?;
        let Predicate::ProjectionEq(left, right) =
            outcome.open(&mut environment.checker.typed.types, substitute, lifetimes)
        else {
            unreachable!()
        };
        solver.prove_declaration_equality(
            environment.checker,
            site,
            assumptions,
            (left, right),
            proof,
            (checkpoint, revision, 1),
        )
    }

    fn check_equality(
        environment: &mut TypeEnvironment<'_, '_, '_>,
        site: Site,
        (left, right): (TypeId, TypeId),
        assumptions: &Assumptions,
        (solver, proof): (&mut TraitProof, &mut regions::Proof),
    ) -> Result<bool> {
        let checkpoint = environment.checker.typed.types.checkpoint();
        let revision = environment.checker.type_publication_revision();
        let Predicate::ProjectionEq(left, right) =
            environment.predicate(Predicate::ProjectionEq(left, right))?
        else {
            unreachable!()
        };
        solver.prove_declaration_equality(
            environment.checker,
            site,
            assumptions,
            (left, right),
            proof,
            (checkpoint, revision, 0),
        )
    }

    pub(super) fn is_trait_edge(&self, edge: usize) -> bool {
        self.trait_edges.iter().any(|range| range.contains(&edge))
    }

    fn require_capability(
        checker: &Checker<'_>,
        proof: &mut regions::Proof,
        result: TypeId,
        site: Site,
        capability: regions::Capability,
    ) {
        if !capability.holds(&checker.typed.types, result) {
            proof.predicate(
                &checker.typed,
                Predicate::Capability(result, capability, regions::CapabilityCause::TraitResult),
                false,
                site,
            );
        }
    }
}

pub(super) fn sibling_result_equation(types: &Types, left: TypeId, right: TypeId) -> bool {
    let (Shape::Projection(_, inner, ..), Shape::Projection(sibling, subject, lifetimes, args)) =
        (types.get(left), types.get(right))
    else {
        return false;
    };
    matches!(types.get(inner), Shape::Projection(member, parent, regions, arguments)
        if member != sibling && parent == subject && regions == lifetimes && arguments == args
            && types.declaring_trait(member) == types.declaring_trait(sibling))
}

impl Annotation<'_, '_> {
    pub(in crate::names::types) fn associated_result(
        &mut self,
        method: DefId,
        mut site: Site,
    ) -> Result<Option<Term>> {
        let Some((trait_def, self_def)) = self
            .checker
            .typed
            .traits
            .method_traits
            .get(&method)
            .copied()
        else {
            return Ok(None);
        };
        let Some(results) = self.checker.typed.traits.results.as_ref() else {
            return Ok(None);
        };
        while let Syntax::Group(inner)
        | Syntax::Expansion(_, Some(inner))
        | Syntax::Attributed(_, _, inner) = self.checker.syntax(site)
        {
            site = site.child(inner);
        }
        let (prefix, member, qualification) = match self.checker.syntax(site) {
            Syntax::Qualified(subject, Some(path), member)
                if self.checker.resolved_type(site.child(subject)) == Some(self_def)
                    && self.checker.resolved_type(site.child(path)) == Some(trait_def) =>
            {
                (
                    site.child(subject),
                    site.child(member),
                    Some(site.child(path)),
                )
            }
            Syntax::Path(false, segments) => {
                let mut segments = self.checker.children(site, segments);
                if segments.len() != 2 {
                    return Ok(None);
                }
                let prefix = segments.next().ok_or(Missing("path segment"))?;
                if !matches!(self.checker.syntax(prefix), Syntax::Name)
                    || self
                        .checker
                        .graph
                        .modules
                        .file(prefix.file)
                        .name(prefix.node)
                        != self.checker.graph.def(self_def).name
                {
                    return Ok(None);
                }
                (
                    prefix,
                    segments.next().ok_or(Missing("path segment"))?,
                    None,
                )
            }
            _ => return Ok(None),
        };
        if !matches!(self.checker.syntax(member), Syntax::Name) {
            return Ok(None);
        }
        let name = self
            .checker
            .graph
            .modules
            .file(member.file)
            .name(member.node);
        let Some(&declaration) = results.declarations.get(&(trait_def, name)) else {
            return Ok(None);
        };
        if self.checker.family(declaration).is_some() {
            return Ok(None);
        }
        if qualification.is_none() && self.checker.references.get(&site) != Some(&declaration) {
            return Ok(None);
        }
        if let Some(qualification) = qualification {
            let identity = self.checker.typed.traits.identities[&trait_def];
            if self.trait_application(qualification, identity.subject, trait_def)? != identity {
                return Err(self.checker.error(
                    qualification,
                    "associated result requires the declaring trait application",
                ));
            }
        }
        if qualification.is_none() {
            self.check_self_projection_name(site, trait_def, name)?;
        }
        self.checker
            .typed
            .traits
            .results
            .as_mut()
            .ok_or(Missing("associated type table"))?
            .methods
            .insert(
                method,
                ProjectedMethod {
                    member: Some(declaration),
                    shared_input: false,
                    direct_input: false,
                    callable_input: false,
                },
            );
        self.checker
            .require_formal_projection(trait_def, declaration)?;
        let result = self.checker.typed.definition_type(declaration)?;
        if self.checker.inspect_source_types() {
            let subject = self.checker.typed.traits.identities[&trait_def].subject;
            self.push_type_fact(prefix, subject.into())?;
        }
        if self.checker.inspect_traits {
            self.checker
                .typed
                .retain_normalized_node(site, result, result);
        }
        self.push_type_fact(site, result.into())?;
        Ok(Some(result.into()))
    }
}

impl Checker<'_> {
    pub(super) fn selected_result_types(
        &mut self,
        source: Site,
        roots: impl IntoIterator<Item = (TypeId, u32)>,
        owner: DefId,
        capture: Option<(List, List)>,
    ) -> Result<Vec<(DefId, Argument)>> {
        let typed = &self.typed;
        let Some(results) = &typed.traits.results else {
            return Ok(Vec::new());
        };
        let inherited = typed.traits.specialization_parent(owner).is_some();
        if !inherited && results.members(owner).is_empty() {
            return Ok(Vec::new());
        }
        let mut walk = NominalApplications::default();
        walk.start_scoped(
            roots
                .into_iter()
                .filter(|&(ty, _)| typed.types.has_parameters(ty)),
        );
        let mut definitions = Vec::new();
        let mut seen = HashSet::default();
        while let Some((ty, depth)) = walk.next_projection(&typed.types) {
            let Shape::Projection(member, ..) = typed.types.get(ty) else {
                unreachable!();
            };
            if typed.types.is_formal_projection_at(member, ty, depth)?
                && self.family(member).is_none()
                && (inherited || results.find_definition(owner, member).is_some())
                && seen.insert(member)
            {
                definitions.push(member);
            }
        }
        let mut values = Vec::with_capacity(definitions.len());
        for member in definitions {
            let (arguments, lifetimes) = capture.unwrap_or((List::EMPTY, List::EMPTY));
            let ty =
                self.selected_associated_result(source, member, owner, arguments, lifetimes)?;
            values.push((member, ty.into()));
        }
        Ok(values)
    }
}
