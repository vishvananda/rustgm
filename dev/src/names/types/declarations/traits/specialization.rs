use super::super::generics::NominalApplications;
use super::{
    Application, Argument, Assumptions, Checker, CoherenceCandidates, ConstArgument, DefId,
    GenericKind, Goal, HashMap, HashSet, HeaderChecks, Implementation, ItemKind, List, Members,
    Missing, Predicate, Region, Result, Shape, Site, Terms, TraitProof, Traits, TypeEnvironment,
    TypedCrate, overlap, projections, proof, regions, terms,
};
use crate::names::api_policy::{
    DEFAULT, NEGATIVE, SPECIALIZATION_TRAIT, UNSAFE_SPECIALIZATION_MARKER,
};
use crate::names::metadata::WireResult;
use projections::Selection;

#[derive(Default)]
pub(in crate::names::types) struct Specializations {
    // Only specializing impls own edges. The arguments use the child's
    // binder, so the same edge serves every later concrete instantiation.
    pub(in crate::names::types) parents: HashMap<DefId, Selection>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Minimal,
    Full,
}

impl Traits {
    pub(in crate::names::types) fn specialization_parent(&self, owner: DefId) -> Option<Selection> {
        self.specialization.as_ref()?.parents.get(&owner).copied()
    }

    pub(super) fn specializes(&self, mut child: DefId, ancestor: DefId) -> bool {
        while let Some(parent) = self.specialization_parent(child) {
            if parent.owner == ancestor {
                return true;
            }
            child = parent.owner;
        }
        false
    }
}

