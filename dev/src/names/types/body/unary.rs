use super::{
    BlockFlavor, Body, CallOperand, Missing, Operation, PendingOp, Reference, RegionOrigin, Result,
    Shape, Site, Syntax, Term, UnaryOp, UnsafeContext, Value, closure,
};

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn require_unsafe(
        &mut self,
        site: Site,
        message: &'static str,
    ) -> Result<()> {
        match self.unsafe_context {
            UnsafeContext::Safe => Err(self.checker.error(site, message)),
            UnsafeContext::Function => self
                .checker
                .attributes
                .as_mut()
                .ok_or(Missing("checked attributes"))?
                .unsafe_operation(self.checker.graph, site),
            UnsafeContext::Block => Ok(()),
        }
    }

    pub(super) fn unary(
        &mut self,
        site: Site,
        op: UnaryOp,
        operand: Site,
        expected: Option<Term>,
        reachable: bool,
        place: bool,
    ) -> Result<Value> {
        if self.checker.for_lowir && matches!(op, UnaryOp::RawConst | UnaryOp::RawMut) {
            return self.raw_address(site, operand, matches!(op, UnaryOp::RawMut), reachable);
        }
        if matches!(op, UnaryOp::Borrow | UnaryOp::BorrowMut | UnaryOp::Deref) {
            let dereference = matches!(op, UnaryOp::Deref);
            let hint = if self.checker.flow.loans && !dereference {
                let referent = expected
                    .and_then(|term| Reference::from_shape(self.shape(term).1))
                    .map(|reference| reference.referent);
                self.borrow_referent_hint(operand, referent)?
            } else {
                None
            };
            let previous = self.call_operand;
            if !dereference && previous == Some(CallOperand::ContextualInput(site)) {
                self.call_operand = Some(CallOperand::ContextualInput(self.transparent(operand)));
            }
            let operand_site = operand;
            let demand = if dereference {
                self.take_place_demand(site)
            } else {
                None
            };
            let place_start = demand.map(|_| self.scratch.place_calls.len());
            let operand = if op == UnaryOp::BorrowMut {
                self.mutable_place(operand, hint, reachable)
            } else {
                self.expression_in_context(
                    operand,
                    hint,
                    reachable,
                    !dereference || self.checker.flow.loans,
                )
            };
            self.call_operand = previous;
            let operand = operand?;
            if dereference {
                if self.is_never(operand.term) {
                    return Ok(operand);
                }
                // A trait method can return a parameter determined by the
                // receiver. Resolve ready obligations before choosing a deref.
                let mut shape = self.shape(operand.term).1;
                if shape.is_none() {
                    self.advance_callable_traits()?;
                    shape = self.shape(operand.term).1;
                }
                let referent = match shape {
                    Some(Shape::Reference(_, _, referent)) => referent,
                    Some(Shape::Pointer(_, referent)) => {
                        if self.checker.attributes.is_some()
                            && !self.checker.graph.source_options.cap_lints
                        {
                            self.scratch
                                .raw_dereferences
                                .get_or_insert_with(Box::default)
                                .insert(site);
                        }
                        if let Some(start) = place_start {
                            // The raw pointer is copied out of its place.
                            self.scratch.place_calls.truncate(start);
                        }
                        if self.raw_address_direct != Some(site) {
                            self.require_unsafe(
                                site,
                                "raw pointer dereference requires an unsafe context",
                            )?;
                        }
                        referent
                    }
                    _ => {
                        let step = u32::try_from(self.scratch.deref_steps.len())?;
                        let Some(referent) = self.overloaded_deref(
                            site,
                            operand.term,
                            Some((operand_site, operand.term)),
                            0,
                            demand,
                            reachable && !operand.diverges,
                        )?
                        else {
                            return Err(self
                                .checker
                                .error(site, "dereference requires a reference"));
                        };
                        self.scratch
                            .operations
                            .push((site, PendingOp::Known(Operation::DerefCall(step))));
                        self.check_guard_projection(site, referent, place)?;
                        return Ok(Value {
                            term: referent,
                            diverges: operand.diverges || (!place && self.is_never(referent)),
                        });
                    }
                };
                self.explicit_capture_dereference(site, operand_site, operand.term)?;
                self.scratch
                    .operations
                    .push((site, PendingOp::Known(Operation::Dereference(operand.term))));
                return Ok(Value {
                    term: referent,
                    diverges: operand.diverges || (!place && self.is_never(referent)),
                });
            }
            let mutable = matches!(op, UnaryOp::BorrowMut);
            let static_mutable = self.is_mutable_static_place(operand_site);
            if static_mutable {
                self.lint_mutable_static_reference(site)?;
            }
            self.capture_place_access(
                operand_site,
                operand.term,
                if mutable {
                    closure::CaptureAccess::Mutable
                } else {
                    closure::CaptureAccess::Read
                },
            )?;
            if mutable && self.checker.for_lowir {
                self.expose_capture_storage(operand_site, operand.term, site);
            }
            let from = if mutable {
                None
            } else {
                self.shared_capture_region(operand_site)
                    .filter(|_| expected.is_none_or(|hint| self.shape(hint).1.is_none()))
            };
            let region =
                from.unwrap_or_else(|| self.region_var(site, RegionOrigin::ExpressionBorrow));
            if from.is_none() {
                self.record_capture_borrow(operand_site, region);
            }
            let shape = Shape::Reference(mutable, region, operand.term);
            let deferred = self.checker.listing.types && static_mutable
                || self.defers_inline_reference()
                || self.deferred.field_borrow
                || self.inspects_opaque_result_context(expected)
                || self.call_operand == Some(CallOperand::DeferredBorrow(site))
                || self.checker.listing.semantics
                    && expected.is_some_and(|expected| {
                        let (expected, shape) = self.shape(expected);
                        if shape.is_none()
                            && (mutable || self.scratch.terms.is_generic_argument(expected))
                        {
                            // Keep the initializer borrow in inference storage
                            // until the local or argument has its own type.
                            return true;
                        }
                        let Some(Shape::Reference(_, _, referent)) = shape else {
                            return false;
                        };
                        let referent = self.scratch.terms.root(referent);
                        self.scratch.terms.is_generic_argument(referent)
                    });
            let term = if deferred {
                self.scratch.terms.defer_structure(shape, &[])
            } else {
                self.scratch
                    .terms
                    .structure(&mut self.checker.typed.types, shape, &[])
            };
            self.scratch
                .operations
                .push((site, PendingOp::Known(Operation::Borrow(mutable))));
            if !reachable {
                self.checker.dead_places.borrow(operand_site);
            }
            return Ok(Value { term, ..operand });
        }
        if !matches!(op, UnaryOp::Negate | UnaryOp::Not) {
            return Err(self
                .checker
                .error(site, "unsupported unary operation in scalar profile"));
        }
        let leaf = self.transparent(operand);
        let negative = op == UnaryOp::Negate && self.negated_operand != Some(site);
        let previous = self.negated_operand;
        if negative {
            self.negated_operand = Some(leaf);
        }
        // As in rustc, the operand of `-` and `!` takes the expectation of
        // the whole expression. Only an operand that coerces its result to
        // the expected type, a block, `if`, `match` (and so `?`) or `loop`,
        // uses it: its result coerces to that type, which becomes the type
        // the operator is chosen for, as the whole expression's result
        // must coerce to it too. A call or path operand gets no type from it.
        let coerces = matches!(
            self.checker.syntax(leaf),
            Syntax::Block(BlockFlavor::Plain | BlockFlavor::Unsafe, ..)
                | Syntax::If(..)
                | Syntax::Match(..)
                | Syntax::Label(..)
                | Syntax::Loop(..)
        );
        let target = expected.filter(|_| coerces);
        // A second unary operator passes the same expectation on to its
        // operand. Only the innermost coercion site adjusts its value.
        let hint = if matches!(
            self.checker.syntax(leaf),
            Syntax::Unary(UnaryOp::Negate | UnaryOp::Not, _)
        ) {
            expected
        } else {
            target
        };
        let value = self.expression(operand, hint, reachable);
        self.negated_operand = previous;
        let mut value = value?;
        if let Some(target) = target {
            self.coerce(value.term, target, operand, operand)?;
            value.term = target;
        }
        if let Some(call) = self.operator_call(
            site,
            crate::names::external::Operator::Unary(op),
            value,
            None,
            reachable,
        )? {
            return Ok(call);
        }
        let literal = matches!(self.checker.syntax(leaf), Syntax::Literal(_));
        if literal
            && negative
            && let Some(pending) = self
                .scratch
                .literals
                .last_mut()
                .filter(|lit| lit.site == leaf)
        {
            debug_assert_eq!(pending.site, leaf);
            pending.negative = true;
        }
        self.scratch.operations.push((
            site,
            PendingOp::Known(Operation::Unary(op, value.term, literal)),
        ));
        Ok(value)
    }

    pub(super) fn is_mutable_static_place(&self, mut place: Site) -> bool {
        if !(self.checker.for_lowir || self.checker.listing.types) {
            return false;
        }
        loop {
            place = self.transparent(place);
            match self.checker.syntax(place) {
                Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..) => {
                    return self
                        .checker
                        .references
                        .get(&place)
                        .is_some_and(|&def| self.checker.graph.mutable_static(def));
                }
                Syntax::Field(base, _) | Syntax::Index(base, _)
                    if !self.checker.typed.autoderefs.contains_key(&place) =>
                {
                    place = place.child(base);
                }
                _ => return false,
            }
        }
    }

    pub(super) fn check_static_reference(&mut self, site: Site, place: Site) -> Result<()> {
        if self.is_mutable_static_place(place) {
            self.lint_mutable_static_reference(site)?;
        }
        Ok(())
    }

    pub(super) fn check_implicit_reference(&mut self, site: Site, mut place: Site) -> Result<()> {
        self.check_static_reference(site, place)?;
        let Some(raw) = self
            .scratch
            .raw_dereferences
            .as_ref()
            .filter(|raw| !raw.is_empty())
        else {
            return Ok(());
        };
        loop {
            place = self.transparent(place);
            if raw.contains(&place) {
                return self.checker.lint_raw_autoref(site);
            }
            match self.checker.syntax(place) {
                Syntax::Field(base, _) | Syntax::Index(base, _)
                    if !self.checker.typed.autoderefs.contains_key(&place) =>
                {
                    place = place.child(base);
                }
                _ => return Ok(()),
            }
        }
    }

    pub(super) fn lint_mutable_static_reference(&mut self, site: Site) -> Result<()> {
        self.checker
            .attributes
            .as_mut()
            .ok_or(Missing("checked attributes"))?
            .mutable_static_reference(self.checker.graph, site)
    }
}
