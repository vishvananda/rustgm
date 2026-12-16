use super::{
    Application, Argument, Assumptions, Checker, DefId, Evidence, Goal, HashMap, List, NonZeroU32,
    Outcome, Predicate, Region, RegionFact, RegionOrigin, RegionUnit, Result, Site, Terms,
    TraitProof, TypeEnvironment, TypedCrate, Types, projections, proof, selection,
};
use crate::names::types::FactResult;
use projections::{CallableParents, MISSING_IMPLEMENTATION, Selection};
use proof::PredicateTypeGraph;

#[derive(Default)]
pub(super) struct Parents {
    checked: HashMap<DefId, Box<[CheckedParent]>>,
    concrete: HashMap<Application, Box<[Selection]>>,
    inputs: Option<Box<PredicateTypeGraph>>,
    scoped: Option<Box<ScopedParents>>,
}

#[derive(Default)]
struct ScopedParents {
    proof: TraitProof,
    terms: Terms,
    selections: HashMap<(Site, Site, Application), Selection>,
    templates: HashMap<Application, ScopedParentTemplate>,
    lifetimes: Vec<Region>,
}

struct ScopedParentTemplate {
    selection: Selection,
    start: NonZeroU32,
    end: NonZeroU32,
    requirements: Box<[Predicate]>,
    equalities: Box<[(Region, Region)]>,
}

struct CheckedParent {
    owner: DefId,
    // None forwards the selected impl's complete type and const arguments.
    arguments: Option<List>,
}

pub(super) struct CheckedParents {
    rigid: Vec<Argument>,
    seen: CallableParents,
    parents: Vec<CheckedParent>,
}

impl CheckedParents {
    pub(super) fn new(checker: &Checker<'_>, owner: DefId) -> FactResult<Self> {
        Ok(Self {
            rigid: checker.rigid_arguments(owner)?,
            seen: CallableParents::default(),
            parents: Vec::new(),
        })
    }

    pub(super) fn retain(&mut self, types: &Types, goal: Application, evidence: Evidence) -> bool {
        if goal.has_regions(types) {
            return false;
        }
        let (owner, arguments) = match evidence {
            Evidence::Builtin | Evidence::BuiltinOperator(_) | Evidence::BuiltinIterator { .. } => {
                return true;
            }
            Evidence::Implemented {
                implementation,
                arguments,
                lifetimes: List::EMPTY,
            } => (implementation.owner, arguments),
            Evidence::Assumed(_) | Evidence::Implemented { .. } => return false,
        };
        let arguments = if types.arguments.get(arguments) == self.rigid {
            None
        } else if selection::closed_arguments(types, arguments) {
            Some(arguments)
        } else {
            return false;
        };
        if self.seen.insert(goal) {
            self.parents.push(CheckedParent { owner, arguments });
        }
        true
    }

