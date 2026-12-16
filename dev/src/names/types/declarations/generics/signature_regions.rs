use super::super::traits::{Application, Assumptions, Evidence, Goal, Outcome, TraitProof};
use super::{
    Checker, DefId, HashSet, ItemKind, Missing, NonZeroU32, Predicate, Region, RegionFact,
    RegionOrigin, RegionUnit, Result, Shape, Site, Syntax, Terms, TypeId, regions,
};
use crate::names::types::FactResult;
use regions::substitute::{Substituter, Substitution};

pub(in crate::names::types) struct SignatureRegions {
    pub(in crate::names::types) next: NonZeroU32,
    pub(in crate::names::types) alias_count: u32,
    pub(in crate::names::types) facts: Box<[RegionFact]>,
    pub(in crate::names::types) requirements: Box<[(Site, Predicate)]>,
}

impl Default for SignatureRegions {
    fn default() -> Self {
        Self {
            next: NonZeroU32::MIN,
            alias_count: 0,
            facts: Box::default(),
            requirements: Box::default(),
        }
    }
}

impl SignatureRegions {
    pub(in crate::names::types) fn aliases(alias_count: u32) -> FactResult<Self> {
        Ok(Self {
            next: NonZeroU32::MIN
                .checked_add(alias_count)
                .ok_or(Missing("signature region index"))?,
            alias_count,
            ..Self::default()
        })
    }

    pub(in crate::names::types) fn alias_facts(
        root: Site,
        count: u32,
    ) -> impl Iterator<Item = RegionFact> {
        Region::first_pending(count)
            .zip(0..count)
            .flat_map(move |(region, index)| {
                [
                    RegionFact::Variable {
                        body: root,
                        source: root,
                        region,
                        origin: RegionOrigin::UniversalAlias,
                    },
                    RegionFact::equality(root, root, region, Region::Bound { depth: 0, index }),
                ]
            })
    }

    pub(in crate::names::types) fn from_equalities(
        root: Site,
        alias_count: u32,
        equalities: &[(Region, Region)],
    ) -> FactResult<Self> {
        let mut result = Self::aliases(alias_count)?;
        let mut facts: Vec<_> = Self::alias_facts(root, alias_count).collect();
        let alias = |region: Region| region.signature_alias(0, alias_count);
        facts.extend(
            equalities
                .iter()
                .map(|&(left, right)| RegionFact::equality(root, root, alias(left), alias(right))),
        );
        result.facts = facts.into_boxed_slice();
        Ok(result)
    }
}

#[derive(Default)]
pub(super) struct SignatureInspection {
    pub(super) goals: Vec<(Site, Option<TypeId>, Application)>,
    pub(super) inputs: Vec<(Site, TypeId)>,
    pub(super) capabilities: Vec<(Site, Predicate)>,
    walk: regions::types::Walk,
    substitute: Substituter,
    aliases: Vec<Region>,
}

impl SignatureInspection {
    pub(super) fn inputs(&mut self, checker: &Checker<'_>, source: Site, signature: TypeId) {
        self.inputs.clear();
        let ItemKind::Function {
            parameters, result, ..
        } = checker.item(source).kind
        else {
            unreachable!();
        };
        let types = &checker.typed.types;
        let Shape::Function {
            parameters: inputs,
            result: output,
            ..
        } = types.get(signature)
        else {
            unreachable!();
        };
        self.inputs.extend(
            checker
                .children(source, parameters)
                .filter_map(|site| checker.graph.unwrapped(site))
                .zip(types.lists.get(inputs))
                .map(|(parameter, &ty)| {
                    let site = match checker.syntax(parameter) {
                        Syntax::Parameter(pattern, _) => parameter.child(pattern),
                        _ => parameter,
                    };
                    (site, ty)
                }),
        );
        if let Some(result) = result {
            self.inputs.push((source.child(result), output));
        }
    }

