use super::super::generics::rebase_callable_goal;
use super::super::results::sibling_result_equation;
use super::proof::Elaboration;
use super::{
    Application, Assumptions, Checker, DefId, HashMap, HashSet, List, NameId, NominalApplications,
    Predicate, Result, Shape, Site, TypeEnvironment, TypeId, regions, results,
};
use std::collections::hash_map::Entry;

type ResultContractContext<'a> = (
    Option<(Site, &'a mut Elaboration)>,
    Option<&'a Assumptions>,
    Option<&'a mut ResultEquations>,
    ResultQuantifiers,
);

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResultQuantifiers {
    Retain,
    Local,
    Checked,
}

#[derive(Default)]
pub(in crate::names::types::declarations::traits) struct ResultEquations {
    pub(in crate::names::types::declarations::traits) equations: Vec<(Predicate, EquationOrigin)>,
    pub(in crate::names::types::declarations::traits) direct_only: bool,
    trace: Elaboration,
}

impl ResultEquations {
    fn record(&mut self, predicates: &[(Site, Predicate)], origin: EquationOrigin) {
        self.equations
            .extend(predicates.iter().filter_map(|&(_, predicate)| {
                matches!(predicate, Predicate::ProjectionEq(..)).then_some((predicate, origin))
            }));
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::names::types::declarations::traits) enum EquationOrigin {
    InheritedMember,
    Header,
    Member,
    Caller,
}

#[derive(Default)]
pub(in crate::names::types::declarations) struct HeaderResultInputs {
    indexed_traits: HashMap<DefId, std::ops::Range<usize>>,
    member_slots: HashMap<(DefId, NameId), usize>,
    members: Vec<RecursiveMember>,
    properties: Vec<Predicate>,
    requested: Vec<usize>,
    demands: super::header_inputs::MethodResultNames,
    indexed_properties: HashSet<Predicate>,
    seen_predicates: HashSet<Predicate>,
    seen_goals: HashSet<Application>,
    recursive: Option<RecursiveResultHeaders>,
    assumptions: Assumptions,
    trace: Elaboration,
}

struct RecursiveMember {
    name: NameId,
    edge: Application,
    properties: std::ops::Range<usize>,
}

impl HeaderResultInputs {
    pub(in crate::names::types::declarations) fn retain(
        &mut self,
        checker: &mut Checker<'_>,
        owner: DefId,
        inherited: Option<DefId>,
    ) -> Result<()> {
        if checker.typed.traits.results.is_none() {
            return Ok(());
        }
        self.seen_goals.clear();
        self.seen_predicates.clear();
        let identity = checker.typed.traits.identities.get(&owner).copied();
        let mut derived = Vec::new();
        let mut collected_demands = false;
        let mut collected_predicates = false;
        for index in 0..checker.owner_predicates(owner).len() {
            let (site, predicate) = checker.owner_predicates(owner)[index];
            let Predicate::Trait(goal) = predicate else {
                continue;
            };
            if !checker.typed.traits.schemas.contains_key(&goal.definition)
                || checker.has_erased_binder(site)
                || identity.is_some_and(|identity| {
                    results::result_predicate_member(&checker.typed.types, identity, predicate)
                        .is_some()
                })
                || !self.seen_goals.insert(goal)
            {
                continue;
            }
            let members = self.members(checker, goal.definition)?;
            if members.is_empty() {
                continue;
            }
            if !collected_demands {
                collected_demands = true;
                self.demands.collect(checker, owner, inherited);
                if self.demands.names.is_empty() {
                    break;
                }
            }
            self.requested.clear();
            if self.demands.names.len() < members.len() {
                self.requested.extend(
                    self.demands.names.iter().filter_map(|&name| {
                        self.member_slots.get(&(goal.definition, name)).copied()
                    }),
                );
                self.requested.sort_unstable();
            } else {
                self.requested.extend(
                    members.filter(|&slot| self.demands.names.contains(&self.members[slot].name)),
                );
            }
            if self.requested.is_empty() {
                continue;
            }
            if !collected_predicates {
                collected_predicates = true;
                self.seen_predicates
                    .extend(checker.owner_predicates(owner).iter().map(|&(_, p)| p));
                if let Some(known) = checker.typed.traits.elaborated.get(&owner) {
                    self.seen_predicates.extend(known.iter().map(|&(_, p)| p));
                }
            }
            let schema = checker.typed.traits.schemas[&goal.definition];
            let lifetimes = checker
                .typed
                .types
                .region_lists
                .get(goal.lifetimes)
                .to_vec();
            let arguments = checker.typed.types.arguments.get(goal.arguments).to_vec();
            let mut env = TypeEnvironment::new(
                checker,
                site,
                (schema.self_def, goal.subject),
                goal.definition,
                &lifetimes,
                &arguments,
            );
            // Publish only the result inputs used by method signatures.
            // Typed projection formation still checks each complete application.
            for &slot in &self.requested {
                let member = &self.members[slot];
                for &predicate in &self.properties[member.properties.clone()] {
                    env.checker.spend_trait_work(site)?;
                    let predicate = env.predicate(predicate)?;
                    if self.seen_predicates.insert(predicate) {
                        derived.push((site, predicate));
                    }
                }
                RecursiveResultHeaders::form(&mut self.recursive, &mut env, member.edge)?;
            }
        }
        if !derived.is_empty() {
            self.publish(checker, owner, derived)?;
        }
        Ok(())
    }