impl TypedCrate {
    pub(in crate::names::types) fn implementation_by_owner(
        &self,
        definition: DefId,
        owner: DefId,
    ) -> Option<Implementation> {
        let target = self.definitions[owner.index()]?;
        self.traits
            .by_subject
            .get(&(definition, target))?
            .iter()
            .map(|&index| self.traits.implementations[index as usize])
            .find(|implementation| implementation.owner == owner)
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn validate_imported_specializations(
        &mut self,
        first: usize,
        site: Site,
    ) -> WireResult<()> {
        let mut verified = HashSet::default();
        let mut ancestors = Vec::new();
        for index in first..self.typed.traits.implementations.len() {
            let child = self.typed.traits.implementations[index];
            let mut current = child;
            while let Some(parent) = self.typed.traits.specialization_parent(current.owner) {
                if !verified.insert(current.owner) {
                    if ancestors.contains(&current.owner) {
                        return Err("cyclic metadata specialization parents");
                    }
                    break;
                }
                ancestors.push(current.owner);
                let header = self
                    .typed
                    .implementation_by_owner(current.application.definition, parent.owner)
                    .ok_or("missing metadata specialization parent")?;
                self.validate_imported_parent(site, current, header, parent)?;
                current = header;
            }
            ancestors.clear();
        }
        Ok(())
    }

    fn validate_imported_parent(
        &mut self,
        site: Site,
        child: Implementation,
        parent: Implementation,
        applied: Selection,
    ) -> WireResult<()> {
        let types = &self.typed.types;
        let arguments = types.arguments.get(applied.arguments).to_vec();
        let lifetimes = types.region_lists.get(applied.lifetimes).to_vec();
        let parameters = self.generics.range(parent.owner);
        if lifetimes.len() != parent.universals as usize
            || arguments.len() != parameters.len()
            || arguments
                .iter()
                .zip(&self.generics.parameters[parameters])
                .any(|(argument, parameter)| {
                    !matches!(
                        (argument, parameter.kind),
                        (Argument::Type(_), GenericKind::Type)
                            | (Argument::Const(_), GenericKind::Const)
                    )
                })
        {
            return Err("metadata specialization parent arguments disagree with its header");
        }
        let mut env = TypeEnvironment::new(
            self,
            site,
            (parent.owner, child.application.subject),
            parent.owner,
            &lifetimes,
            &arguments,
        );
        let translated = env
            .application(parent.application)
            .map_err(|_| "invalid metadata specialization substitution")?;
        if !HeaderProof::default()
            .same_inputs(self, site, child, translated)
            .map_err(|_| "invalid metadata specialization projection")?
        {
            return Err("metadata specialization substitution does not match the child header");
        }
        Ok(())
    }

    pub(in crate::names::types) fn prepare_specializations(&mut self) -> Result<()> {
        let Some(mode) = self.specialization_mode() else {
            return Ok(());
        };
        let mut candidates = CoherenceCandidates::new(&self.typed.traits, self.graph);
        let mut headers = HeaderChecks::default();
        let minimal = self.graph.requests_feature("min_specialization");
        for index in 0..self.typed.traits.implementations.len() {
            let implementation = self.typed.traits.implementations[index];
            let Some(source) = self.graph.def(implementation.owner).site else {
                continue;
            };
            // An always-applicable trait promises that every impl applies
            // to all well-formed inputs, even without a parent impl.
            if minimal
                && self
                    .graph
                    .policy_flag(implementation.application.definition, SPECIALIZATION_TRAIT)
                && !self.graph.policy_flag(
                    implementation.application.definition,
                    UNSAFE_SPECIALIZATION_MARKER,
                )
            {
                let proof = headers.specialization.get_or_insert_with(Box::default);
                proof.check_trait_impl(self, source, implementation)?;
            }
            headers.overlap(self, index, source, &mut candidates, Some(mode))?;
        }
        Ok(())
    }

    pub(super) fn specialization_enabled(&self) -> bool {
        self.specialization_mode().is_some()
    }

    fn specialization_mode(&self) -> Option<Mode> {
        if !self.graph.has_source_sysroot() {
            None
        } else if self.graph.requests_feature("specialization") {
            Some(Mode::Full)
        } else {
            self.graph
                .requests_feature("min_specialization")
                .then_some(Mode::Minimal)
        }
    }

    pub(super) fn check_specialization_trait_request(
        &self,
        source: Site,
        definition: DefId,
    ) -> Result<()> {
        if self.graph.policy_flag(definition, SPECIALIZATION_TRAIT)
            && !self.specialization_enabled()
        {
            return Err(self.error(source, "implementing an always-applicable trait requires specialization or min_specialization"));
        }
        Ok(())
    }

    pub(super) fn check_default_specialization(&self, member: DefId) -> Result<()> {
        if self.graph.has_source_sysroot()
            && self.graph.policy_flag(member, DEFAULT)
            && !self.specialization_enabled()
        {
            return Err(self.error(
                self.graph.def(member).source_site()?,
                "default implementation members require specialization",
            ));
        }
        Ok(())
    }

    pub(super) fn inherited_method(
        &self,
        goal: Application,
        owner: DefId,
        declaration: DefId,
        members: &HashMap<DefId, Members>,
    ) -> Option<(DefId, bool)> {
        let name = self.graph.def(declaration).name;
        let immediate = self.typed.traits.specialization_parent(owner)?.owner;
        let mut owner = immediate;
        loop {
            if let Some(method) = members
                .get(&owner)
                .and_then(|members| members.by_name.get(&name))
            {
                return Some((
                    method.def,
                    owner == immediate && self.graph.policy_flag(method.def, DEFAULT),
                ));
            }
            if self.graph.def(owner).site.is_none()
                && let Some(implementation) =
                    self.typed.implementation_by_owner(goal.definition, owner)
            {
                let selected = self
                    .typed
                    .traits
                    .written_dispatch(implementation, declaration)?;
                let overrides = self
                    .typed
                    .traits
                    .specialization_parent(owner)
                    .and_then(|parent| {
                        self.typed
                            .implementation_by_owner(goal.definition, parent.owner)
                    })
                    .and_then(|parent| self.typed.traits.written_dispatch(parent, declaration));
                let default = owner == immediate
                    && selected != declaration
                    && overrides != Some(selected)
                    && self.graph.policy_flag(selected, DEFAULT);
                return Some((selected, default));
            }
            let Some(parent) = self.typed.traits.specialization_parent(owner) else {
                return Some((declaration, false));
            };
            owner = parent.owner;
        }
    }

    pub(in crate::names::types) fn specialize_parent_application(
        &mut self,
        site: Site,
        child: Selection,
        parent: Selection,
    ) -> Result<Selection> {
        if child.arguments == List::EMPTY && child.lifetimes == List::EMPTY {
            return Ok(parent);
        }
        let types = &self.typed.types;
        let child_arguments = types.arguments.get(child.arguments).to_vec();
        let child_lifetimes = types.region_lists.get(child.lifetimes).to_vec();
        let arguments = types.arguments.get(parent.arguments).to_vec();
        let lifetimes = types.region_lists.get(parent.lifetimes).to_vec();
        let subject = self.typed.definition_type(child.owner)?;
        let mut env = TypeEnvironment::new(
            self,
            site,
            (child.owner, subject),
            child.owner,
            &child_lifetimes,
            &child_arguments,
        );
        let arguments = arguments
            .into_iter()
            .map(|argument| env.argument(argument))
            .collect::<Result<Vec<_>>>()?;
        let lifetimes: Vec<_> = lifetimes
            .into_iter()
            .map(|region| env.region(region))
            .collect();
        let types = &mut self.typed.types;
        Ok(Selection::new(
            parent.owner,
            types.arguments.intern(&arguments),
            types.region_lists.intern(&lifetimes),
        ))
    }

    pub(in crate::names::types) fn defining_method_application(
        &mut self,
        site: Site,
        definition: DefId,
        declaration: DefId,
        selected: DefId,
        mut applied: Selection,
    ) -> Result<Selection> {
        while let Some(parent) = self.typed.traits.specialization_parent(applied.owner) {
            let implementation = self
                .typed
                .implementation_by_owner(definition, parent.owner)
                .ok_or(Missing("implementation for a member owner"))?;
            if self
                .typed
                .traits
                .written_dispatch(implementation, declaration)
                != Some(selected)
            {
                break;
            }
            applied = self.specialize_parent_application(site, applied, parent)?;
        }
        Ok(applied)
    }
}

impl HeaderChecks {
    pub(super) fn record_specialization(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        left: Implementation,
        right: Implementation,
        mode: Mode,
    ) -> Result<bool> {
        if [left, right]
            .into_iter()
            .any(|header| checker.graph.policy_flag(header.owner, NEGATIVE))
        {
            return Ok(false);
        }
        let forward = self.specialization_match(checker, source, left, right, mode)?;
        let reverse = self.specialization_match(checker, source, right, left, mode)?;
        let (child, parent) = match (forward, reverse) {
            (Some(parent), None) => (left, parent),
            (None, Some(parent)) => (right, parent),
            _ => return Ok(false),
        };
        let Some(child_site) = checker.graph.def(child.owner).site else {
            return Ok(false);
        };
        if let Some(previous) = checker.typed.traits.specialization_parent(child.owner) {
            if previous.owner == parent.owner {
                return Ok(true);
            }
            let definition = child.application.definition;
            let old = checker
                .typed
                .implementation_by_owner(definition, previous.owner)
                .ok_or(Missing("implementation for a member owner"))?;
            let new = checker
                .typed
                .implementation_by_owner(definition, parent.owner)
                .ok_or(Missing("implementation for a member owner"))?;
            if self
                .specialization_match(checker, source, old, new, mode)?
                .is_some()
            {
                return Ok(true);
            }
            if self
                .specialization_match(checker, source, new, old, mode)?
                .is_none()
            {
                return Ok(false);
            }
        } else if mode == Mode::Minimal {
            let ItemKind::Impl { items, .. } = checker.item(child_site).kind else {
                unreachable!()
            };
            if !checker
                .children(child_site, items)
                .any(|member| checker.active(member))
            {
                return Err(checker.error(
                    child_site,
                    "minimal specializing implementation must define an associated item",
                ));
            }
        }
        checker
            .typed
            .traits
            .specialization
            .get_or_insert_with(Box::default)
            .parents
            .insert(child.owner, parent);
        Ok(true)
    }

