use super::{
    Argument, Assumptions, Checker, DefId, HashMap, HashSet, Missing, NominalApplications,
    Predicate, Proof, Region, Result, Shape, Site, TypeId, regions,
};
use std::collections::VecDeque;
use std::ops::Range;

type DependencyIndex = HashMap<DefId, Vec<usize>>;

#[derive(Default)]
struct RequiredBounds {
    proof: Proof,
    assumptions: Assumptions,
    walk: NominalApplications,
    uses: Vec<(TypeId, u32)>,
    queries: Vec<(DefId, Predicate, Range<usize>)>,
    answers: Vec<bool>,
    targets: Vec<(Region, Region)>,
    region_inputs: Vec<(Region, Region)>,
    type_inputs: Vec<(TypeId, TypeId)>,
    rebase: regions::substitute::Substituter,
    from_method: HashMap<DefId, HashSet<Predicate>>,
    required: HashMap<DefId, HashSet<Predicate>>,
}

struct Dependency {
    target: DefId,
    uses: Vec<(TypeId, u32)>,
    inferred: Option<HashSet<Predicate>>,
}

impl Checker<'_> {
    pub(in crate::names::types::declarations::traits) fn validate_required_family_bounds(
        &mut self,
    ) -> Result<()> {
        let Some(families) = self
            .typed
            .traits
            .results
            .as_ref()
            .and_then(|results| results.families.as_ref())
        else {
            return Ok(());
        };
        let traits: HashSet<_> = families
            .members
            .iter()
            .filter(|&(&member, family)| {
                self.graph.def(member).site.is_some() && family.regions > family.captures
            })
            .map(|(_, family)| family.parent)
            .collect();
        if traits.is_empty() {
            return Ok(());
        }
        let mut methods: Vec<_> = self
            .typed
            .traits
            .method_traits
            .iter()
            .filter_map(|(&method, &(owner, _))| traits.contains(&owner).then_some((method, owner)))
            .collect();
        methods.sort_unstable();
        let mut work = RequiredBounds::default();
        for (method, owner) in methods {
            work.method(self, method, owner)?;
        }
        work.propagate(self)?;
        work.validate(self)
    }
}

impl RequiredBounds {
    fn method(&mut self, checker: &mut Checker<'_>, method: DefId, owner: DefId) -> Result<()> {
        let Some(item) = checker.typed.definitions[method.index()] else {
            return Ok(());
        };
        let Shape::Item(_, signature, ..) = checker.typed.types.get(item) else {
            return Ok(());
        };
        let Shape::Function {
            parameters,
            result,
            binders,
            ..
        } = checker.typed.types.get(signature)
        else {
            unreachable!()
        };
        let identity = checker.typed.traits.identities[&owner];
        self.uses.clear();
        let types = &checker.typed.types;
        self.walk
            .start(types.lists.get(parameters).iter().copied().chain([result]));
        while let Some((projection, depth)) = self.walk.next_projection(types) {
            let (member, application) = checker.projection_goal(projection);
            if application.definition == owner
                && application.subject == identity.subject
                && checker.family(member).is_some()
            {
                self.uses.push((projection, depth));
            }
        }
        if self.uses.is_empty() {
            return Ok(());
        }
        let source = checker.graph.def(method).source_site()?;
        let scratch = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let universals = checker
            .typed
            .contracts
            .body_universals
            .get(&method)
            .copied()
            .unwrap_or(binders);
        self.start(checker, method, source, universals, &[])?;
        if let Some(implied) = checker.typed.contracts.nominal_implied_types.get(&method) {
            for &predicate in implied {
                self.proof
                    .predicate(&checker.typed, predicate, true, source);
            }
        }
        let types = &checker.typed.types;
        for &ty in types.lists.get(parameters) {
            self.proof.well_formed(&checker.typed, ty, true, source);
        }
        self.from_method.clear();
        self.queries.clear();
        let first = self.proof.requirement_count();
        for index in 0..self.uses.len() {
            let (projection, depth) = self.uses[index];
            let member = checker.projection_goal(projection).0;
            self.from_method.entry(member).or_default();
            self.candidates(checker, source, member, projection, depth, first)?;
        }
        self.evaluate(checker, source, first)?;
        for (member, bounds) in self.from_method.drain() {
            self.required
                .entry(member)
                .and_modify(|previous| previous.retain(|bound| bounds.contains(bound)))
                .or_insert(bounds);
        }
        if revision == checker.type_publication_revision() {
            if scratch.has_new_shapes(&checker.typed.types) {
                self.proof.forget_type_summaries();
            }
            checker.typed.types.rewind(scratch);
        }
        Ok(())
    }