    fn publish(
        &mut self,
        checker: &mut Checker<'_>,
        owner: DefId,
        mut derived: Vec<(Site, Predicate)>,
    ) -> Result<()> {
        if let Some(retained) = checker.typed.traits.elaborated.get_mut(&owner) {
            retained.append(&mut derived);
        } else {
            // When the result facts are the first early publication, also
            // retain the owner's ordinary elaboration at this boundary.
            self.assumptions.clear();
            let source = checker.graph.def(owner).source_site()?;
            self.assumptions
                .extend_owner(checker, owner, source, Some(&mut self.trace))?;
            if !self.trace.derived.is_empty() {
                self.seen_predicates.clear();
                let result_count = derived.len();
                derived.append(&mut self.trace.derived);
                derived.rotate_left(result_count);
                derived.retain(|&(_, predicate)| self.seen_predicates.insert(predicate));
            }
            checker.typed.traits.elaborated.insert(owner, derived);
        }
        Ok(())
    }

    fn members(
        &mut self,
        checker: &mut Checker<'_>,
        definition: DefId,
    ) -> Result<std::ops::Range<usize>> {
        if let Some(range) = self.indexed_traits.get(&definition) {
            return Ok(range.clone());
        }
        checker.require_trait_environment(definition)?;
        let results = checker.typed.traits.results()?;
        let types = &checker.typed.types;
        let identity = checker.typed.traits.identities[&definition];
        let start = self.members.len();
        for &(site, predicate) in checker.owner_predicates(definition) {
            let Predicate::Trait(edge) = predicate else {
                continue;
            };
            if edge.definition != definition || checker.has_erased_binder(site) {
                continue;
            }
            let Shape::Projection(member, subject, lifetimes, arguments) = types.get(edge.subject)
            else {
                continue;
            };
            if subject != identity.subject
                || lifetimes != identity.lifetimes
                || arguments != identity.arguments
                || types.declaring_trait(member) != definition
            {
                continue;
            }
            let name = checker.graph.def(member).name;
            let key = (definition, name);
            let Entry::Vacant(slot) = self.member_slots.entry(key) else {
                continue;
            };
            slot.insert(self.members.len());
            let first = self.properties.len();
            // Duplicated written bounds remain in the declaration. Share
            // their instantiated consequences across its consuming headers.
            self.indexed_properties.clear();
            self.properties
                .extend(
                    results
                        .where_contract(member)
                        .iter()
                        .filter_map(|&(site, predicate)| {
                            (matches!(predicate, Predicate::Capability(..) | Predicate::Type(..))
                                && !checker.has_erased_binder(site)
                                && self.indexed_properties.insert(predicate))
                            .then_some(predicate)
                        }),
                );
            self.members.push(RecursiveMember {
                name,
                edge,
                properties: first..self.properties.len(),
            });
        }
        let range = start..self.members.len();
        self.indexed_traits.insert(definition, range.clone());
        Ok(range)
    }
}

#[derive(Default)]
pub(in crate::names::types::declarations::traits) struct RecursiveResultHeaders {
    members: HashMap<DefId, std::ops::Range<usize>>,
    operands: Vec<TypeId>,
    seen: HashSet<TypeId>,
}

impl RecursiveResultHeaders {
    pub(in crate::names::types::declarations::traits) fn form(
        cache: &mut Option<Self>,
        env: &mut TypeEnvironment<'_, '_, '_>,
        edge: Application,
    ) -> Result<()> {
        let identity = env.checker.typed.traits.identities[&env.definition];
        let Some(member) = results::result_predicate_member(
            &env.checker.typed.types,
            identity,
            Predicate::Trait(edge),
        ) else {
            return Ok(());
        };
        let child = env.application(edge)?;
        let types = &env.checker.typed.types;
        let lifetimes = types.region_lists.get(child.lifetimes).to_vec();
        let arguments = types.arguments.get(child.arguments).to_vec();
        let mut recursive = TypeEnvironment::new(
            env.checker,
            env.source,
            (env.self_type.0, child.subject),
            child.definition,
            &lifetimes,
            &arguments,
        );
        let count = recursive
            .checker
            .typed
            .traits
            .results()?
            .where_contract(member)
            .len();
        if count <= 2 {
            // A single recursive predicate, optionally with an equality or
            // capability, can be visited directly without a scratch index.
            for index in 0..count {
                let (site, predicate) = recursive
                    .checker
                    .typed
                    .traits
                    .results()?
                    .where_contract(member)[index];
                if matches!(predicate, Predicate::ProjectionEq(..) | Predicate::Trait(_))
                    && !recursive.checker.has_erased_binder(site)
                {
                    recursive.checker.spend_trait_work(recursive.source)?;
                    recursive.predicate(predicate)?;
                }
            }
            return Ok(());
        }
        let cache = cache.get_or_insert_with(Self::default);
        let range = match cache.members.entry(member) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let start = cache.operands.len();
                cache.seen.clear();
                let results = recursive.checker.typed.traits.results()?;
                let types = &recursive.checker.typed.types;
                let mut record = |ty| {
                    if cache.seen.insert(ty) {
                        cache.operands.push(ty);
                    }
                };
                for &(site, predicate) in results.where_contract(member) {
                    if recursive.checker.has_erased_binder(site) {
                        continue;
                    }
                    match predicate {
                        Predicate::ProjectionEq(left, right) => {
                            record(left);
                            record(right);
                        }
                        Predicate::Trait(application) => {
                            record(application.subject);
                            for ty in types.arguments.resolved_types(application.arguments) {
                                record(ty?);
                            }
                        }
                        _ => {}
                    }
                }
                entry.insert(start..cache.operands.len())
            }
        };
        // Retain only the types formed in this child scope. The normal result
        // worklist proves each application with its complete arguments.
        for &ty in &cache.operands[range.clone()] {
            recursive.checker.spend_trait_work(recursive.source)?;
            recursive.ty(ty)?;
        }
        Ok(())
    }
}

