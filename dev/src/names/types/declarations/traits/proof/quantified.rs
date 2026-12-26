use super::{
    Application, Argument, Assumptions, Checker, Conditions, DefId, Error, Evidence, Failure, Goal,
    GoalOrigin, HashMap, HashSet, Kind, List, Missing, NonZeroU32, Outcome, Predicate, Region,
    RegionFact, RegionOrigin, RegionUnit, Relation, Result, Shape, Site, Syntax, Terms, TraitProof,
    TypeEnvironment, TypeId, TypedCrate, Types, UNIT, WitnessMode, cap_holds,
    projection_arguments_on_result, regions, selection,
};
use crate::names::types::FactResult;
use crate::names::types::regions::quantified::{Clause, Instantiation};

type EquationContext<'a> = (
    u32,
    Option<&'a mut SignatureEquationProof>,
    Option<(&'a mut Option<Clause>, &'a mut Instantiation)>,
);

#[derive(Default)]
pub(in crate::names::types) struct AnnotationPremise {
    pub(in crate::names::types::declarations::traits) clause: Option<Clause>,
    slots: Instantiation,
    occurrences: Vec<(u32, Region)>,
}

impl AnnotationPremise {
    pub(super) fn clear(&mut self) {
        self.clause = None;
    }

    pub(in crate::names::types::declarations::traits) fn bindings(&self) -> &[Option<Region>] {
        self.slots.bindings()
    }

    pub(in crate::names::types::declarations::traits) fn occurrences(&self) -> &[(u32, Region)] {
        &self.occurrences
    }

    pub(in crate::names::types) fn open(
        &self,
        unit: &mut RegionUnit,
        facts: &mut Vec<RegionFact>,
        source: Site,
    ) -> FactResult<()> {
        Self::publish(
            unit,
            facts,
            source,
            (self.bindings(), self.occurrences()),
            false,
        )
    }

    pub(in crate::names::types) fn open_with_anchors(
        &self,
        unit: &mut RegionUnit,
        facts: &mut Vec<RegionFact>,
        source: Site,
        anchors: &HashMap<Region, u32>,
        first: NonZeroU32,
    ) -> FactResult<()> {
        Self::publish_bound_witnesses(
            unit,
            facts,
            source,
            self.bindings().len(),
            self.occurrences(),
            |actual| {
                anchors
                    .get(&actual)
                    .map_or(Ok(actual), |&slot| Region::pending_at(first, slot))
            },
        )
    }

    pub(in crate::names::types::declarations::traits) fn publish(
        unit: &mut RegionUnit,
        facts: &mut Vec<RegionFact>,
        source: Site,
        (bindings, occurrences): (&[Option<Region>], &[(u32, Region)]),
        retain_exact_inputs: bool,
    ) -> FactResult<()> {
        if retain_exact_inputs {
            facts.extend(
                bindings
                    .iter()
                    .flatten()
                    .filter(|&&actual| matches!(actual, Region::Pending(_)))
                    .map(|&actual| RegionFact::equality(unit.root, source, actual, actual)),
            );
        }
        Self::publish_bound_witnesses(unit, facts, source, bindings.len(), occurrences, Ok)
    }

    fn publish_bound_witnesses(
        unit: &mut RegionUnit,
        facts: &mut Vec<RegionFact>,
        source: Site,
        count: usize,
        occurrences: &[(u32, Region)],
        anchor: impl Fn(Region) -> FactResult<Region>,
    ) -> FactResult<()> {
        let first = unit.next;
        for _ in 0..count {
            unit.fresh(facts, source, RegionOrigin::Inference);
        }
        for &(slot, actual) in occurrences {
            let witness = Region::pending_at(first, slot)?;
            facts.push(RegionFact::equality(
                unit.root,
                source,
                anchor(actual)?,
                witness,
            ));
        }
        Ok(())
    }
}

impl TraitProof {
    pub(in crate::names::types) fn annotation_premise(&self) -> Option<&AnnotationPremise> {
        self.annotation_premise
            .as_deref()
            .filter(|premise| premise.clause.is_some())
    }

    pub(in crate::names::types) fn select_annotation_premise(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        application: Application,
    ) -> Result<Option<&AnnotationPremise>> {
        if !assumptions.has_quantified_trait(application.definition) {
            return Ok(None);
        }
        let mut goal = Goal::from_application(&checker.typed.types, application);
        goal.assumption_only = true;
        goal.origin = Some(GoalOrigin::ProjectionAnnotation);
        terms.reset();
        if matches!(
            self.prove(checker, source, terms, assumptions, &goal, None)?,
            Outcome::Proven(Evidence::Assumed(_))
        ) {
            return Ok(self.annotation_premise());
        }
        Ok(None)
    }
}

#[derive(Default)]
pub(super) struct Witnesses {
    pub(super) depth: u32,
    pub(super) origins: Vec<(NonZeroU32, RegionOrigin)>,
    pub(super) bound_inputs: Vec<(TypeId, NonZeroU32)>,
}

impl Witnesses {
    pub(super) fn record(&mut self, id: NonZeroU32) {
        if self.depth != 0 {
            while self.origins.last().is_some_and(|&(last, _)| last >= id) {
                self.origins.pop();
            }
            self.origins
                .push((id, RegionOrigin::QuantifiedWitness(self.depth)));
        }
    }

    pub(super) fn current_universal_first(&self) -> Option<NonZeroU32> {
        if self.depth == 0 {
            return None;
        }
        let target = self.depth;
        let matches_depth =
            |origin| matches!(origin, RegionOrigin::QuantifiedUniversal(depth) if depth == target);
        let mut iter = self
            .origins
            .iter()
            .rev()
            .skip_while(|&&(_, origin)| !matches_depth(origin));
        let mut first = iter.next()?.0;
        for &(id, origin) in iter {
            if !matches_depth(origin) {
                break;
            }
            first = id;
        }
        Some(first)
    }
}

#[derive(Default)]
pub(in crate::names::types::declarations::traits) struct Premises {
    traits: HashMap<DefId, Vec<usize>>,
    receivers: HashMap<ReceiverKey, ReceiverClauses>,
    receiver_links: Vec<Option<NonZeroU32>>,
    rigid_arguments: HashMap<(DefId, List), Vec<usize>>,
    open_arguments: HashMap<DefId, Vec<usize>>,
    equations: HashMap<(DefId, EquationSubject), selection::Indices>,
    clauses: Vec<Clause>,
    seen: HashSet<Clause>,
    local: Option<Box<HashSet<Clause>>>,
    callable_inputs: Option<Box<HashMap<List, List>>>,
    receiver_substitution: regions::substitute::Substituter,
    elaborated: usize,
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
enum ReceiverKey {
    Parameter(DefId),
    Type(TypeId),
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
enum EquationSubject {
    Parameter(DefId),
    Opaque(u32),
    Other,
}

impl ReceiverKey {
    fn of(types: &Types, subject: TypeId) -> Self {
        match types.get(subject) {
            Shape::Parameter(def, _) => Self::Parameter(def),
            _ => Self::Type(subject),
        }
    }
}

struct ReceiverClauses {
    first: NonZeroU32,
    last: NonZeroU32,
    count: usize,
}

// The indexes are alternatives. Iterating one never needs storage for the
// other, and the ordered groups already hold the original clause indices.
struct PremiseCandidates<'a> {
    premises: &'a Premises,
    indices: PremiseIndices<'a>,
}

pub(super) struct CaptureEvidence<'a> {
    pairs: &'a [(Region, Region)],
    wide: Option<HashSet<(Region, Region)>>,
}

impl CaptureEvidence<'_> {
    fn relates(&self, actual: Region, expected: Region) -> bool {
        let pair = (actual, expected);
        self.wide
            .as_ref()
            .map_or_else(|| self.pairs.contains(&pair), |wide| wide.contains(&pair))
    }
}

enum PremiseIndices<'a> {
    Groups([&'a [usize]; 2]),
    Receiver(Option<NonZeroU32>, DefId),
}

impl Iterator for PremiseCandidates<'_> {
    type Item = Clause;

    fn next(&mut self) -> Option<Clause> {
        match &mut self.indices {
            PremiseIndices::Groups(groups) => {
                for group in groups {
                    if let Some((&index, rest)) = group.split_first() {
                        *group = rest;
                        return Some(self.premises.clauses[index]);
                    }
                }
                None
            }
            PremiseIndices::Receiver(current, definition) => {
                while let Some(slot) = *current {
                    let index = slot.get() as usize - 1;
                    *current = self.premises.receiver_links[index];
                    let clause = self.premises.clauses[index];
                    if matches!(clause.predicate, Predicate::Trait(goal) if goal.definition == *definition)
                    {
                        return Some(clause);
                    }
                }
                None
            }
        }
    }
}