    fn specialization_match(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        child: Implementation,
        parent: Implementation,
        mode: Mode,
    ) -> Result<Option<Selection>> {
        let work = self.specialization.get_or_insert_with(Box::default);
        let types = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let result = work.match_parent(checker, source, &mut self.terms, child, parent, mode);
        if !matches!(result, Ok(Some(_))) && revision == checker.type_publication_revision() {
            if types.has_new_shapes(&checker.typed.types) {
                work.regions.forget_type_summaries();
            }
            work.solver.start_body();
            checker.typed.types.rewind(types);
        }
        result
    }
}

#[derive(Default)]
pub(super) struct HeaderProof {
    solver: TraitProof,
    assumptions: Assumptions,
    regions: regions::Proof,
    translated: Vec<Predicate>,
    minimal: Option<Box<MinimalPremises>>,
}

#[derive(Default)]
struct MinimalPremises {
    applications: NominalApplications,
    missing: Vec<Predicate>,
}

impl HeaderProof {
    fn match_parent(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        child: Implementation,
        parent: Implementation,
        mode: Mode,
    ) -> Result<Option<Selection>> {
        terms.reset();
        let goal = Goal::from_application(&checker.typed.types, child.application);
        let projected = parent.application.contains_projection(&checker.typed.types);
        let mut assumptions_ready = false;
        let applied = if projected
            && parent.universals == 0
            && !parent.application.has_regions(&checker.typed.types)
        {
            let (header, arguments) =
                overlap::instantiate_header(checker, source, terms, parent, &mut Vec::new())?;
            match overlap::relate_inputs(&checker.typed.types, terms, &header, &goal) {
                Ok(()) => proof::HeaderMatch {
                    arguments,
                    lifetimes: Vec::new(),
                },
                Err(terms::Failure::Budget) => {
                    return Err(checker.error(source, terms::Failure::Budget.message()));
                }
                Err(_) => return Ok(None),
            }
        } else {
            if parent.universals != 0
                && checker
                    .owner_predicates(parent.owner)
                    .iter()
                    .any(|&(_, predicate)| matches!(predicate, Predicate::ProjectionEq(..)))
            {
                self.load_child_assumptions(checker, source, child.owner)?;
                assumptions_ready = true;
            }
            let Ok(applied) = self.solver.projection_header(
                checker,
                source,
                terms,
                &goal,
                parent,
                proof::ProjectionHeader {
                    commit: true,
                    assumptions: assumptions_ready.then_some(&self.assumptions),
                    ..Default::default()
                },
            )?
            else {
                return Ok(None);
            };
            applied
        };
        let resolve = |checker: &mut Checker<'_>, terms: &mut Terms| {
            proof::resolve_projection_arguments(&mut checker.typed.types, terms, &applied.arguments)
                .map_err(|failure| checker.error(source, failure.message()))
        };
        let arguments = if let Some(arguments) = resolve(checker, terms)? {
            arguments
        } else {
            if !checker
                .typed
                .traits
                .inferred_impl_parameters
                .as_ref()
                .is_some_and(|plans| plans.contains_key(&parent.owner))
            {
                return Ok(None);
            }
            if !assumptions_ready {
                self.load_child_assumptions(checker, source, child.owner)?;
                assumptions_ready = true;
            }
            self.solver.start_body();
            if self.solver.infer_associated_parameters(
                checker,
                source,
                terms,
                &self.assumptions,
                parent.owner,
                &applied.lifetimes,
                &applied.arguments,
                &mut Vec::new(),
            )? != Some(true)
            {
                return Ok(None);
            }
            let Some(arguments) = resolve(checker, terms)? else {
                return Ok(None);
            };
            arguments
        };
        if mode == Mode::Minimal && !distinct_inputs(checker, parent, arguments, &applied.lifetimes)
        {
            return Ok(None);
        }
        let types = &mut checker.typed.types;
        let regional = child.application.has_regions(types)
            || parent.application.has_regions(types)
            || child.universals != 0
            || parent.universals != 0;
        let selection = Selection::new(
            parent.owner,
            arguments,
            types.region_lists.intern(&applied.lifetimes),
        );
        self.translated.clear();
        for (&argument, &parameter) in types
            .arguments
            .get(arguments)
            .iter()
            .zip(&checker.generics.parameters[checker.generics.range(parent.owner)])
        {
            if let Argument::Type(ty) = argument {
                let ty = ty.resolved_type()?;
                self.translated.extend(
                    proof::parameter_capabilities(parameter)
                        .filter(|&cap| !cap.holds(types, ty))
                        .map(|cap| {
                            Predicate::Capability(ty, cap, regions::CapabilityCause::Argument)
                        }),
                );
            }
        }
        if !regional
            && !projected
            && self.translated.is_empty()
            && checker.owner_predicates(parent.owner).is_empty()
            && checker.owner_predicates(child.owner).is_empty()
        {
            return Ok(Some(selection));
        }
        let parent_arguments = checker.typed.types.arguments.get(arguments).to_vec();
        let mut env = TypeEnvironment::new(
            checker,
            source,
            (parent.owner, child.application.subject),
            parent.owner,
            &applied.lifetimes,
            &parent_arguments,
        );
        // Header selection can leave a region equality for its caller to
        // prove. An edge must reconstruct the child header in its own scope.
        let translated = (regional || projected)
            .then(|| env.application(parent.application))
            .transpose()?;
        let count = env.checker.owner_predicates(parent.owner).len();
        for index in 0..count {
            let (_, predicate) = env.checker.owner_predicates(parent.owner)[index];
            self.translated.push(env.predicate(predicate)?);
        }
        if let Some(translated) = translated
            && !self.same_inputs(checker, source, child, translated)?
        {
            return Ok(None);
        }
        if mode == Mode::Minimal && !self.minimal_premises_hold(checker, source, child, &[])? {
            return Ok(None);
        }
        if !self.parent_premises_hold(checker, source, terms, child, assumptions_ready)? {
            return Ok(None);
        }
        Ok(Some(selection))
    }

