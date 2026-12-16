use super::{
    Argument, Body, ConstArgument, DefId, Evidence, Goal, GoalOrigin, List, Missing, NonZeroU32,
    Outcome, Predicate, Region, RegionFact, RegionOrigin, RegionUnit, Result, Shape, Site, Syntax,
    Term, TypeId, TypedCrate, declarations,
};
use crate::names::types::FactResult;
use crate::names::types::body::call::ArgumentBorrows;

#[derive(Clone, Copy)]
pub(in crate::names::types::body) struct ParentDispatch {
    proof: u32,
    owner: DefId,
    pub(super) comparison: Option<TypeId>,
    pub(super) input_borrows: Option<NonZeroU32>,
    group_borrows: Option<NonZeroU32>,
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<ParentDispatch>() == 20);

type ImplementationEvidence = (declarations::traits::Implementation, List, List);

#[derive(Clone, Copy)]
pub(in crate::names::types::body) struct OpaqueImplementation {
    proof: u32,
    pub(super) evidence: ImplementationEvidence,
}

impl OpaqueImplementation {
    pub(super) fn dispatch(self) -> ParentDispatch {
        ParentDispatch {
            proof: self.proof,
            owner: self.evidence.0.owner,
            comparison: None,
            input_borrows: None,
            group_borrows: None,
        }
    }
}

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn open_parent_opaque_call(
        &mut self,
        source: Site,
        item: Term,
        shape: Option<Shape<Term>>,
    ) -> Result<Option<Term>> {
        if !self.checker.inspect_generics
            || self.const_query
            || !matches!(
                self.checker.syntax(source),
                Syntax::Path(..) | Syntax::Qualified(_, Some(_), _)
            )
        {
            return Ok(None);
        }
        let Some(Shape::Item(method, written, arguments, captures)) = shape else {
            return Ok(None);
        };
        if captures == List::EMPTY || !self.has_trait_opaque_result(method) {
            return Ok(None);
        }
        let Some(Shape::Function {
            binders: 0, result, ..
        }) = self.shape(written).1
        else {
            return Ok(None);
        };
        let Some(Shape::Opaque(id, ..)) = self.shape(result).1 else {
            return Ok(None);
        };
        let types = &self.checker.typed.types;
        let terms = &self.scratch.terms;
        if terms
            .item_arguments(types, item, arguments)
            .iter()
            .any(|argument| match argument {
                Argument::Type(ty) => ty.concrete().is_none(),
                Argument::Const(value) => matches!(value, ConstArgument::Infer(_)),
            })
        {
            return Ok(None);
        }
        let work = &mut self.scratch.trait_work;
        let Some((site, goal)) = work.pending.last() else {
            return Ok(None);
        };
        if *site != source
            || goal.lifetimes == List::EMPTY
            || goal.assumption_only
            || self
                .checker
                .typed
                .traits
                .supertraits
                .contains_key(&goal.definition)
            || !matches!(goal.origin, Some(GoalOrigin::Dispatch { .. }))
        {
            return Ok(None);
        }
        let (_, goal) = work.pending.pop().ok_or(Missing("pending obligation"))?;
        let Some(selection) =
            self.stage_opaque_implementation(source, &goal, id, goal.lifetimes)?
        else {
            self.scratch.trait_work.pending.push((source, goal));
            return Ok(None);
        };
        let selected = self.caller_opaque_result(source, method, result, selection.evidence)?;
        let signature = self.replace_call_result(written, selected.into());
        self.scratch.terms.select_item_signature(item, signature);
        self.scratch
            .opaque_capture_uses
            .get_or_insert_with(Box::default)
            .parent_dispatch
            .push(selection.dispatch());
        Ok(Some(signature))
    }

    pub(super) fn stage_opaque_implementation(
        &mut self,
        source: Site,
        goal: &Goal,
        id: super::store::OpaqueId,
        captures: List,
    ) -> Result<Option<OpaqueImplementation>> {
        let work = &mut self.scratch.trait_work;
        let first = self.regions.next;
        let types = &self.checker.typed.types;
        let checkpoint = types.checkpoint();
        let revision = types.publication_revision;
        let evidence = work.proof.prove(
            self.checker,
            source,
            &mut self.scratch.terms,
            &work.assumptions,
            goal,
            Some(first),
        )?;
        let staged = match evidence {
            Outcome::Proven(Evidence::Implemented {
                implementation,
                arguments,
                lifetimes,
            }) if arguments == List::EMPTY
                && lifetimes != List::EMPTY
                && work.proof.requirements.iter().all(|&predicate| {
                    goal.lifetimes == List::EMPTY
                        && matches!(predicate, Predicate::WellFormed(ty) if goal.subject.concrete() == Some(ty))
                })
                && work.proof.alias_equalities == 0
                && work.proof.opened_witness_count(first) == implementation.universals
                && self
                    .checker
                    .owner_predicates(implementation.owner)
                    .is_empty()
                && self
                    .checker
                    .typed
                    .opaque_returns
                    .as_ref()
                    .ok_or(Missing("opaque return table"))?
                    .overrides
                    .contains_key(&(implementation.owner, id.index))
                && self
                    .checker
                    .typed
                    .types
                    .region_lists
                    .get(lifetimes)
                    .iter()
                    .copied()
                    .eq((0..implementation.universals)
                        .map(|slot| Region::Pending(first.checked_add(slot).unwrap()))) =>
            {
                Some((implementation, arguments, lifetimes))
            }
            _ => None,
        };
        let Some(evidence) = staged else {
            work.proof.discard_witness_opening();
            let types = &mut self.checker.typed.types;
            let cached = matches!(evidence, Outcome::Proven(Evidence::Implemented { arguments, lifetimes, .. })
                if arguments != List::EMPTY && lifetimes == List::EMPTY);
            if !cached && types.publication_revision == revision {
                types.rewind(checkpoint);
            }
            return Ok(None);
        };

        // The declaration's qualification and the invocation each get their
        // own witnesses. Only the latter contributes equations to the body.
        let work = &mut self.scratch.trait_work;
        // The caller already supplies the input. Its nominal formation
        // requirement belongs to the body, outside the lookup binder.
        self.checker.typed.contracts.uses.extend(
            work.proof
                .requirements
                .drain(..)
                .map(|predicate| (self.regions.root, source, predicate)),
        );
        let start = self
            .dispatch_proof_position()?
            .ok_or(Missing("dispatch proof position"))?;
        let work = &mut self.scratch.trait_work;
        let crate_data = &mut self.checker.typed;
        crate_data.regions.extend(
            crate_data
                .types
                .region_lists
                .get(captures)
                .iter()
                .filter(|&&region| region != Region::Static)
                .map(|&region| RegionFact::equality(self.regions.root, source, region, region)),
        );
        work.proof
            .publish_quantified_witnesses(source, &mut self.regions, &mut crate_data.regions);
        let rebase = work.witness_captures.get_or_insert_with(Box::default);
        rebase.prepare(first, work.proof.equalities.iter().copied());
        crate_data.regions.extend(
            work.proof
                .equalities
                .drain(..)
                .map(|(left, right)| RegionFact::equality(self.regions.root, source, left, right)),
        );
        let proof = crate_data.contracts.dispatch_proofs.len();
        crate_data.retain_dispatch_proof(
            self.regions.root,
            source,
            start,
            self.regions.next.get(),
        )?;
        crate_data
            .contracts
            .scoped_proofs
            .get_or_insert_with(Box::default)
            .push_explicit_binder(proof, 0)?;

        Ok(Some(OpaqueImplementation {
            proof: u32::try_from(proof)?,
            evidence,
        }))
    }

    pub(super) fn caller_opaque_result(
        &mut self,
        source: Site,
        method: DefId,
        result: Term,
        evidence: ImplementationEvidence,
    ) -> Result<TypeId> {
        let selected = self
            .select_call_opaques(source, method, result, evidence)?
            .ok_or(Missing("opaque call result"))?;
        let selected = self.finish_term(selected)?;
        Ok(self
            .scratch
            .trait_work
            .witness_captures
            .as_mut()
            .ok_or(Missing("witness captures"))?
            .rewrite_type(&mut self.checker.typed.types, selected))
    }

    pub(in crate::names::types::body) fn finish_parent_opaque_calls(&mut self) {
        let Some(uses) = self.scratch.opaque_capture_uses.as_mut() else {
            return;
        };
        let typed = &mut self.checker.typed;
        for &pending in &uses.parent_dispatch {
            replay_parent_dispatch(
                typed,
                &mut self.regions,
                &mut self.scratch.call_binders,
                pending,
            );
            if let Some(subject) = pending.comparison {
                self.scratch.substitutions.nominal(
                    &mut typed.types,
                    subject,
                    &self.scratch.call_binders,
                );
            }
        }
    }

    pub(in crate::names::types::body) fn begin_parent_opaque_arguments(
        &mut self,
        source: Site,
    ) -> Option<bool> {
        let uses = self.scratch.opaque_capture_uses.as_mut()?;
        let pending = uses.parent_dispatch.last()?;
        if pending.comparison.is_some()
            || self.checker.typed.contracts.dispatch_proofs[pending.proof as usize].source != source
        {
            return None;
        }
        let root = uses.parent_arguments.is_none();
        uses.parent_arguments
            .get_or_insert_with(ArgumentBorrows::default);
        Some(root)
    }

    pub(in crate::names::types::body) fn finish_parent_opaque_arguments(
        &mut self,
        root: Option<bool>,
    ) -> FactResult<()> {
        if root != Some(true) {
            return Ok(());
        }
        let uses = self
            .scratch
            .opaque_capture_uses
            .as_mut()
            .ok_or(Missing("opaque capture uses"))?;
        // Publish every callable in this nested group before its borrows.
        let group = uses
            .parent_arguments
            .take()
            .ok_or(Missing("parent arguments"))?;
        uses.parent_dispatch
            .last_mut()
            .ok_or(Missing("parent dispatch"))?
            .group_borrows = group.first;
        Ok(())
    }

    pub(in crate::names::types::body) fn parent_opaque_argument_borrows(
        &self,
        source: Site,
        next: &mut usize,
    ) -> (Option<NonZeroU32>, Option<NonZeroU32>) {
        let call = self
            .scratch
            .opaque_capture_uses
            .as_ref()
            .and_then(|uses| uses.parent_dispatch.get(*next));
        let Some(call) = call else {
            return (None, None);
        };
        if self.checker.typed.contracts.dispatch_proofs[call.proof as usize].source != source {
            return (None, None);
        }
        *next += 1;
        (call.input_borrows, call.group_borrows)
    }
}