#[derive(Default)]
pub(in crate::names::types) struct EquationMatchWork {
    terms: Terms,
    slots: Instantiation,
    pub(super) substitute: regions::substitute::Substituter,
}

#[derive(Default)]
pub(in crate::names::types) struct DispatchEquation {
    work: EquationMatchWork,
    selected: Option<Clause>,
    bindings: Instantiation,
}

impl DispatchEquation {
    pub(in crate::names::types) fn selected(&self) -> Option<(Clause, &[Option<Region>])> {
        self.selected
            .map(|clause| (clause, self.bindings.bindings()))
    }

    pub(in crate::names::types) fn compare_result(
        &mut self,
        checker: &Checker<'_>,
        source: Site,
        result: TypeId,
    ) -> Result<()> {
        let terms = &mut self.work.terms;
        terms
            .relate(
                &checker.typed.types,
                result.into(),
                result.into(),
                Relation::TraitHeader,
                true,
            )
            .map_err(|failure| checker.error(source, failure.message()))
    }

    pub(in crate::names::types) fn result_regions(&self) -> &[(Region, Region)] {
        &self.work.terms.region_pairs
    }

    pub(in crate::names::types::declarations::traits) fn rebuild_result(
        &mut self,
        types: &mut Types,
    ) -> FactResult<TypeId> {
        let Predicate::ProjectionEq(_, result) = self
            .selected
            .ok_or(Missing("selected dispatch equation"))?
            .predicate
        else {
            unreachable!()
        };
        self.work.substitute.reset();
        Ok(self
            .work
            .substitute
            .rewrite(types, result, 0, &|region, inner| {
                self.bindings.result_region(region, (inner, 0))
            }))
    }
}

pub(super) struct SignatureEquationProof {
    proof: regions::Proof,
    binders: u32,
    next: u32,
    candidates: Vec<(Clause, std::ops::Range<usize>)>,
    bindings: Vec<Option<Region>>,
    referenced: Vec<u32>,
    captures: Vec<u32>,
    aliases: Vec<Region>,
    walk: regions::types::Walk,
    comparison: Vec<Region>,
    substitute: regions::substitute::Substituter,
    saved: Option<Box<SignatureEquationTemplates>>,
    pub(super) uses_captures: bool,
    pub(super) empty_capture: bool,
}

#[derive(Default)]
struct SignatureEquationTemplates {
    clauses: Vec<(Clause, std::ops::Range<usize>)>,
    bindings: Vec<Option<Region>>,
}

impl SignatureEquationProof {
    pub(super) fn new(binders: u32) -> Self {
        Self {
            proof: regions::Proof::default(),
            binders,
            next: 0,
            candidates: Vec::new(),
            bindings: Vec::new(),
            referenced: Vec::new(),
            captures: Vec::new(),
            aliases: Vec::new(),
            walk: regions::types::Walk::default(),
            comparison: Vec::new(),
            substitute: regions::substitute::Substituter::default(),
            saved: None,
            uses_captures: false,
            empty_capture: false,
        }
    }

    fn candidate(&mut self, clause: Clause, slots: &Instantiation) {
        let start = self.bindings.len();
        self.bindings.extend_from_slice(slots.bindings());
        self.candidates.push((clause, start..self.bindings.len()));
        if let Some(saved) = &mut self.saved {
            let start = saved.bindings.len();
            saved.bindings.extend_from_slice(slots.bindings());
            saved.clauses.push((clause, start..saved.bindings.len()));
        }
    }

    pub(super) fn save_comparison(&mut self) -> usize {
        self.saved.get_or_insert_with(Box::default).clauses.len()
    }

    pub(super) fn finish_comparison(
        &mut self,
        start: usize,
        matched: bool,
    ) -> FactResult<std::ops::Range<usize>> {
        let saved = self
            .saved
            .as_mut()
            .ok_or(Missing("saved signature comparison"))?;
        if !matched && let Some((_, bindings)) = saved.clauses.get(start) {
            saved.bindings.truncate(bindings.start);
            saved.clauses.truncate(start);
        }
        Ok(start..saved.clauses.len())
    }

    pub(super) fn replay_comparison(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        comparison: std::ops::Range<usize>,
    ) -> Result<()> {
        let saved = self.saved.as_ref().ok_or(Missing("saved state"))?;
        for &(clause, ref bindings) in &saved.clauses[comparison] {
            let start = self.bindings.len();
            self.bindings
                .extend_from_slice(&saved.bindings[bindings.clone()]);
            self.candidates.push((clause, start..self.bindings.len()));
        }
        self.retain(checker, source)
    }

    fn retain(&mut self, checker: &mut Checker<'_>, source: Site) -> Result<()> {
        let mut base = self.next;
        let mut end = base;
        for (index, (clause, bindings)) in self.candidates.drain(..).enumerate() {
            let Predicate::ProjectionEq(left, right) = clause.predicate else {
                unreachable!()
            };
            self.captures.clear();
            for ty in [left, right] {
                self.captures.extend(
                    self.walk
                        .summary(&checker.typed, ty)
                        .free
                        .iter()
                        .filter_map(|region| match *region {
                            Region::Bound { depth: 1, index } if index < self.binders => {
                                Some(index)
                            }
                            _ => None,
                        }),
                );
            }
            self.captures.sort_unstable();
            self.captures.dedup();
            if self.walk.exhausted {
                return Err(checker.error(source, "region contract work budget exhausted"));
            }
            if !self.captures.is_empty() {
                self.uses_captures = true;
                self.empty_capture |= clause.regions == 0;
            }
            let preceding = if index == 0 { self.next } else { base };
            let local_opens = if index == 0 { 3 } else { 1 } * clause.regions;
            end = end.max(preceding + local_opens + u32::try_from(self.captures.len())?);
            if end as usize >= regions::LIMIT {
                return Err(checker.error(source, "region contract work budget exhausted"));
            }
            if clause.regions == 0 && self.captures.is_empty() {
                continue;
            }
            let bindings = &mut self.bindings[bindings];
            let mut binders = self.binders;
            let compact = binders as usize > bindings.len() + self.captures.len();
            if compact {
                // A comparison only needs the declaration lifetimes it
                // matched. Keep their identities distinct without starting
                // a full signature-sized region graph for each projection.
                self.referenced.clear();
                self.referenced.extend_from_slice(&self.captures);
                self.referenced
                    .extend(bindings.iter().filter_map(|binding| match *binding {
                        Some(Region::Bound { depth: 0, index }) if index < binders => Some(index),
                        _ => None,
                    }));
                self.referenced.sort_unstable();
                self.referenced.dedup();
                for binding in &mut *bindings {
                    if let Some(Region::Bound { depth: 0, index }) = binding
                        && let Ok(rank) = self.referenced.binary_search(index)
                    {
                        *index = u32::try_from(rank)?;
                    }
                }
                binders = u32::try_from(self.referenced.len())?;
            }
            // Independent alternatives share the caller's two opening
            // scopes. Each comparison gets its own region constraints.
            self.proof.start_declaration_scope(binders, preceding);
            if index == 0 {
                for &binding in bindings.iter() {
                    self.proof.alias_declaration_region(
                        &checker.typed,
                        source,
                        binding.unwrap_or(Region::Static),
                    );
                }
            }
            self.aliases.clear();
            for &slot in &self.captures {
                let index = if compact {
                    u32::try_from(
                        self.referenced
                            .binary_search(&slot)
                            .map_err(|_| Missing("referenced region slot"))?,
                    )?
                } else {
                    slot
                };
                self.aliases.push(self.proof.alias_declaration_region(
                    &checker.typed,
                    source,
                    Region::Bound { depth: 0, index },
                ));
            }
            let mut captured = clause;
            if !self.captures.is_empty() {
                captured.predicate = regions::quantified::rewrite(
                    &mut checker.typed.types,
                    &mut self.substitute,
                    clause.predicate,
                    &|region, nesting| match region {
                        Region::Bound { depth, index } if depth == nesting + 1 => self
                            .captures
                            .binary_search(&index)
                            .ok()
                            .map_or(region, |slot| self.aliases[slot]),
                        _ => region,
                    },
                );
            }
            if index == 0 {
                for &binding in bindings.iter() {
                    self.proof.alias_declaration_region(
                        &checker.typed,
                        source,
                        binding.unwrap_or(Region::Static),
                    );
                }
                base = self.proof.declaration_witness_base().get() - 1;
            }
            self.comparison.clear();
            for &binding in bindings.iter() {
                self.comparison.push(self.proof.alias_declaration_region(
                    &checker.typed,
                    source,
                    binding.unwrap_or(Region::Static),
                ));
            }
            self.proof.check(checker.graph, source)?;
            // The comparison owns this substitution. The later body
            // environment may substitute a different set of aliases.
            if captured != clause && clause.regions != 0 && checker.inspect_generics {
                checker.typed.intern_quantified(captured);
            }
            self.substitute.with_reversed_tuples(|substitute| {
                captured.open(&mut checker.typed.types, substitute, &self.comparison);
            });
        }
        self.next = end;
        self.bindings.clear();
        Ok(())
    }
}