    fn evaluate(&mut self, checker: &Checker<'_>, source: Site, first: usize) -> Result<()> {
        self.proof
            .implied_outlives(checker.graph, source, first, &mut self.answers)?;
        for (member, predicate, edges) in self.queries.drain(..) {
            if self.answers[edges].iter().all(|&answer| answer) {
                self.from_method
                    .entry(member)
                    .or_default()
                    .insert(predicate);
            }
        }
        Ok(())
    }

    fn propagate(&mut self, checker: &mut Checker<'_>) -> Result<()> {
        let (mut edges, outgoing, incoming) = self.dependencies(checker)?;
        if edges.is_empty() {
            return Ok(());
        }
        let direct: HashMap<_, _> = incoming
            .keys()
            .filter_map(|member| Some((*member, self.required.get(member)?.clone())))
            .collect();
        // A result bound can use another family even when no method uses
        // either one. Its written where clauses participate in the intersection.
        let mut seeds: Vec<_> = outgoing.keys().copied().collect();
        seeds.sort_unstable();
        let mut dirty = HashSet::default();
        let mut queued: HashSet<_> = seeds.iter().copied().collect();
        let mut pending = VecDeque::from(seeds);
        while let Some(member) = pending.pop_front() {
            queued.remove(&member);
            let changed = dirty.remove(&member)
                && self.intersect(member, direct.get(&member), &incoming[&member], &edges)?;
            let Some(indices) = outgoing.get(&member) else {
                continue;
            };
            if !changed && edges[indices[0]].inferred.is_some() {
                continue;
            }
            let source = checker.graph.def(member).source_site()?;
            checker.spend_trait_work(source)?;
            let family = checker
                .family(member)
                .ok_or(Missing("associated type family"))?;
            let (owner, universals) = (family.parent, family.regions);
            let mut available = family.predicates.clone();
            available.extend(
                self.required
                    .get(&member)
                    .into_iter()
                    .flatten()
                    .map(|&predicate| (source, predicate)),
            );
            self.start(checker, owner, source, universals, &available)?;
            self.from_method.clear();
            self.queries.clear();
            let first = self.proof.requirement_count();
            for &index in indices {
                let edge = &edges[index];
                for &(projection, depth) in &edge.uses {
                    self.candidates(checker, source, edge.target, projection, depth, first)?;
                }
            }
            self.evaluate(checker, source, first)?;
            for &index in indices {
                let target = edges[index].target;
                let bounds = self.from_method.remove(&target).unwrap_or_default();
                if edges[index].inferred.as_ref() == Some(&bounds) {
                    continue;
                }
                edges[index].inferred = Some(bounds);
                // Combine incoming changes once when the target is visited.
                dirty.insert(target);
                if queued.insert(target) {
                    pending.push_back(target);
                }
            }
        }
        Ok(())
    }

    fn intersect(
        &mut self,
        member: DefId,
        direct: Option<&HashSet<Predicate>>,
        incoming: &[usize],
        edges: &[Dependency],
    ) -> Result<bool> {
        let mut premises = direct.into_iter().chain(
            incoming
                .iter()
                .filter_map(|&index| edges[index].inferred.as_ref()),
        );
        let mut intersection = premises
            .next()
            .ok_or(Missing("incoming family requirement"))?
            .clone();
        for bounds in premises {
            intersection.retain(|bound| bounds.contains(bound));
        }
        if self.required.get(&member) == Some(&intersection) {
            return Ok(false);
        }
        self.required.insert(member, intersection);
        Ok(true)
    }

