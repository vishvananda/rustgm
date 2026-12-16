use super::{
    Application, Argument, Body, ConstArgument, DefId, Evidence, Goal, GoalOrigin, HashMap,
    Missing, NonZeroU32, Outcome, Position, Predicate, Region, RegionFact, RegionOrigin,
    RegionUnit, Result, Shape, Site, Syntax, Term, TypeId, TypedCrate, declarations, store,
};
use crate::names::types::FactResult;
use store::List;
mod compound;
mod parent;
mod receiver;
pub(in crate::names::types::body) use compound::{CompoundOpaqueDispatch, QualifiedOpaqueCall};
pub(in crate::names::types::body) use parent::ParentDispatch;

#[derive(Clone, Copy)]
pub(in crate::names::types::body) struct OpaqueDispatch {
    obligation: u32,
    qualification: bool,
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<OpaqueDispatch>() == 8);

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn default_opaque_receiver_result(
        &self,
        goal: Application,
        method: DefId,
    ) -> Option<TypeId> {
        if goal.lifetimes != List::EMPTY
            || goal.arguments != List::EMPTY
            || self.checker.parameterized(method)
            || !self.checker.closed_trait(goal)
            || self
                .checker
                .typed
                .contracts
                .signatures
                .get(&method)
                .is_some_and(|signature| !signature.early.is_empty())
        {
            return None;
        }
        let types = &self.checker.typed.types;
        let Shape::Item(_, signature, ..) =
            types.get(self.checker.typed.definitions[method.index()]?)
        else {
            return None;
        };
        let Shape::Function {
            binders: 1, result, ..
        } = types.get(signature)
        else {
            return None;
        };
        let (receiver, depth) = self.method_receiver_shape(method)?;
        (depth == 1
            && matches!(
                types.get(receiver),
                Shape::Reference(false, Region::Bound { depth: 0, index: 0 }, _)
            )
            && matches!(types.get(result), Shape::Opaque(..)))
        .then_some(result)
    }

    pub(in crate::names::types::body) fn open_default_opaque_receiver(
        &mut self,
        source: Site,
        goal: Application,
        method: DefId,
        result: TypeId,
    ) -> Result<NonZeroU32> {
        let (_, formal) = self.checker.typed.traits.method_traits[&method];
        let opened = self.region_var(source, RegionOrigin::CallArgument);
        let Region::Pending(slot) = opened else {
            unreachable!()
        };
        let types = &mut self.checker.typed.types;
        let result = declarations::generics::substitute::Substitute::new(
            types,
            &mut self.scratch.terms,
            self.checker.graph,
            source,
            |def| (def == formal).then_some(goal.subject.into()),
        )
        .apply_reusing(result, &mut self.scratch.call_substitution)?
        .resolved_type()?;
        let substitutions = &mut self.scratch.substitutions;
        substitutions.nominal(types, result, &[opened]);
        if self
            .direct_receiver
            .as_ref()
            .is_some_and(|context| context.source == source)
        {
            substitutions.nominal(types, result, &[Region::Static]);
        }
        self.retain_receiver_shape(goal.subject.into(), false);
        Ok(slot)
    }

    pub(in crate::names::types::body) fn prepare_qualified_opaque_invocation(
        &mut self,
        source: Site,
        item: Term,
        shape: Option<Shape<Term>>,
    ) -> Result<Option<Shape<Term>>> {
        if !self.checker.inspect_generics
            || self.const_query
            || !matches!(
                self.checker.syntax(source),
                Syntax::Qualified(_, Some(_), _)
            )
            || !self
                .checker
                .typed
                .opaque_returns
                .as_ref()
                .is_some_and(|returns| returns.has_trait_results)
        {
            return Ok(None);
        }
        let Some(Shape::Item(method, signature, arguments, lifetimes)) = shape else {
            return Ok(None);
        };
        if lifetimes != List::EMPTY || !self.has_trait_opaque_result(method) {
            return Ok(None);
        }
        let Some(Shape::Function {
            binders, result, ..
        }) = self.shape(signature).1
        else {
            return Ok(None);
        };
        if binders == 0 {
            return Ok(None);
        }
        let Some(Shape::Opaque(_, _, captures, _)) = self.shape(result).1 else {
            return Ok(None);
        };
        let pending = &self.scratch.trait_work.pending;
        let Some((site, goal)) = pending.last() else {
            return Ok(None);
        };
        if *site != source
            || goal.assumption_only
            || !matches!(goal.origin, Some(GoalOrigin::Dispatch { .. }))
            || self
                .scratch
                .terms
                .item_arguments(&self.checker.typed.types, item, arguments)
                .iter()
                .any(|argument| match argument {
                    Argument::Type(ty) => ty.concrete().is_none(),
                    Argument::Const(value) => matches!(value, ConstArgument::Infer(_)),
                })
        {
            return Ok(None);
        }
        let pending = self
            .scratch
            .trait_work
            .pending
            .pop()
            .ok_or(Missing("pending trait obligation"))?;
        let start = self
            .dispatch_proof_position()?
            .ok_or(Missing("dispatch proof position"))?;
        let outcome = self.prove_body_trait(source, &pending.1)?;
        let Outcome::Proven(Evidence::Implemented {
            implementation,
            arguments: selected,
            lifetimes: regions,
        }) = outcome
        else {
            if matches!(outcome, Outcome::Proven(_)) {
                self.retain_dispatch_proof(source, Some(start))?;
            } else {
                self.scratch.trait_work.pending.push(pending);
            }
            return Ok(None);
        };
        if self.regions.next.get() == start.region {
            self.retain_opaque_method_binder(source, start, binders, captures)?;
        } else {
            self.retain_dispatch_proof(source, Some(start))?;
        }
        let written = if let Some(selected) =
            self.select_call_opaques(source, method, result, (implementation, selected, regions))?
        {
            let signature = self.replace_call_result(signature, selected);
            self.scratch.terms.select_item_signature(item, signature);
            signature
        } else {
            signature
        };
        let written = self.finish_term(written)?;
        Ok(Some(Shape::Item(
            method,
            written.into(),
            arguments,
            lifetimes,
        )))
    }

    pub(in crate::names::types::body) fn retain_qualified_opaque_callable(
        &mut self,
        source: Site,
        item: Term,
        signature: Option<Shape<Term>>,
    ) -> Result<()> {
        if matches!(signature, Some(Shape::Function { result, .. }) if result.concrete().is_some_and(|result| {
            let types = &self.checker.typed.types;
            matches!(types.get(result), Shape::Tuple(..)) && types.has_regions(result)
        })) {
            // The local's tuple fields get their destination regions before
            // the generic item is published at body completion.
            return Ok(());
        }
        self.retain_opaque_callable(source, item)
    }

    fn retain_opaque_method_binder(
        &mut self,
        source: Site,
        start: Position,
        binders: u32,
        captures: List,
    ) -> FactResult<()> {
        let slots = &mut self
            .scratch
            .opaque_capture_uses
            .get_or_insert_with(Box::default)
            .method_slots;
        slots.clear();
        slots.extend(
            self.checker
                .typed
                .types
                .region_lists
                .get(captures)
                .iter()
                .filter_map(|&region| match region {
                    Region::Bound { depth: 0, index } if index < binders => Some(index),
                    _ => None,
                }),
        );
        slots.sort_unstable();
        slots.dedup();
        for _ in slots.iter() {
            self.regions.fresh(
                &mut self.checker.typed.regions,
                source,
                RegionOrigin::QuantifiedProof,
            );
        }
        let proof = self.checker.typed.contracts.dispatch_proofs.len();
        self.checker.typed.retain_dispatch_proof(
            self.regions.root,
            source,
            start,
            self.regions.next.get(),
        )?;
        self.checker
            .typed
            .contracts
            .scoped_proofs
            .get_or_insert_with(Box::default)
            .push_binder(proof, binders, slots)?;

        Ok(())
    }

    pub(in crate::names::types::body) fn opaque_call_dispatch(
        &mut self,
        source: Site,
        item: Option<Term>,
    ) -> Option<OpaqueDispatch> {
        if !self
            .checker
            .typed
            .opaque_returns
            .as_ref()
            .is_some_and(|returns| returns.has_trait_results)
        {
            return None;
        }
        let (item, Some(Shape::Item(method, signature, arguments, _))) = self.shape(item?) else {
            return None;
        };
        if !self.has_trait_opaque_result(method) {
            return None;
        }
        let pending = &self.scratch.trait_work.pending;
        let (site, goal) = pending.last()?;
        if *site != source
            || !matches!(goal.origin, Some(GoalOrigin::Dispatch { .. }))
            || goal.assumption_only && !self.checker.inspect_generics
        {
            return None;
        }
        let qualification = self.checker.inspect_generics
            && !goal.assumption_only
            && goal.lifetimes == List::EMPTY
            && matches!(
                self.checker.syntax(source),
                Syntax::Path(..) | Syntax::Qualified(..)
            )
            && self.closed_opaque_qualification(method, (item, signature, arguments));
        Some(OpaqueDispatch {
            obligation: u32::try_from(pending.len() - 1).ok()?,
            qualification,
        })
    }

    fn closed_opaque_qualification(
        &self,
        method: DefId,
        (item, signature, arguments): (Term, Term, List),
    ) -> bool {
        let types = &self.checker.typed.types;
        let terms = &self.scratch.terms;
        let Some(Shape::Function {
            binders: 0, result, ..
        }) = terms.shape(types, signature)
        else {
            return false;
        };
        let arguments = terms.item_arguments(types, item, arguments);
        let first_method = arguments
            .len()
            .saturating_sub(self.checker.generics.range(method).len());
        matches!(terms.shape(types, result), Some(Shape::Tuple(..)))
            || arguments[first_method..]
                .iter()
                .any(|argument| match argument {
                    Argument::Type(ty) => ty.concrete().is_none(),
                    Argument::Const(value) => matches!(value, ConstArgument::Infer(_)),
                })
    }

    pub(in crate::names::types::body) fn prove_opaque_dispatch(
        &mut self,
        source: Site,
        dispatch: OpaqueDispatch,
    ) -> Result<Option<(declarations::traits::Implementation, List, List)>> {
        let index = dispatch.obligation as usize;
        let pending = &self.scratch.trait_work.pending;
        if pending.get(index).is_none_or(|(site, _)| *site != source) {
            return Ok(None);
        }
        let pending = self.scratch.trait_work.pending.remove(index);
        let start = self.dispatch_proof_position()?;
        let outcome = self.prove_body_trait(source, &pending.1)?;
        if matches!(outcome, Outcome::Proven(_)) {
            if dispatch.qualification
                && matches!(outcome, Outcome::Proven(Evidence::Implemented { implementation, .. })
                if implementation.universals == 0 && self.checker.owner_predicates(implementation.owner).is_empty())
            {
                // The qualified item has a closed trait application. Its
                // dispatch still checks the independently formed call.
                self.retain_dispatch_proof(source, self.dispatch_proof_position()?)?;
            }
            self.retain_dispatch_proof(source, start)?;
        }
        match outcome {
            Outcome::Proven(Evidence::Implemented {
                implementation,
                arguments,
                lifetimes,
            }) => Ok(Some((implementation, arguments, lifetimes))),
            Outcome::Proven(_) => Ok(None),
            _ => {
                self.scratch.trait_work.pending.insert(index, pending);
                Ok(None)
            }
        }
    }

    pub(in crate::names::types::body) fn finish_default_opaque_receiver(
        &mut self,
        source: Site,
        item: Term,
        opened: Term,
    ) -> Result<()> {
        let Some(Shape::Item(_, written, ..)) = self.shape(item).1 else {
            return Ok(());
        };
        let Some(Shape::Function {
            binders, result, ..
        }) = self.shape(written).1
        else {
            return Ok(());
        };
        let Some(Shape::Opaque(_, _, captures, _)) = self.shape(result).1 else {
            return Ok(());
        };
        let Some(Shape::Opaque(_, _, applied, _)) = self.shape(opened).1 else {
            return Ok(());
        };
        self.prove_ready_dispatch(source)?;
        let root = self.regions.root;
        let typed = &mut self.checker.typed;
        for &region in typed.types.region_lists.get(applied) {
            // The selected public application carries the same lifetime
            // through item substitution and through invocation opening.
            let identity = RegionFact::equality(root, source, region, region);
            typed.regions.extend([identity, identity]);
        }
        let start = self
            .dispatch_proof_position()?
            .ok_or(Missing("dispatch proof position"))?;
        self.retain_opaque_method_binder(source, start, binders, captures)?;
        Ok(())
    }
}