impl Premises {
    pub(super) fn len(&self) -> usize {
        self.clauses.len()
    }

    pub(super) fn clear(&mut self) {
        self.traits.clear();
        self.receivers.clear();
        self.receiver_links.clear();
        self.rigid_arguments.clear();
        self.open_arguments.clear();
        self.equations.clear();
        self.clauses.clear();
        self.seen.clear();
        if let Some(clauses) = &mut self.local {
            clauses.clear();
        }
        if let Some(inputs) = &mut self.callable_inputs {
            inputs.clear();
        }
        self.elaborated = 0;
    }

    pub(super) fn under_signature_binders(
        &self,
        typed: &mut TypedCrate,
        depth: u32,
        target: Application,
    ) -> Box<Self> {
        let mut scoped = Box::<Self>::default();
        let mut shift = regions::substitute::Substituter::default();
        for &clause in &self.clauses {
            // The method's own quantified input can prove the parent
            // trait without supplying its associated value. Select that
            // value from an impl using the other header premises.
            if matches!(clause.predicate, Predicate::Trait(goal)
                if goal.definition == target.definition && goal.subject == target.subject
                    && goal.arguments == target.arguments)
            {
                continue;
            }
            // The quantified premise binds its own innermost slots. Move
            // only its free inputs past the method signature's binders.
            let predicate = regions::quantified::rewrite(
                &mut typed.types,
                &mut shift,
                clause.predicate,
                &|region, inner| match region {
                    Region::Bound { depth: slot, .. } if slot > inner => {
                        regions::substitute::shift(region, depth)
                    }
                    _ => region,
                },
            );
            scoped.insert_local(
                typed,
                Clause {
                    predicate,
                    ..clause
                },
            );
        }
        scoped.index_receivers(&mut typed.types);
        scoped
    }

    pub(super) fn insert_local(&mut self, typed: &TypedCrate, clause: Clause) {
        if typed.quantified_id(clause).is_none() {
            self.local.get_or_insert_with(Box::default).insert(clause);
        }
        self.insert(&typed.types, clause);
    }

    fn publish_local(&self, typed: &mut TypedCrate, clause: Clause) {
        if self
            .local
            .as_ref()
            .is_some_and(|local| local.contains(&clause))
        {
            typed.intern_quantified(clause);
        }
    }

    pub(super) fn insert(&mut self, types: &Types, clause: Clause) {
        if !matches!(
            clause.predicate,
            Predicate::Trait(_) | Predicate::ProjectionEq(..)
        ) || !self.seen.insert(clause)
        {
            return;
        }
        let index = self.clauses.len();
        match clause.predicate {
            Predicate::Trait(goal) => {
                self.traits.entry(goal.definition).or_default().push(index);
                if goal.arguments != List::EMPTY {
                    if Self::exact_arguments(types, goal.arguments) {
                        self.rigid_arguments
                            .entry((goal.definition, goal.arguments))
                            .or_default()
                            .push(index);
                    } else {
                        self.open_arguments
                            .entry(goal.definition)
                            .or_default()
                            .push(index);
                    }
                }
            }
            Predicate::ProjectionEq(left, _) => {
                selection::insert_index(
                    &mut self.equations,
                    Self::equation_key(types, left),
                    crate::arena_index::offset(index),
                );
            }
            _ => unreachable!(),
        }
        self.clauses.push(clause);
    }

    pub(super) fn elaborate(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        certify: bool,
        implied: &mut Vec<Clause>,
    ) -> Result<Vec<Clause>> {
        let mut uncertified = Vec::new();
        let mut withheld = None;
        let source_parents = certify && checker.graph.has_source_sysroot();
        let mut unchecked = 0;
        loop {
            let clause = if let Some(&clause) = self.clauses.get(self.elaborated) {
                self.elaborated += 1;
                clause
            } else if let Some(&clause) = uncertified.get(unchecked) {
                unchecked += 1;
                clause
            } else {
                break;
            };
            if let Predicate::Trait(goal) = clause.predicate {
                let proven = source_parents && self.seen.contains(&clause);
                Self::expand_trait(checker, source, goal, clause.regions, |types, derived| {
                    if matches!(
                        derived.predicate,
                        Predicate::Type(..) | Predicate::Capability(..) | Predicate::Region(..)
                    ) {
                        if self.seen.insert(derived) {
                            implied.push(derived);
                        }
                    } else if certify
                        && matches!(derived.predicate, Predicate::Trait(parent)
                        if projection_arguments_on_result(types, parent)
                            && !(proven && super::assumptions::forwards_projected_inputs(types, goal, parent)))
                    {
                        if !self.seen.contains(&derived)
                            && withheld
                                .get_or_insert_with(HashSet::default)
                                .insert(derived)
                        {
                            uncertified.push(derived);
                        }
                    } else {
                        self.insert(types, derived);
                    }
                })?;
            }
        }
        Ok(uncertified)
    }

    fn expand_trait(
        checker: &mut Checker<'_>,
        source: Site,
        goal: Application,
        regions: u32,
        mut retain: impl FnMut(&Types, Clause),
    ) -> Result<()> {
        let Some(schema) = checker.typed.traits.schemas.get(&goal.definition).copied() else {
            return Ok(());
        };
        checker.require_trait_environment(goal.definition)?;
        let identity = checker.typed.traits.identities[&goal.definition];
        let headers = checker.typed.traits.supertraits.get(&goal.definition);
        let written = checker.owner_predicates(goal.definition);
        if headers.is_none_or(Vec::is_empty) && written.is_empty() {
            return Ok(());
        }
        let supers: Vec<_> = headers
            .into_iter()
            .flatten()
            .map(|&(_, goal)| Predicate::Trait(goal))
            .chain(
                written
                    .iter()
                    .enumerate()
                    .filter_map(|(index, &(site, predicate))| {
                        if checker.indirect_self_bound(site) {
                            return None;
                        }
                        let inherits_inner = |inner: Predicate| match inner {
                            Predicate::Trait(required) => {
                                required.subject == identity.subject
                                    || !checker.has_erased_binder(site)
                                        && super::assumptions::is_implied_supertrait_constraint(
                                            checker,
                                            goal.definition,
                                            identity.subject,
                                            index,
                                            site,
                                            required.subject,
                                        )
                            }
                            Predicate::ProjectionEq(left, _) => {
                                !checker.has_erased_binder(site)
                                    && (matches!(checker.typed.types.get(left),
                            Shape::Projection(_, subject, ..) if subject == identity.subject)
                                        || super::assumptions::is_implied_supertrait_constraint(
                                            checker,
                                            goal.definition,
                                            identity.subject,
                                            index,
                                            site,
                                            left,
                                        ))
                            }
                            Predicate::Type(ty, _) | Predicate::Capability(ty, ..) => {
                                ty == identity.subject
                                    || !checker.has_erased_binder(site)
                                        && super::assumptions::is_implied_supertrait_constraint(
                                            checker,
                                            goal.definition,
                                            identity.subject,
                                            index,
                                            site,
                                            ty,
                                        )
                            }
                            _ => false,
                        };
                        let inherits = match predicate {
                            Predicate::ForAll(id) => {
                                inherits_inner(checker.typed.quantified(id).predicate)
                            }
                            other => inherits_inner(other),
                        };
                        inherits.then_some(predicate)
                    }),
            )
            .collect();
        if supers.is_empty() {
            return Ok(());
        }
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
        let mut scratch = regions::substitute::Substituter::default();
        for predicate in supers {
            env.checker.spend_trait_work(source)?;
            if let Predicate::ForAll(id) = predicate {
                let inner = env.quantified_clause(id)?;
                let flattened = regions::quantified::rewrite(
                    &mut env.checker.typed.types,
                    &mut scratch,
                    inner.predicate,
                    &|region, depth| match region {
                        Region::Bound { depth: d, index } if d == depth => Region::Bound {
                            depth,
                            index: index + regions,
                        },
                        Region::Bound { depth: d, index } if d > depth => Region::Bound {
                            depth: d - 1,
                            index,
                        },
                        _ => region,
                    },
                );
                retain(
                    &env.checker.typed.types,
                    Clause {
                        regions: regions + inner.regions,
                        predicate: flattened,
                    },
                );
            } else {
                let predicate = env.predicate(predicate)?;
                retain(&env.checker.typed.types, Clause { regions, predicate });
            }
        }
        Ok(())
    }