impl Assumptions {
    pub(in crate::names::types) fn extend_discard_contracts(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        root: TypeId,
        caller: &Self,
    ) -> Result<()> {
        self.elaborate_projection_contracts(
            checker,
            source,
            [root],
            0,
            (None, Some(caller), None, None),
        )
    }

    pub(in crate::names::types) fn extend_projection_contracts(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        root: TypeId,
    ) -> Result<()> {
        self.elaborate_projection_contracts(checker, source, [root], 0, (None, None, None, None))
    }

    pub(in crate::names::types::declarations::traits) fn elaborate_projection_contracts(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        roots: impl IntoIterator<Item = TypeId>,
        start_depth: u32,
        scope: (
            Option<&mut Elaboration>,
            Option<&Self>,
            Option<&mut ResultEquations>,
            Option<TypeId>,
        ),
    ) -> Result<()> {
        self.elaborate_contracts(checker, source, roots, (start_depth, false), scope)
    }

    pub(in crate::names::types) fn extend_storage_projection_contracts(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        roots: impl IntoIterator<Item = TypeId>,
    ) -> Result<()> {
        self.elaborate_contracts(checker, source, roots, (0, true), (None, None, None, None))
    }

    fn elaborate_contracts(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        roots: impl IntoIterator<Item = TypeId>,
        (start_depth, storage): (u32, bool),
        (mut trace, inherited, mut result_equations, checked_receiver): (
            Option<&mut Elaboration>,
            Option<&Self>,
            Option<&mut ResultEquations>,
            Option<TypeId>,
        ),
    ) -> Result<()> {
        let Some(results) = &checker.typed.traits.results else {
            return Ok(());
        };
        let preparing_headers = checker.header_readiness.is_some();
        if !preparing_headers && !results.has_explicit_contracts() {
            return Ok(());
        }
        let mut walk = NominalApplications::default();
        let mut rebase = regions::substitute::Substituter::default();
        let mut requests = Vec::new();
        walk.start_at_depth(roots, start_depth);
        while let Some((ty, nesting)) = if storage {
            walk.next_storage_projection(&checker.typed)
        } else {
            walk.next_projection(&checker.typed.types)
        } {
            let Shape::Projection(member, ..) = checker.typed.types.get(ty) else {
                unreachable!();
            };
            if preparing_headers
                || !results.written_contract(member).is_empty()
                || !results.where_contract(member).is_empty()
            {
                requests.push((ty, nesting));
            }
        }
        // Interned children precede their parents. This order supplies only
        // the result bounds needed by the written type graph, including when
        // a trait's result recursively implements the same trait.
        requests.sort_unstable_by_key(|&(ty, nesting)| (ty.index(), nesting));
        let count = requests.len();
        for (index, (ty, nesting)) in requests.into_iter().enumerate() {
            let (member, goal) = checker.projection_goal(ty);
            if index + 1 == count
                && result_equations
                    .as_ref()
                    .is_some_and(|capture| capture.direct_only)
                && self
                    .equation_result(&checker.typed.types, ty)
                    .is_some_and(|ty| !checker.typed.types.contains_projection(ty))
                && matches!(checker.typed.types.get(goal.subject),
                    Shape::Projection(parent, _, lifetimes, arguments)
                        if parent == member && (lifetimes, arguments) == (goal.lifetimes, goal.arguments))
                && checker
                    .typed
                    .traits
                    .results()?
                    .where_contract(member)
                    .is_empty()
            {
                // The terminal recursive demand already has an equation.
                // Expanding the member again would only grow the chain.
                break;
            }
            if let Some(goal) = rebase_callable_goal(
                &mut checker.typed.types,
                &mut rebase,
                goal,
                nesting.saturating_sub(1),
            ) {
                if matches!(checker.typed.types.get(goal.subject), Shape::Opaque(..))
                    && !self.has_opaque_contract(goal.subject)
                {
                    self.extend_opaque_contract(checker, source, goal.subject)?;
                }
                let trace = trace.as_deref_mut().and_then(|trace| {
                    let premise = *trace.sources.get(&goal)?;
                    Some((premise, trace))
                });
                self.apply_result_contract(
                    checker,
                    source,
                    member,
                    goal,
                    (
                        trace,
                        inherited,
                        result_equations.as_deref_mut(),
                        if Some(ty) == checked_receiver {
                            ResultQuantifiers::Checked
                        } else {
                            ResultQuantifiers::Retain
                        },
                    ),
                )?;
            }
        }
        Ok(())
    }