fn replay_parent_dispatch(
    typed: &mut TypedCrate,
    regions: &mut RegionUnit,
    lifetimes: &mut Vec<Region>,
    pending: ParentDispatch,
) {
    let proof = &typed.contracts.dispatch_proofs[pending.proof as usize];
    let source = proof.source;
    let owned = proof.owned.clone();
    let facts = proof.facts.clone();
    let first = regions.next;
    lifetimes.clear();
    for _ in owned.clone() {
        lifetimes.push(regions.fresh(&mut typed.regions, source, RegionOrigin::Inference));
    }
    let lifetimes = typed.types.region_lists.intern(lifetimes);
    let rebase = |region| match region {
        Region::Pending(slot) if owned.contains(&slot.get()) => {
            Region::Pending(first.checked_add(slot.get() - owned.start).unwrap())
        }
        _ => region,
    };
    for index in facts {
        if let RegionFact::Equal { regions: pair, .. } = typed.regions[index as usize] {
            let [left, right] = RegionFact::equality_regions(pair);
            if left != right {
                typed.regions.push(RegionFact::equality(
                    regions.root,
                    source,
                    rebase(left),
                    rebase(right),
                ));
            }
        }
    }
    typed
        .traits
        .dispatch_uses
        .push((source, pending.owner, lifetimes, List::EMPTY));
}
