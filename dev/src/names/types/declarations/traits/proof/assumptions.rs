use super::{
    Application, Argument, Checker, DefId, HashMap, HashSet, List, Missing, Predicate, Region,
    Result, Shape, Site, TypeEnvironment, TypeId, TypedCrate, Types, VecDeque, projections,
    quantified, regions, results,
};
use crate::on_demand::OnDemand;

type ArgumentEquations = HashMap<(DefId, TypeId), Option<TypeId>>;

#[derive(Default)]
pub(super) struct OrdinaryEquations {
    pub(super) map: HashMap<TypeId, Option<TypeId>>,
    pub(super) ambiguous: Vec<(TypeId, TypeId)>,
}

impl OrdinaryEquations {
    fn clear(&mut self) {
        self.map.clear();
        self.ambiguous.clear();
    }
}

#[derive(Default)]
pub(in crate::names::types) struct Assumptions {
    pub(in crate::names::types) source_body: bool,
    pub(in crate::names::types) feature_owner: Option<DefId>,
    pub(super) applications: HashMap<DefId, Vec<Application>>,
    pub(super) subjects: HashMap<TypeId, Vec<Application>>,
    pub(super) self_view: Option<(TypeId, TypeId)>,
    pub(super) opaque_contracts: Option<Box<HashSet<TypeId>>>,
    object_contracts: Option<Box<HashSet<TypeId>>>,
    pub(super) seen: HashSet<Application>,
    pub(in crate::names::types::declarations::traits) result_contracts:
        Option<Box<ResultContracts>>,
    pub(super) equations: Option<Box<OrdinaryEquations>>,
    pub(super) conflicting_equations: OnDemand<Vec<(TypeId, TypeId, bool)>>,
    pub(in crate::names::types::declarations::traits) quantified: Option<Box<quantified::Premises>>,
    pub(super) quantified_outlives: std::cell::OnceCell<Box<HashSet<regions::quantified::Id>>>,
    pub(in crate::names::types) implied: Vec<(Site, Predicate)>,
    pub(in crate::names::types) derived: Vec<Predicate>,
    normalized: NormalizedPremises,
}

// Like rustc's normalized parameter environment, an indexed premise with a
// projected input is replaced by its spelling under the environment's own
// equalities. Premises the equations have not rewritten wait for later ones.
#[derive(Default)]
struct NormalizedPremises {
    pending: Vec<Application>,
    rigid: Vec<Application>,
    rigid_equations: usize,
    // A rewritten subject is not a written bound on that type: associated
    // type shorthand still sees only the declared spelling.
    subjects: Option<Box<HashSet<Application>>>,
}

#[derive(Default)]
pub(in crate::names::types::declarations::traits) struct ResultContracts {
    pub(in crate::names::types::declarations::traits) applied: HashSet<(DefId, Application)>,
    // Argument-bearing projection premises added by member contracts.
    pub(super) projected_premises: Option<Box<HashSet<Application>>>,
    // Region-free ordinary member applications needed by a supertrait.
    // An equation alone does not require a TypeId for its left side.
    pub(super) argument_equations: Option<Box<ArgumentEquations>>,
}