    pub(in crate::names::types) fn extend_result_contract(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        member: DefId,
        goal: Application,
    ) -> Result<bool> {
        self.apply_result_contract(
            checker,
            source,
            member,
            goal,
            (None, None, None, ResultQuantifiers::Retain),
        )
    }

    pub(in crate::names::types) fn extend_local_result_contract(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        member: DefId,
        goal: Application,
    ) -> Result<bool> {
        let quantifiers = if checker.inspect_generics {
            ResultQuantifiers::Local
        } else {
            ResultQuantifiers::Retain
        };
        self.apply_result_contract(
            checker,
            source,
            member,
            goal,
            (None, None, None, quantifiers),
        )
    }

    pub(super) fn extend_checked_result_contract(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        member: DefId,
        goal: Application,
    ) -> Result<bool> {
        self.apply_result_contract(
            checker,
            source,
            member,
            goal,
            (None, None, None, ResultQuantifiers::Checked),
        )
    }

    fn apply_result_contract(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        member: DefId,
        goal: Application,
        (trace, inherited, mut result_equations, quantifiers): ResultContractContext<'_>,
    ) -> Result<bool> {
        // A family has its own application prerequisites and argument
        // identity. This entry point has only the enclosing trait premise.
        if checker.family(member).is_some() {
            return Ok(false);
        }
        if !self.contains(goal)
            && !inherited.is_some_and(|caller| caller.contains(goal))
            && !checker.is_discriminant_application(goal)
            && !checker.is_pointee_application(goal)
            && !self.proves_quantified_parent(checker, source, goal, None)?
            && !match inherited {
                Some(caller) => caller.proves_quantified_parent(checker, source, goal, None)?,
                None => false,
            }
        {
            return Ok(false);
        }
        if checker.header_readiness.is_some() {
            checker.require_written_result_contract(member)?;
        }
        let results = checker.typed.traits.results()?;
        let written = results.written_contract(member);
        let where_clause = results.where_contract(member);
        if (written.is_empty() && where_clause.is_empty())
            || !self
                .result_contracts
                .get_or_insert_with(Box::default)
                .applied
                .insert((member, goal))
        {
            return Ok(false);
        }
        if self.redundant_recursive_result(checker, member, goal) {
            return Ok(false);
        }
        let mut applied: Vec<_> = written
            .iter()
            .copied()
            .chain(results.proof_where_contract(member))
            .collect();
        let written_count = written.len();
        if checker.inspect_generics && !checker.typed.traits.elaborated.contains_key(&member)
            && let Some(equations) = result_equations.as_mut()
            && equations.direct_only
            && written.iter().any(|&(_, predicate)| {
                matches!(predicate, Predicate::Trait(parent) if checker.owner_predicates(parent.definition).iter()
                    .any(|&(_, predicate)| matches!(predicate, Predicate::ForAll(id)
                        if matches!(checker.typed.quantified(id).predicate, Predicate::ProjectionEq(..)))))
            })
        {
            // Publish the member's inherited quantified equations before
            // forming the specialized receiver of this signature's proof.
            checker.retain_formal_member_contract(
                member, &applied[..written_count], &mut equations.trace,
            )?;
        }
        let (separator, deferred) = Self::instantiate_result_contract(
            checker,
            source,
            goal,
            &mut applied,
            written_count,
            (self, quantifiers),
        )?;
        if let Some(equations) = result_equations {
            let (written, where_clause) = applied.split_at(separator);
            if equations.direct_only {
                equations.record(written, EquationOrigin::Member);
                self.extend_result_predicates(checker, source, &applied, inherited.is_some())?;
                return Ok(!applied.is_empty());
            }
            let inherited = self.capture_result_equations(
                checker,
                source,
                written,
                equations,
                (
                    EquationOrigin::Member,
                    Some(EquationOrigin::InheritedMember),
                ),
            )?;
            if inherited && !checker.typed.traits.elaborated.contains_key(&member) {
                // Publish the formal inherited contract when a declaration first
                // uses one of its equations. The applied proof uses the caller's inputs.
                let written = checker
                    .typed
                    .traits
                    .results()?
                    .written_contract(member)
                    .to_vec();
                checker.retain_formal_member_contract(member, &written, &mut equations.trace)?;
            }
            self.capture_result_equations(
                checker,
                source,
                where_clause,
                equations,
                (EquationOrigin::Header, None),
            )?;
        } else if let Some((premise, trace)) = trace.filter(|_| separator < applied.len()) {
            let (written, where_clause) = applied.split_at(separator);
            self.extend_result_predicates(checker, source, written, false)?;
            let derived = self.derived.len();
            self.retain_result_properties(where_clause);
            let mut inherited = Elaboration::default();
            self.extend_equation_trace(checker, source, where_clause, &mut inherited)?;
            // The member owns both its explicit bounds and their consequences.
            // The enclosing trait owns the where-clause result contract.
            for &predicate in &self.derived[derived..] {
                trace.record(premise, predicate);
            }
            for &(_, predicate) in where_clause.iter().chain(&inherited.derived) {
                if matches!(predicate, Predicate::ProjectionEq(..)) {
                    trace.record(premise, predicate);
                } else if checker.inspect_generics
                    && let Predicate::ForAll(id) = predicate
                    && matches!(
                        checker.typed.quantified(id).predicate,
                        Predicate::ProjectionEq(..)
                    )
                {
                    trace.record_quantified_parent(premise, id);
                }
            }
        } else {
            self.extend_result_predicates(checker, source, &applied, inherited.is_some())?;
        }
        Ok(!applied.is_empty() || deferred)
    }