    pub(super) fn publish(self, checker: &mut Checker<'_>, owner: DefId) {
        if let Some(results) = &mut checker.typed.traits.results {
            results
                .dispatch_parents
                .get_or_insert_with(Box::default)
                .checked
                .insert(owner, self.parents.into_boxed_slice());
        }
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn publish_checked_dispatch_parents(
        &mut self,
        site: Site,
        owner: DefId,
        arguments: List,
    ) -> bool {
        let traits = &mut self.typed.traits;
        if !traits.coherent || !selection::closed_arguments(&self.typed.types, arguments) {
            return false;
        }
        let Some(parents) = traits
            .results
            .as_ref()
            .and_then(|results| results.dispatch_parents.as_ref())
            .and_then(|parents| parents.checked.get(&owner))
        else {
            return false;
        };
        // A checked coherent header supplies these selected parents even
        // when many distinct concrete calls instantiate the same impl.
        traits.uses.extend(parents.iter().map(|parent| {
            (
                site,
                parent.owner,
                List::EMPTY,
                parent.arguments.unwrap_or(arguments),
            )
        }));
        true
    }

    pub(in crate::names::types) fn retain_closed_dispatch_parents(
        &mut self,
        site: Site,
        goal: Application,
        regions: &mut RegionUnit,
    ) -> Result<()> {
        let traits = &mut self.typed.traits;
        let Some(results) = &traits.results else {
            return Ok(());
        };
        if let Some(parents) = results
            .dispatch_parents
            .as_ref()
            .and_then(|memo| memo.concrete.get(&goal))
        {
            traits
                .uses
                .extend(parents.iter().map(|parent| parent.at(site)));
            return Ok(());
        }
        if goal.has_regions(&self.typed.types) || !self.closed_trait(goal) {
            return Ok(());
        }
        let traits = &self.typed.traits;
        let Some(parents) = traits.supertraits.get(&goal.definition).cloned() else {
            return Ok(());
        };
        let schema = traits.schemas[&goal.definition];
        let arguments = self.typed.types.arguments.get(goal.arguments).to_vec();
        let mut env = TypeEnvironment::new(
            self,
            site,
            (schema.self_def, goal.subject),
            goal.definition,
            &[],
            &arguments,
        );
        let mut selections = Vec::with_capacity(parents.len());
        let mut seen = CallableParents::default();
        let mut reusable = true;
        for (_, parent) in parents {
            let parent = env.application(parent)?;
            let checker = &mut *env.checker;
            if parent.has_regions(&checker.typed.types)
                || checker.typed.traits.is_auto(parent.definition)
                || checker.graph.call_trait(parent.definition).is_some()
            {
                // Scoped and builtin parents use the ordinary caller proof.
                continue;
            }
            // A blanket impl can prove a direct parent from a premise whose
            // arguments only become closed after substituting a projection.
            let parent = if parent.contains_projection(&checker.typed.types) {
                checker.normalize_dispatch_parent(site, parent)?
            } else {
                parent
            };
            if !parent.has_regions(&checker.typed.types)
                && checker.closed_trait(parent)
                && seen.insert(parent)
            {
                let selection =
                    checker.select_projection_parent(site, parent, MISSING_IMPLEMENTATION)?;
                if selection.needs_dispatch_scope(&checker.typed.types) {
                    reusable = false;
                    let selection = checker.scope_dispatch_parent(site, parent, regions)?;
                    checker.typed.traits.uses.push(selection.at(site));
                } else {
                    checker.typed.traits.uses.push(selection.at(site));
                    selections.push(selection);
                }
            }
        }
        if reusable {
            let memo = &mut self.dispatch_parents()?.concrete;
            if memo.len() < 65_536 {
                memo.insert(goal, selections.into_boxed_slice());
            }
        }
        Ok(())
    }

    pub(super) fn scope_dispatch_parent(
        &mut self,
        site: Site,
        parent: Application,
        regions: &mut RegionUnit,
    ) -> Result<Selection> {
        let mut scoped = self.dispatch_parents()?.scoped.take().unwrap_or_default();
        let result = scoped.open(self, site, parent, regions);
        self.dispatch_parents()?.scoped = Some(scoped);
        result
    }

    pub(super) fn retain_alias_parent(
        &mut self,
        site: Site,
        parent: Application,
        regions: &mut RegionUnit,
    ) -> Result<()> {
        let mut scoped = self.dispatch_parents()?.scoped.take().unwrap_or_default();
        let result = match scoped.templates.get(&parent) {
            Some(template) => {
                // Alias uses need the proof facts. They do not carry a
                // dispatch identity or consume the rebased argument list.
                template.publish(&mut self.typed, site, regions);
                Ok(())
            }
            None => scoped.prove(self, site, parent, regions).map(|_| ()),
        };
        self.dispatch_parents()?.scoped = Some(scoped);
        result
    }

    pub(super) fn normalize_dispatch_parent(
        &mut self,
        site: Site,
        parent: Application,
    ) -> Result<Application> {
        let mut graph = self.dispatch_parents()?.inputs.take().unwrap_or_default();
        let result = parent.normalize_type_inputs(self, |checker, inputs| {
            checker.normalize_closed_result_graph_with(
                site,
                inputs,
                None,
                MISSING_IMPLEMENTATION,
                &mut graph,
            )
        });
        self.dispatch_parents()?.inputs = Some(graph);
        result
    }

    fn dispatch_parents(&mut self) -> FactResult<&mut Parents> {
        Ok(self
            .typed
            .traits
            .results_mut()?
            .dispatch_parents
            .get_or_insert_with(Box::default))
    }

    pub(super) fn is_transitive_dispatch_parent(
        &self,
        definition: DefId,
        parent: Application,
    ) -> bool {
        let traits = &self.typed.traits;
        let Some(parents) = traits.supertraits.get(&definition) else {
            return false;
        };
        let inherits = |definition| {
            traits
                .elaborated
                .get(&definition)
                .is_some_and(|predicates| {
                    let subject = traits.identities[&definition].subject;
                    predicates.iter().any(|&(_, predicate)| {
                        matches!(predicate, Predicate::Trait(goal)
                    if goal.subject == subject && goal.definition == parent.definition)
                    })
                })
        };
        if !parents
            .iter()
            .any(|&(_, goal)| goal.definition == parent.definition)
        {
            return inherits(definition);
        }
        // A direct parent can use the same trait with different arguments.
        // Direct selections already supply their rows before dispatch, so
        // leave any additional inherited selection after that dispatch.
        !parent.has_regions(&self.typed.types)
            && parents.iter().any(|&(_, goal)| {
                goal.definition != parent.definition
                    && (inherits(goal.definition)
                        || traits
                            .supertraits
                            .get(&goal.definition)
                            .is_some_and(|supers| {
                                supers
                                    .iter()
                                    .any(|&(_, goal)| goal.definition == parent.definition)
                            }))
            })
    }
}

impl ScopedParents {
    fn open(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        parent: Application,
        regions: &mut RegionUnit,
    ) -> Result<Selection> {
        let key = (regions.root, site, parent);
        if let Some(&selection) = self.selections.get(&key) {
            return Ok(selection);
        }
        let selection = if let Some(template) = self.templates.get(&parent) {
            template.rebase(&mut checker.typed, site, regions, &mut self.lifetimes)
        } else {
            self.prove(checker, site, parent, regions)?
        };
        if self.selections.len() < 65_536 {
            self.selections.insert(key, selection);
        }
        Ok(selection)
    }