#[derive(Default)]
pub(in crate::names::types::declarations::traits) struct Elaboration {
    known: HashSet<Predicate>,
    scope: ElaborationScope,
    pub(in crate::names::types::declarations::traits) sources: HashMap<Application, Site>,
    pub(in crate::names::types::declarations::traits) derived: Vec<(Site, Predicate)>,
    pub(in crate::names::types::declarations::traits) quantified_parents:
        Vec<regions::quantified::Id>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ElaborationScope {
    #[default]
    Plain,
    Signature,
    Header,
    Equations,
    ResultTrait,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ElaborationOrder {
    Proof,
    ImplHeader,
    ResultProof,
    ResultDiscard,
}

#[derive(Default)]
struct CertifiedInputs {
    lists: HashMap<(List, u32), Option<List>>,
    arguments: Vec<Argument>,
}

impl CertifiedInputs {
    fn resolve(
        &mut self,
        assumptions: &Assumptions,
        checker: &mut Checker<'_>,
        source: Site,
        arguments: List,
        nesting: u32,
    ) -> Result<Option<List>> {
        let key = (arguments, nesting);
        if let Some(&resolved) = self.lists.get(&key) {
            return Ok(resolved);
        }
        self.arguments.clear();
        let count = checker.typed.types.arguments.get(arguments).len();
        for index in 0..count {
            let types = &checker.typed.types;
            let argument = types.arguments.get(arguments)[index];
            let resolved = if let Argument::Type(ty) = argument
                && types.contains_projection(ty.resolved_type()?)
            {
                let mut root = [ty.resolved_type()?];
                assumptions.normalize_equations(checker, source, &mut root, nesting)?;
                if checker.typed.types.contains_projection(root[0]) {
                    self.lists.insert(key, None);
                    return Ok(None);
                }
                root[0].into()
            } else {
                argument
            };
            self.arguments.push(resolved);
        }
        let resolved = checker.typed.types.arguments.intern(&self.arguments);
        self.lists.insert(key, Some(resolved));
        Ok(Some(resolved))
    }
}

impl Elaboration {
    fn reset(&mut self, predicates: &[(Site, Predicate)], scope: ElaborationScope) {
        self.known.clear();
        self.sources.clear();
        self.derived.clear();
        self.quantified_parents.clear();
        self.scope = scope;
        self.known.extend(
            predicates
                .iter()
                .filter_map(|&(_, predicate)| scope.accepts(predicate).then_some(predicate)),
        );
    }

    pub(in crate::names::types::declarations::traits) fn record(
        &mut self,
        source: Site,
        predicate: Predicate,
    ) {
        if self.scope.accepts(predicate) && self.known.insert(predicate) {
            self.derived.push((source, predicate));
        }
    }

    pub(in crate::names::types::declarations::traits) fn record_quantified_parent(
        &mut self,
        source: Site,
        id: regions::quantified::Id,
    ) {
        let first = self.derived.len();
        self.record(source, Predicate::ForAll(id));
        if self.derived.len() != first {
            self.quantified_parents.push(id);
        }
    }
}

impl ElaborationScope {
    fn accepts(self, predicate: Predicate) -> bool {
        match self {
            Self::Equations => matches!(predicate, Predicate::ProjectionEq(..)),
            Self::ResultTrait => matches!(predicate, Predicate::Trait(..) | Predicate::Type(..)),
            _ => true,
        }
    }
}

pub(super) fn projection_arguments_on_result(types: &Types, goal: Application) -> bool {
    goal.arguments != List::EMPTY
        && types.contains_projection(goal.subject)
        && types.arguments.get(goal.arguments).iter().any(
            |argument| matches!(argument, Argument::Type(ty) if ty.may_contain_projection(types)),
        )
}

pub(super) fn forwards_projected_inputs(
    types: &Types,
    premise: Application,
    parent: Application,
) -> bool {
    parent.subject == premise.subject
        && types
            .arguments
            .get(parent.arguments)
            .iter()
            .all(|&argument| match argument {
                Argument::Type(ty) => {
                    ty.concrete()
                        .is_some_and(|ty| ty == premise.subject || !types.contains_projection(ty))
                        || types.arguments.get(premise.arguments).contains(&argument)
                }
                Argument::Const(_) => true,
            })
}

pub(in crate::names::types::declarations::traits) fn projected_trait_premise(
    typed: &TypedCrate,
    predicate: Predicate,
) -> bool {
    let predicate = if let Predicate::ForAll(id) = predicate {
        typed.quantified(id).predicate
    } else {
        predicate
    };
    matches!(predicate, Predicate::Trait(goal) if typed.types.contains_projection(goal.subject))
}

impl Assumptions {
    // Separate opaque calls can imply the same trait at different
    // lifetimes. If two premises match a fully specified nominal type,
    // let an implementation prove the goal without choosing a borrow.
    pub(super) fn try_concrete_impl(
        &self,
        checker: &Checker<'_>,
        goal: &super::Goal,
        key: Option<Application>,
    ) -> bool {
        let types = &checker.typed.types;
        checker.for_lowir
            && !goal.assumption_only
            && self.opaque_contracts.is_some()
            && key.is_some_and(|app| {
                matches!(types.get(app.subject), Shape::Aggregate(..))
                    && app.has_regions(types)
                    && !app.contains_projection(types)
                    && app.has_concrete_inputs(types)
            })
    }

    pub(in crate::names::types) fn clear(&mut self) {
        self.source_body = false;
        self.feature_owner = None;
        self.applications.clear();
        self.subjects.clear();
        self.self_view = None;
        if let Some(contracts) = &mut self.opaque_contracts {
            contracts.clear();
        }
        if let Some(contracts) = &mut self.object_contracts {
            contracts.clear();
        }
        self.seen.clear();
        self.implied.clear();
        self.quantified_outlives.take();
        self.derived.clear();
        self.normalized.pending.clear();
        self.normalized.rigid.clear();
        self.normalized.rigid_equations = 0;
        if let Some(subjects) = &mut self.normalized.subjects {
            subjects.clear();
        }
        if let Some(contracts) = &mut self.result_contracts {
            contracts.applied.clear();
            if let Some(premises) = &mut contracts.projected_premises {
                premises.clear();
            }
            if let Some(equations) = &mut contracts.argument_equations {
                equations.clear();
            }
        }
        if let Some(equations) = &mut self.equations {
            equations.clear();
        }
        if let Some(conflicts) = self.conflicting_equations.get_mut() {
            conflicts.clear();
        }
        if let Some(quantified) = &mut self.quantified {
            quantified.clear();
        }
    }

    pub(in crate::names::types) fn matching(&self, definition: DefId) -> &[Application] {
        self.applications
            .get(&definition)
            .map_or(&[], Vec::as_slice)
    }

    pub(super) fn has_object_contract(&self, subject: TypeId) -> bool {
        self.object_contracts
            .as_ref()
            .is_some_and(|contracts| contracts.contains(&subject))
    }

    pub(in crate::names::types) fn extend_object_contract(
        &mut self,
        types: &mut Types,
        subject: TypeId,
        regions: &mut regions::substitute::Substituter,
    ) {
        use crate::names::types::store::ObjectBound;
        let Shape::Object(_, bounds) = types.get(subject) else {
            return;
        };
        if !self
            .object_contracts
            .get_or_insert_with(Box::default)
            .insert(subject)
        {
            return;
        }
        let mut shifted = None;
        for index in 0..types.object_bound_list(bounds).len() {
            let bound = types.object_bound_list(bounds)[index];
            let binders = bound.inputs().map_or(0, |inputs| inputs.binders);
            let receiver = if binders == 0 {
                subject
            } else {
                *shifted.get_or_insert_with(|| {
                    regions.reset();
                    regions.rewrite(types, subject, 0, &|region, depth| {
                        if matches!(region, Region::Bound { depth: owner, .. } if owner >= depth) {
                            super::regions::substitute::shift(region, 1)
                        } else {
                            region
                        }
                    })
                })
            };
            let predicate = match bound {
                ObjectBound::Principal(definition, inputs)
                | ObjectBound::Supertrait(definition, inputs) => Predicate::Trait(Application {
                    definition,
                    subject: receiver,
                    lifetimes: inputs.lifetimes,
                    arguments: inputs.arguments,
                }),
                ObjectBound::Marker(definition) | ObjectBound::InheritedMarker(definition) => {
                    Predicate::Trait(Application {
                        definition,
                        subject,
                        lifetimes: List::EMPTY,
                        arguments: List::EMPTY,
                    })
                }
                ObjectBound::Equality(member, inputs, right) => {
                    let left = types.intern(Shape::Projection(
                        member,
                        receiver,
                        inputs.lifetimes,
                        inputs.arguments,
                    ));
                    Predicate::ProjectionEq(left, right)
                }
                ObjectBound::SelfOutlives(_) => continue,
            };
            if binders != 0 {
                self.insert_scoped_quantified(
                    types,
                    regions::quantified::Clause {
                        regions: binders,
                        predicate,
                    },
                );
            } else {
                match predicate {
                    Predicate::Trait(goal) if self.seen.insert(goal) => {
                        self.index_application(types, goal);
                    }
                    Predicate::ProjectionEq(left, right) => self.record_equation(left, right),
                    _ => {}
                }
            }
        }
        if let Some(quantified) = &mut self.quantified {
            quantified.index_receivers(types);
        }
    }

    pub(in crate::names::types::declarations::traits) fn record_result_argument(
        &mut self,
        key: (DefId, TypeId),
        result: TypeId,
    ) {
        self.result_contracts
            .get_or_insert_with(Box::default)
            .argument_equations
            .get_or_insert_with(Box::default)
            .entry(key)
            .and_modify(|known| {
                if *known != Some(result) {
                    *known = None;
                }
            })
            .or_insert(Some(result));
    }

    pub(in crate::names::types) fn for_subject(&self, subject: TypeId) -> &[Application] {
        self.subjects
            .get(&self.subject_key(subject))
            .map_or(&[], Vec::as_slice)
    }

    pub(in crate::names::types::declarations::traits) fn subject_premises(
        &self,
        checker: &Checker<'_>,
        subject: TypeId,
        definition: DefId,
    ) -> &[Application] {
        let exact = self.for_subject(subject);
        if !exact.is_empty() || !checker.graph.has_source_sysroot() {
            return exact;
        }
        let types = &checker.typed.types;
        if self.projects_method_self(types, subject) {
            // A method's sized Self and the trait's Self share their
            // associated types. The matcher compares both spellings.
            return self.matching(definition);
        }
        // A fresh borrow of a parameter can use a bound such as &'a T: Neg.
        // Consult the trait index only for a matching referent. Otherwise an
        // unrelated premise could block ordinary implementation selection.
        if let Shape::Reference(mutable, Region::Pending(_), referent) = types.get(subject)
            && matches!(types.get(referent), Shape::Parameter(..))
        {
            let candidates = self.matching(definition);
            if candidates.iter().any(|premise| {
                matches!(types.get(premise.subject), Shape::Reference(other, _, inner)
                    if other == mutable && inner == referent)
            }) {
                return candidates;
            }
        }
        exact
    }

    pub(in crate::names::types::declarations::traits) fn has_trait(
        &self,
        definition: DefId,
    ) -> bool {
        self.applications.contains_key(&definition) || self.has_quantified_trait(definition)
    }

    pub(super) fn subject_key(&self, subject: TypeId) -> TypeId {
        Self::viewed_subject(self.self_view, subject)
    }

    pub(super) fn projects_method_self(&self, types: &Types, ty: TypeId) -> bool {
        self.self_view.is_some_and(|(scoped, original)| {
            let mut ty = ty;
            while let Shape::Projection(_, subject, ..) = types.get(ty) {
                if subject == scoped || subject == original {
                    return true;
                }
                ty = subject;
            }
            false
        })
    }

    fn viewed_subject(view: Option<(TypeId, TypeId)>, subject: TypeId) -> TypeId {
        view.filter(|&(_, original)| original == subject)
            .map_or(subject, |(scoped, _)| scoped)
    }

    pub(in crate::names::types) fn contains(&self, goal: Application) -> bool {
        self.seen.contains(&Application {
            subject: self.subject_key(goal.subject),
            ..goal
        })
    }

    pub(in crate::names::types) fn extend_opaque_contract(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        ty: TypeId,
    ) -> Result<()> {
        if !self
            .opaque_contracts
            .get_or_insert_with(Box::default)
            .insert(ty)
        {
            return Ok(());
        }
        let first = self
            .quantified
            .as_deref()
            .map_or(0, quantified::Premises::len);
        let predicates = checker.opaque_predicates(source, ty, ty)?;
        self.extend_predicates(checker, source, &predicates)?;
        self.normalize_source_callable_premises(checker, source, first)
    }

    pub(in crate::names::types::declarations::traits) fn has_opaque_contract(
        &self,
        ty: TypeId,
    ) -> bool {
        self.opaque_contracts
            .as_ref()
            .is_some_and(|contracts| contracts.contains(&ty))
    }

    pub(super) fn result_facts(
        &self,
        checker: &mut Checker<'_>,
        source: Site,
        subject: Option<TypeId>,
        trait_def: DefId,
    ) -> Result<Option<Self>> {
        let Some(subject) = subject else {
            return Ok(None);
        };
        if let Some(facts) = self.opaque_result_facts(checker, source, subject)? {
            return Ok(Some(facts));
        }
        if let Some(facts) = self.object_result_facts(checker, subject, trait_def) {
            return Ok(Some(facts));
        }
        self.projection_result_facts(checker, source, subject)
    }

    pub(super) fn object_result_facts(
        &self,
        checker: &mut Checker<'_>,
        subject: TypeId,
        trait_def: DefId,
    ) -> Option<Self> {
        let types = &checker.typed.types;
        let Shape::Object(_, bounds) = types.get(subject) else {
            return None;
        };
        // A forwarding impl may introduce a fresh lifetime for its bound
        // on the referent. Relate it to the principal's actual inputs when
        // the requested trait application is not an exact match yet.
        if self.has_object_contract(subject)
            || types.object_principal(bounds) != Some(trait_def)
                && checker.graph.call_trait(trait_def).is_none()
                && !checker.graph.source_call_trait(trait_def)
        {
            return None;
        }
        let mut intrinsic = Self::default();
        intrinsic.extend_object_contract(
            &mut checker.typed.types,
            subject,
            &mut regions::substitute::Substituter::default(),
        );
        Some(intrinsic)
    }

    pub(super) fn opaque_result_facts(
        &self,
        checker: &mut Checker<'_>,
        source: Site,
        subject: TypeId,
    ) -> Result<Option<Self>> {
        if !matches!(checker.typed.types.get(subject), Shape::Opaque(..))
            || self.has_opaque_contract(subject)
        {
            return Ok(None);
        }
        let mut facts = Self::default();
        facts.extend_opaque_contract(checker, source, subject)?;
        Ok(Some(facts))
    }

    pub(in crate::names::types) fn extend(
        &mut self,
        checker: &mut Checker<'_>,
        owner: DefId,
        source: Site,
    ) -> Result<()> {
        self.extend_owner(checker, owner, source, None)
    }

    pub(in crate::names::types::declarations::traits) fn extend_owner(
        &mut self,
        checker: &mut Checker<'_>,
        owner: DefId,
        source: Site,
        trace: Option<&mut Elaboration>,
    ) -> Result<()> {
        self.extend_scope(
            checker,
            owner,
            source,
            (trace, ElaborationOrder::Proof),
            None,
        )
    }

    pub(in crate::names::types::declarations) fn extend_impl_header(
        &mut self,
        checker: &mut Checker<'_>,
        owner: DefId,
        source: Site,
    ) -> Result<()> {
        let order = if checker.for_lowir || checker.inspect_generics {
            ElaborationOrder::ImplHeader
        } else {
            ElaborationOrder::Proof
        };
        self.extend_scope(checker, owner, source, (None, order), None)
    }

    pub(in crate::names::types::declarations::traits) fn extend_method_comparison_header(
        &mut self,
        checker: &mut Checker<'_>,
        owner: DefId,
        source: Site,
    ) -> Result<()> {
        checker.require_trait_environment(owner)?;
        let predicates = checker
            .owner_predicates(owner)
            .iter()
            .copied()
            .filter(|&(_, predicate)| !projected_trait_premise(&checker.typed, predicate));
        let pending = self.collect(checker, predicates);
        self.expand(
            checker,
            source,
            pending,
            (None, ElaborationOrder::ImplHeader),
        )
    }

    pub(in crate::names::types) fn extend_body(
        &mut self,
        checker: &mut Checker<'_>,
        owner: DefId,
        source: Site,
        (aliases, substitute): (&[Region], &mut regions::substitute::Substituter),
    ) -> Result<()> {
        self.extend_scope(
            checker,
            owner,
            source,
            (None, ElaborationOrder::Proof),
            Some((aliases, substitute)),
        )
    }

    fn extend_scope(
        &mut self,
        checker: &mut Checker<'_>,
        owner: DefId,
        source: Site,
        (mut trace, order): (Option<&mut Elaboration>, ElaborationOrder),
        aliases: Option<(&[Region], &mut regions::substitute::Substituter)>,
    ) -> Result<()> {
        checker.require_trait_environment(owner)?;
        self.feature_owner = Some(owner);
        if (checker.for_lowir || checker.inspect_traits)
            && let Some((def, scoped)) = checker.scoped_method_self(owner)
        {
            self.self_view = Some((scoped, checker.typed.definition_type(def)?));
        }
        let mut pending = self.collect(checker, checker.proof_predicates(owner).iter().copied());
        let folded_signature = trace
            .is_some()
            .then(|| checker.folded_signature(owner))
            .flatten();
        let projected_signature =
            checker.has_projected_signature(owner) || folded_signature.is_some();
        if let Some(trace) = &mut trace {
            let scope = if checker.inspect_traits && projected_signature {
                ElaborationScope::Signature
            } else if checker.inspect_traits && checker.typed.traits.identities.contains_key(&owner)
            {
                ElaborationScope::Header
            } else {
                ElaborationScope::Plain
            };
            let predicates = checker.owner_predicates(owner);
            trace.reset(predicates, scope);
            if scope == ElaborationScope::Header {
                let identity = checker.typed.traits.identities[&owner];
                trace
                    .sources
                    .extend(predicates.iter().filter_map(|&(source, predicate)| {
                        let Predicate::Trait(goal) = predicate else {
                            return None;
                        };
                        results::result_predicate_member(&checker.typed.types, identity, predicate)
                            .map(|_| (goal, source))
                    }));
            }
            if let Some(parent) = checker.typed.associated.method_predicate_owner(owner)
                && let Some(derived) = checker.typed.traits.elaborated.get(&parent)
            {
                // The method can use its owner's consequences without
                // publishing a second declaration of the same predicates.
                trace.known.extend(derived.iter().map(|&(_, p)| p));
            }
            if let Some(supers) = checker.typed.traits.supertraits.get(&owner) {
                pending.extend(supers.iter().copied());
                trace
                    .known
                    .extend(supers.iter().map(|&(_, goal)| Predicate::Trait(goal)));
            }
        }
        if let Some(&(trait_def, _)) = checker.typed.traits.method_traits.get(&owner) {
            pending.push_back((source, checker.typed.traits.identities[&trait_def]));
        }
        if let Some(app) = checker.typed.traits.identities.get(&owner) {
            pending.push_back((source, *app));
            if let Some(trace) = &mut trace {
                trace.known.insert(Predicate::Trait(*app));
            }
        }
        let original_regions = aliases.is_none();
        if let Some((arguments, substitute)) = aliases {
            let types = &mut checker.typed.types;
            let env = regions::substitute::Substitution {
                arguments,
                captures: &[],
                remove_binder: false,
            };
            substitute.reset();
            for (_, goal) in &mut pending {
                *goal = goal.substitute_regions(types, substitute, &env);
            }
            self.alias_capabilities(types, substitute, &env);
            if let Some(equations) = &mut self.equations {
                // Substitution can intern types reported by inspection.
                // Replay equations in canonical ID order and preserve conflicts.
                let mut originals: Vec<_> = equations.map.iter().map(|(&l, &r)| (l, r)).collect();
                originals.sort_unstable_by_key(|&(left, _)| left.index());
                for (left, right) in originals {
                    let left = substitute.apply(types, left, 0, &env);
                    let right = right.map(|ty| substitute.apply(types, ty, 0, &env));
                    equations
                        .map
                        .entry(left)
                        .and_modify(|known| {
                            if *known != right {
                                *known = None;
                            }
                        })
                        .or_insert(right);
                }
                let mut ambiguous = std::mem::take(&mut equations.ambiguous);
                for (left, right) in &mut ambiguous {
                    *left = substitute.apply(types, *left, 0, &env);
                    *right = substitute.apply(types, *right, 0, &env);
                }
                equations.ambiguous = ambiguous;
            }
            if let Some(quantified) = &mut self.quantified {
                quantified.aliases(&mut checker.typed, substitute, arguments);
            }
        }
        self.expand(checker, source, pending, (trace.as_deref_mut(), order))?;
        self.normalize_concrete_premises(checker, owner, source)?;
        if original_regions
            && projected_signature
            && let Some(signature) = folded_signature.or_else(|| {
                let item = checker.typed.definitions[owner.index()]?;
                let Shape::Item(_, signature, ..) = checker.typed.types.get(item) else {
                    return None;
                };
                Some(signature)
            })
        {
            let checked_receiver = checker
                .captured_result_proof(owner)
                .map(|projection| checker.projection_goal(projection).1.subject);
            self.elaborate_projection_contracts(
                checker,
                source,
                [signature],
                0,
                (trace, None, None, checked_receiver),
            )?;
        }
        Ok(())
    }

    pub(in crate::names::types::declarations::traits) fn alias_capabilities(
        &mut self,
        types: &mut Types,
        substitute: &mut regions::substitute::Substituter,
        env: &regions::substitute::Substitution<'_>,
    ) {
        // A compound capability assumption is keyed by its complete type.
        for index in 0..self.implied.len() {
            let (site, predicate) = self.implied[index];
            if let Predicate::Capability(ty, cap, cause) = predicate {
                let aliased = substitute.apply(types, ty, 0, env);
                if aliased != ty {
                    self.implied
                        .push((site, Predicate::Capability(aliased, cap, cause)));
                }
            }
        }
    }

    pub(in crate::names::types) fn extend_predicates(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        predicates: &[(Site, Predicate)],
    ) -> Result<()> {
        let pending = self.collect(checker, predicates.iter().copied());
        self.expand(checker, source, pending, (None, ElaborationOrder::Proof))
    }

    pub(in crate::names::types::declarations::traits) fn expand_result_predicates(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        predicates: &[(Site, Predicate)],
        discard: bool,
    ) -> Result<()> {
        let pending = self.collect(checker, predicates.iter().copied());
        let order = if discard {
            ElaborationOrder::ResultDiscard
        } else {
            ElaborationOrder::ResultProof
        };
        self.expand(checker, source, pending, (None, order))
    }

    // When the implementation itself is selected through a projection,
    // its supertraits may have been proved from this very declaration.
    // Collect the promises separately from the caller's assumptions.
    pub(in crate::names::types::declarations::traits) fn inherited_result_bounds(
        checker: &mut Checker<'_>,
        site: Site,
        goal: Application,
    ) -> Result<Vec<(Site, Predicate)>> {
        let mut trace = Elaboration::default();
        trace.reset(&[(site, Predicate::Trait(goal))], ElaborationScope::Plain);
        Self::default().expand(
            checker,
            site,
            VecDeque::from([(site, goal)]),
            (Some(&mut trace), ElaborationOrder::Proof),
        )?;
        Ok(trace.derived)
    }

    pub(in crate::names::types::declarations::traits) fn extend_member(
        &mut self,
        checker: &mut Checker<'_>,
        member: DefId,
        source: Site,
        predicates: &[(Site, Predicate)],
        trace: &mut Elaboration,
    ) -> Result<()> {
        trace.reset(predicates, ElaborationScope::Plain);
        let pending = self.collect(checker, predicates.iter().copied());
        self.expand(
            checker,
            source,
            pending,
            (Some(trace), ElaborationOrder::Proof),
        )?;
        if !trace.derived.is_empty() {
            checker
                .typed
                .traits
                .elaborated
                .insert(member, std::mem::take(&mut trace.derived));
        }
        Ok(())
    }

    pub(in crate::names::types::declarations::traits) fn extend_equation_trace(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        predicates: &[(Site, Predicate)],
        trace: &mut Elaboration,
    ) -> Result<()> {
        trace.reset(predicates, ElaborationScope::Equations);
        let pending = self.collect(checker, predicates.iter().copied());
        self.expand(
            checker,
            source,
            pending,
            (Some(trace), ElaborationOrder::Proof),
        )
    }

    pub(in crate::names::types::declarations::traits) fn result_trait_template(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        identity: Application,
        trace: &mut Elaboration,
    ) -> Result<Box<[Predicate]>> {
        self.clear();
        let root = (source, Predicate::Trait(identity));
        trace.reset(&[root], ElaborationScope::ResultTrait);
        let pending = VecDeque::from([(source, identity)]);
        self.expand(
            checker,
            source,
            pending,
            (Some(trace), ElaborationOrder::Proof),
        )?;
        Ok(trace
            .derived
            .iter()
            .map(|&(_, predicate)| predicate)
            .collect())
    }

    fn collect(
        &mut self,
        checker: &Checker<'_>,
        predicates: impl IntoIterator<Item = (Site, Predicate)>,
    ) -> VecDeque<(Site, Application)> {
        let mut pending = VecDeque::new();
        for (site, predicate) in predicates {
            match predicate {
                Predicate::Trait(goal) => pending.push_back((site, goal)),
                Predicate::Capability(..) | Predicate::Type(..) | Predicate::Region(..) => {
                    self.implied.push((site, predicate));
                }
                Predicate::ProjectionEq(left, right) if !checker.has_erased_binder(site) => {
                    self.record_equation(left, right);
                }
                Predicate::ForAll(id) => {
                    self.collect_quantified(checker, site, id);
                }
                _ => {}
            }
        }
        pending
    }

    pub(in crate::names::types::declarations::traits) fn insert_local_quantified(
        &mut self,
        typed: &TypedCrate,
        clause: regions::quantified::Clause,
    ) {
        self.quantified
            .get_or_insert_with(Box::default)
            .insert_local(typed, clause);
    }

    pub(in crate::names::types::declarations::traits) fn insert_scoped_quantified(
        &mut self,
        types: &Types,
        clause: regions::quantified::Clause,
    ) {
        self.quantified
            .get_or_insert_with(Box::default)
            .insert(types, clause);
    }

    fn collect_quantified(
        &mut self,
        checker: &Checker<'_>,
        site: Site,
        id: regions::quantified::Id,
    ) {
        let typed = &checker.typed;
        let clause = typed.quantified(id);
        match clause.predicate {
            Predicate::Trait(_) | Predicate::ProjectionEq(..) => {
                let premises = self.quantified.get_or_insert_with(Box::default);
                premises.insert(&typed.types, clause);
                if checker.for_lowir
                    && let Predicate::Trait(application) = clause.predicate
                    && let Some(headers) = checker.graph.call_traits.as_deref()
                    && let Some(kind) = checker.graph.call_trait(application.definition)
                {
                    for &definition in &headers.definitions[kind as usize + 1..] {
                        let predicate = Predicate::Trait(Application {
                            definition,
                            ..application
                        });
                        premises.insert(
                            &typed.types,
                            regions::quantified::Clause {
                                predicate,
                                ..clause
                            },
                        );
                    }
                }
            }
            Predicate::Capability(..) | Predicate::Type(..) | Predicate::Region(..) => {
                self.implied.push((site, Predicate::ForAll(id)));
                self.quantified_outlives.take();
            }
            _ => {}
        }
    }

    fn expand(
        &mut self,
        checker: &mut Checker<'_>,
        context: Site,
        mut pending: VecDeque<(Site, Application)>,
        (mut trace, order): (Option<&mut Elaboration>, ElaborationOrder),
    ) -> Result<()> {
        let discard = order == ElaborationOrder::ResultDiscard;
        let from_result = self.source_body
            && matches!(
                order,
                ElaborationOrder::ResultProof | ElaborationOrder::ResultDiscard
            );
        let self_view = self.self_view;
        if let Some(view) = self_view {
            for (_, goal) in &mut pending {
                goal.subject = Self::viewed_subject(Some(view), goal.subject);
            }
        }
        if !discard {
            pending.retain(|&(_, goal)| self.seen.insert(goal));
        }
        let certify = order == ElaborationOrder::ImplHeader;
        let source_parents = certify && checker.graph.has_source_sysroot();
        let mut declared = pending.len();
        let mut uncertified = Vec::new();
        let mut forwarded = None::<HashSet<Application>>;
        let mut recursive_headers = None::<projections::RecursiveResultHeaders>;
        let source_sized = checker
            .graph
            .role(crate::names::source_bindings::Role::Sized);
        let source_copy = checker
            .graph
            .role(crate::names::source_bindings::Role::Copy);
        while let Some((source, goal)) = if discard {
            pending.pop_back()
        } else {
            pending.pop_front()
        } {
            // The discard diagnostic considers the last declared bound and
            // its inherited bounds before moving to the preceding bound.
            if discard && !self.seen.insert(goal) {
                continue;
            }
            let capability = if source_sized == Some(goal.definition)
                && !checker.typed.types.sized(goal.subject)
            {
                Some(regions::Capability::Sized)
            } else if source_copy == Some(goal.definition)
                && !checker.typed.types.is_copy(goal.subject)
            {
                Some(regions::Capability::Copy)
            } else {
                None
            };
            if let Some(capability) = capability {
                let premise = Predicate::Capability(
                    goal.subject,
                    capability,
                    regions::CapabilityCause::Argument,
                );
                self.implied.push((source, premise));
                self.derived.push(premise);
            }
            if let Some(trace) = &mut trace
                && trace.scope == ElaborationScope::Signature
            {
                trace.sources.insert(goal, source);
            }
            let inherited = declared == 0;
            declared = declared.saturating_sub(1);
            let certified = !certify
                || !inherited
                || !projection_arguments_on_result(&checker.typed.types, goal)
                || forwarded
                    .as_mut()
                    .is_some_and(|parents| parents.remove(&goal));
            if certified {
                if from_result
                    && goal.arguments != List::EMPTY
                    && matches!(checker.typed.types.get(goal.subject), Shape::Projection(..))
                {
                    // The caller's elaborated premises were indexed before
                    // applying the member, so duplicates retain that origin.
                    self.result_contracts
                        .get_or_insert_with(Box::default)
                        .projected_premises
                        .get_or_insert_with(Box::default)
                        .insert(goal);
                }
                self.index_application(&checker.typed.types, goal);
            } else {
                // Continue elaboration so independent, simpler supertraits
                // can still be certified from this application.
                uncertified.push(goal);
            }
            if let Some(kind) = checker.graph.call_trait(goal.definition) {
                checker.spend_trait_work(context)?;
                for &definition in &checker
                    .graph
                    .call_traits
                    .as_ref()
                    .ok_or(Missing("call traits"))?
                    .definitions[kind as usize + 1..]
                {
                    let weaker = Application { definition, ..goal };
                    if discard || self.seen.insert(weaker) {
                        pending.push_back((source, weaker));
                    }
                }
                continue;
            }
            checker.require_trait_environment(goal.definition)?;
            let Some(&schema) = checker.typed.traits.schemas.get(&goal.definition) else {
                continue;
            };
            // A terminal fact needs indexing above, but has no parent
            // applications to instantiate or enqueue.
            if checker.owner_predicates(goal.definition).is_empty()
                && checker
                    .typed
                    .traits
                    .supertraits
                    .get(&goal.definition)
                    .is_none_or(Vec::is_empty)
            {
                continue;
            }
            checker.spend_trait_work(context)?;
            let self_type = checker.typed.traits.identities[&goal.definition].subject;
            let lifetimes = checker
                .typed
                .types
                .region_lists
                .get(goal.lifetimes)
                .to_vec();
            let arguments = checker.typed.types.arguments.get(goal.arguments).to_vec();
            let predicates = checker.owner_predicates(goal.definition).to_vec();
            let supers = checker
                .typed
                .traits
                .supertraits
                .get(&goal.definition)
                .cloned()
                .unwrap_or_default();
            let mut env = TypeEnvironment::new(
                checker,
                context,
                (schema.self_def, goal.subject),
                goal.definition,
                &lifetimes,
                &arguments,
            );
            let mut require = |types: &Types,
                               seen: &mut HashSet<_>,
                               mut required: Application,
                               trace: &mut Option<&mut Elaboration>| {
                required.subject = Self::viewed_subject(self_view, required.subject);
                if discard || seen.insert(required) {
                    pending.push_back((source, required));
                    // A well-formed premise already carries the projected
                    // input when the parent forwards Self or an argument.
                    if source_parents
                        && certified
                        && projection_arguments_on_result(types, required)
                        && forwards_projected_inputs(types, goal, required)
                    {
                        forwarded
                            .get_or_insert_with(HashSet::default)
                            .insert(required);
                    }
                }
                if let Some(trace) = trace {
                    trace.record(source, Predicate::Trait(required));
                }
            };
            for (_, supertrait) in supers {
                let required = self.inherit_supertrait(&mut env, supertrait)?;
                require(
                    &env.checker.typed.types,
                    &mut self.seen,
                    required,
                    &mut trace,
                );
            }
            self.expand_parent_predicates(
                &mut env,
                (source, goal, self_type),
                predicates,
                &mut trace,
                &mut recursive_headers,
                require,
            )?;
        }
        let mut implied_quantified = Vec::new();
        let withheld = if let Some(quantified) = &mut self.quantified {
            quantified.elaborate(checker, context, certify, &mut implied_quantified)?
        } else {
            Vec::new()
        };
        for clause in implied_quantified {
            let unquantified = clause.regions == 0
                || matches!(
                    clause.predicate,
                    Predicate::Type(ty, Region::Static) | Predicate::Capability(ty, ..)
                        if !checker.typed.types.has_regions(ty)
                );
            if !unquantified {
                continue;
            }
            let predicate = clause.predicate;
            self.implied.push((context, predicate));
            self.derived.push(predicate);
            self.quantified_outlives.take();
        }
        if !uncertified.is_empty() || !withheld.is_empty() {
            self.certify_inherited_inputs(checker, context, uncertified, withheld)?;
        }
        if let Some(quantified) = &mut self.quantified {
            quantified.index_receivers(&mut checker.typed.types);
        }
        self.reconcile_equations(checker, context)?;
        self.normalize_premises(checker, context)
    }

    fn expand_parent_predicates(
        &mut self,
        env: &mut TypeEnvironment<'_, '_, '_>,
        (source, goal, self_type): (Site, Application, TypeId),
        predicates: Vec<(Site, Predicate)>,
        trace: &mut Option<&mut Elaboration>,
        recursive_headers: &mut Option<projections::RecursiveResultHeaders>,
        mut require: impl FnMut(
            &Types,
            &mut HashSet<Application>,
            Application,
            &mut Option<&mut Elaboration>,
        ),
    ) -> Result<()> {
        let result_header = trace.as_ref().is_some_and(|trace| {
            trace.scope == ElaborationScope::Header && trace.sources.contains_key(&goal)
        });
        let implied_projection = |checker: &Checker<'_>, index, site, ty| {
            is_implied_supertrait_constraint(checker, goal.definition, self_type, index, site, ty)
        };
        let mut formed_recursive_header = false;
        for (index, (site, predicate)) in predicates.into_iter().enumerate() {
            if env.checker.indirect_self_bound(site) {
                continue;
            }
            match predicate {
                Predicate::Trait(required)
                    if required.subject == self_type
                        || !env.checker.has_erased_binder(site)
                            && implied_projection(env.checker, index, site, required.subject) =>
                {
                    let required = env.application(required)?;
                    require(&env.checker.typed.types, &mut self.seen, required, trace);
                }
                Predicate::ForAll(id)
                    if match env.checker.typed.quantified(id).predicate {
                        Predicate::Trait(required) => {
                            required.subject == self_type
                                || implied_projection(env.checker, index, site, required.subject)
                        }
                        Predicate::ProjectionEq(left, _) => {
                            matches!(env.checker.typed.types.get(left),
                                Shape::Projection(_, base, ..) if base == self_type)
                                || implied_projection(env.checker, index, site, left)
                        }
                        _ => false,
                    } =>
                {
                    let instantiated = env.predicate(predicate)?;
                    let Predicate::ForAll(id) = instantiated else {
                        unreachable!()
                    };
                    self.collect_quantified(env.checker, site, id);
                    if let Some(trace) = trace {
                        if env.checker.inspect_generics
                            && matches!(
                                env.checker.typed.quantified(id),
                                regions::quantified::Clause {
                                    regions: 1..,
                                    predicate: Predicate::Trait(..),
                                }
                            )
                        {
                            trace.record_quantified_parent(source, id);
                        } else {
                            trace.record(source, instantiated);
                        }
                    }
                }
                Predicate::Trait(required)
                    if result_header
                        && required == goal
                        && !formed_recursive_header
                        && env.checker.header_readiness.is_some()
                        && !env.checker.has_erased_binder(site) =>
                {
                    // This written edge seeded the child scope. Other
                    // branches acquire their own scopes when demanded.
                    projections::RecursiveResultHeaders::form(recursive_headers, env, required)?;
                    formed_recursive_header = true;
                }
                Predicate::Type(ty, _) | Predicate::Capability(ty, ..)
                    if ty == self_type
                        || !env.checker.has_erased_binder(site)
                            && implied_projection(env.checker, index, site, ty) =>
                {
                    let instantiated = env.predicate(predicate)?;
                    self.implied.push((site, instantiated));
                    self.derived.push(instantiated);
                    if let Some(trace) = trace {
                        trace.record(source, instantiated);
                    }
                }
                Predicate::ProjectionEq(left, _)
                    if !env.checker.has_erased_binder(site)
                        && (matches!(env.checker.typed.types.get(left), Shape::Projection(_, base, ..) if base == self_type)
                            || implied_projection(env.checker, index, site, left)) =>
                {
                    let Predicate::ProjectionEq(left, right) = env.predicate(predicate)? else {
                        unreachable!()
                    };
                    self.record_inherited_equation(left, right);
                    if let Some(trace) = trace {
                        trace.record(source, Predicate::ProjectionEq(left, right));
                    }
                }
                Predicate::Capability(..) | Predicate::Type(..) | Predicate::ProjectionEq(..)
                    if result_header
                        && let Some(trace) = trace
                        && !env.checker.has_erased_binder(site)
                        && results::result_predicate_member(
                            &env.checker.typed.types,
                            env.checker.typed.traits.identities[&goal.definition],
                            predicate,
                        )
                        .is_some() =>
                {
                    trace.record(source, env.predicate(predicate)?);
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn inherit_supertrait(
        &self,
        env: &mut TypeEnvironment<'_, '_, '_>,
        parent: Application,
    ) -> Result<Application> {
        let equations = self
            .result_contracts
            .as_ref()
            .and_then(|contracts| contracts.argument_equations.as_ref());
        let Some(equations) =
            equations.filter(|equations| parent.arguments != List::EMPTY && !equations.is_empty())
        else {
            return env.application(parent);
        };
        env.application_with_arguments(parent, |env, argument| {
            if let Argument::Type(ty) = argument
                && let Shape::Projection(member, subject, List::EMPTY, List::EMPTY) =
                    env.checker.typed.types.get(ty.resolved_type()?)
            {
                let receiver = env.ty(subject)?;
                if let Some(&Some(result)) = equations.get(&(member, receiver)) {
                    let shape = Shape::Projection(member, receiver, List::EMPTY, List::EMPTY);
                    let existing = self.equations.as_ref().and_then(|equations| {
                        equations
                            .map
                            .get(&env.checker.typed.types.find_shape(shape)?)
                    });
                    if existing.is_none_or(|&known| known == Some(result)) {
                        return Ok(result.into());
                    }
                }
            }
            env.argument(argument)
        })
    }

    fn certify_inherited_inputs(
        &mut self,
        checker: &mut Checker<'_>,
        context: Site,
        ordinary: Vec<Application>,
        quantified: Vec<regions::quantified::Clause>,
    ) -> Result<()> {
        for goal in &ordinary {
            self.seen.remove(goal);
        }
        if !self.has_equations() {
            return Ok(());
        }
        // Each argument list is normalized in this environment once per
        // binder depth. Successful normalization preserves the receiver.
        let mut inputs = CertifiedInputs::default();
        for goal in ordinary {
            if inputs
                .resolve(self, checker, context, goal.arguments, 0)?
                .is_some()
                && self.seen.insert(goal)
            {
                // Keep the certified written key for exact application
                // queries. Equation matching still serves other spellings.
                self.index_application(&checker.typed.types, goal);
            }
        }
        for clause in quantified {
            let Predicate::Trait(goal) = clause.predicate else {
                unreachable!()
            };
            if let Some(arguments) = inputs.resolve(self, checker, context, goal.arguments, 1)? {
                let predicate = Predicate::Trait(Application { arguments, ..goal });
                self.quantified
                    .as_mut()
                    .ok_or(Missing("quantified predicates"))?
                    .insert(
                        &checker.typed.types,
                        regions::quantified::Clause {
                            predicate,
                            ..clause
                        },
                    );
            }
        }
        Ok(())
    }

    /// Header trait premises remain available inside a method signature.
    /// Keep callable-local slots distinct from equally numbered header slots.
    pub(super) fn under_signature_binders(
        &self,
        crate_data: &mut TypedCrate,
        depth: u32,
        target: Application,
    ) -> Self {
        let types = &mut crate_data.types;
        let mut scoped = Self::default();
        let mut shift = regions::substitute::Substituter::default();
        for &premise in self.applications.values().flatten() {
            let premise = shift.application(types, premise, &|region, inner| match region {
                Region::Bound { depth: slot, .. } if slot >= inner => {
                    regions::substitute::shift(region, depth)
                }
                _ => region,
            });
            if scoped.seen.insert(premise) {
                scoped.index_application(types, premise);
            }
        }
        if let Some(premises) = self.quantified.as_deref().filter(|p| p.len() != 0) {
            scoped.quantified = Some(premises.under_signature_binders(crate_data, depth, target));
        }
        scoped
    }

    fn index_application(&mut self, types: &Types, goal: Application) {
        if goal.contains_projection(types) {
            self.normalized.pending.push(goal);
        }
        self.applications
            .entry(goal.definition)
            .or_default()
            .push(goal);
        self.subjects.entry(goal.subject).or_default().push(goal);
    }

    fn unindex_application(&mut self, goal: Application) {
        fn remove<K: std::hash::Hash + Eq>(
            index: &mut HashMap<K, Vec<Application>>,
            key: &K,
            goal: Application,
        ) {
            if let Some(indexed) = index.get_mut(key) {
                indexed.retain(|&known| known != goal);
                if indexed.is_empty() {
                    index.remove(key);
                }
            }
        }
        remove(&mut self.applications, &goal.definition, goal);
        remove(&mut self.subjects, &goal.subject, goal);
    }

    fn equation_count(&self) -> usize {
        self.equations
            .as_deref()
            .map_or(0, |equations| equations.map.len())
            + self
                .result_contracts
                .as_deref()
                .and_then(|contracts| contracts.argument_equations.as_deref())
                .map_or(0, HashMap::len)
            + self
                .quantified
                .as_deref()
                .map_or(0, quantified::Premises::clause_count)
    }

    /// Normalizes concrete-receiver and blanket-impl projection premises (such
    /// as `<Aligned<P, T> as Field<F>>::Type: KnownLayout` -> `T: KnownLayout`
    /// or `<<A as IntoFuture>::Item as IntoFuture>::Future: Debug` ->
    /// `<<A as Future>::Item as IntoFuture>::Future: Debug`) so declarations,
    /// impl headers, constants and bodies can match the normalized subject
    /// against the same premise index as explicit equations.
    fn normalize_concrete_premises(
        &mut self,
        checker: &mut Checker<'_>,
        owner: DefId,
        source: Site,
    ) -> Result<()> {
        if checker.header_readiness.is_some()
            || checker.typed.traits.results.is_none()
            || checker
                .typed
                .traits
                .active_premise_normalizations
                .contains(&owner)
        {
            return Ok(());
        }
        let types = &checker.typed.types;
        let has_projected_argument = |arguments| {
            types.arguments.get(arguments).iter().any(|arg| {
                matches!(
                    *arg,
                    Argument::Type(term)
                        if term.concrete().is_some_and(|ty| types.contains_projection(ty))
                )
            })
        };
        let has_projected_premise = self
            .normalized
            .pending
            .iter()
            .chain(&self.normalized.rigid)
            .any(|goal| {
                types.contains_projection(goal.subject) || has_projected_argument(goal.arguments)
            });
        let has_projected_implied = self.implied.iter().any(|&(_, predicate)| match predicate {
            Predicate::Capability(ty, ..) | Predicate::Type(ty, _) => types.contains_projection(ty),
            _ => false,
        });
        if !has_projected_premise && !has_projected_implied {
            return Ok(());
        }
        let mut walk = ConcreteProjectionWalk::default();
        let mut roots = Vec::new();
        let mut root_index = HashMap::default();
        let mut pending_roots = Vec::new();
        let mut rigid_roots = Vec::new();
        let mut implied_roots = Vec::new();
        let mut argument_types = Vec::new();
        let mut add_root = |ty: TypeId| -> usize {
            *root_index.entry(ty).or_insert_with(|| {
                let index = roots.len();
                roots.push(ty);
                index
            })
        };
        for (pending, goals) in [
            (true, &self.normalized.pending),
            (false, &self.normalized.rigid),
        ] {
            let target = if pending {
                &mut pending_roots
            } else {
                &mut rigid_roots
            };
            for (index, goal) in goals.iter().enumerate() {
                if walk.collect(self, checker, source, goal.subject)? {
                    target.push((index, add_root(goal.subject)));
                }
                if goal.arguments != List::EMPTY {
                    argument_types.clear();
                    let types = &checker.typed.types;
                    types.for_each_type_argument(goal.arguments, |ty| {
                        if types.contains_projection(ty) {
                            argument_types.push(ty);
                        }
                    });
                    for &ty in &argument_types {
                        let _ = walk.collect(self, checker, source, ty)?;
                    }
                }
            }
        }
        for (index, &(_, predicate)) in self.implied.iter().enumerate() {
            if let Predicate::Capability(ty, ..) | Predicate::Type(ty, _) = predicate
                && walk.collect(self, checker, source, ty)?
            {
                implied_roots.push((index, add_root(ty)));
            }
        }
        if pending_roots.is_empty()
            && rigid_roots.is_empty()
            && implied_roots.is_empty()
            && walk.depth_zero.is_empty()
        {
            return Ok(());
        }
        let depth_zero_indices: Vec<(TypeId, usize)> = walk
            .depth_zero
            .into_iter()
            .map(|ty| (ty, add_root(ty)))
            .collect();
        let checkpoint = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let originals = roots.clone();
        checker
            .typed
            .traits
            .active_premise_normalizations
            .push(owner);
        let status = super::TraitProof::default().normalize_formed_predicate_types(
            checker,
            source,
            self,
            &mut roots,
            &mut super::constraints::PredicateTypeGraph::default(),
        );
        checker.typed.traits.active_premise_normalizations.pop();
        status?;
        if roots == originals {
            if revision == checker.type_publication_revision() {
                checker.typed.types.rewind(checkpoint);
            }
            return Ok(());
        }
        let mut recorded_equations = false;
        for (written, slot) in depth_zero_indices {
            let result = roots[slot];
            if written != result {
                self.record_equation(written, result);
                recorded_equations = true;
            }
        }
        let mut changed_goals = Vec::new();
        self.take_changed_premises(&pending_roots, &roots, &mut changed_goals, true);
        self.take_changed_premises(&rigid_roots, &roots, &mut changed_goals, false);
        for (goal, subject) in changed_goals {
            self.replace_concrete_premise(&checker.typed.types, goal, subject);
        }
        if recorded_equations {
            self.normalize_premises(checker, source)?;
        }
        for (index, slot) in implied_roots {
            let (site, predicate) = self.implied[index];
            let new_ty = roots[slot];
            let normalized = match predicate {
                Predicate::Capability(ty, cap, cause) if new_ty != ty => {
                    Predicate::Capability(new_ty, cap, cause)
                }
                Predicate::Type(ty, region) if new_ty != ty => Predicate::Type(new_ty, region),
                _ => continue,
            };
            self.implied.push((site, normalized));
        }
        Ok(())
    }

    fn take_changed_premises(
        &mut self,
        entries: &[(usize, usize)],
        roots: &[TypeId],
        changed: &mut Vec<(Application, TypeId)>,
        pending: bool,
    ) {
        let bucket = if pending {
            &mut self.normalized.pending
        } else {
            &mut self.normalized.rigid
        };
        if !entries
            .iter()
            .any(|&(index, slot)| roots[slot] != bucket[index].subject)
        {
            return;
        }
        let mut cursor = 0;
        let mut write = 0;
        for index in 0..bucket.len() {
            let mut updated = None;
            if cursor < entries.len() && entries[cursor].0 == index {
                let new_subject = roots[entries[cursor].1];
                cursor += 1;
                if new_subject != bucket[index].subject {
                    updated = Some(new_subject);
                }
            }
            if let Some(new_subject) = updated {
                changed.push((bucket[index], new_subject));
            } else {
                bucket[write] = bucket[index];
                write += 1;
            }
        }
        bucket.truncate(write);
    }

    fn replace_concrete_premise(&mut self, types: &Types, goal: Application, subject: TypeId) {
        self.unindex_application(goal);
        let normalized = Application {
            subject: self.subject_key(subject),
            ..goal
        };
        if let Some(premises) = self
            .result_contracts
            .as_mut()
            .and_then(|contracts| contracts.projected_premises.as_mut())
            && premises.contains(&goal)
        {
            premises.insert(normalized);
        }
        if self.seen.insert(normalized) {
            if normalized.subject != goal.subject {
                self.normalized
                    .subjects
                    .get_or_insert_with(Box::default)
                    .insert(normalized);
            }
            self.index_application(types, normalized);
        }
    }

    /// A method can constrain an associated type of its concrete receiver,
    /// such as `Self::Item: Clone` on a view of `T`. Make the selected result
    /// available to the same premise index as explicit equations.
    pub(in crate::names::types) fn normalize_method_premises(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        owner: DefId,
    ) -> Result<()> {
        if self.normalized.pending.is_empty() && self.normalized.rigid.is_empty()
            || checker
                .typed
                .associated
                .method_predicate_owner(owner)
                .is_none()
        {
            return Ok(());
        }
        let types = &checker.typed.types;
        let mut subjects = Vec::new();
        let mut parents = Vec::new();
        let mut collect = |ty| {
            if let Shape::Projection(_, receiver, ..) = types.get(ty) {
                match types.get(receiver) {
                    Shape::Aggregate(..) if subjects.last() != Some(&ty) => subjects.push(ty),
                    Shape::Projection(..) => parents.push(receiver),
                    _ => {}
                }
            }
        };
        for goal in self.normalized.pending.iter().chain(&self.normalized.rigid) {
            collect(goal.subject);
            // A method can also promise C: Sink<Self::Item>. A call
            // requesting C: Sink<T> must see the same selected Item.
            for arg in types.arguments.get(goal.arguments) {
                if let Argument::Type(term) = *arg
                    && let Some(ty) = term.concrete()
                {
                    collect(ty);
                }
            }
        }
        // A method may constrain an associated type of another member.
        // Apply the parent's own contract before indexing the constraint.
        // For example K: J<I = A> transfers <Self::K as J>::I: M to A.
        if !parents.is_empty() {
            self.elaborate_projection_contracts(
                checker,
                source,
                parents,
                0,
                (None, None, None, None),
            )?;
        }
        if subjects.is_empty() {
            return Ok(());
        }
        // Formation only folds results that have no outstanding region debt.
        let mut normalized = subjects.clone();
        super::TraitProof::default().normalize_formed_predicate_types(
            checker,
            source,
            self,
            &mut normalized,
            &mut super::constraints::PredicateTypeGraph::default(),
        )?;
        if subjects != normalized {
            for (written, result) in subjects.into_iter().zip(normalized) {
                if written != result {
                    self.record_equation(written, result);
                }
            }
            self.normalize_premises(checker, source)?;
        }
        Ok(())
    }

    // Rewrites each indexed premise once per new equality. The written key
    // stays seen, so exact queries and later elaboration still recognize it.
    fn normalize_premises(&mut self, checker: &mut Checker<'_>, source: Site) -> Result<()> {
        if !self.has_equations() {
            return Ok(());
        }
        let equations = self.equation_count();
        let mut premises = std::mem::take(&mut self.normalized.pending);
        if equations != self.normalized.rigid_equations {
            premises.append(&mut self.normalized.rigid);
            self.normalized.rigid_equations = equations;
        }
        let mut rewritten_inputs = HashMap::default();
        for goal in premises {
            let normalized = self.normalize_application_equations(checker, source, goal)?;
            if normalized == goal {
                self.normalized.rigid.push(goal);
                continue;
            }
            self.unindex_application(goal);
            // A callable's input tuple and its Output equation use the
            // same key. Keep the normalized tuple available for both
            // when an associated input becomes a generic parameter.
            let types = &mut checker.typed.types;
            if self.source_body
                && checker.graph.source_call_trait(goal.definition)
                && let Some(member) = checker.graph.callable_output_member()
                && let Some(written) = types.find_shape(Shape::Projection(
                    member,
                    goal.subject,
                    List::EMPTY,
                    goal.arguments,
                ))
                && let Some(result) = self.equation_result(types, written)
            {
                let projection = types.intern(Shape::Projection(
                    member,
                    normalized.subject,
                    List::EMPTY,
                    normalized.arguments,
                ));
                self.record_equation(projection, result);
            }
            let normalized = Application {
                subject: self.subject_key(normalized.subject),
                ..normalized
            };
            if let Some(premises) = self
                .result_contracts
                .as_mut()
                .and_then(|contracts| contracts.projected_premises.as_mut())
                && premises.contains(&goal)
            {
                premises.insert(normalized);
            }
            if normalized.subject == goal.subject
                && normalized.arguments != goal.arguments
                && matches!(checker.typed.types.get(goal.subject), Shape::Projection(..))
            {
                rewritten_inputs.insert(goal, normalized);
            }
            if self.seen.insert(normalized) {
                if normalized.subject != goal.subject {
                    self.normalized
                        .subjects
                        .get_or_insert_with(Box::default)
                        .insert(normalized);
                }
                self.index_application(&checker.typed.types, normalized);
            }
        }
        if !rewritten_inputs.is_empty() {
            self.retain_result_equations(checker, &rewritten_inputs);
        }
        // A rewritten premise is already in normal form for these equations.
        let rewritten = std::mem::take(&mut self.normalized.pending);
        self.normalized.rigid.extend(rewritten);
        Ok(())
    }

    // A bound on a member may refer to another member of its parent,
    // as in S::Pending: Replace<S::Item, Output = S>. If S::Item is T,
    // remember that <S::Pending as Replace<T>>::Output is also S.
    // Scan the equations once for all the applications that changed.
    fn retain_result_equations(
        &mut self,
        checker: &mut Checker<'_>,
        rewritten: &HashMap<Application, Application>,
    ) {
        let Some(equations) = self.equations.as_deref() else {
            return;
        };
        let types = &checker.typed.types;
        let mut copies = Vec::new();
        for (&left, &right) in &equations.map {
            let Some(right) = right else { continue };
            let Shape::Projection(member, subject, lifetimes, arguments) = types.get(left) else {
                continue;
            };
            if arguments == List::EMPTY || types.arguments.trait_arguments(arguments) != arguments {
                continue;
            }
            let source = Application {
                definition: types.declaring_trait(member),
                subject,
                lifetimes,
                arguments,
            };
            if let Some(&normalized) = rewritten.get(&source) {
                copies.push((normalized.projection(member), right));
            }
        }
        for (shape, right) in copies {
            self.record_equation(checker.typed.types.intern(shape), right);
        }
    }

    // Associated type shorthand names bounds written on a parameter.
    pub(in crate::names::types::declarations::traits) fn written_bound(
        &self,
        goal: Application,
    ) -> bool {
        self.normalized
            .subjects
            .as_ref()
            .is_none_or(|subjects| !subjects.contains(&goal))
    }

    pub(in crate::names::types) fn record_equation(&mut self, left: TypeId, right: TypeId) {
        self.record_ordinary_equation(left, right, false);
    }

    // A method's `F: Feed<Item = Self::Part>` contributes one equation.
    // Selecting the impl's `Part` changes its right side. Update that
    // promise before adding the selected clauses so the two spellings do
    // not conflict. Leave other results and actual conflicts untouched.
    pub(in crate::names::types::declarations::traits) fn select_equation_result(
        &mut self,
        left: TypeId,
        original: TypeId,
        result: TypeId,
    ) {
        if let Some(Some(known)) = self
            .equations
            .as_mut()
            .and_then(|equations| equations.map.get_mut(&left))
            && *known == original
        {
            *known = result;
        }
    }

    pub(super) fn record_inherited_equation(&mut self, left: TypeId, right: TypeId) {
        self.record_ordinary_equation(left, right, true);
    }

    fn resolve_equation_chain(
        map: &HashMap<TypeId, Option<TypeId>>,
        start: TypeId,
    ) -> Option<TypeId> {
        let step = |ty: TypeId| match map.get(&ty).copied() {
            Some(Some(next)) if next != ty => Ok(Some(next)),
            Some(None) => Err(()),
            _ => Ok(None),
        };
        let mut slow = start;
        let mut fast = start;
        loop {
            match step(fast) {
                Err(()) => return None,
                Ok(None) => return Some(fast),
                Ok(Some(next)) => fast = next,
            }
            match step(fast) {
                Err(()) => return None,
                Ok(None) => return Some(fast),
                Ok(Some(next)) => fast = next,
            }
            let Ok(Some(next)) = step(slow) else {
                return None;
            };
            slow = next;
            if slow == fast {
                return None;
            }
        }
    }

    fn creates_equation_cycle(
        map: &HashMap<TypeId, Option<TypeId>>,
        left: TypeId,
        unified: TypeId,
    ) -> bool {
        if unified == left {
            return true;
        }
        let step = |ty: TypeId| match map.get(&ty).copied() {
            Some(Some(next)) if next != ty => Some(next),
            _ => None,
        };
        let mut slow = unified;
        let mut fast = unified;
        loop {
            let Some(next) = step(fast) else {
                return false;
            };
            if next == left {
                return true;
            }
            fast = next;
            let Some(next) = step(fast) else {
                return false;
            };
            if next == left {
                return true;
            }
            fast = next;
            let Some(next) = step(slow) else {
                return false;
            };
            slow = next;
            if slow == fast {
                return true;
            }
        }
    }

    fn record_ordinary_equation(&mut self, left: TypeId, right: TypeId, inherited: bool) {
        let equations = self.equations.get_or_insert_with(Box::default);
        let existing = equations.map.get(&left).copied();
        match existing {
            None => {
                equations.map.insert(left, Some(right));
            }
            Some(Some(previous)) if previous == right => {}
            Some(Some(previous)) => {
                if let (Some(a), Some(b)) = (
                    Self::resolve_equation_chain(&equations.map, previous),
                    Self::resolve_equation_chain(&equations.map, right),
                ) && a == b
                    && a != left
                {
                    equations.map.insert(left, Some(a));
                    return;
                }
                if let Some(conflicts) = self.conflicting_equations.get_mut() {
                    conflicts.push((left, previous, false));
                    conflicts.push((left, right, inherited));
                }
                equations.ambiguous.push((left, previous));
                equations.ambiguous.push((left, right));
                equations.map.insert(left, None);
            }
            Some(None) => {
                if let Some(conflicts) = self.conflicting_equations.get_mut() {
                    conflicts.push((left, right, inherited));
                }
                equations.ambiguous.push((left, right));
            }
        }
    }

    pub(super) fn reconcile_equations(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
    ) -> Result<()> {
        let Some(equations) = self.equations.as_deref() else {
            return Ok(());
        };
        if equations.ambiguous.is_empty() {
            return Ok(());
        }
        let mut groups: Vec<AmbiguousGroup> = Vec::new();
        let mut group_by_left: HashMap<TypeId, usize> = HashMap::default();
        for &(left, right) in &equations.ambiguous {
            if let Some(&gid) = group_by_left.get(&left) {
                groups[gid].rights.push(right);
            } else {
                let gid = groups.len();
                group_by_left.insert(left, gid);
                groups.push(AmbiguousGroup {
                    left,
                    rights: vec![right],
                    resolved: false,
                    queued: true,
                });
            }
        }
        let mut queue: VecDeque<usize> = (0..groups.len()).collect();
        let mut dependents: HashMap<TypeId, Vec<usize>> = HashMap::default();
        let mut registered: HashSet<(TypeId, usize)> = HashSet::default();
        let mut batch: Vec<(usize, usize, usize)> = Vec::new();
        let mut work_rights: Vec<TypeId> = Vec::new();
        let mut newly_committed: Vec<(usize, TypeId)> = Vec::new();
        let mut walk_stack: Vec<TypeId> = Vec::new();
        let mut walk_seen: HashSet<TypeId> = HashSet::default();
        let mut any_resolved = false;
        while !queue.is_empty() {
            batch.clear();
            work_rights.clear();
            newly_committed.clear();
            while let Some(gid) = queue.pop_front() {
                groups[gid].queued = false;
                if groups[gid].resolved {
                    continue;
                }
                checker.spend_trait_work(source)?;
                let start = work_rights.len();
                work_rights.extend_from_slice(&groups[gid].rights);
                batch.push((gid, start, work_rights.len()));
            }
            if batch.is_empty() {
                break;
            }
            self.normalize_equations(checker, source, &mut work_rights, 0)?;
            for &(gid, start, end) in &batch {
                let slice = &work_rights[start..end];
                groups[gid].rights.copy_from_slice(slice);
                if let Some((&first, rest)) = slice.split_first()
                    && first != groups[gid].left
                    && rest.iter().all(|&ty| ty == first)
                {
                    newly_committed.push((gid, first));
                } else {
                    walk_seen.clear();
                    for &right in slice {
                        collect_unresolved_equation_deps(
                            &checker.typed.types,
                            right,
                            (&group_by_left, &groups),
                            (groups[gid].left, gid),
                            (&mut walk_stack, &mut walk_seen),
                            &mut EquationDeps {
                                dependents: &mut dependents,
                                registered: &mut registered,
                            },
                        );
                    }
                }
            }
            if newly_committed.is_empty() {
                break;
            }
            let equations = self.equations.as_deref_mut().ok_or(Missing("equations"))?;
            for &(gid, unified) in &newly_committed {
                let left = groups[gid].left;
                if Self::creates_equation_cycle(&equations.map, left, unified) {
                    continue;
                }
                equations.map.insert(left, Some(unified));
                groups[gid].resolved = true;
                any_resolved = true;
                if let Some(waiters) = dependents.remove(&left) {
                    for waiter in waiters {
                        if !groups[waiter].resolved && !groups[waiter].queued {
                            groups[waiter].queued = true;
                            queue.push_back(waiter);
                        }
                    }
                }
            }
        }
        if any_resolved {
            let equations = self.equations.as_deref_mut().ok_or(Missing("equations"))?;
            equations.ambiguous.retain(|&(entry, _)| {
                !group_by_left
                    .get(&entry)
                    .is_some_and(|&gid| groups[gid].resolved)
            });
        }
        Ok(())
    }
}

struct AmbiguousGroup {
    left: TypeId,
    rights: Vec<TypeId>,
    resolved: bool,
    queued: bool,
}

struct EquationDeps<'a> {
    dependents: &'a mut HashMap<TypeId, Vec<usize>>,
    registered: &'a mut HashSet<(TypeId, usize)>,
}

fn collect_unresolved_equation_deps(
    types: &Types,
    root: TypeId,
    (group_by_left, groups): (&HashMap<TypeId, usize>, &[AmbiguousGroup]),
    (self_left, gid): (TypeId, usize),
    (stack, seen): (&mut Vec<TypeId>, &mut HashSet<TypeId>),
    deps: &mut EquationDeps<'_>,
) {
    use crate::names::types::store::Child;
    if !types.contains_projection(root) {
        return;
    }
    stack.push(root);
    while let Some(ty) = stack.pop() {
        if !types.contains_projection(ty) || !seen.insert(ty) {
            continue;
        }
        if ty != self_left
            && let Some(&dep_gid) = group_by_left.get(&ty)
            && !groups[dep_gid].resolved
            && deps.registered.insert((ty, gid))
        {
            deps.dependents.entry(ty).or_default().push(gid);
        }
        types.for_each_child(ty, |child| match child {
            Child::Direct(inner) | Child::Pattern(inner) => stack.push(inner),
            Child::Projection(base, args) => {
                stack.push(base);
                types.for_each_type_argument(args, |inner| stack.push(inner));
                let (_, family_args) = types.arguments.family_arguments(args);
                types.for_each_type_argument(family_args, |inner| stack.push(inner));
            }
            Child::Opaque(args) | Child::Future(args) | Child::Coroutine(args) => {
                types.for_each_type_argument(args, |inner| stack.push(inner));
            }
            Child::Function(_, parameters, result) => {
                stack.extend_from_slice(types.lists.get(parameters));
                stack.push(result);
            }
            Child::Object(bounds) => {
                for &bound in types.object_bound_list(bounds) {
                    if let Some(inputs) = bound.inputs() {
                        types.for_each_type_argument(inputs.arguments, |inner| {
                            stack.push(inner);
                        });
                    }
                    if let Some(result) = bound.result() {
                        stack.push(result);
                    }
                }
            }
            Child::Item(signature, args) | Child::Generator(signature, args) => {
                stack.push(signature);
                types.for_each_type_argument(args, |inner| stack.push(inner));
            }
            Child::Closure(signature, args, env) => {
                stack.push(signature);
                stack.push(env);
                types.for_each_type_argument(args, |inner| stack.push(inner));
            }
        });
    }
}

#[derive(Default)]
struct ConcreteProjectionWalk {
    visited: HashSet<(TypeId, u32)>,
    local_seen: HashSet<(TypeId, u32)>,
    stack: Vec<(TypeId, u32)>,
    depth_zero: Vec<TypeId>,
    blanket: HashMap<DefId, bool>,
}

impl ConcreteProjectionWalk {
    fn collect(
        &mut self,
        assumptions: &Assumptions,
        checker: &mut Checker<'_>,
        source: Site,
        root: TypeId,
    ) -> Result<bool> {
        use crate::names::types::store::Child;
        if !checker.typed.types.contains_projection(root) {
            return Ok(false);
        }
        let mut found = false;
        self.local_seen.clear();
        self.stack.clear();
        self.stack.push((root, 0));
        while let Some((ty, depth)) = self.stack.pop() {
            if !checker.typed.types.contains_projection(ty) || !self.local_seen.insert((ty, depth))
            {
                continue;
            }
            let first_global = self.visited.insert((ty, depth));
            if let Shape::Projection(member, receiver, lifetimes, arguments) =
                checker.typed.types.get(ty)
            {
                let types = &checker.typed.types;
                let receiver_shape = types.get(receiver);
                let concrete_receiver = !matches!(
                    receiver_shape,
                    Shape::Parameter(..)
                        | Shape::Projection(..)
                        | Shape::Opaque(..)
                        | Shape::Object(..)
                );
                let blanket_receiver = if !concrete_receiver
                    && matches!(receiver_shape, Shape::Parameter(..) | Shape::Projection(..))
                    && types.arguments.family_arguments(arguments) == (List::EMPTY, List::EMPTY)
                {
                    let definition = types.declaring_trait(member);
                    let parent = Application {
                        definition,
                        subject: receiver,
                        lifetimes,
                        arguments,
                    };
                    if assumptions.contains(parent) {
                        false
                    } else {
                        match self.blanket.entry(definition) {
                            std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                            std::collections::hash_map::Entry::Vacant(entry) => {
                                *entry.insert(checker.has_blanket_candidate(source, definition)?)
                            }
                        }
                    }
                } else {
                    false
                };
                let types = &checker.typed.types;
                if concrete_receiver || blanket_receiver {
                    // Only collect depth-0 projections as ordinary equations;
                    // region-bearing projections inside higher-ranked binders
                    // stay inside their enclosing root and never detach.
                    if depth == 0 {
                        found = true;
                        if first_global {
                            self.depth_zero.push(ty);
                        }
                    } else if !types.has_regions(ty) {
                        found = true;
                    }
                }
                self.stack.push((receiver, depth));
                types.for_each_type_argument(arguments, |inner| {
                    self.stack.push((inner, depth));
                });
                let (_, family_args) = types.arguments.family_arguments(arguments);
                types.for_each_type_argument(family_args, |inner| {
                    self.stack.push((inner, depth));
                });
                continue;
            }
            let types = &checker.typed.types;
            types.for_each_child(ty, |child| match child {
                Child::Direct(inner) => self.stack.push((inner, depth)),
                Child::Opaque(arguments) => {
                    types.for_each_type_argument(arguments, |inner| {
                        self.stack.push((inner, depth));
                    });
                }
                Child::Function(binders, parameters, result) => {
                    let inner_depth = depth + binders;
                    self.stack.extend(
                        types
                            .lists
                            .get(parameters)
                            .iter()
                            .map(|&param| (param, inner_depth)),
                    );
                    self.stack.push((result, inner_depth));
                }
                Child::Projection(..)
                | Child::Future(_)
                | Child::Pattern(_)
                | Child::Object(_)
                | Child::Item(..)
                | Child::Closure(..)
                | Child::Generator(..)
                | Child::Coroutine(_) => {}
            });
        }
        Ok(found)
    }
}

pub(super) fn is_implied_supertrait_constraint(
    checker: &Checker<'_>,
    trait_def: DefId,
    self_type: TypeId,
    predicate_index: usize,
    site: Site,
    ty: TypeId,
) -> bool {
    let mut root = ty;
    let mut projected = false;
    while let Shape::Projection(_, base, ..) = checker.typed.types.get(root) {
        projected = true;
        root = base;
    }
    projected
        && root == self_type
        && !checker.indirect_self_bound(site)
        && checker
            .typed
            .traits
            .is_supertrait_predicate(trait_def, predicate_index)
}

#[cfg(test)]
mod equation_chain_tests {
    use super::*;

    #[test]
    fn resolve_equation_chain_handles_long_acyclic_chains_and_cycles() {
        let mut map: HashMap<TypeId, Option<TypeId>> = HashMap::default();
        // 32-link acyclic chain (exceeds the old 16-link cap).
        for index in 1..=32 {
            map.insert(TypeId::new(index), Some(TypeId::new(index + 1)));
        }
        assert_eq!(
            Assumptions::resolve_equation_chain(&map, TypeId::new(1)),
            Some(TypeId::new(33))
        );
        assert!(Assumptions::creates_equation_cycle(
            &map,
            TypeId::new(33),
            TypeId::new(1),
        ));
        assert!(!Assumptions::creates_equation_cycle(
            &map,
            TypeId::new(34),
            TypeId::new(1),
        ));

        // 24-node genuine cycle.
        let mut cycle: HashMap<TypeId, Option<TypeId>> = HashMap::default();
        for index in 100..124 {
            cycle.insert(TypeId::new(index), Some(TypeId::new(index + 1)));
        }
        cycle.insert(TypeId::new(124), Some(TypeId::new(100)));
        assert_eq!(
            Assumptions::resolve_equation_chain(&cycle, TypeId::new(100)),
            None
        );

        // Rho-shaped stem leading into a cycle.
        cycle.insert(TypeId::new(98), Some(TypeId::new(99)));
        cycle.insert(TypeId::new(99), Some(TypeId::new(100)));
        assert_eq!(
            Assumptions::resolve_equation_chain(&cycle, TypeId::new(98)),
            None
        );

        // Chain ending in an ambiguous entry returns None.
        map.insert(TypeId::new(33), None);
        assert_eq!(
            Assumptions::resolve_equation_chain(&map, TypeId::new(1)),
            None
        );
    }
}