    fn capture_result_equations(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        predicates: &[(Site, Predicate)],
        capture: &mut ResultEquations,
        (direct, inherited): (EquationOrigin, Option<EquationOrigin>),
    ) -> Result<bool> {
        if predicates.is_empty() {
            return Ok(false);
        }
        capture.record(predicates, direct);
        let Some(inherited) = inherited else {
            self.extend_result_predicates(checker, source, predicates, false)?;
            return Ok(false);
        };
        self.retain_result_properties(predicates);
        self.extend_equation_trace(checker, source, predicates, &mut capture.trace)?;
        let start = capture.equations.len();
        capture.equations.extend(
            capture
                .trace
                .derived
                .iter()
                .map(|&(_, predicate)| (predicate, inherited)),
        );
        Ok(start != capture.equations.len())
    }

    fn extend_result_predicates(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        predicates: &[(Site, Predicate)],
        discard: bool,
    ) -> Result<()> {
        self.retain_result_properties(predicates);
        self.expand_result_predicates(checker, source, predicates, discard)
    }

    fn retain_result_properties(&mut self, predicates: &[(Site, Predicate)]) {
        self.derived
            .extend(predicates.iter().filter_map(|&(_, predicate)| {
                matches!(predicate, Predicate::Capability(..) | Predicate::Type(..))
                    .then_some(predicate)
            }));
    }