    fn prove(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        parent: Application,
        regions: &mut RegionUnit,
    ) -> Result<Selection> {
        self.terms.reset();
        self.proof.start_body();
        let start = regions.next;
        let goal = Goal::from_application(&checker.typed.types, parent);
        let Outcome::Proven(Evidence::Implemented {
            implementation,
            arguments,
            lifetimes,
        }) = self.proof.prove(
            checker,
            site,
            &mut self.terms,
            &Assumptions::default(),
            &goal,
            Some(start),
        )?
        else {
            return Err(checker.error(site, MISSING_IMPLEMENTATION));
        };
        self.proof
            .publish_witnesses(site, regions, &mut checker.typed.regions);
        let stable = checker.status.aggregate_properties_ready
            && checker.typed.traits.coherent
            && checker.header_readiness.is_none();
        let closed = !parent.has_regions(&checker.typed.types) || checker.closed_trait(parent);
        let typed = &mut checker.typed;
        let selection = Selection::new(implementation.owner, arguments, lifetimes);
        let local =
            |region| !matches!(region, Region::Pending(id) if id < start || id >= regions.next);
        if stable
            && self.templates.len() < 4096
            && start != regions.next
            && closed
            && selection::closed_arguments(&typed.types, arguments)
            && typed
                .types
                .region_lists
                .get(lifetimes)
                .iter()
                .copied()
                .all(local)
            && self
                .proof
                .equalities
                .iter()
                .all(|&(a, b)| local(a) && local(b))
            && self
                .proof
                .requirements
                .iter()
                .all(|&predicate| match predicate {
                    Predicate::Region(a, b) => local(a) && local(b),
                    Predicate::Type(ty, region) => !typed.types.has_regions(ty) && local(region),
                    _ => false,
                })
        {
            // Only slots in this interval are local. The replay leaves
            // closed type identities and caller-independent regions intact.
            self.templates.insert(
                parent,
                ScopedParentTemplate {
                    selection,
                    start,
                    end: regions.next,
                    requirements: self.proof.requirements.as_slice().into(),
                    equalities: self.proof.equalities.as_slice().into(),
                },
            );
        }
        typed.contracts.uses.extend(
            self.proof
                .requirements
                .drain(..)
                .map(|predicate| (regions.root, site, predicate)),
        );
        typed.regions.extend(
            self.proof
                .equalities
                .drain(..)
                .map(|(left, right)| RegionFact::equality(regions.root, site, left, right)),
        );
        Ok(selection)
    }
}

impl ScopedParentTemplate {
    fn rebase(
        &self,
        typed: &mut TypedCrate,
        site: Site,
        regions: &mut RegionUnit,
        scratch: &mut Vec<Region>,
    ) -> Selection {
        let base = self.publish(typed, site, regions);
        let (_, owner, lifetimes, arguments) = self.selection.at(site);
        scratch.clear();
        scratch.extend(
            typed
                .types
                .region_lists
                .get(lifetimes)
                .iter()
                .copied()
                .map(|region| self.region(region, base)),
        );
        let lifetimes = typed.types.region_lists.intern(scratch);
        Selection::new(owner, arguments, lifetimes)
    }

    fn publish(&self, typed: &mut TypedCrate, site: Site, regions: &mut RegionUnit) -> NonZeroU32 {
        let base = regions.next;
        for _ in self.start.get()..self.end.get() {
            regions.fresh(&mut typed.regions, site, RegionOrigin::Inference);
        }
        let rebase = |region| self.region(region, base);
        typed
            .contracts
            .uses
            .extend(self.requirements.iter().map(|&predicate| {
                let predicate = match predicate {
                    Predicate::Region(a, b) => Predicate::Region(rebase(a), rebase(b)),
                    Predicate::Type(ty, region) => Predicate::Type(ty, rebase(region)),
                    _ => unreachable!(),
                };
                (regions.root, site, predicate)
            }));
        typed
            .regions
            .extend(self.equalities.iter().map(|&(left, right)| {
                RegionFact::equality(regions.root, site, rebase(left), rebase(right))
            }));
        base
    }

    fn region(&self, region: Region, base: NonZeroU32) -> Region {
        match region {
            Region::Pending(id) if self.start <= id && id < self.end => Region::Pending(
                crate::arena_index::advance(base, id.get() - self.start.get()),
            ),
            other => other,
        }
    }
}