    pub(super) fn index_receivers(&mut self, types: &mut Types) {
        for index in self.receiver_links.len()..self.clauses.len() {
            self.receiver_links.push(None);
            let Some(subject) = self.receiver_subject(types, index) else {
                continue;
            };
            let id = crate::arena_index::slot(index);
            match self.receivers.entry(subject) {
                std::collections::hash_map::Entry::Occupied(mut entry) => {
                    let chain = entry.get_mut();
                    self.receiver_links[chain.last.get() as usize - 1] = Some(id);
                    chain.last = id;
                    chain.count += 1;
                }
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(ReceiverClauses {
                        first: id,
                        last: id,
                        count: 1,
                    });
                }
            }
        }
    }

    fn receiver_subject(&mut self, types: &mut Types, index: usize) -> Option<ReceiverKey> {
        let Predicate::Trait(goal) = self.clauses[index].predicate else {
            return None;
        };
        if !matches!(
            types.get(goal.subject),
            Shape::Parameter(..) | Shape::Projection(..) | Shape::Opaque(..) | Shape::Object(..)
        ) {
            return None;
        }
        let head = Application {
            lifetimes: List::EMPTY,
            arguments: List::EMPTY,
            ..goal
        };
        let subject = if types.has_regions(head.subject) {
            super::super::super::generics::rebase_callable_goal(
                types,
                &mut self.receiver_substitution,
                head,
                1,
            )?
            .subject
        } else {
            head.subject
        };
        Some(ReceiverKey::of(types, subject))
    }

    fn receiver_candidates(
        &self,
        key: ReceiverKey,
        subject: TypeId,
    ) -> impl Iterator<Item = (Application, u32)> + '_ {
        let first = self.receivers.get(&key).map(|chain| chain.first);
        self.receiver_indices(first).map(move |index| {
            let Clause {
                predicate: Predicate::Trait(goal),
                regions,
            } = self.clauses[index]
            else {
                unreachable!()
            };
            (Application { subject, ..goal }, regions)
        })
    }

    fn receiver_indices(
        &self,
        mut current: Option<NonZeroU32>,
    ) -> impl Iterator<Item = usize> + '_ {
        std::iter::from_fn(move || {
            let index = current?.get() as usize - 1;
            current = self.receiver_links[index];
            Some(index)
        })
    }

    fn candidates(
        &self,
        types: &Types,
        definition: DefId,
        key: Option<Application>,
        subject: Option<TypeId>,
    ) -> PremiseCandidates<'_> {
        let exact = key.filter(|key| {
            key.arguments != List::EMPTY && Self::exact_arguments(types, key.arguments)
        });
        let (first, second) = if let Some(key) = exact {
            (
                self.rigid_arguments.get(&(definition, key.arguments)),
                self.open_arguments.get(&definition),
            )
        } else {
            (self.traits.get(&definition), None)
        };
        let first = first.map_or(&[][..], Vec::as_slice);
        let second = second.map_or(&[][..], Vec::as_slice);
        if let Some(key) = subject
            .filter(|&subject| {
                matches!(
                    types.get(subject),
                    Shape::Parameter(..) | Shape::Opaque(_, _, List::EMPTY, List::EMPTY)
                )
            })
            .map(|subject| ReceiverKey::of(types, subject))
        {
            // These receivers can match only themselves. An opaque with
            // captures may still need to open the clause's local slots.
            let chain = self.receivers.get(&key);
            if chain.map_or(0, |chain| chain.count) <= first.len() + second.len() {
                return PremiseCandidates {
                    premises: self,
                    indices: PremiseIndices::Receiver(chain.map(|chain| chain.first), definition),
                };
            }
        }
        PremiseCandidates {
            premises: self,
            indices: PremiseIndices::Groups([first, second]),
        }
    }

    fn exact_arguments(types: &Types, arguments: List) -> bool {
        types.arguments.get(arguments).iter().all(|&argument| {
            matches!(argument, Argument::Type(ty) if ty.concrete().is_some_and(|ty| {
                matches!(types.get(ty), Shape::Aggregate(_, _, List::EMPTY, List::EMPTY))
            })) || selection::exact_argument(types, argument)
        })
    }

    pub(super) fn has_equations(&self) -> bool {
        !self.equations.is_empty()
    }

    pub(super) fn clause_count(&self) -> usize {
        self.clauses.len()
    }

    pub(in crate::names::types::declarations::traits) fn has_trait(
        &self,
        definition: DefId,
    ) -> bool {
        self.traits.contains_key(&definition)
    }

    fn equation_key(types: &Types, projection: TypeId) -> (DefId, EquationSubject) {
        let Shape::Projection(member, receiver, ..) = types.get(projection) else {
            unreachable!()
        };
        // Both rigid parameters and opaque declarations match by identity.
        // Captures of the same opaque still need structural matching.
        let subject = match types.get(receiver) {
            Shape::Parameter(definition, _) => EquationSubject::Parameter(definition),
            Shape::Opaque(id, ..) => EquationSubject::Opaque(id.index),
            _ => EquationSubject::Other,
        };
        (member, subject)
    }

    pub(super) fn equation(
        &self,
        checker: &mut Checker<'_>,
        source: Site,
        (projection, assumptions): (TypeId, &Assumptions),
        (nesting, mut signature, mut dispatch): EquationContext<'_>,
        work: &mut EquationMatchWork,
        captures: Option<&CaptureEvidence<'_>>,
    ) -> Result<Option<TypeId>> {
        let Some(index) = self
            .equations
            .get(&Self::equation_key(&checker.typed.types, projection))
        else {
            return Ok(None);
        };
        let index_count = index.as_slice().len();
        let EquationMatchWork {
            terms,
            slots,
            substitute,
        } = work;
        terms.reset();
        let mut result = None;
        for &index in index.as_slice() {
            checker.spend_trait_work(source)?;
            let clause = self.clauses[index as usize];
            let Predicate::ProjectionEq(mut left, right) = clause.predicate else {
                unreachable!()
            };
            let mut target = projection;
            let types = &mut checker.typed.types;
            let Shape::Projection(member, formal, formal_lifetimes, formal_args) = types.get(left)
            else {
                unreachable!()
            };
            let Shape::Projection(_, actual, actual_lifetimes, actual_args) = types.get(projection)
            else {
                unreachable!()
            };
            if same_object_receiver(types, substitute, formal, actual, nesting) {
                left = types.intern(Shape::Projection(
                    member,
                    UNIT,
                    formal_lifetimes,
                    formal_args,
                ));
                target = types.intern(Shape::Projection(
                    member,
                    UNIT,
                    actual_lifetimes,
                    actual_args,
                ));
            }
            let mut match_inputs = |types: &Types, left: TypeId| {
                terms.relate(
                    types,
                    left.into(),
                    target.into(),
                    Relation::TraitHeader,
                    true,
                )
            };
            let matched = match_inputs(&checker.typed.types, left);
            let normalized =
                if matches!(matched, Err(Failure::Mismatch | Failure::OpaqueProjection)) {
                    if checker.graph.callable_output_member() == Some(member) {
                        self.normalized_callable_input(formal_args)
                    } else {
                        assumptions.normalized_quantified_arguments(checker, source, left)?
                    }
                } else {
                    None
                };
            let matched = if let Some(arguments) = normalized {
                let Shape::Projection(_, subject, regions, _) = checker.typed.types.get(left)
                else {
                    unreachable!()
                };
                let normalized = checker
                    .typed
                    .types
                    .intern(Shape::Projection(member, subject, regions, arguments));
                match_inputs(&checker.typed.types, normalized)
            } else {
                matched
            };
            match matched {
                Ok(()) => {}
                Err(Failure::Budget) => {
                    return Err(checker.error(source, Failure::Budget.message()));
                }
                Err(_) => continue,
            }
            slots.reset(clause.regions);
            if !terms.region_pairs.iter().all(|&(formal, actual)| {
                let expected = slots.bind_at(formal, actual, nesting);
                expected == actual
                    || captures.is_some_and(|captures| {
                        matches!(formal, Region::Bound { depth: 1.., .. })
                            && matches!(actual, Region::Pending(_))
                            && captures.relates(actual, expected)
                    })
            }) {
                continue;
            }
            if index_count == 1
                && let Some(proof) = signature.as_deref_mut()
            {
                proof.candidate(clause, slots);
                proof.retain(checker, source)?;
            }
            substitute.reset();
            let applied =
                substitute.rewrite(&mut checker.typed.types, right, 0, &|region, inner| {
                    slots.result_region(region, (inner, nesting))
                });
            if result
                .replace(applied)
                .is_some_and(|previous| previous != applied)
            {
                if let Some(proof) = signature {
                    proof.candidates.clear();
                    proof.bindings.clear();
                }
                return Ok(None);
            }
            if index_count != 1
                && let Some(proof) = signature.as_deref_mut()
            {
                proof.candidate(clause, slots);
            }
            if let Some((selected, bindings)) = &mut dispatch
                && selected.is_none()
            {
                **selected = Some(clause);
                bindings.copy_from(slots);
            }
        }
        if let Some(proof) = signature {
            proof.retain(checker, source)?;
        }
        Ok(result)
    }

    fn normalized_callable_input(&self, arguments: List) -> Option<List> {
        self.callable_inputs.as_ref()?.get(&arguments).copied()
    }

    pub(super) fn aliases(
        &mut self,
        typed: &mut TypedCrate,
        substitute: &mut regions::substitute::Substituter,
        arguments: &[Region],
    ) {
        let original = self.clauses.len();
        let mut changed_receiver = false;
        for index in 0..original {
            let mut clause = self.clauses[index];
            clause.substitute_outer(&mut typed.types, substitute, arguments);
            if clause != self.clauses[index] {
                changed_receiver |= matches!((clause.predicate, self.clauses[index].predicate),
                    (Predicate::Trait(after), Predicate::Trait(before)) if after.subject != before.subject);
                typed.intern_quantified(clause);
                self.seen.remove(&self.clauses[index]);
                self.seen.insert(clause);
                self.clauses[index] = clause;
            }
        }
        if changed_receiver {
            self.receivers.clear();
            self.receiver_links.clear();
        }
    }
}