    fn check_trait_impl(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        child: Implementation,
    ) -> Result<()> {
        use crate::names::source_bindings::Role;
        let application = child.application;
        let types = &checker.typed.types;
        let mut inputs = vec![(application.subject.into(), 0)];
        inputs.extend(
            types
                .arguments
                .get(application.arguments)
                .iter()
                .map(|&arg| (arg, 0)),
        );
        if !distinct_arguments(
            checker,
            inputs,
            types.region_lists.get(application.lifetimes),
            &Parameters::default(),
        ) {
            return Err(checker.error(source,
                "an always-applicable trait impl cannot repeat a parameter or specialize on a lifetime"));
        }

        // A concrete parent can supply predicates for ordinary specialization.
        // Here the only assumptions come from the input types themselves.
        self.translated.clear();
        let mut required = Vec::new();
        if !checker.graph.role(Role::Sized).is_some_and(|id| {
            checker
                .graph
                .policy_flag(id, SPECIALIZATION_TRAIT | UNSAFE_SPECIALIZATION_MARKER)
        }) {
            for parameter in &checker.generics.parameters[checker.generics.range(child.owner)] {
                if parameter.sized && matches!(parameter.kind, GenericKind::Type) {
                    required.push(Predicate::Capability(
                        checker.typed.definition_type(parameter.def)?,
                        regions::Capability::Sized,
                        regions::CapabilityCause::Argument,
                    ));
                }
            }
        }
        if !self.minimal_premises_hold(checker, source, child, &required)? {
            return Err(checker.error(
                source,
                "an always-applicable trait impl adds a conditional bound",
            ));
        }
        Ok(())
    }