    fn dependencies(
        &mut self,
        checker: &Checker<'_>,
    ) -> Result<(Vec<Dependency>, DependencyIndex, DependencyIndex)> {
        let results = checker.typed.traits.results()?;
        let families = results
            .families
            .as_ref()
            .ok_or(Missing("associated families"))?;
        let mut members: Vec<_> = families
            .members
            .iter()
            .filter(|&(&member, _)| checker.graph.def(member).site.is_some())
            .map(|(&member, family)| (member, family.parent))
            .collect();
        members.sort_unstable();
        let mut edges: Vec<Dependency> = Vec::new();
        let mut outgoing = HashMap::<_, Vec<_>>::default();
        let mut incoming = HashMap::<_, Vec<_>>::default();
        let mut indexed = HashMap::default();
        let mut roots = [Vec::new(), Vec::new()];
        let types = &checker.typed.types;
        for (member, owner) in members {
            if !checker.typed.traits.identities.contains_key(&owner) {
                continue;
            }
            indexed.clear();
            roots.iter_mut().for_each(Vec::clear);
            for &(_, predicate) in results.written_contract(member) {
                let (predicate, depth) = match predicate {
                    Predicate::ForAll(id) => {
                        let clause = checker.typed.quantified(id);
                        (clause.predicate, usize::from(clause.regions != 0))
                    }
                    predicate => (predicate, 0),
                };
                let roots = &mut roots[depth];
                match predicate {
                    Predicate::ProjectionEq(left, right) => roots.extend([left, right]),
                    Predicate::Type(ty, _) | Predicate::Capability(ty, ..) => roots.push(ty),
                    Predicate::Trait(goal) => {
                        roots.push(goal.subject);
                        roots.extend(types.arguments.get(goal.arguments).iter().filter_map(
                            |arg| match *arg {
                                Argument::Type(ty) => ty.concrete(),
                                Argument::Const(_) => None,
                            },
                        ));
                    }
                    _ => {}
                }
            }
            for (nesting, roots) in (0..).zip(&roots) {
                self.walk.start_at_depth(roots.iter().copied(), nesting);
                while let Some((projection, depth)) = self.walk.next_projection(types) {
                    let (target, _) = checker.projection_goal(projection);
                    if target == member
                        || checker
                            .family(target)
                            .is_none_or(|family| family.parent != owner)
                    {
                        continue;
                    }
                    let index = *indexed.entry(target).or_insert_with(|| {
                        let index = edges.len();
                        edges.push(Dependency {
                            target,
                            uses: Vec::new(),
                            inferred: None,
                        });
                        outgoing.entry(member).or_default().push(index);
                        incoming.entry(target).or_default().push(index);
                        index
                    });
                    edges[index].uses.push((projection, depth));
                }
            }
        }
        Ok((edges, outgoing, incoming))
    }

    fn start(
        &mut self,
        checker: &mut Checker<'_>,
        owner: DefId,
        source: Site,
        universals: u32,
        extra: &[(Site, Predicate)],
    ) -> Result<()> {
        self.assumptions.clear();
        self.assumptions.extend(checker, owner, source)?;
        self.assumptions.extend_predicates(checker, source, extra)?;
        self.proof.start(universals, 0, &[]);
        for &(source, predicate) in &self.assumptions.implied {
            self.proof
                .predicate(&checker.typed, predicate, true, source);
        }
        Ok(())
    }