impl Assumptions {
    pub(in crate::names::types) fn normalize_source_callable_premises(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        first: usize,
    ) -> Result<()> {
        if !self.source_body {
            return Ok(());
        }
        let Some(premises) = &self.quantified else {
            return Ok(());
        };
        let output = checker.graph.callable_output_member();
        let mut unique = HashSet::default();
        let mut lists = Vec::new();
        let mut inputs = Vec::new();
        for &clause in &premises.clauses[first..] {
            let types = &checker.typed.types;
            let arguments = match clause.predicate {
                Predicate::Trait(goal) if checker.graph.source_call_trait(goal.definition) => {
                    goal.arguments
                }
                Predicate::ProjectionEq(left, _) => match types.get(left) {
                    Shape::Projection(member, _, _, arguments) if Some(member) == output => {
                        arguments
                    }
                    _ => continue,
                },
                _ => continue,
            };
            if let [Argument::Type(input)] = *types.arguments.get(arguments)
                && let Some(input) = input.concrete()
                && types.contains_projection(input)
                && premises.normalized_callable_input(arguments).is_none()
                && unique.insert(arguments)
            {
                lists.push(arguments);
                inputs.push(input);
            }
        }
        if !inputs.is_empty() {
            // Trait premises and Output equations use the same argument
            // view. Formation only replaces projections with no region debt.
            TraitProof::default().normalize_formed_predicate_types(
                checker,
                source,
                self,
                &mut inputs,
                &mut super::constraints::PredicateTypeGraph::default(),
            )?;
            let premises = self
                .quantified
                .as_mut()
                .ok_or(Missing("quantified predicates"))?;
            let types = &mut checker.typed.types;
            for (written, input) in lists.into_iter().zip(inputs) {
                let normalized = types.arguments.intern(&[Argument::Type(input.into())]);
                if normalized != written {
                    premises
                        .callable_inputs
                        .get_or_insert_with(Box::default)
                        .insert(written, normalized);
                }
            }
        }
        Ok(())
    }
}

impl Assumptions {
    pub(in crate::names::types) fn has_quantified_trait(&self, definition: DefId) -> bool {
        self.quantified
            .as_ref()
            .is_some_and(|premises| premises.has_trait(definition))
    }

    pub(in crate::names::types) fn has_quantified_equations(&self) -> bool {
        self.quantified
            .as_ref()
            .is_some_and(|premises| premises.has_equations())
    }

    pub(in crate::names::types) fn dispatch_equation(
        &self,
        checker: &mut Checker<'_>,
        source: Site,
        projection: TypeId,
        dispatch: &mut DispatchEquation,
    ) -> Result<Option<TypeId>> {
        dispatch.selected = None;
        let Some(premises) = &self.quantified else {
            return Ok(None);
        };
        let capture = (&mut dispatch.selected, &mut dispatch.bindings);
        premises.equation(
            checker,
            source,
            (projection, self),
            (0, None, Some(capture)),
            &mut dispatch.work,
            None,
        )
    }

    pub(super) fn forwarded_output_equation(
        &self,
        checker: &mut Checker<'_>,
        source: Site,
        projection: TypeId,
        dispatch: &mut DispatchEquation,
        equalities: &[(Region, Region)],
    ) -> Result<Option<TypeId>> {
        let Some(premises) = &self.quantified else {
            return Ok(None);
        };
        let evidence = CaptureEvidence {
            pairs: equalities,
            wide: (equalities.len() > 8).then(|| equalities.iter().copied().collect()),
        };
        premises.equation(
            checker,
            source,
            (projection, self),
            (0, None, None),
            &mut dispatch.work,
            Some(&evidence),
        )
    }

    pub(in crate::names::types) fn assumes_quantified_outlives(
        &self,
        typed: &TypedCrate,
        clause: Clause,
    ) -> bool {
        if self.implied.is_empty()
            || !matches!(
                clause.predicate,
                Predicate::Type(..) | Predicate::Region(..)
            )
        {
            return false;
        }
        let Some(id) = typed.quantified_id(clause) else {
            return false;
        };
        self.quantified_outlives
            .get_or_init(|| {
                Box::new(
                    self.implied
                        .iter()
                        .filter_map(|&(_, predicate)| {
                            let Predicate::ForAll(id) = predicate else {
                                return None;
                            };
                            matches!(
                                typed.quantified(id).predicate,
                                Predicate::Type(..) | Predicate::Region(..)
                            )
                            .then_some(id)
                        })
                        .collect(),
                )
            })
            .contains(&id)
    }

    pub(in crate::names::types) fn quantified_receivers<'s>(
        &'s self,
        types: &Types,
        subject: TypeId,
    ) -> impl Iterator<Item = (Application, u32)> + use<'s> {
        let subject = self.subject_key(subject);
        self.quantified
            .as_deref()
            .map(|premises| premises.receiver_candidates(ReceiverKey::of(types, subject), subject))
            .into_iter()
            .flatten()
    }

    pub(in crate::names::types) fn proves_quantified_parent(
        &self,
        checker: &mut Checker<'_>,
        source: Site,
        goal: Application,
        equalities: Option<&mut Vec<(Region, Region)>>,
    ) -> Result<bool> {
        if !self.has_quantified_trait(goal.definition) {
            return Ok(false);
        }
        let mut proof = TraitProof::default();
        let mut terms = Terms::default();
        let query = Goal::from_application(&checker.typed.types, goal);
        let matched = proof.match_quantified_assumptions(
            checker,
            source,
            &mut terms,
            self,
            &query,
            Some(goal),
        )?;
        if matched.is_none() {
            return Ok(false);
        }
        if let Some(out) = equalities {
            out.extend_from_slice(&proof.equalities);
            return Ok(true);
        }
        Ok(proof.equalities.is_empty() || self.source_body)
    }

    pub(in crate::names::types::declarations::traits) fn has_quantified_reference_premise(
        &self,
        types: &Types,
        terms: &mut Terms,
        subject: TypeId,
        goal: &Goal,
    ) -> bool {
        let Shape::Reference(mutable, _, referent) = types.get(subject) else {
            return false;
        };
        let Some(premises) = self.quantified.as_deref() else {
            return false;
        };
        let Some(indices) = premises.traits.get(&goal.definition) else {
            return false;
        };
        indices.iter().any(|&index| {
            let Predicate::Trait(premise) = premises.clauses[index].predicate else {
                return false;
            };
            matches!(
                types.get(premise.subject),
                Shape::Reference(other, _, inner) if other == mutable && inner == referent
            ) && super::compatible_arguments(types, terms, premise.arguments, None, &goal.arguments)
        })
    }
}

impl TraitProof {
    pub(super) fn start_quantified_witnesses(&mut self, depth: u32) {
        if depth != 0 || self.quantified_witnesses.is_some() {
            let witnesses = self.quantified_witnesses.get_or_insert_with(Box::default);
            witnesses.depth = depth;
            witnesses.origins.clear();
            witnesses.bound_inputs.clear();
        }
    }

    pub(super) fn publish_bound_inputs(
        &self,
        source: Site,
        unit: &RegionUnit,
        end: NonZeroU32,
        facts: &mut Vec<RegionFact>,
    ) {
        if let Some(witnesses) = &self.quantified_witnesses {
            for &(ty, first) in &witnesses.bound_inputs {
                if first < end {
                    facts.push(RegionFact::BoundInput {
                        body: unit.root,
                        source,
                        ty,
                        first,
                    });
                }
            }
        }
    }

