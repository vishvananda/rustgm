use super::{
    BodyProjections, Checker, HashMap, LocalProjections, NonZeroU32, Predicate, ProjectionProof,
    Region, Result, Site, Term, Terms, TypeId, regions,
};
use crate::names::types::FactResult;
use crate::source::Missing;
use crate::source::output_index;
use std::{cell::RefCell, ops::Range};

#[derive(Default)]
pub(super) struct Scope {
    parent: Option<NonZeroU32>,
    nesting: u32,
    inputs: Range<u32>,
    used: bool,
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<Scope>() == 20);

impl BodyProjections {
    pub(in crate::names::types) fn begin_family_scope(&mut self, nesting: u32) -> FactResult<()> {
        let parent = self.family_scope;
        let scopes = &mut self
            .pending()
            .families
            .get_or_insert_with(Box::default)
            .scopes;
        scopes.push(Scope {
            parent,
            nesting,
            ..Scope::default()
        });
        self.family_scope = NonZeroU32::new(output_index(scopes.len())?);
        Ok(())
    }

    pub(in crate::names::types) fn end_family_scope(
        &mut self,
        inputs: impl IntoIterator<Item = Term>,
    ) -> FactResult<()> {
        let id = self
            .family_scope
            .ok_or(Missing("active family scope"))?
            .get() as usize
            - 1;
        let work = self
            .pending
            .as_mut()
            .ok_or(Missing("pending projections"))?
            .families
            .as_mut()
            .ok_or(Missing("pending family projections"))?;
        let scope = &mut work.scopes[id];
        self.family_scope = scope.parent;
        if scope.used {
            let first = output_index(work.inputs.len())?;
            work.inputs.extend(inputs);
            scope.inputs = first..output_index(work.inputs.len())?;
            if let Some(parent) = scope.parent {
                work.scopes[parent.get() as usize - 1].used = true;
            }
        } else {
            debug_assert_eq!(id + 1, work.scopes.len());
            work.scopes.pop();
        }
        Ok(())
    }

    pub(in crate::names::types::declarations::traits) fn demand_family_scope(
        &mut self,
    ) -> Option<NonZeroU32> {
        let id = self.family_scope?;
        self.pending.as_mut()?.families.as_mut()?.scopes[id.get() as usize - 1].used = true;
        Some(id)
    }
}

#[derive(Default)]
struct Requirements {
    inputs: Vec<(TypeId, u32)>,
    proof: regions::Proof,
    rebase: regions::substitute::Substituter,
    slots: HashMap<Region, Region>,
    implied: Vec<bool>,
    edges: Vec<(usize, usize, Range<usize>)>,
}

impl LocalProjections {
    pub(in crate::names::types::declarations::traits) fn check_callable_families(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        completed: &mut [ProjectionProof],
    ) -> Result<()> {
        let Some(work) = &self.families else {
            return Ok(());
        };
        if work.scopes.is_empty() {
            return Ok(());
        }
        let mut pending: Vec<_> = completed
            .iter()
            .enumerate()
            .filter_map(|(index, projection)| {
                let scope = projection.family_scope?;
                projection
                    .requirements
                    .iter()
                    .any(|&predicate| local_outlives(predicate, projection.nesting))
                    .then_some(((scope, projection.nesting), index))
            })
            .collect();
        pending.sort_unstable();
        let mut scratch = Requirements::default();
        for group in pending.chunk_by(|left, right| left.0 == right.0) {
            let ((mut scope, nesting), first) = group[0];
            scratch.inputs.clear();
            loop {
                let entry = &work.scopes[scope.get() as usize - 1];
                let delta = nesting - entry.nesting;
                for &input in &work.inputs[entry.inputs.start as usize..entry.inputs.end as usize] {
                    if let Some(ty) = terms
                        .finish_known(&mut checker.typed.types, input)
                        .map_err(|failure| {
                            checker.error(completed[first].site, failure.message())
                        })?
                    {
                        scratch.inputs.push((ty, delta));
                    }
                }
                let Some(parent) = entry.parent else { break };
                scope = parent;
            }
            if !scratch.inputs.is_empty() {
                scratch.check(
                    checker,
                    completed,
                    group.iter().map(|&(_, index)| index),
                    completed[first].site,
                )?;
            }
        }
        Ok(())
    }
}

impl Requirements {
    fn check(
        &mut self,
        checker: &mut Checker<'_>,
        projections: &mut [ProjectionProof],
        group: impl Iterator<Item = usize> + Clone,
        source: Site,
    ) -> Result<()> {
        let checkpoint = checker.typed.types.checkpoint();
        self.proof.start(0, 0, &[]);
        self.slots.clear();
        self.edges.clear();
        let slots = RefCell::new((&mut self.slots, &mut self.proof));
        let region = |region, inner, delta| {
            let key = match region {
                Region::Static | Region::Erased => return region,
                Region::Bound { depth, .. } if depth < inner => return region,
                Region::Bound { depth, index } => Region::Bound {
                    depth: depth - inner + delta,
                    index,
                },
                Region::Pending(_) => region,
            };
            let (slots, proof) = &mut *slots.borrow_mut();
            *slots
                .entry(key)
                .or_insert_with(|| proof.open_projection_binder())
        };
        // Each predicate sees only the inputs from its lexical callable and
        // its ancestors. Rebase those inputs to the predicate's coordinates.
        let mut prior_delta = None;
        for &(input, delta) in &self.inputs {
            if prior_delta != Some(delta) {
                self.rebase.reset();
                prior_delta = Some(delta);
            }
            let input = self
                .rebase
                .rewrite(&mut checker.typed.types, input, 0, &|bound, inner| {
                    region(bound, inner, delta)
                });
            slots
                .borrow_mut()
                .1
                .well_formed(&checker.typed, input, true, source);
        }
        self.rebase.reset();
        for id in group.clone() {
            let projection = &projections[id];
            for (index, &predicate) in projection.requirements.iter().enumerate() {
                if !local_outlives(predicate, projection.nesting) {
                    continue;
                }
                let predicate = regions::quantified::rewrite(
                    &mut checker.typed.types,
                    &mut self.rebase,
                    predicate,
                    &|bound, inner| region(bound, inner, 0),
                );
                let mut handles = slots.borrow_mut();
                let proof = &mut *handles.1;
                let first = proof.requirement_count();
                proof.predicate(&checker.typed, predicate, false, projection.site);
                self.edges
                    .push((id, index, first..proof.requirement_count()));
            }
        }
        let result = self
            .proof
            .implied_outlives(checker.graph, source, 0, &mut self.implied);
        self.proof.forget_type_summaries();
        checker.typed.types.rewind(checkpoint);
        result?;
        let mut remove = self
            .edges
            .iter()
            .filter_map(|(id, index, range)| {
                self.implied[range.clone()]
                    .iter()
                    .all(|&known| known)
                    .then_some((*id, *index))
            })
            .peekable();
        for id in group {
            let mut index = 0;
            projections[id].retain_requirements(|_| {
                let keep = remove.next_if_eq(&(id, index)).is_none();
                index += 1;
                keep
            });
        }
        Ok(())
    }
}

fn local_outlives(predicate: Predicate, nesting: u32) -> bool {
    matches!(predicate, Predicate::Type(_, Region::Bound { depth, .. })
        | Predicate::Region(_, Region::Bound { depth, .. }) if depth < nesting)
}