    fn candidates(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        member: DefId,
        projection: TypeId,
        depth: u32,
        first: usize,
    ) -> Result<()> {
        let formal = checker.typed.definition_type(member)?;
        let Shape::Projection(_, self_type, captures, formal_args) =
            checker.typed.types.get(formal)
        else {
            unreachable!()
        };
        let Shape::Projection(_, actual_self, actual_captures, actual_args) =
            checker.typed.types.get(projection)
        else {
            unreachable!()
        };
        let types = &checker.typed.types;
        let (formal_regions, formal_types) = types.arguments.family_arguments(formal_args);
        let (actual_regions, actual_types) = types.arguments.family_arguments(actual_args);
        let region_pairs = |formal, actual| {
            types
                .region_lists
                .get(formal)
                .iter()
                .copied()
                .zip(types.region_lists.get(actual).iter().copied())
        };
        let bound = |region| match region {
            Region::Bound {
                depth: binder,
                index,
            } if binder == depth => Some(Region::Bound { depth: 0, index }),
            _ => None,
        };
        self.targets.clear();
        self.targets.extend(
            region_pairs(formal_regions, actual_regions)
                .filter_map(|(formal, actual)| bound(actual).map(|actual| (formal, actual))),
        );
        if self.targets.is_empty() {
            return Ok(());
        }
        self.region_inputs.clear();
        self.region_inputs.extend(
            region_pairs(captures, actual_captures)
                .chain(region_pairs(formal_regions, actual_regions))
                .filter_map(|(formal, actual)| bound(actual).map(|actual| (formal, actual))),
        );
        let type_pairs = |formal, actual| {
            types
                .arguments
                .get(formal)
                .iter()
                .zip(types.arguments.get(actual))
                .filter_map(|(&left, &right)| match (left, right) {
                    (Argument::Type(left), Argument::Type(right)) => {
                        Some((left.concrete()?, right.concrete()?))
                    }
                    _ => None,
                })
        };
        self.type_inputs.clear();
        self.type_inputs.extend(
            std::iter::once((self_type, actual_self))
                .chain(type_pairs(formal_args, actual_args))
                .chain(type_pairs(formal_types, actual_types)),
        );
        if depth != 0 {
            self.type_inputs.retain_mut(|(_, actual)| {
                let has_capture = std::cell::Cell::new(false);
                self.rebase.reset();
                *actual =
                    self.rebase
                        .rewrite(
                            &mut checker.typed.types,
                            *actual,
                            0,
                            &|region, inner| match region {
                                Region::Bound {
                                    depth: binder,
                                    index,
                                } if binder >= inner + depth => Region::Bound {
                                    depth: binder - depth,
                                    index,
                                },
                                Region::Bound { depth: binder, .. } if binder >= inner => {
                                    has_capture.set(true);
                                    region
                                }
                                region => region,
                            },
                        );
                !has_capture.get()
            });
        }
        for index in 0..self.targets.len() {
            let (target, actual_target) = self.targets[index];
            for index in 0..self.type_inputs.len() {
                let (formal, actual) = self.type_inputs[index];
                self.query(
                    checker,
                    source,
                    member,
                    Predicate::Type(formal, target),
                    Predicate::Type(actual, actual_target),
                    first,
                )?;
            }
            for index in 0..self.region_inputs.len() {
                let (longer, actual) = self.region_inputs[index];
                if actual != actual_target {
                    self.query(
                        checker,
                        source,
                        member,
                        Predicate::Region(longer, target),
                        Predicate::Region(actual, actual_target),
                        first,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn query(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        member: DefId,
        formal: Predicate,
        actual: Predicate,
        first: usize,
    ) -> Result<()> {
        checker.spend_trait_work(source)?;
        // A projected family argument outlives the borrow when all of
        // its inputs do. Prove this before testing the formal parameter.
        if let Predicate::Type(ty, target) = actual {
            self.proof.prove_projection_bound(
                &checker.typed,
                checker.graph,
                source,
                (ty, target),
                &mut self.answers,
            )?;
        }
        let start = self.proof.requirement_count();
        self.proof.predicate(&checker.typed, actual, false, source);
        self.queries.push((
            member,
            formal,
            start - first..self.proof.requirement_count() - first,
        ));
        Ok(())
    }

    fn validate(&mut self, checker: &mut Checker<'_>) -> Result<()> {
        let mut members: Vec<_> = self.required.keys().copied().collect();
        members.sort_unstable();
        for member in members {
            let bounds = self
                .required
                .remove(&member)
                .ok_or(Missing("required member"))?;
            if bounds.is_empty() {
                continue;
            }
            let source = checker.graph.def(member).source_site()?;
            let family = checker
                .family(member)
                .ok_or(Missing("associated type family"))?;
            let (owner, universals) = (family.parent, family.regions);
            let written = family.predicates.clone();
            self.start(checker, owner, source, universals, &written)?;
            for bound in bounds {
                self.proof.predicate(&checker.typed, bound, false, source);
            }
            self.proof.check_outlives(
                checker.graph,
                source,
                "associated type is missing required where clauses",
            )?;
        }
        Ok(())
    }
}