    pub(in crate::names::types::declarations::traits) fn projection_result_facts(
        &self,
        checker: &mut Checker<'_>,
        source: Site,
        ty: TypeId,
    ) -> Result<Option<Self>> {
        if matches!(checker.typed.types.get(ty), Shape::Opaque(..)) {
            if self.has_opaque_contract(ty) {
                return Ok(None);
            }
            let predicates = checker.opaque_predicates(source, ty, ty)?;
            if predicates.is_empty() {
                return Ok(None);
            }
            let mut facts = Self::default();
            facts.extend_predicates(checker, source, &predicates)?;
            return Ok(Some(facts));
        }
        let Shape::Projection(..) = checker.typed.types.get(ty) else {
            return Ok(None);
        };
        let (member, goal) = checker.projection_goal(ty);
        if checker.family(member).is_some()
            || self
                .result_contracts
                .as_ref()
                .is_some_and(|done| done.applied.contains(&(member, goal)))
        {
            return Ok(None);
        }
        if !self.contains(goal)
            && !checker.is_discriminant_application(goal)
            && !checker.is_pointee_application(goal)
            && !self.proves_quantified_parent(checker, source, goal, None)?
        {
            if !matches!(checker.typed.types.get(goal.subject), Shape::Opaque(..)) {
                return Ok(None);
            }
            let mut facts = Self::default();
            facts.extend_opaque_contract(checker, source, goal.subject)?;
            if !facts.contains(goal) {
                return Ok(None);
            }
            facts.extend_result_contract(checker, source, member, goal)?;
            return Ok(Some(facts));
        }
        Self::member_result_facts(checker, source, member, goal)
    }

    /// Instantiates a non-family member's result contract under its parent
    /// application, which the caller has established.
    pub(in crate::names::types::declarations::traits) fn member_result_facts(
        checker: &mut Checker<'_>,
        source: Site,
        member: DefId,
        goal: Application,
    ) -> Result<Option<Self>> {
        if checker.header_readiness.is_some() {
            checker.require_written_result_contract(member)?;
        }
        // A candidate may demand a result absent from the written graph.
        // Elaborate that member under its exact caller premise.
        let results = checker.typed.traits.results()?;
        let mut predicates: Vec<_> = results
            .written_contract(member)
            .iter()
            .copied()
            .chain(results.proof_where_contract(member))
            .collect();
        if predicates.is_empty() {
            return Ok(None);
        }
        let mut facts = Self::default();
        Self::instantiate_result_contract(
            checker,
            source,
            goal,
            &mut predicates,
            0,
            (&mut facts, ResultQuantifiers::Retain),
        )?;
        facts.extend_predicates(checker, source, &predicates)?;
        Ok(Some(facts))
    }