    pub(super) fn restore_witnesses(&mut self, end: Option<NonZeroU32>) {
        if end.is_none() && self.next_witness.is_none() {
            // A compatibility check can suspend allocation while a parent
            // proof still owns the universals it already opened.
            return;
        }
        self.next_witness = end;
        if let Some(work) = &mut self.implementation_conditions {
            work.rewind_allocations(end);
        }
        if let Some(witnesses) = &mut self.quantified_witnesses {
            while witnesses
                .origins
                .last()
                .is_some_and(|&(id, _)| end.is_none_or(|end| id >= end))
            {
                witnesses.origins.pop();
            }
            while witnesses
                .bound_inputs
                .last()
                .is_some_and(|&(_, id)| end.is_none_or(|end| id >= end))
            {
                witnesses.bound_inputs.pop();
            }
        }
    }

    pub(super) fn register_region_witnesses(
        &self,
        proof: &mut regions::Proof,
        source: Site,
    ) -> FactResult<()> {
        let end = self.next_witness.ok_or(Missing("next region witness"))?;
        if let Some(witnesses) = &self.quantified_witnesses {
            let start = proof.declaration_witness_base();
            let first = witnesses.origins.partition_point(|&(id, _)| id < start);
            for &(id, origin) in &witnesses.origins[first..] {
                if id >= end {
                    break;
                }
                proof.register_declaration_witnesses(id, source);
                match origin {
                    RegionOrigin::QuantifiedUniversal(depth) => {
                        proof.register_quantified_witness(depth, true);
                    }
                    RegionOrigin::QuantifiedWitness(depth) => {
                        proof.register_quantified_witness(depth, false);
                    }
                    _ => unreachable!(),
                }
            }
        }
        proof.register_declaration_witnesses(end, source);
        Ok(())
    }

    pub(super) fn check_quantified_condition(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        id: regions::quantified::Id,
        (owner, captures, arguments): (DefId, &[Region], &[Argument]),
    ) -> Result<Conditions> {
        let mut clause = checker.typed.quantified(id);
        let waiting =
            clause.regions != 0 && self.next_witness.is_none() && !self.selecting_instance;
        let exact_premises = if waiting && assumptions.source_body {
            assumptions
                .quantified
                .as_deref()
                .filter(|premises| match clause.predicate {
                    Predicate::Trait(goal) => premises.has_trait(goal.definition),
                    Predicate::ProjectionEq(..) => premises.has_equations(),
                    _ => false,
                })
        } else {
            None
        };
        if waiting && exact_premises.is_none() {
            return Ok(Conditions::Pending);
        }
        let mut substitute = regions::substitute::Substituter::default();
        clause.substitute_outer(&mut checker.typed.types, &mut substitute, captures);
        clause.substitute_arguments(
            &mut checker.typed.types,
            terms,
            checker.graph,
            source,
            |def| checker.generics.argument(owner, arguments, def),
        )?;
        if exact_premises.is_some_and(|premises| premises.seen.contains(&clause)) {
            // The caller already promises this complete quantified
            // condition, with its binder in the same scope.
            return Ok(Conditions::Complete);
        }
        self.check_applied_quantified(checker, source, terms, assumptions, clause, &mut substitute)
    }

    pub(super) fn check_applied_quantified(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        clause: Clause,
        substitute: &mut regions::substitute::Substituter,
    ) -> Result<Conditions> {
        if clause.regions != 0 && self.next_witness.is_none() {
            if self.selecting_instance {
                let predicate = clause.static_instance(&mut checker.typed.types, substitute, &[]);
                return self.check_opened_condition(checker, source, terms, assumptions, predicate);
            }
            return Ok(Conditions::Pending);
        }
        let lifetimes = self.open_quantified_witnesses(checker, source, clause.regions)?;
        let result = if assumptions.assumes_quantified_outlives(&checker.typed, clause) {
            Ok(Conditions::Complete)
        } else {
            let predicate = clause.open(&mut checker.typed.types, substitute, &lifetimes);
            self.check_condition(
                checker,
                source,
                terms,
                assumptions,
                predicate,
                clause.regions != 0,
            )
        };
        if clause.regions != 0 {
            self.quantified_witnesses
                .as_mut()
                .ok_or(Missing("quantified witnesses"))?
                .depth -= 1;
        }
        result
    }

    fn record_quantified_bound_inputs(&mut self, checker: &Checker<'_>, predicate: Predicate) {
        let Some(witnesses) = &mut self.quantified_witnesses else {
            return;
        };
        let Some(first) = witnesses.current_universal_first() else {
            return;
        };
        for ty in quantified_bound_inputs(&checker.typed.types, predicate) {
            witnesses.bound_inputs.push((ty, first));
        }
    }
}

pub(in crate::names::types) fn quantified_bound_inputs(
    types: &Types,
    predicate: Predicate,
) -> impl Iterator<Item = TypeId> + '_ {
    let inputs = match predicate {
        Predicate::Trait(goal) => Some((goal.subject, goal.arguments)),
        Predicate::ProjectionEq(left, _) => match types.get(left) {
            Shape::Projection(_, subject, _, arguments) => {
                Some((subject, types.arguments.trait_arguments(arguments)))
            }
            _ => None,
        },
        _ => None,
    };
    inputs
        .into_iter()
        .flat_map(move |(subject, arguments)| {
            std::iter::once(subject).chain(types.arguments.get(arguments).iter().filter_map(
                |&argument| match argument {
                    Argument::Type(input) => input.concrete(),
                    Argument::Const(_) => None,
                },
            ))
        })
        .filter(|&ty| types.has_regions(ty))
}

impl TraitProof {
    pub(super) fn open_quantified_witnesses(
        &mut self,
        checker: &Checker<'_>,
        source: Site,
        count: u32,
    ) -> Result<Vec<Region>> {
        if count == 0 {
            return Ok(Vec::new());
        }
        self.nested_condition_binder()?;
        let first = self.next_witness.ok_or(Missing("next witness index"))?;
        self.enter_quantified_witnesses(checker, source, count)?;
        let end = self.next_witness.ok_or(Missing("next witness index"))?;
        Ok(Region::pending_between(first, end).collect())
    }

    pub(super) fn enter_quantified_witnesses(
        &mut self,
        checker: &Checker<'_>,
        source: Site,
        count: u32,
    ) -> Result<()> {
        let witnesses = self.quantified_witnesses.get_or_insert_with(Box::default);
        witnesses.depth += 1;
        let depth = witnesses.depth;
        for _ in 0..count {
            self.witness_region(checker, source)?;
            let (_, origin) = self
                .quantified_witnesses
                .as_mut()
                .ok_or(Missing("quantified witnesses"))?
                .origins
                .last_mut()
                .ok_or(Missing("quantified witnesses entry"))?;
            *origin = RegionOrigin::QuantifiedUniversal(depth);
        }
        Ok(())
    }

    pub(super) fn check_opened_condition(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        predicate: Predicate,
    ) -> Result<Conditions> {
        self.check_condition(checker, source, terms, assumptions, predicate, false)
    }

    pub(super) fn check_condition(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        predicate: Predicate,
        quantified: bool,
    ) -> Result<Conditions> {
        if quantified && checker.for_lowir {
            self.record_quantified_bound_inputs(checker, predicate);
        }
        let source_callable = quantified && checker.for_lowir && checker.graph.has_source_sysroot();
        match predicate {
            Predicate::Trait(application) => {
                let mut goal = Goal::from_application(&checker.typed.types, application);
                if source_callable && checker.graph.source_call_trait(application.definition) {
                    goal.origin = Some(GoalOrigin::QuantifiedCallableInput);
                }
                self.check_premise(checker, source, terms, assumptions, &goal)
                    .map(|status| match status {
                        Some(true) => Conditions::Complete,
                        Some(false) => Conditions::Pending,
                        None => Conditions::Rejected(None),
                    })
            }
            Predicate::Capability(ty, cap, _) => {
                self.check_capabilities(checker, source, assumptions, ty, |types, ty| {
                    (!cap_holds(types, assumptions, ty, cap)).then_some(cap)
                })
            }
            Predicate::ProjectionEq(left, right) => {
                let equal = if source_callable
                    && matches!(checker.typed.types.get(left), Shape::Projection(member, ..)
                    if checker.graph.callable_output_member() == Some(member))
                {
                    self.equate_quantified_callable_result(
                        checker,
                        source,
                        assumptions,
                        [left, right],
                    )?
                } else {
                    self.equate_projection_results(checker, source, assumptions, left, right)?
                };
                Ok(if equal {
                    Conditions::Complete
                } else {
                    Conditions::Rejected(None)
                })
            }
            Predicate::Type(ty, shorter) if checker.typed.types.contains_projection(ty) => {
                let ty = self.normalize_constraint_type(checker, source, assumptions, ty)?;
                self.requirements.push(Predicate::Type(ty, shorter));
                Ok(Conditions::Complete)
            }
            _ => {
                self.requirements.push(predicate);
                Ok(Conditions::Complete)
            }
        }
    }

