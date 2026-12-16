use super::{
    Checker, ConstantDispatch, ConstantUse, DefId, HashMap, Missing, Region, RegionFact,
    RegionOrigin, RegionUnit, Result, Site, TypeId, query,
};
use crate::names::types::declarations::traits::{
    Application, Evidence, Outcome, TraitProof,
    constants::{ConstantImpl, PatternBody, PatternSelections},
};
use crate::names::types::regions::substitute::{Substituter, Substitution, WitnessRebase};
use crate::names::types::terms::Terms;

type ReplayKey = (u32, ConstantUse, DefId, Option<TypeId>);

#[derive(Default)]
pub(in crate::names::types::constants) struct PatternReplay(Option<Box<Replay>>);

struct Replay {
    requests: Box<PatternSelections>,
    completed: HashMap<ReplayKey, (ConstantUse, ConstantDispatch)>,
    work: Work,
}

#[derive(Default)]
struct Work {
    solver: TraitProof,
    terms: Terms,
    substitute: Substituter,
    aliases: Vec<Region>,
    facts: Vec<RegionFact>,
    value_captures: WitnessRebase,
}

impl PatternReplay {
    pub(super) fn load(&mut self, access: &mut query::Access<'_, '_>) {
        if self.0.is_some() {
            return;
        }
        let query::Access::Complete(checker) = access else {
            return;
        };
        let requests = checker
            .typed
            .traits
            .constants
            .as_mut()
            .and_then(|constants| constants.pattern_selections.take());
        self.0 = requests.map(|requests| {
            Box::new(Replay {
                requests,
                completed: HashMap::default(),
                work: Work::default(),
            })
        });
    }

    pub(super) fn selection(
        &mut self,
        access: &mut query::Access<'_, '_>,
        source: Site,
        declared: ConstantUse,
        known_dispatch: ConstantDispatch,
    ) -> Result<Option<(ConstantUse, ConstantDispatch)>> {
        let Some(replay) = &mut self.0 else {
            return Ok(None);
        };
        let Some((body, written_subject)) = replay.requests.sites.get(&source).copied() else {
            return Ok(None);
        };
        let Some(implementation) = known_dispatch.implementation else {
            return Ok(None);
        };
        let key = (body, declared, implementation.owner, written_subject);
        if let Some(&dispatch) = replay.completed.get(&key) {
            return Ok(Some(dispatch));
        }
        let query::Access::Complete(checker) = access else {
            unreachable!()
        };
        let selected = if let Some(written_subject) = written_subject {
            replay.work.open(
                checker,
                declared,
                written_subject,
                known_dispatch,
                &mut replay.requests.bodies[body as usize],
            )?
        } else {
            // Outer lifetimes inside type arguments are already written in
            // the complete application. Reuse its checked value selection
            // while each source site keeps its own typing proof.
            Some((declared, known_dispatch))
        };
        if let Some(dispatch) = selected {
            replay.completed.insert(key, dispatch);
        }
        Ok(selected)
    }
}

impl Work {
    fn open(
        &mut self,
        checker: &mut Checker<'_>,
        declared: ConstantUse,
        written_subject: TypeId,
        dispatch: ConstantDispatch,
        body: &mut PatternBody,
    ) -> Result<Option<(ConstantUse, ConstantDispatch)>> {
        let root = body.root;
        let application = declared
            .application(&mut checker.typed)
            .ok_or(Missing("application"))?;
        let Some(checked_impl) = dispatch.implementation else {
            return Ok(None);
        };
        let implementation = checker
            .typed
            .traits
            .constant_impl(checked_impl.owner)
            .ok_or(Missing("implementation of an associated constant"))?;
        let checkpoint = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        let mut unit = RegionUnit {
            root,
            next: body.next,
        };
        self.aliases.clear();
        self.facts.clear();
        // The aliases refer to the same caller lifetime slots across this
        // body's values. The chosen impl still opens independent witnesses.
        let first_alias = body.first_alias.unwrap_or(unit.next);
        if body.first_alias.is_some() {
            self.aliases.extend(
                (0..body.universals)
                    .map(|offset| Region::Pending(first_alias.checked_add(offset).unwrap())),
            );
        } else {
            for index in 0..body.universals {
                let alias = unit.fresh(&mut self.facts, root, RegionOrigin::Inference);
                self.aliases.push(alias);
                self.facts.push(RegionFact::equality(
                    root,
                    root,
                    alias,
                    Region::Bound { depth: 0, index },
                ));
            }
        }
        self.substitute.reset();
        let types = &mut checker.typed.types;
        let written = Application {
            subject: written_subject,
            ..application
        };
        let opened = written.substitute_regions(
            types,
            &mut self.substitute,
            &Substitution {
                arguments: &self.aliases,
                captures: &[],
                remove_binder: false,
            },
        );
        let witness_base = unit.next;
        let Outcome::Proven(Evidence::Implemented {
            arguments,
            lifetimes,
            ..
        }) = self.solver.reopen_value_selection(
            (checker, root, &mut self.terms),
            &body.assumptions,
            opened,
            implementation,
            &unit,
        )?
        else {
            // The original selection already proved the requesting pattern.
            // A fresh opening may be unable to use its exact type assumptions.
            if revision == checker.type_publication_revision() {
                checker.typed.types.rewind(checkpoint);
            }
            return Ok(None);
        };
        let (arguments, lifetimes) = self.value_captures.captures(
            &mut checker.typed.types,
            witness_base,
            self.solver.equalities.iter().copied(),
            arguments,
            lifetimes,
        );
        self.solver
            .publish_witnesses(root, &mut unit, &mut self.facts);
        self.facts.extend(
            self.solver
                .equalities
                .drain(..)
                .map(|(left, right)| RegionFact::equality(root, root, left, right)),
        );
        checker.typed.regions.append(&mut self.facts);
        checker.typed.contracts.uses.extend(
            self.solver
                .requirements
                .drain(..)
                .map(|predicate| (root, root, predicate)),
        );
        body.next = unit.next;
        body.first_alias = Some(first_alias);

        let types = &mut checker.typed.types;
        let instantiated = if opened == application {
            declared
        } else {
            ConstantUse::from_application(types, declared.declaration, opened)
        };
        let written = if written == application {
            declared
        } else {
            ConstantUse::from_application(types, declared.declaration, written)
        };
        let selected = if dispatch.selected.declaration == declared.declaration {
            instantiated
        } else {
            ConstantUse {
                lifetimes,
                arguments,
                ..dispatch.selected
            }
        };
        Ok(Some((
            written,
            ConstantDispatch {
                selected,
                implementation: Some(ConstantImpl {
                    arguments,
                    lifetimes,
                    trait_arguments: instantiated.arguments,
                    trait_lifetimes: instantiated.lifetimes,
                    ..checked_impl
                }),
            },
        )))
    }
}