    pub(super) fn check(
        &mut self,
        checker: &mut Checker<'_>,
        owner: DefId,
        (source, body, signature): (Site, Option<Site>, TypeId),
        (proof, assumptions, traits, terms): (
            &mut regions::Proof,
            &mut Assumptions,
            &mut TraitProof,
            &mut Terms,
        ),
    ) -> Result<()> {
        if self.goals.is_empty() && self.capabilities.is_empty() {
            return Ok(());
        }
        let first = self.goals.first().map_or(source, |&(site, _, _)| site);
        let root = body.unwrap_or(source);
        let mut unit = RegionUnit::new(root);
        let mut facts = Vec::new();
        let mut requirements = Vec::new();
        let Shape::Function { binders, .. } = checker.typed.types.get(signature) else {
            unreachable!();
        };
        let family_aliases = body
            .and_then(|body| checker.body_regions.signatures.get(&body))
            .map_or(0, |signature| signature.alias_count);
        let aliases = &mut self.aliases;
        aliases.clear();
        if family_aliases != 0
            || binders != 0
                && self
                    .goals
                    .iter()
                    .any(|&(_, _, goal)| goal.uses_outer_lifetimes(&checker.typed, &mut self.walk))
        {
            aliases.extend(
                (0..binders.max(family_aliases))
                    .map(|_| unit.fresh(&mut facts, first, RegionOrigin::UniversalAlias)),
            );
        }
        let record_result = (!aliases.is_empty() && body.is_some())
            .then(|| checker.find_projected_record_result(signature))
            .flatten()
            .filter(|_| Self::nominal_goals_are_declared(&self.goals, checker, owner));
        let record_goal = record_result.map(|(record, _)| checker.projection_goal(record.input).1);
        if let Some((record, position)) = record_result {
            for fact in &mut facts {
                if let RegionFact::Variable { source, .. } = fact {
                    *source = root;
                }
            }
            let ItemKind::Function { parameters, .. } = checker.item(source).kind else {
                unreachable!();
            };
            let parameter = checker
                .children(source, parameters)
                .filter_map(|site| checker.graph.unwrapped(site))
                .nth(position)
                .ok_or(Missing("syntax child"))?;
            for &region in &self.walk.summary(&checker.typed, record.input).free {
                if let Region::Bound { depth: 0, index } = region
                    && index < binders
                {
                    let slot = unit.fresh(&mut facts, parameter, RegionOrigin::Inference);
                    facts.push(RegionFact::equality(root, parameter, slot, region));
                }
            }
        }
        assumptions.clear();
        traits.start_body();
        if aliases.is_empty() {
            assumptions.extend(checker, owner, source)?;
        } else {
            assumptions.extend_body(checker, owner, source, (aliases, &mut self.substitute))?;
        }
        self.substitute.reset();
        let env = Substitution {
            arguments: aliases,
            captures: &[],
            remove_binder: false,
        };
        let mut only_assumptions = true;
        for &(site, _, mut written) in &self.goals {
            let record_goal = record_goal == Some(written);
            if !aliases.is_empty() {
                written = written.substitute_regions(
                    &mut checker.typed.types,
                    &mut self.substitute,
                    &env,
                );
            }
            terms.reset();
            let goal = Goal::from_application(&checker.typed.types, written);
            let Outcome::Proven(evidence) =
                traits.prove(checker, site, terms, assumptions, &goal, Some(unit.next))?
            else {
                return Err(checker.error(
                    source,
                    "nominal type argument must implement its declared trait",
                ));
            };
            traits.publish_witnesses(site, &mut unit, &mut facts);
            facts.extend(
                traits
                    .equalities
                    .drain(..)
                    .map(|(left, right)| RegionFact::equality(root, site, left, right)),
            );
            requirements.extend(
                traits
                    .requirements
                    .drain(..)
                    .map(|predicate| (site, predicate)),
            );
            if let Evidence::Implemented {
                implementation,
                lifetimes,
                arguments,
            } = evidence
            {
                only_assumptions = false;
                checker
                    .typed
                    .traits
                    .uses
                    .push((site, implementation.owner, lifetimes, arguments));
            } else if record_goal
                && matches!(evidence, Evidence::Assumed(assumed) if assumed == written)
            {
                facts.extend(
                    checker
                        .typed
                        .types
                        .region_lists
                        .get(written.lifetimes)
                        .iter()
                        .copied()
                        .map(|region| RegionFact::equality(root, site, region, region)),
                );
            }
        }
        let goal_facts_end = facts.len();
        let aliases_from_assumptions = only_assumptions
            || (goal_facts_end == aliases.len()
                && assumptions.implied.iter().any(|&(_, predicate)| {
                    matches!(predicate, Predicate::Capability(ty, _, _)
                        if checker.typed.types.has_regions(ty)
                            && self.walk.summary(&checker.typed, ty).free.iter().any(|region| {
                                matches!(region, Region::Pending(id) if id.get() as usize <= aliases.len())
                            }))
                }));
        for (index, &alias) in aliases.iter().enumerate() {
            facts.push(RegionFact::equality(
                root,
                if aliases_from_assumptions {
                    root
                } else {
                    first
                },
                alias,
                Region::Bound {
                    depth: 0,
                    index: u32::try_from(index)?,
                },
            ));
        }
        if record_result.is_none() && aliases_from_assumptions && !aliases.is_empty() {
            // These aliases belong to the body's existing assumptions. Install
            // their bindings before recording the equations that use them.
            let (variables, rest) = facts.split_at_mut(aliases.len());
            for variable in variables {
                let RegionFact::Variable { source, .. } = variable else {
                    unreachable!();
                };
                *source = root;
            }
            rest.rotate_left(goal_facts_end - aliases.len());
        }
        proof.start(binders.max(family_aliases), 0, &facts);
        proof.signature(&checker.typed, signature, owner, source);
        for &(site, predicate) in &assumptions.implied {
            proof.predicate(&checker.typed, predicate, true, site);
        }
        for &(site, predicate) in &requirements {
            proof.predicate(&checker.typed, predicate, false, site);
        }
        for &(site, predicate) in &self.capabilities {
            proof.predicate(&checker.typed, predicate, false, site);
        }
        proof.facts(&checker.typed, &facts, root);
        proof.prove_capabilities(&checker.typed, checker.graph, source, [])?;
        proof.check(checker.graph, source).map_err(|_| checker.error(
            source,
            "trait argument lifetime requirement is not satisfied: required lifetime does not outlive its target",
        ))?;
        for &(site, nominal, _) in &self.goals {
            if let Some(nominal) = nominal {
                checker.retain_signature_field_regions(site, nominal)?;
            }
        }
        if let Some(body) = body {
            if let Some((result, _)) = record_result {
                facts.truncate(goal_facts_end);
                checker
                    .body_regions
                    .record_results
                    .get_or_insert_with(Box::default)
                    .insert(owner, result);
            }
            if !facts.is_empty() || !requirements.is_empty() {
                let previous = checker
                    .body_regions
                    .signatures
                    .remove(&body)
                    .unwrap_or_default();
                let requirements = if previous.requirements.is_empty() {
                    requirements.into_boxed_slice()
                } else {
                    let mut merged = previous.requirements.into_vec();
                    merged.append(&mut requirements);
                    merged.into_boxed_slice()
                };
                checker.body_regions.signatures.insert(
                    body,
                    SignatureRegions {
                        next: unit.next,
                        alias_count: u32::try_from(aliases.len())?,
                        facts: facts.into_boxed_slice(),
                        requirements,
                    },
                );
            }
        } else if !only_assumptions {
            checker.typed.regions.extend(facts);
            checker.typed.contracts.uses.extend(
                requirements
                    .into_iter()
                    .map(|(site, predicate)| (root, site, predicate)),
            );
        }
        Ok(())
    }

    fn nominal_goals_are_declared(
        goals: &[(Site, Option<TypeId>, Application)],
        checker: &Checker<'_>,
        owner: DefId,
    ) -> bool {
        let predicates = checker.owner_predicates(owner);
        let indexed = (goals.len().min(predicates.len()) > 8).then(|| {
            predicates
                .iter()
                .filter_map(|&(_, predicate)| match predicate {
                    Predicate::Trait(goal) => Some(goal),
                    _ => None,
                })
                .collect::<HashSet<_>>()
        });
        goals.iter().all(|&(_, _, goal)| {
            indexed.as_ref().map_or_else(
                || {
                    predicates
                        .iter()
                        .any(|&(_, predicate)| predicate == Predicate::Trait(goal))
                },
                |index| index.contains(&goal),
            )
        })
    }
}