    fn instantiate_result_contract(
        checker: &mut Checker<'_>,
        source: Site,
        goal: Application,
        predicates: &mut Vec<(Site, Predicate)>,
        written: usize,
        (assumptions, quantifiers): (&mut Assumptions, ResultQuantifiers),
    ) -> Result<(usize, bool)> {
        let schema = checker.typed.traits.schemas[&goal.definition];
        let lifetimes = checker
            .typed
            .types
            .region_lists
            .get(goal.lifetimes)
            .to_vec();
        let arguments = checker.typed.types.arguments.get(goal.arguments).to_vec();
        let mut env = TypeEnvironment::new(
            checker,
            source,
            (schema.self_def, goal.subject),
            goal.definition,
            &lifetimes,
            &arguments,
        );
        let mut separator = 0;
        let mut kept = 0;
        let mut deferred = false;
        for index in 0..predicates.len() {
            let (site, predicate) = predicates[index];
            let predicate = match predicate {
                Predicate::ProjectionEq(..) if env.checker.has_erased_binder(site) => continue,
                Predicate::ForAll(id)
                    if quantifiers == ResultQuantifiers::Local
                        && matches!(
                            env.checker.typed.quantified(id).predicate,
                            Predicate::Trait(..)
                        ) =>
                {
                    // Local annotations can use a result without opening
                    // any of its universally quantified trait premises.
                    let clause = env.quantified_clause(id)?;
                    assumptions.insert_local_quantified(&env.checker.typed, clause);
                    deferred = true;
                    continue;
                }
                Predicate::ForAll(id)
                    if quantifiers == ResultQuantifiers::Checked
                        && matches!(
                            env.checker.typed.quantified(id).predicate,
                            Predicate::Trait(..) | Predicate::ProjectionEq(..)
                        ) =>
                {
                    // The signature owns the captured proof. Formation can
                    // use its premises without publishing another opening.
                    let clause = env.quantified_clause(id)?;
                    assumptions.insert_scoped_quantified(&env.checker.typed.types, clause);
                    deferred = true;
                    continue;
                }
                Predicate::ProjectionEq(left, right)
                    if env.checker.inspect_generics
                        && env.defer_result_argument(assumptions, left, right)? =>
                {
                    deferred = true;
                    continue;
                }
                Predicate::ProjectionEq(left, right)
                    if env.checker.inspect_traits
                        && sibling_result_equation(&env.checker.typed.types, left, right) =>
                {
                    // Form the sibling of the nested receiver before
                    // substituting the projection that consumes it.
                    let right = env.ty(right)?;
                    Predicate::ProjectionEq(env.ty(left)?, right)
                }
                Predicate::Trait(mut required)
                    if env.checker.inspect_traits
                        && required.lifetimes == List::EMPTY
                        && required.arguments == List::EMPTY
                        && let Shape::Projection(member, subject, lifetimes, arguments) =
                            env.checker.typed.types.get(required.subject)
                        && (subject, lifetimes, arguments) == {
                            let identity = env.checker.typed.traits.identities[&goal.definition];
                            (identity.subject, identity.lifetimes, identity.arguments)
                        }
                        && let Some(applied) =
                            env.checker.typed.types.find_shape(goal.projection(member)) =>
                {
                    required.subject = applied;
                    Predicate::Trait(required)
                }
                predicate => env.predicate(predicate)?,
            };
            predicates[kept] = (source, predicate);
            kept += 1;
            separator += usize::from(index < written);
        }
        predicates.truncate(kept);
        Ok((separator, deferred))
    }
}