    pub(in crate::names::types::declarations::traits) fn competing_quantified_assumption(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: &Goal,
        key: Option<Application>,
    ) -> Result<bool> {
        let Some(premises) = &assumptions.quantified else {
            return Ok(false);
        };
        if !premises.has_trait(goal.definition) {
            return Ok(false);
        }
        let subject = terms.root(goal.subject).concrete();
        let mut regions = regions::types::Walk::default();
        let mut slots = Instantiation::default();
        for clause in premises.candidates(&checker.typed.types, goal.definition, key, subject) {
            let Predicate::Trait(pattern) = clause.predicate else {
                unreachable!()
            };
            if clause.regions == 0 || !pattern.uses_outer_lifetimes(&checker.typed, &mut regions) {
                continue;
            }
            let checkpoint = terms.checkpoint();
            let types = checker.typed.types.checkpoint();
            let start = self.equalities.len();
            let result = self.match_quantified_assumption(
                checker,
                source,
                (terms, premises, assumptions),
                clause,
                goal,
                &mut slots,
            );
            terms.resolve_checkpoint(checkpoint, false);
            self.equalities.truncate(start);
            checker.typed.types.rewind(types);
            // Region requirements belong to the selected candidate. Inputs
            // that match structurally already compete in selection.
            if result?.is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(in crate::names::types::declarations::traits) fn prove_quantified_assumption_under_binders(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        application: Application,
        binders: u32,
    ) -> Result<Option<Application>> {
        self.requirements.clear();
        self.equalities.clear();
        self.next_witness = None;
        self.start_quantified_witnesses(0);
        self.witness_mode = WitnessMode::Matched;
        let mut goal = Goal::from_application(&checker.typed.types, application);
        goal.assumption_only = true;
        self.depth += 1;
        let result = self.under_binders(binders, |proof| {
            proof.match_quantified_assumptions(
                checker,
                source,
                terms,
                assumptions,
                &goal,
                Some(application),
            )
        });
        self.depth -= 1;
        result
    }

    pub(super) fn match_quantified_assumptions(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: &Goal,
        key: Option<Application>,
    ) -> Result<Option<Application>> {
        self.match_quantified_assumptions_with_witnesses(
            checker,
            source,
            terms,
            assumptions,
            goal,
            (key, false),
        )
    }

    pub(super) fn match_quantified_assumptions_with_witnesses(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: &Goal,
        (key, retain): (Option<Application>, bool),
    ) -> Result<Option<Application>> {
        let Some(premises) = assumptions.quantified.as_ref() else {
            return Ok(None);
        };
        let mut fallback = None;
        let mut ambiguous = false;
        let mut slots = Instantiation::default();
        let subject = terms.root(goal.subject).concrete();
        for clause in premises.candidates(&checker.typed.types, goal.definition, key, subject) {
            let checkpoint = terms.checkpoint();
            let start = self.equalities.len();
            let result = self.match_quantified_assumption(
                checker,
                source,
                (terms, premises, assumptions),
                clause,
                goal,
                &mut slots,
            );
            let exact = matches!(result, Ok(Some(_))) && self.equalities.len() == start;
            terms.resolve_checkpoint(checkpoint, exact);
            self.equalities.truncate(start);
            if exact {
                if self.depth == 1 {
                    premises.publish_local(&mut checker.typed, clause);
                }
                self.retain_quantified_use(checker, source, goal, &slots, (retain, clause))?;
                return result;
            }
            if result?.is_some() {
                ambiguous |= fallback.replace(clause).is_some();
            }
        }
        if let Some(clause) = fallback.filter(|_| !ambiguous) {
            let result = self.match_quantified_assumption(
                checker,
                source,
                (terms, premises, assumptions),
                clause,
                goal,
                &mut slots,
            )?;
            if result.is_some() {
                if self.depth == 1 {
                    premises.publish_local(&mut checker.typed, clause);
                }
                self.retain_quantified_use(checker, source, goal, &slots, (retain, clause))?;
            }
            Ok(result)
        } else {
            Ok(None)
        }
    }

    fn retain_quantified_use(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        goal: &Goal,
        slots: &Instantiation,
        (projection, clause): (bool, Clause),
    ) -> Result<()> {
        if self.depth == 1
            && clause.regions != 0
            && matches!(goal.origin, Some(GoalOrigin::ProjectionAnnotation))
        {
            let premise = self.annotation_premise.get_or_insert_with(Box::default);
            premise.clause = Some(clause);
            premise.slots.copy_from(slots);
        }
        if projection {
            if checker.graph.call_trait(goal.definition).is_some() && self.next_witness.is_some() {
                self.retain_call_comparison(checker, source, clause, slots.bindings())?;
                return Ok(());
            }
            return self.retain_quantified_instantiation(checker, source, slots);
        }
        let Some(first) = self
            .next_witness
            .filter(|_| checker.inspect_generics && self.depth == 1)
        else {
            return Ok(());
        };
        if goal.origin.is_none()
            && goal.lifetimes != List::EMPTY
            && checker
                .references
                .get(&source)
                .is_some_and(|&def| checker.graph.def(def).kind == Kind::Function)
        {
            return self.retain_callable_quantified_input(checker, source, slots, first);
        }
        let opaque = || {
            goal.subject
                .concrete()
                .is_some_and(|ty| matches!(checker.typed.types.get(ty), Shape::Opaque(..)))
        };
        if let Some(GoalOrigin::Quantified {
            sourced: false,
            retain_assumption,
        }) = goal.origin
            && (retain_assumption || opaque())
        {
            if checker.graph.call_trait(goal.definition).is_some() {
                self.retain_call_comparison(checker, source, clause, slots.bindings())?;
                return Ok(());
            }
            return self.retain_quantified_instantiation(checker, source, slots);
        }
        let projected_qualifier =
            matches!(checker.syntax(source), Syntax::Qualified(_, Some(_), _))
                && matches!(clause.predicate, Predicate::Trait(premise)
                if matches!(checker.typed.types.get(premise.subject), Shape::Projection(..)));
        let receiver = goal.assumption_only
            && matches!(
                checker.syntax(source),
                Syntax::MethodCall(..) | Syntax::GenericMethodCall(..)
            )
            && (matches!(
                goal.origin,
                Some(GoalOrigin::Dispatch {
                    scoped_result: true
                })
            ) || checker
                .references
                .get(&source)
                .is_some_and(|&method| !checker.has_projected_signature(method)));
        if matches!(goal.origin, Some(GoalOrigin::Dispatch { .. }))
            && goal.lifetimes != List::EMPTY
            && (projected_qualifier || receiver)
        {
            let bindings = slots.bindings();
            let mut used = 0;
            for binding in bindings {
                if binding.is_some() {
                    self.witness_region(checker, source)?;
                    used += 1;
                }
            }
            let comparison = self.next_witness.ok_or(Missing("next witness index"))?;
            for _ in 0..used {
                self.witness_region(checker, source)?;
            }
            // The invocation uses the premise's instantiation, with its own
            // comparison witnesses independent of the caller's regions. Keep
            // the two equality runs in the same order and skip unused slots.
            let input_first = opaque() || projected_qualifier;
            self.equalities.reserve(2 * used);
            for input in [input_first, !input_first] {
                let mut index = 0;
                for &binding in bindings {
                    if let Some(actual) = binding {
                        let premise =
                            Region::Pending(first.checked_add(index).ok_or_else(|| {
                                Error::internal("region index exceeds representation")
                            })?);
                        let pair = if input {
                            (actual, premise)
                        } else {
                            let witness =
                                Region::Pending(comparison.checked_add(index).ok_or_else(
                                    || Error::internal("region index exceeds representation"),
                                )?);
                            (premise, witness)
                        };
                        self.equalities.push(pair);
                        index += 1;
                    }
                }
            }
        }
        Ok(())
    }

    fn retain_callable_quantified_input(
        &mut self,
        checker: &Checker<'_>,
        source: Site,
        slots: &Instantiation,
        first: NonZeroU32,
    ) -> Result<()> {
        let bindings = slots.bindings();
        let count = u32::try_from(bindings.len())?;
        let middle = first
            .checked_add(count)
            .ok_or(Missing("premise region range"))?;
        let end = middle
            .checked_add(count)
            .ok_or(Missing("comparison region range"))?;
        for _ in first.get()..end.get() {
            self.witness_region(checker, source)?;
        }
        // Opening the caller premise and comparing it with the callee's
        // predicate use independent slots. Unused slots keep their position.
        let inputs = || Region::pending_between(first, middle);
        let pairs = inputs().zip(Region::pending_between(middle, end));
        self.equalities.extend(
            bindings
                .iter()
                .zip(pairs)
                .filter_map(|(slot, pair)| slot.map(|_| pair)),
        );
        self.equalities.extend(
            bindings
                .iter()
                .zip(inputs())
                .filter_map(|(slot, bound)| slot.map(|actual| (actual, bound))),
        );
        Ok(())
    }

    fn retain_quantified_instantiation(
        &mut self,
        checker: &Checker<'_>,
        source: Site,
        slots: &Instantiation,
    ) -> Result<()> {
        for &region in slots.bindings().iter().flatten() {
            let witness = self.witness_region(checker, source)?;
            self.equalities.push((region, witness));
        }
        Ok(())
    }

    fn match_quantified_assumption(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        (terms, premises, assumptions): (&mut Terms, &Premises, &Assumptions),
        clause: Clause,
        actual: &Goal,
        slots: &mut Instantiation,
    ) -> Result<Option<Application>> {
        let Predicate::Trait(pattern) = clause.predicate else {
            unreachable!()
        };
        let callable = premises
            .normalized_callable_input(pattern.arguments)
            .filter(|_| checker.graph.source_call_trait(pattern.definition));
        let types = &checker.typed.types;
        if callable.is_some()
            || pattern.arguments != List::EMPTY
                && assumptions.has_equations()
                && types.arguments.get(pattern.arguments).iter().any(
                    |&arg| matches!(arg, Argument::Type(ty) if ty.may_contain_projection(types)),
                )
        {
            let checkpoint = terms.checkpoint();
            let equalities = self.equalities.len();
            let matched = self.match_quantified_clause(
                checker,
                source,
                terms,
                (pattern, clause.regions),
                actual,
                slots,
            );
            let selected = matches!(matched, Ok(Some(_)));
            terms.resolve_checkpoint(checkpoint, selected);
            if selected {
                return matched;
            }
            self.equalities.truncate(equalities);
            matched?;
            let arguments = if let Some(arguments) = callable {
                arguments
            } else {
                // The receiver already selected this premise. Its other
                // inputs can name a member fixed by a supertrait equality,
                // as in for<'a> Accept<&'a Self::Input>. Rewrite just
                // those arguments under the clause's binder.
                let normalized = pattern.normalize_type_inputs(checker, |checker, roots| {
                    assumptions.normalize_equations(checker, source, &mut roots[1..], 1)
                })?;
                if normalized.arguments == pattern.arguments {
                    return Ok(None);
                }
                normalized.arguments
            };
            return self.match_quantified_clause(
                checker,
                source,
                terms,
                (
                    Application {
                        arguments,
                        ..pattern
                    },
                    clause.regions,
                ),
                actual,
                slots,
            );
        }
        self.match_quantified_clause(
            checker,
            source,
            terms,
            (pattern, clause.regions),
            actual,
            slots,
        )
    }

    fn match_quantified_clause(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        (pattern, regions): (Application, u32),
        actual: &Goal,
        slots: &mut Instantiation,
    ) -> Result<Option<Application>> {
        checker.spend_trait_work(source)?;
        let ambient = self.premise_binders;
        let within_binder =
            |region| matches!(region, Region::Bound { depth, .. } if depth < ambient);
        let same_object = terms
            .root(actual.subject)
            .concrete()
            .is_some_and(|subject| {
                same_object_receiver(
                    &mut checker.typed.types,
                    &mut regions::substitute::Substituter::default(),
                    pattern.subject,
                    subject,
                    ambient,
                )
            });
        let types = &checker.typed.types;
        let lifetimes = types.region_lists.get(pattern.lifetimes);
        let applied = types.region_lists.get(actual.lifetimes);
        let args = types.arguments.get(pattern.arguments);
        if lifetimes.len() != applied.len() || args.len() != actual.arguments.len() {
            return Ok(None);
        }
        slots.reset(regions);
        let mut annotation = (self.depth == 1
            && matches!(actual.origin, Some(GoalOrigin::ProjectionAnnotation)))
        .then(|| self.annotation_premise.get_or_insert_with(Box::default));
        if let Some(premise) = &mut annotation {
            premise.occurrences.clear();
        }
        let mut relate_region = |formal, actual| {
            // Terms has already compared any inner callable binder. The
            // remaining depths are relative to the clause and its caller.
            if let (Some(premise), Region::Bound { depth: 0, index }) = (&mut annotation, formal) {
                premise.occurrences.push((index, actual));
            }
            let formal = slots.bind_at(formal, actual, ambient);
            if formal != actual {
                if ambient != 0 && (within_binder(actual) || within_binder(formal)) {
                    return false;
                }
                self.equalities.push((actual, formal));
            }
            true
        };
        for (&formal, &actual) in lifetimes.iter().zip(applied) {
            if !relate_region(formal, actual) {
                return Ok(None);
            }
        }
        let subjects = (
            Argument::Type(pattern.subject.into()),
            Argument::Type(actual.subject),
        );
        let mut inferred_types = Vec::new();
        for (formal, actual) in (!same_object)
            .then_some(subjects)
            .into_iter()
            .chain(args.iter().copied().zip(actual.arguments.iter().copied()))
        {
            let result = match (formal, actual) {
                (Argument::Type(formal), Argument::Type(actual)) => {
                    let actual = terms.root(actual);
                    let pattern = formal.resolved_type()?;
                    if types.has_regions(pattern) && terms.variable_class(actual).is_some() {
                        // Other inputs may bind the quantified slots. Delay
                        // installing a type that still uses the clause's binder.
                        inferred_types.push((pattern, actual));
                        continue;
                    }
                    let result = terms.relate(types, formal, actual, Relation::TraitHeader, true);
                    for &(formal, actual) in &terms.region_pairs {
                        if !relate_region(formal, actual) {
                            return Ok(None);
                        }
                    }
                    result
                }
                (Argument::Const(formal), Argument::Const(actual)) => {
                    terms.unify_consts(formal, actual)
                }
                _ => return Ok(None),
            };
            match result {
                Ok(()) => {}
                Err(Failure::Budget) => {
                    return Err(checker.error(source, Failure::Budget.message()));
                }
                Err(_) => return Ok(None),
            }
        }
        if !inferred_types.is_empty() {
            if self.next_witness.is_some() {
                // rustc instantiates the clause's binder with fresh inference
                // regions. A hole takes those, not `'static`, for any slot
                // that no other input bound.
                let first = self.next_witness;
                for index in 0..regions {
                    if slots.bindings()[index as usize].is_none() {
                        let witness = self.witness_region(checker, source)?;
                        slots.bind(Region::Bound { depth: 0, index }, witness);
                    }
                }
                self.record_condition_allocation(first)?;
            }
            let types = &mut checker.typed.types;
            let mut substitute = regions::substitute::Substituter::default();
            for (formal, actual) in inferred_types {
                let formal = substitute.rewrite(types, formal, 0, &|region, depth| {
                    slots.result_region(region, (depth, ambient))
                });
                match terms.relate(types, formal.into(), actual, Relation::TraitHeader, true) {
                    Ok(()) => {
                        for &(formal, actual) in &terms.region_pairs {
                            if formal == actual {
                                continue;
                            }
                            if ambient != 0 && (within_binder(actual) || within_binder(formal)) {
                                return Ok(None);
                            }
                            self.equalities.push((actual, formal));
                        }
                    }
                    Err(Failure::Budget) => {
                        return Err(checker.error(source, Failure::Budget.message()));
                    }
                    Err(_) => return Ok(None),
                }
            }
        }
        actual
            .resolve(&mut checker.typed.types, terms)
            .map_err(|failure| checker.error(source, failure.message()))
    }
}

fn same_object_receiver(
    types: &mut Types,
    substitute: &mut regions::substitute::Substituter,
    formal: TypeId,
    actual: TypeId,
    nesting: u32,
) -> bool {
    if !matches!(types.get(formal), Shape::Object(..))
        || !matches!(types.get(actual), Shape::Object(..))
    {
        return false;
    }
    // The receiver's own object contracts have their own binders. Compare
    // the whole subject in the bound's scope before matching its trait inputs.
    let captures_local = std::cell::Cell::new(false);
    substitute.reset();
    let rebased = substitute.rewrite(types, actual, 0, &|region, inner| match region {
        Region::Bound { depth, index } if depth >= inner + nesting => Region::Bound {
            depth: depth - nesting + 1,
            index,
        },
        Region::Bound { depth, .. } if depth >= inner => {
            captures_local.set(true);
            region
        }
        _ => region,
    });
    !captures_local.get() && rebased == formal
}
