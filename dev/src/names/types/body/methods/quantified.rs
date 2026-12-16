use super::{
    Application, Argument, Body, DefId, Goal, List, Missing, ReceiverInspection, ReceiverLifetimes,
    Region, RegionFact, RegionOrigin, Result, SelectedReceiver, Shape, Site, Substitution, Syntax,
    Term,
};
use crate::names::types::FactResult;

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn remember_receiver_constructor(
        &mut self,
        pattern: Site,
        initializer: Site,
        ty: Term,
        first: usize,
    ) {
        let initializer = self.transparent(initializer);
        let Syntax::Call(callee, _) = self.checker.syntax(initializer) else {
            return;
        };
        let callee = self.transparent(initializer.child(callee));
        if !self.call_has_constructor_context(callee)
            || !(self.region_free_generic_receiver(ty)
                || self.checker.graph.call_traits.is_some() && self.has_callable_arguments(ty))
        {
            return;
        }
        let Some(&binding) = self.checker.bindings.get(&self.transparent(pattern)) else {
            return;
        };
        if let Some(&(_, constructor)) = self.scratch.generic_items[first..]
            .iter()
            .find(|&&(site, _)| site == callee)
        {
            self.scratch
                .receiver_constructors
                .get_or_insert_with(Box::default)
                .insert(binding, constructor);
        }
    }

    pub(super) fn local_receiver_constructor(&self, source: Site) -> Option<Term> {
        let binding = self.checker.references.get(&self.transparent(source))?;
        self.scratch
            .receiver_constructors
            .as_ref()?
            .get(binding)
            .copied()
    }

    pub(super) fn region_free_generic_receiver(&mut self, receiver: Term) -> bool {
        let (receiver, shape) = self.shape(receiver);
        matches!(shape, Some(Shape::Aggregate(_, _, List::EMPTY, arguments))
            if arguments != List::EMPTY)
            && receiver
                .concrete()
                .is_none_or(|ty| !self.checker.typed.types.has_regions(ty))
    }

    pub(in crate::names::types::body) fn specialize_quantified_bound_receiver(
        &mut self,
        site: Site,
        method: DefId,
        arguments: &mut [Argument],
        captures: &[Region],
        (receiver, goal): (&mut SelectedReceiver, &Goal),
    ) -> Result<(Term, bool)> {
        // Open the trait captures before specializing the receiver and
        // establishing its published associated result.
        let item = self.open_associated_item(site, method, captures, false)?;
        if let ReceiverInspection::QuantifiedFamily(slots) = receiver.inspection {
            if let Some(item) = self.specialize_opaque_family_receiver(
                site,
                method,
                item,
                arguments,
                goal,
                (receiver, slots),
            )? {
                return Ok((item, false));
            }
            receiver.inspection = ReceiverInspection::Immediate;
            if receiver.borrow == Some(true) {
                self.retain_receiver_shape(receiver.base, false);
            }
        }
        if receiver.inspection == ReceiverInspection::QuantifiedBound {
            self.finish_opaque_producer(receiver.base)?;
        }
        let scoped = if receiver.inspection == ReceiverInspection::QuantifiedBound
            && let Some((_, binders)) = self.checker.borrowed_projected_output(method, true)
            && matches!(self.shape(item).1, Some(Shape::Item(_, signature, ..))
                if matches!(signature.concrete().map(|ty| self.checker.typed.types.get(ty)),
                    Some(Shape::Function { binders: remaining, .. }) if remaining == binders))
        {
            self.prepare_quantified_dispatch_result(site, goal, receiver, binders)?
        } else {
            false
        };
        self.retain_receiver_shape(
            receiver.base,
            receiver.borrow.ok_or(Missing("borrow information"))?,
        );
        let item =
            self.specialize_open_associated_item(site, method, item, arguments, (true, None))?;
        Ok((item, scoped))
    }

    pub(in crate::names::types::body) fn mark_family_invocation(
        &self,
        receiver: &mut SelectedReceiver,
        signature: Term,
    ) {
        receiver.lifetimes = ReceiverLifetimes::CheckedFamily(signature);
    }

    pub(in crate::names::types::body) fn reserve_associated_receiver(
        &mut self,
        site: Site,
        receiver: &mut SelectedReceiver,
        binders: u32,
    ) -> FactResult<()> {
        let first = self.regions.next;
        for _ in 0..binders {
            self.region_var(site, RegionOrigin::CallArgument);
        }
        let borrow = self.region_var(site, RegionOrigin::ExpressionBorrow);
        let actual = Shape::Reference(
            receiver.borrow.ok_or(Missing("receiver borrow"))?,
            borrow,
            receiver.base,
        );
        receiver.borrow_term = Some(self.scratch.terms.defer_structure(actual, &[]));
        receiver.lifetimes = ReceiverLifetimes::OpenedAssociated(first);
        Ok(())
    }

    pub(in crate::names::types::body) fn open_quantified_receiver_arguments(
        &mut self,
        site: Site,
        application: Application,
        count: u32,
        receiver: &mut SelectedReceiver,
    ) -> FactResult<Vec<Argument>> {
        let Region::Pending(invocation) = self.region_var(site, RegionOrigin::CallArgument) else {
            unreachable!();
        };
        let borrow = self.region_var(site, RegionOrigin::ExpressionBorrow);
        let actual = Shape::Reference(
            receiver.borrow.ok_or(Missing("receiver borrow"))?,
            borrow,
            receiver.base,
        );
        receiver.borrow_term = Some(self.scratch.terms.defer_structure(actual, &[]));
        receiver.lifetimes = ReceiverLifetimes::OpenedQuantified(invocation);

        let first = self.regions.next;
        let typed = &mut self.checker.typed;
        let slots = &mut self.scratch.call_binders;
        slots.clear();
        for _ in 0..count {
            slots.push(
                self.regions
                    .fresh(&mut typed.regions, site, RegionOrigin::Inference),
            );
        }
        for offset in 0..count {
            let formal = Region::Pending(
                first
                    .checked_add(offset)
                    .ok_or(Missing("representable receiver lifetime"))?,
            );
            let witness = self
                .regions
                .fresh(&mut typed.regions, site, RegionOrigin::Inference);
            typed.regions.push(RegionFact::equality(
                self.regions.root,
                site,
                formal,
                witness,
            ));
        }
        // The receiver is already in the caller's scope. Open only the
        // type inputs supplied by the selected quantified clause.
        let opening = Substitution {
            arguments: slots,
            captures: &[],
            remove_binder: true,
        };
        let rebase = &mut self.scratch.substitutions;
        rebase.reset();
        let arguments = rebase.arguments(
            &mut typed.types,
            application.arguments,
            0,
            &|region, depth| opening.region(region, depth),
        );
        Ok(typed.types.arguments.get(arguments).to_vec())
    }

    pub(super) fn retain_quantified_receiver_comparison(
        &mut self,
        receiver: SelectedReceiver,
        count: u32,
        callable: Term,
        actual: Term,
    ) -> Result<()> {
        let ReceiverLifetimes::OpenedQuantified(invocation) = receiver.lifetimes else {
            unreachable!()
        };
        self.finish_term(actual)?;
        let callable = self.finish_term(callable)?;
        let types = &mut self.checker.typed.types;
        let Shape::Item(_, _, arguments, _) = types.get(callable) else {
            unreachable!()
        };
        // The two receiver lifetimes precede both copies of the clause's
        // slots. Rebase the selected arguments into the comparison view.
        let first = invocation.get() + 2;
        let rebase = &mut self.scratch.substitutions;
        rebase.reset();
        rebase.arguments(types, arguments, 0, &|region, _| match region {
            Region::Pending(id) if (first..first + count).contains(&id.get()) => {
                Region::Pending(id.checked_add(count).unwrap())
            }
            _ => region,
        });
        Ok(())
    }
}