impl Assumptions {
    fn redundant_recursive_result(
        &self,
        checker: &Checker<'_>,
        member: DefId,
        goal: Application,
    ) -> bool {
        if !self.has_equations() {
            return false;
        }
        let types = &checker.typed.types;
        let Shape::Projection(prerequisite, subject, lifetimes, arguments) =
            types.get(goal.subject)
        else {
            return false;
        };
        if prerequisite != member
            || (lifetimes, arguments) != (goal.lifetimes, goal.arguments)
            || !self.result_contracts.as_ref().is_some_and(|contracts| {
                contracts
                    .applied
                    .contains(&(member, Application { subject, ..goal }))
            })
        {
            return false;
        }
        let Some(results) = &checker.typed.traits.results else {
            return false;
        };
        let Some(equation) = checker.recursive_member_equation(member) else {
            return false;
        };
        let identity = checker.typed.traits.identities[&goal.definition];
        let Some(formal) = checker.typed.definitions[member.index()] else {
            return false;
        };
        if !results.where_contract(member).is_empty()
            || !results
                .written_contract(member)
                .iter()
                .all(|&(_, predicate)| match predicate {
                    Predicate::Trait(bound) => {
                        bound
                            == Application {
                                subject: formal,
                                ..identity
                            }
                    }
                    Predicate::ProjectionEq(..) => predicate == equation,
                    Predicate::Type(ty, _) | Predicate::Capability(ty, ..) => ty == formal,
                    _ => false,
                })
        {
            return false;
        }
        // The prior application has established the same contract for the
        // same result. Applying it again can only grow the projection chain.
        let shape = Shape::Projection(member, goal.subject, lifetimes, arguments);
        types
            .find_shape(shape)
            .and_then(|result| self.equation_result(types, result))
            == Some(goal.subject)
    }
}

impl TypeEnvironment<'_, '_, '_> {
    fn defer_result_argument(
        &mut self,
        assumptions: &mut Assumptions,
        left: TypeId,
        right: TypeId,
    ) -> Result<bool> {
        let types = &self.checker.typed.types;
        let Shape::Projection(member, receiver, List::EMPTY, List::EMPTY) = types.get(left) else {
            return Ok(false);
        };
        if !matches!(types.get(receiver), Shape::Projection(..))
            || self.checker.family(member).is_some()
            || types.contains_projection(right)
            || !self
                .checker
                .typed
                .traits
                .supertrait_result_arguments
                .as_ref()
                .is_some_and(|members| members.contains(&member))
        {
            return Ok(false);
        }
        // The inherited application can substitute this argument directly.
        // Keep its equation by member and receiver until a type use needs it.
        let subject = self.ty(receiver)?;
        let types = &self.checker.typed.types;
        let applied = Shape::Projection(member, subject, List::EMPTY, List::EMPTY);
        if types.has_regions(subject) || types.find_shape(applied).is_some() {
            return Ok(false);
        }
        let right = self.ty(right)?;
        let types = &self.checker.typed.types;
        if types.has_regions(right) || types.contains_projection(right) {
            return Ok(false);
        }
        assumptions.record_result_argument((member, subject), right);
        Ok(true)
    }
}

impl Checker<'_> {
    pub(in crate::names::types::declarations::traits) fn retain_formal_member_contract(
        &mut self,
        member: DefId,
        written: &[(Site, Predicate)],
        trace: &mut Elaboration,
    ) -> Result<()> {
        let mut assumptions = self
            .typed
            .traits
            .results_mut()?
            .projections
            .member_assumptions
            .take()
            .unwrap_or_default();
        assumptions.clear();
        let source = self.graph.def(member).source_site()?;
        let result = assumptions.extend_member(self, member, source, written, trace);
        self.typed
            .traits
            .results_mut()?
            .projections
            .member_assumptions = Some(assumptions);
        result
    }

    pub(in crate::names::types::declarations::traits) fn recursive_member_equation(
        &self,
        member: DefId,
    ) -> Option<Predicate> {
        let types = &self.typed.types;
        let identity = self.typed.traits.identities[&types.declaring_trait(member)];
        self.typed.traits.results.as_ref()?.written_contract(member).iter().find_map(|&(site, predicate)| {
            let Predicate::ProjectionEq(left, right) = predicate else { return None };
            (types.is_formal_projection(member, right) && !self.has_erased_binder(site)
                && matches!(types.get(left), Shape::Projection(projected, subject, lifetimes, arguments)
                    if projected == member && subject == right
                        && (lifetimes, arguments) == (identity.lifetimes, identity.arguments)))
                .then_some(predicate)
        })
    }
}