    fn minimal_premises_hold(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        child: Implementation,
        required: &[Predicate],
    ) -> Result<bool> {
        let mut missing = required.iter().copied().chain(checker.owner_predicates(child.owner).iter().filter_map(|&(_, predicate)| {
            let permitted = self.translated.iter().any(|&found| same_premise(predicate, found))
                || matches!(predicate, Predicate::Trait(goal)
                    if checker.graph.policy_flag(goal.definition, SPECIALIZATION_TRAIT | UNSAFE_SPECIALIZATION_MARKER));
            (!permitted).then_some(predicate)
        }));
        let Some(first) = missing.next() else {
            return Ok(true);
        };
        let work = self.minimal.get_or_insert_with(Box::default);
        work.missing.clear();
        work.missing.push(first);
        work.missing.extend(missing);
        let types = &checker.typed.types;
        let inputs = types
            .arguments
            .get(child.application.arguments)
            .iter()
            .filter_map(|&argument| match argument {
                Argument::Type(ty) => ty.concrete(),
                Argument::Const(_) => None,
            });
        work.applications
            .start(std::iter::once(child.application.subject).chain(inputs));
        // A bound required to form one of the input types holds for every
        // well-formed application of this header.
        while let Some((ty, depth)) = work.applications.next(&checker.typed.types) {
            if depth != 0 {
                continue;
            }
            let Shape::Aggregate(def, nominal, ..) = checker.typed.types.get(ty) else {
                return Err(Missing("nominal input for specialization").into());
            };
            checker.require_nominal_predicates(def, nominal)?;
            for implied in checker.nominal_requirements(source, ty, true)? {
                work.missing
                    .retain(|&predicate| !same_premise(predicate, implied));
            }
            if work.missing.is_empty() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn same_inputs(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        child: Implementation,
        translated: Application,
    ) -> Result<bool> {
        if translated == child.application {
            return Ok(true);
        }
        let types = &checker.typed.types;
        if !translated.contains_projection(types)
            || translated.has_regions(types)
            || child.application.has_regions(types)
        {
            return Ok(false);
        }
        self.load_child_assumptions(checker, source, child.owner)?;
        self.solver.start_body();
        let normalized = self.solver.normalize_specialization_header(
            checker,
            source,
            &self.assumptions,
            translated,
        )?;
        Ok(normalized == Some(child.application))
    }

    fn load_child_assumptions(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        child: DefId,
    ) -> Result<()> {
        self.assumptions.clear();
        self.assumptions.extend_impl_header(checker, child, source)
    }

    fn parent_premises_hold(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        child: Implementation,
        mut assumptions_ready: bool,
    ) -> Result<bool> {
        let mut proving = false;
        for index in 0..self.translated.len() {
            let predicate = self.translated[index];
            if checker
                .owner_predicates(child.owner)
                .iter()
                .any(|&(_, found)| same_premise(predicate, found))
            {
                continue;
            }
            if !assumptions_ready {
                self.load_child_assumptions(checker, source, child.owner)?;
                assumptions_ready = true;
            }
            if matches!(predicate, Predicate::Trait(goal) if self.assumptions.contains(goal)) {
                continue;
            }
            if !proving {
                self.solver.start_body();
                self.regions.start(child.universals, 0, &[]);
                self.regions.forget_type_summaries();
                for &(site, predicate) in &self.assumptions.implied {
                    self.regions
                        .predicate(&checker.typed, predicate, true, site);
                }
                let inputs = checker
                    .typed
                    .associated
                    .header_inputs
                    .get(&child.owner)
                    .copied()
                    .unwrap_or(List::EMPTY);
                if inputs != List::EMPTY {
                    self.regions
                        .assume_input_formation(&checker.typed, inputs, source);
                }
                let written = checker.typed.types.lists.get(inputs);
                let subject = child.application.subject;
                if !written.contains(&subject) {
                    self.regions
                        .well_formed(&checker.typed, subject, true, source);
                }
                for &argument in checker
                    .typed
                    .types
                    .arguments
                    .get(child.application.arguments)
                {
                    if let Argument::Type(ty) = argument
                        && let Some(ty) = ty.concrete()
                        && !written.contains(&ty)
                    {
                        self.regions.well_formed(&checker.typed, ty, true, source);
                    }
                }
                proving = true;
            }
            if matches!(
                predicate,
                Predicate::Trait(_) | Predicate::ProjectionEq(..) | Predicate::ForAll(_)
            ) {
                if !self.solver.prove_type_requirement(
                    checker,
                    source,
                    terms,
                    &self.assumptions,
                    predicate,
                    &mut self.regions,
                )? {
                    return Ok(false);
                }
            } else {
                let predicate = self.solver.normalize_declaration_predicate(
                    checker,
                    source,
                    &self.assumptions,
                    predicate,
                    &mut self.regions,
                )?;
                self.regions
                    .predicate(&checker.typed, predicate, false, source);
            }
        }
        if !proving {
            return Ok(true);
        }
        Ok(self
            .regions
            .prove_capabilities(&checker.typed, checker.graph, source, [])
            .is_ok()
            && self.regions.outlives_satisfiable(checker.graph, source)?)
    }
}

#[derive(Default)]
struct Parameters {
    generic: HashSet<DefId>,
    regions: HashSet<u32>,
}

fn projection_outputs(checker: &Checker<'_>, parent: Implementation) -> Parameters {
    use regions::types::Walk;
    fn indices(regions: &[Region]) -> impl Iterator<Item = u32> + '_ {
        regions.iter().filter_map(|&region| match region {
            Region::Bound { depth: 0, index } => Some(index),
            _ => None,
        })
    }

    let mut determined = Parameters::default();
    let mut seen = Parameters::default();
    let mut all = Walk::default();
    let mut constraining = Walk::constraining();
    let crate_data = &checker.typed;
    let types = &crate_data.types;
    for &(_, predicate) in checker.owner_predicates(parent.owner) {
        let Predicate::ProjectionEq(left, right) = predicate else {
            continue;
        };
        if checker.projection_goal(left).1 == parent.application {
            continue;
        }
        // An output already mentioned as an input cannot determine itself.
        seen.generic.extend(types.generic_inputs(left));
        seen.regions
            .extend(indices(&all.summary(crate_data, left).free));
        determined
            .generic
            .extend(types.constraining_inputs(right).difference(&seen.generic));
        determined.regions.extend(
            indices(&constraining.summary(crate_data, right).free)
                .filter(|index| !seen.regions.contains(index)),
        );
        seen.generic.extend(types.generic_inputs(right));
        seen.regions
            .extend(indices(&all.summary(crate_data, right).free));
    }
    determined
}

fn distinct_inputs(
    checker: &Checker<'_>,
    parent: Implementation,
    arguments: List,
    lifetimes: &[Region],
) -> bool {
    if arguments == List::EMPTY && lifetimes.is_empty() {
        return true;
    }
    let types = &checker.typed.types;
    let determined = projection_outputs(checker, parent);
    let mut work = Vec::new();
    for (&argument, parameter) in types
        .arguments
        .get(arguments)
        .iter()
        .zip(&checker.generics.parameters[checker.generics.range(parent.owner)])
    {
        if !determined.generic.contains(&parameter.def) {
            work.push((argument, 0));
        }
    }
    distinct_arguments(checker, work, lifetimes, &determined)
}

fn distinct_arguments(
    checker: &Checker<'_>,
    mut work: Vec<(Argument, u32)>,
    lifetimes: &[Region],
    determined: &Parameters,
) -> bool {
    let types = &checker.typed.types;
    let mut parameters = Parameters::default();
    let mut add_region = |region, nesting| match region {
        Region::Bound { depth, index } if depth == nesting => parameters.regions.insert(index),
        Region::Bound { depth, .. } => depth < nesting,
        _ => false,
    };
    for (index, &region) in lifetimes.iter().enumerate() {
        let Ok(index) = u32::try_from(index) else {
            return false;
        };
        if !determined.regions.contains(&index) && !add_region(region, 0) {
            return false;
        }
    }
    let mut seen = HashSet::default();
    let mut regions = regions::types::Walk::default();
    while let Some((argument, depth)) = work.pop() {
        let Argument::Type(term) = argument else {
            if let Argument::Const(ConstArgument::Parameter(def)) = argument
                && !parameters.generic.insert(def)
            {
                return false;
            }
            continue;
        };
        let Some(ty) = term.concrete() else {
            return false;
        };
        if !seen.insert((ty, depth)) {
            if types.has_parameters(ty)
                || regions.any_free_region(
                    &checker.typed,
                    ty,
                    |region| matches!(region, Region::Bound { depth: outer, .. } if outer >= depth),
                )
            {
                return false;
            }
            continue;
        }
        match types.get(ty) {
            Shape::Primitive(_) | Shape::Never | Shape::Foreign(_) => {}
            Shape::Parameter(def, _) if parameters.generic.insert(def) => {}
            Shape::Tuple(fields) => {
                work.extend(types.lists.get(fields).iter().map(|&ty| (ty.into(), depth)));
            }
            Shape::Aggregate(_, _, lifetimes, args)
            | Shape::Opaque(_, _, lifetimes, args)
            | Shape::Item(_, _, args, lifetimes) => {
                if !types
                    .region_lists
                    .get(lifetimes)
                    .iter()
                    .all(|&r| add_region(r, depth))
                {
                    return false;
                }
                work.extend(types.arguments.get(args).iter().map(|&arg| (arg, depth)));
            }
            Shape::Projection(_, subject, lifetimes, args) => {
                let (family_regions, family_args) = types.arguments.family_arguments(args);
                if !types
                    .region_lists
                    .get(lifetimes)
                    .iter()
                    .chain(types.region_lists.get(family_regions))
                    .all(|&r| add_region(r, depth))
                {
                    return false;
                }
                work.push((subject.into(), depth));
                work.extend(
                    types
                        .arguments
                        .get(args)
                        .iter()
                        .chain(types.arguments.get(family_args))
                        .map(|&arg| (arg, depth)),
                );
            }
            Shape::Object(lifetime, bounds) if add_region(lifetime, depth) => {
                for &bound in types.object_bound_list(bounds) {
                    if let crate::names::types::store::ObjectBound::SelfOutlives(lifetime) = bound
                        && !add_region(lifetime, depth)
                    {
                        return false;
                    }
                    if let Some(inputs) = bound.inputs() {
                        let nesting = depth + u32::from(inputs.binders != 0);
                        if !types
                            .region_lists
                            .get(inputs.lifetimes)
                            .iter()
                            .all(|&r| add_region(r, nesting))
                        {
                            return false;
                        }
                        work.extend(
                            types
                                .arguments
                                .get(inputs.arguments)
                                .iter()
                                .map(|&arg| (arg, nesting)),
                        );
                        work.extend(bound.result().map(|ty| (ty.into(), nesting)));
                    }
                }
            }
            Shape::DependentArray(child, def) if parameters.generic.insert(def) => {
                work.push((child.into(), depth));
            }
            Shape::Array(child, _)
            | Shape::Slice(child)
            | Shape::Pointer(_, child)
            | Shape::Pattern(child, _) => work.push((child.into(), depth)),
            Shape::Reference(_, lifetime, child) if add_region(lifetime, depth) => {
                work.push((child.into(), depth));
            }
            Shape::Function {
                parameters, result, ..
            } => {
                work.extend(
                    types
                        .lists
                        .get(parameters)
                        .iter()
                        .map(|&ty| (ty.into(), depth + 1)),
                );
                work.push((result.into(), depth + 1));
            }
            _ => return false,
        }
    }
    true
}

fn same_premise(left: Predicate, right: Predicate) -> bool {
    match (left, right) {
        (Predicate::Capability(a, capability, _), Predicate::Capability(b, other, _)) => {
            a == b && capability == other
        }
        _ => left == right,
    }
}
