use super::{
    Adjustment, Argument, BinaryOp, Body, Class, DefId, DerefStep, HashMap, Missing, NodeLink,
    Operation, PendingOp, Predicate, Primitive, Reference, Region, RegionCoercion, RegionOrigin,
    Result, Shape, Site, Syntax, Term, UNIT, UnaryOp, Value, closure, declarations, methods, store,
};
use crate::names::external::Operator;
use crate::names::source_bindings::Role;
use declarations::traits::{Goal, GoalOrigin, Outcome};

// Operator inputs shared with an enclosing closure call. Comparisons
// have a fixed boolean result and need only the input equation.
type NumericOperand = (Site, DefId, Term, Term, Option<(Term, bool, DefId)>);

fn is_same_width_assign(op: BinaryOp) -> bool {
    matches!(
        op,
        BinaryOp::AddAssign
            | BinaryOp::SubAssign
            | BinaryOp::MulAssign
            | BinaryOp::DivAssign
            | BinaryOp::RemAssign
            | BinaryOp::AndAssign
            | BinaryOp::OrAssign
            | BinaryOp::XorAssign
    )
}

#[derive(Default)]
pub(in crate::names::types::body) struct DeferredNumericOperands {
    entries: Vec<Option<(u32, NumericOperand)>>,
    token_to_slot: HashMap<u32, usize>,
    active: usize,
    ready_tokens: Vec<u32>,
    unclaimed_tokens: Vec<u32>,
    active_slots: Vec<usize>,
    deps: Vec<super::terms::Dependency>,
}

impl DeferredNumericOperands {
    pub(in crate::names::types::body) fn is_empty(&self) -> bool {
        self.active == 0
    }

    fn push(&mut self, token: u32, entry: NumericOperand) {
        let slot = self.entries.len();
        self.entries.push(Some((token, entry)));
        self.token_to_slot.insert(token, slot);
        self.active += 1;
    }

    pub(in crate::names::types::body) fn extend_from(&mut self, other: Self) {
        for (token, entry) in other.entries.into_iter().flatten() {
            self.push(token, entry);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::names::types::body) enum PlaceDemand {
    Mutable,
    Deferred,
}

#[derive(Clone, Copy)]
pub(in crate::names::types::body) struct IndexedPlace {
    operation: usize,
    dependency: Option<usize>,
    base: (Site, Term),
    subject: Term,
    index: Term,
    element: Term,
}

#[derive(Clone, Copy)]
pub(in crate::names::types::body) enum PlaceCall {
    Index(IndexedPlace),
    Range {
        operation: usize,
        subject: Term,
        slice: Term,
        region: Region,
    },
    Deref {
        site: Site,
        step: usize,
        dependency: Option<usize>,
        receiver: Option<(Site, Term)>,
        subject: Term,
        target: Term,
    },
}

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn operator_call(
        &mut self,
        site: Site,
        operator: Operator,
        subject: Value,
        rhs: Option<(Site, Value)>,
        reachable: bool,
    ) -> Result<Option<Value>> {
        if !self.checker.for_lowir {
            return Ok(None);
        }
        let graph = self.checker.graph;
        let source = graph
            .has_source_sysroot()
            .then(|| {
                operator
                    .source_value_role()
                    .and_then(|role| graph.role(role))
            })
            .flatten();
        if source.is_none() && graph.operators.is_empty() {
            return Ok(None);
        }
        if source.is_some()
            && (self.unresolved_operator_output(subject.term)
                || rhs.is_some_and(|(_, rhs)| self.unresolved_operator_output(rhs.term)))
        {
            // A preceding generic operator or closure can still determine
            // whether these operands have primitive storage.
            self.advance_numeric_operands()?;
            self.advance_callable_traits()?;
        }
        // Literal widths alone can stay on the primitive path. An open
        // generic result still needs overload resolution.
        let scalar = |body: &mut Self, term| {
            body.scalar_operator_operand(term)
                && (source.is_none() || !body.unresolved_operator_output(term))
        };
        if scalar(self, subject.term) && rhs.is_none_or(|(_, rhs)| scalar(self, rhs.term)) {
            if self.checker.inspect_source_resumables()
                && let Some(definition) = source
            {
                self.retain_scalar_operator_item(site, operator, definition, subject, rhs)?;
            }
            return Ok(None);
        }
        let target = if let Some(def) = source {
            Some((
                def,
                self.checker.source_operator_method(site, operator, def)?,
            ))
        } else {
            graph
                .operators
                .iter()
                .find(|header| header.operator == operator)
                .map(|header| (header.definition, header.method))
        };
        let Some((definition, method)) = target else {
            return Ok(None);
        };
        let diverges = subject.diverges || rhs.is_some_and(|(_, rhs)| rhs.diverges);
        let input = match rhs {
            Some((source, rhs)) if self.checker.graph.has_source_sysroot() && !diverges => {
                Some(self.operator_input(site, source, definition, subject.term, rhs.term)?)
            }
            _ => rhs.map(|(_, rhs)| rhs.term),
        };
        let (left, input) = if !diverges
            && let (Some(right), Syntax::Binary(_, lhs, rhs)) = (input, self.checker.syntax(site))
            && matches!(self.shape(subject.term).1, Some(Shape::Aggregate(def, ..))
                if matches!(self.shape(right).1, Some(Shape::Aggregate(peer,..)) if def == peer))
            && let Some(actual) = self
                .scratch
                .terms
                .finish_known(&mut self.checker.typed.types, subject.term)
                .map_err(|failure| self.checker.error(site, failure.message()))?
            && let Some(other) = self
                .scratch
                .terms
                .finish_known(&mut self.checker.typed.types, right)
                .map_err(|failure| self.checker.error(site, failure.message()))?
            && actual != other
            && self.checker.typed.types.has_regions(actual)
        {
            // An impl may require both by-value operands to have the
            // same type. Let each operand shorten its borrows before
            // selection equates the impl's type parameters.
            let left = self.fresh_operand_regions(site.child(lhs), actual)?;
            let view = self.fresh_operand_regions(site.child(rhs), other)?;
            self.coerce(subject.term, left.into(), site.child(lhs), site)?;
            self.coerce(right, view.into(), site.child(rhs), site)?;
            (left.into(), Some(view.into()))
        } else {
            (subject.term, input)
        };
        let (item, signature, result) = self.select_operator_call(
            site,
            (operator, definition, method),
            left,
            input,
            reachable && !diverges,
        )?;
        let shift = matches!(operator, Operator::Binary(BinaryOp::Shl | BinaryOp::Shr));
        let same_width = source.is_some()
            && matches!(
                operator,
                Operator::Binary(
                    BinaryOp::Add
                        | BinaryOp::Sub
                        | BinaryOp::Mul
                        | BinaryOp::Div
                        | BinaryOp::Rem
                        | BinaryOp::BitAnd
                        | BinaryOp::BitOr
                        | BinaryOp::BitXor
                )
            );
        let same_width_assign = source.is_some()
            && matches!(operator, Operator::Binary(op) if is_same_width_assign(op));
        let assign = matches!(operator, Operator::Binary(op) if op.precedence() == crate::operator::ASSIGNMENT);
        if source.is_some()
            && (shift || same_width || assign)
            && self.scratch.closure_body
            && let Some(other) = input
            && (self.unresolved_operator_output(subject.term)
                || self.unresolved_operator_output(other))
        {
            // The first call of |index| stride * index may supply an
            // unsuffixed literal. Keep the operand open for overloads.
            self.defer_numeric_operand(
                site,
                definition,
                subject.term,
                other,
                (!assign).then_some((result, shift, method)),
            )?;
        }
        if (shift || same_width || same_width_assign)
            && (same_width_assign || self.shape(result).1.is_none())
            && let Some(rhs) = input
            && let Some(left) = self.numeric_operator_operand(subject.term)
            && let Some(right) = self.numeric_operator_operand(rhs)
        {
            // Core forwards an operation on a shared reference to its
            // primitive implementation. A shift returns the width of its
            // left operand, independently of the shift count's type.
            // The operator call still requires the selected implementation.
            if same_width || same_width_assign {
                self.unify(left, right, site)?;
            }
            if !same_width_assign {
                self.unify(result, left, site)?;
            }
        }
        self.scratch.operations.push((
            site,
            PendingOp::Known(Operation::OperatorCall(item, signature)),
        ));
        if source.is_some() {
            self.scratch.terms.mark_open_operator_operand(result);
        }
        Ok(Some(Value {
            term: result,
            diverges: diverges || self.is_never(result),
        }))
    }

    pub(in crate::names::types::body) fn defer_numeric_operand(
        &mut self,
        site: Site,
        definition: DefId,
        subject: Term,
        other: Term,
        output: Option<(Term, bool, DefId)>,
    ) -> Result<()> {
        let token = self.scratch.terms.alloc_numeric_token();
        let pending = self.scratch.deferred_numeric_operands.ensure();
        pending.deps.clear();
        self.scratch
            .terms
            .dependencies(
                &self.checker.typed.types,
                [Argument::Type(subject), Argument::Type(other)].into_iter(),
                &mut pending.deps,
            )
            .map_err(|failure| self.checker.error(site, failure.message()))?;
        let mut subscribed = false;
        for &dep in &pending.deps {
            if matches!(dep, super::terms::Dependency::Type(_)) {
                self.scratch.terms.observe_numeric(dep, token);
                subscribed = true;
            }
        }
        if !subscribed {
            self.scratch.terms.mark_numeric_ready(token);
        }
        pending.push(token, (site, definition, subject, other, output));
        Ok(())
    }

    pub(in crate::names::types::body) fn infer_numeric_operands(&mut self) -> Result<()> {
        self.finalize_numeric_operands()?;
        if self.checker.for_lowir && self.has_deferred_numeric_closure() {
            self.advance_child_calls()?;
            self.advance_callable_traits()?;
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn advance_numeric_operands(&mut self) -> Result<()> {
        if !self.scratch.terms.has_ready_numeric()
            || self
                .scratch
                .deferred_numeric_operands
                .get()
                .is_none_or(DeferredNumericOperands::is_empty)
        {
            return Ok(());
        }
        let Some(mut pending) = self.scratch.deferred_numeric_operands.take() else {
            return Ok(());
        };
        let result = self.advance_ready_numeric_operands(&mut pending);
        if !pending.is_empty() {
            self.scratch.deferred_numeric_operands.restore(pending);
        }
        result
    }

    fn advance_ready_numeric_operands(
        &mut self,
        pending: &mut DeferredNumericOperands,
    ) -> Result<()> {
        pending.unclaimed_tokens.clear();
        while self.scratch.terms.has_ready_numeric() {
            self.scratch
                .terms
                .take_ready_numeric(&mut pending.ready_tokens);
            pending.active_slots.clear();
            for token in pending.ready_tokens.drain(..) {
                if let Some(&slot) = pending.token_to_slot.get(&token) {
                    if pending.entries[slot].is_some() {
                        pending.active_slots.push(slot);
                    }
                } else {
                    pending.unclaimed_tokens.push(token);
                }
            }
            if pending.active_slots.is_empty() {
                break;
            }
            pending.active_slots.sort_unstable();
            pending.active_slots.dedup();
            let mut progressed = false;
            for index in 0..pending.active_slots.len() {
                let slot = pending.active_slots[index];
                let Some((token, entry)) = pending.entries[slot] else {
                    continue;
                };
                if self.try_resolve_numeric_operand(entry)? {
                    pending.entries[slot] = None;
                    pending.active -= 1;
                    progressed = true;
                } else {
                    let (site, _, subject, other, _) = entry;
                    pending.deps.clear();
                    self.scratch
                        .terms
                        .dependencies(
                            &self.checker.typed.types,
                            [Argument::Type(subject), Argument::Type(other)].into_iter(),
                            &mut pending.deps,
                        )
                        .map_err(|failure| self.checker.error(site, failure.message()))?;
                    for &dep in &pending.deps {
                        if matches!(dep, super::terms::Dependency::Type(_)) {
                            self.scratch.terms.observe_numeric(dep, token);
                        }
                    }
                }
            }
            if !progressed {
                break;
            }
        }
        for token in pending.unclaimed_tokens.drain(..) {
            self.scratch.terms.requeue_numeric_ready(token);
        }
        Ok(())
    }

    fn finalize_numeric_operands(&mut self) -> Result<()> {
        let Some(mut pending) = self.scratch.deferred_numeric_operands.take() else {
            return Ok(());
        };
        for entry in pending.entries.drain(..).flatten() {
            let (_, operand @ (site, definition, subject, other, _)) = entry;
            let terms = &self.scratch.terms;
            if [subject, other].into_iter().any(|item| {
                matches!(
                    terms.variable_class(terms.find_root(item)),
                    Some(Class::Integer | Class::Float)
                )
            }) {
                // A literal can rule out overloads involving a local type.
                // The closure still has to prove its dispatch obligation.
                let goal = Goal {
                    definition,
                    subject,
                    lifetimes: store::List::EMPTY,
                    arguments: vec![Argument::Type(other)],
                    assumption_only: false,
                    origin: None,
                };
                self.prove_body_trait(site, &goal)?;
            }
            let _ = self.try_resolve_numeric_operand(operand)?;
        }
        if !self.scratch.closure_body {
            self.scratch.terms.clear_numeric_observers();
        }
        Ok(())
    }

    fn try_resolve_numeric_operand(
        &mut self,
        (site, _, subject, other, output): NumericOperand,
    ) -> Result<bool> {
        // A caller may immediately use the closure's result in
        // another operation. Primitive arithmetic and shifts return
        // the left operand's type, including for unequal shift widths.
        let Some((output, shift, method)) = output else {
            if let Syntax::Binary(op, ..) = self.checker.syntax(site)
                && is_same_width_assign(op.kind)
                && let Some(left) = self.numeric_operator_operand(subject)
                && let Some(right) = self.numeric_operator_operand(other)
            {
                self.unify(left, right, site)?;
                return Ok(true);
            }
            return Ok(false);
        };
        if let Some(left) = self.numeric_operator_operand(subject)
            && let Some(right) = self.numeric_operator_operand(other)
        {
            if !shift {
                self.unify(left, right, site)?;
            }
            self.unify(output, left, site)?;
            return Ok(true);
        }
        if self.shape(output).1.is_none()
            && let Some(Shape::Item(_, signature, ..)) = self.checker.typed.definitions
                [method.index()]
            .map(|ty| self.checker.typed.types.get(ty))
            && let Shape::Function { result, .. } = self.checker.typed.types.get(signature)
            && let Shape::Projection(member, ..) = self.checker.typed.types.get(result)
            && let Some(lhs) = self.known_method_subject(site, subject)?
            && let Some(rhs) = self.known_method_subject(site, other)?
        {
            // An overload need not return either operand. Use the
            // selected implementation's associated type once the
            // caller has supplied both inputs.
            let types = &mut self.checker.typed.types;
            let inputs = types.arguments.intern(&[Argument::Type(rhs.into())]);
            let projection =
                types.intern(Shape::Projection(member, lhs, store::List::EMPTY, inputs));
            let result = self.normalize_required_type(site, projection)?;
            self.unify(output, result.into(), site)?;
            return Ok(true);
        }
        Ok(false)
    }

    fn retain_scalar_operator_item(
        &mut self,
        site: Site,
        operator: Operator,
        definition: DefId,
        subject: Value,
        rhs: Option<(Site, Value)>,
    ) -> Result<()> {
        if subject.term.concrete().is_none()
            || rhs.is_some_and(|(_, value)| value.term.concrete().is_none())
        {
            return Ok(());
        }
        let goal = Goal {
            definition,
            subject: subject.term,
            lifetimes: store::List::EMPTY,
            arguments: rhs
                .into_iter()
                .map(|(_, value)| Argument::Type(value.term))
                .collect(),
            assumption_only: false,
            origin: None,
        };
        let method = self
            .checker
            .source_operator_method(site, operator, definition)?;
        self.prepare_trait_assumptions()?;
        if self.exact_trait_choice(site, method, &goal)?.is_some() {
            let item = self
                .trait_declaration_item(site, method, goal, None, (false, None), None)?
                .term;
            self.invoke_operator(site, item, false)?;
        }
        Ok(())
    }

    fn operator_input(
        &mut self,
        site: Site,
        source: Site,
        definition: DefId,
        subject: Term,
        actual: Term,
    ) -> Result<Term> {
        if !matches!(self.shape(actual).1, Some(Shape::Reference(..)))
            || self.numeric_operator_operand(actual).is_some()
                && self.numeric_operator_operand(subject).is_some()
            || self.shape(subject).1.is_none()
        {
            return Ok(actual);
        }
        self.prepare_trait_assumptions()?;
        if self.probe_operator_input(site, definition, subject, actual)? != Some(false) {
            return Ok(actual);
        }
        let Some(expected) = self.infer_operator_input(site, definition, subject)? else {
            return Ok(actual);
        };
        self.coerce(actual, expected, source, site)?;
        Ok(expected)
    }

    pub(in crate::names::types::body) fn infer_operator_input(
        &mut self,
        site: Site,
        definition: DefId,
        subject: Term,
    ) -> Result<Option<Term>> {
        // A unique RHS selected from Self supplies a coercion target.
        // An ambiguous RHS must still be inferred from the written operand.
        let expected = self.scratch.terms.variable(Class::Any);
        let goal = Goal {
            definition,
            subject,
            lifetimes: store::List::EMPTY,
            arguments: vec![Argument::Type(expected)],
            assumption_only: false,
            origin: Some(GoalOrigin::OperatorInput),
        };
        let mut outcome = self.prove_body_trait(site, &goal)?;
        // A forwarding impl like `impl<A: ?Sized, B: ?Sized> PartialOrd<&B> for &A
        // where A: PartialOrd<B>` checks `B: PointeeSized` before `A: PartialOrd<B>`
        // determines `B`, returning `Partial` on the first pass with `expected` set.
        for _ in 0..8 {
            if !matches!(outcome, Outcome::Partial) || self.shape(expected).1.is_none() {
                break;
            }
            let before = self.scratch.terms.binding_revision();
            outcome = self.prove_body_trait(site, &goal)?;
            if self.scratch.terms.binding_revision() == before {
                break;
            }
        }
        let proved = matches!(outcome, Outcome::Proven(_));
        Ok((proved && self.shape(expected).1.is_some()).then_some(expected))
    }

    pub(in crate::names::types::body) fn select_operator_call(
        &mut self,
        site: Site,
        (operator, definition, method): (Operator, DefId, DefId),
        subject: Term,
        rhs: Option<Term>,
        executes: bool,
    ) -> Result<(Term, Term, Term)> {
        let args = rhs.map(Argument::Type);
        let mut goal = Goal {
            definition,
            subject,
            lifetimes: store::List::EMPTY,
            arguments: args.into_iter().collect(),
            assumption_only: false,
            origin: None,
        };
        self.prepare_trait_assumptions()?;
        if let Operator::Binary(_) = operator
            && self.checker.graph.has_source_sysroot()
            && self.unresolved_operator_output(subject)
            && let Some(peer) = rhs.and_then(|term| self.scratch.terms.root(term).concrete())
            && matches!(
                self.checker.typed.types.get(peer),
                Shape::Projection(..) | Shape::Parameter(..)
            )
        {
            // A bound on the known peer can determine the inferred left
            // operand. Let proof compare all matching premises first.
            goal.origin = Some(GoalOrigin::OperatorReceiver(peer));
            self.prove_body_trait(site, &goal)?;
            goal.origin = None;
        }
        let item = if matches!(operator, Operator::Index(_))
            && !self.checker.graph.has_source_sysroot()
            && let Some(selection) = self.exact_trait_choice(site, method, &goal)?
        {
            self.trait_item(site, selection, None, None)?
        } else {
            if operator == Operator::Index(true)
                && !self.checker.graph.has_source_sysroot()
                && let Some(index) = rhs
                && self.probe_operator_input(site, definition, subject, index)? == Some(false)
            {
                return Err(self.missing_index_mut(site));
            }
            self.trait_declaration_item(site, method, goal, None, (false, None), None)?
        }
        .term;
        let invoked = self.invoke_operator(site, item, executes)?;
        if matches!(operator, Operator::Index(_))
            && self
                .shape(subject)
                .0
                .concrete()
                .is_some_and(|ty| self.checker.typed.types.has_regions(ty))
            && matches!(self.shape(item).1, Some(Shape::Item(def, ..)) if def == method)
        {
            // This item is consumed by the implicit call. Its opened
            // signature has the projected result in the receiver's scope.
            self.scratch.terms.select_item_signature(item, invoked.1);
        }
        Ok(invoked)
    }

    pub(in crate::names::types::body) fn invoke_operator(
        &mut self,
        site: Site,
        item: Term,
        executes: bool,
    ) -> Result<(Term, Term, Term)> {
        self.invoke_operator_with_receiver(site, item, executes, false)
    }

    fn invoke_operator_with_receiver(
        &mut self,
        site: Site,
        item: Term,
        executes: bool,
        defer_receiver: bool,
    ) -> Result<(Term, Term, Term)> {
        self.publish_invocation_projections(site, site);
        let item_shape = self.shape(item);
        let ((signature, shape), projected) = if defer_receiver
            && let Some(Shape::Item(_, signature, ..)) = item_shape.1
            && let Some(signature) = self.scratch.terms.root(signature).concrete()
            && let Shape::Function { binders, .. } = self.checker.typed.types.get(signature)
            && binders != 0
            && !self.checker.typed.types.contains_projection(signature)
        {
            // The selected item already has a normalized signature. Keep the
            // opened receiver and signature local until the place publishes its
            // reborrow and then the callable and its written result.
            self.open_call_binders(site, binders);
            let opened = declarations::generics::substitute::Substitute::new(
                &mut self.checker.typed.types,
                &mut self.scratch.terms,
                self.checker.graph,
                site,
                |_| None,
            )
            .open_call(
                signature,
                &self.scratch.call_binders,
                (true, true),
                &mut self.scratch.call_substitution,
            )?;
            (self.shape(opened), false)
        } else {
            self.open_call_signature(
                site,
                item_shape,
                (site, item),
                self.scratch.template_signatures.get(&item).copied(),
                (false, None, false),
                None,
            )?
        };
        self.publish_opened_callable(site, Some(item), signature, false)?;
        let (_, result, _, _) = self.checked_call_signature(site, signature, shape)?;
        self.settle_projected_call(site, site, (None, Some(item)), signature)?;
        let result_shape = self.shape(result).1;
        if self.checker.graph.has_source_sysroot()
            && (result_shape.is_none()
                || matches!(result_shape, Some(Shape::Reference(.., target)) if self.shape(target).1.is_none()))
        {
            // An operand's trait proof can settle the inputs of this call's
            // associated result before finish_call_result visits it.
            self.advance_callable_traits()?;
        }
        let (signature, result) = self.finish_call_result(
            (site, site),
            Some(item),
            (signature, result),
            None,
            (projected, false),
            (None, None),
        )?;
        if executes {
            self.record_callable(site, item);
        }
        Ok((item, signature, result))
    }

    pub(in crate::names::types::body) fn scalar_operator_operand(&mut self, operand: Term) -> bool {
        matches!(self.shape(operand).1, None | Some(Shape::Primitive(_)))
    }

    fn unresolved_operator_output(&mut self, operand: Term) -> bool {
        let root = self.scratch.terms.root(operand);
        self.scratch.terms.is_open_operator_operand(root)
            || self.scratch.terms.variable_class(root) == Some(Class::Any)
                && self
                    .scratch
                    .local_projections
                    .pending
                    .as_ref()
                    .is_some_and(|work| work.tracks_result(operand) || work.tracks_result(root))
    }

    fn numeric_operator_operand(&mut self, operand: Term) -> Option<Term> {
        let operand = match self.shape(operand).1 {
            Some(Shape::Reference(false, _, referent)) => referent,
            _ => operand,
        };
        let (root, shape) = self.shape(operand);
        let numeric = matches!(
            shape,
            Some(Shape::Primitive(
                Primitive::Integer(_) | Primitive::Float(_)
            ))
        ) || matches!(
            self.scratch.terms.variable_class(root),
            Some(Class::Integer | Class::Float)
        );
        numeric.then_some(root)
    }
}

impl Body<'_, '_> {
    fn missing_index_mut(&self, site: Site) -> crate::names::ExpansionError {
        self.checker
            .error(site, "mutable indexing requires an IndexMut implementation")
    }

    fn index_trait_method(&mut self, site: Site, mutable: bool) -> Result<Option<(DefId, DefId)>> {
        let graph = self.checker.graph;
        let Some(definition) = graph.source_index_trait(mutable) else {
            return Ok(graph
                .index_operator(mutable)
                .map(|header| (header.definition, header.method)));
        };
        if !self.checker.typed.traits.schemas.contains_key(&definition) {
            self.checker.demand_imported_declaration(definition, site)?;
        }
        self.checker.require_trait_environment(definition)?;
        let method = graph
            .names
            .find(Operator::Index(mutable).names().1)
            .and_then(|name| {
                self.checker
                    .typed
                    .traits
                    .method_names
                    .get(&(definition, name))
            })
            .copied()
            .ok_or_else(|| {
                self.checker
                    .error(site, "source indexing trait is missing its method")
            })?;
        Ok(Some((definition, method)))
    }

    pub(in crate::names::types::body) fn mutable_place(
        &mut self,
        source: Site,
        hint: Option<Term>,
        reachable: bool,
    ) -> Result<Value> {
        let scope = self.begin_place_demand(source, true);
        let value = self.expression_in_context(source, hint, reachable, true)?;
        self.finish_place_demand(scope, true)?;
        Ok(value)
    }

    /// rustc checks a scrutinee or initializer as a mutable place when one
    /// of its patterns binds by `ref mut`, so `match v[i] { Some(ref mut
    /// x) => .. }` selects `IndexMut` like `&mut v[i]`. Finish the returned
    /// scope as mutable after checking the source.
    pub(in crate::names::types::body) fn begin_binding_demand(
        &mut self,
        source: Site,
        binds_mutably: impl FnOnce(&Self) -> bool,
    ) -> Option<(usize, usize)> {
        let place = matches!(
            self.checker.syntax(self.transparent(source)),
            Syntax::Index(..) | Syntax::Field(..) | Syntax::Unary(UnaryOp::Deref, _)
        );
        (place && self.checker.for_lowir && binds_mutably(self))
            .then(|| self.begin_place_demand(source, true))
    }

    pub(in crate::names::types::body) fn begin_place_demand(
        &mut self,
        source: Site,
        mut definitely_mutable: bool,
    ) -> (usize, usize) {
        let probes = self.scratch.place_steps.len();
        if !self.checker.for_lowir {
            return (probes, self.scratch.place_calls.len());
        }
        let has_deref = self.checker.graph.role(Role::Deref).is_some();
        let has_index = self.checker.graph.has_index_trait() || self.checker.graph.range.is_some();
        if has_index || has_deref {
            let mut site = self.transparent(source);
            let mut projected = false;
            loop {
                let (base, tracked, demand) = match self.checker.syntax(site) {
                    Syntax::Index(base, _) => {
                        projected |= has_index;
                        (base, has_index, has_deref && definitely_mutable)
                    }
                    Syntax::Unary(UnaryOp::Deref, base) => {
                        projected |= has_deref;
                        let demand = has_deref && definitely_mutable;
                        definitely_mutable = false;
                        (base, true, demand)
                    }
                    Syntax::Field(base, _) => {
                        projected |= has_deref;
                        (base, has_deref, definitely_mutable)
                    }
                    _ => break,
                };
                if tracked {
                    let demand = if demand {
                        PlaceDemand::Mutable
                    } else {
                        PlaceDemand::Deferred
                    };
                    self.scratch.place_steps.push((site, demand));
                }
                site = self.transparent(site.child(base));
            }
            if projected {
                let steps = &mut self.scratch.place_steps[probes..];
                if !has_deref && definitely_mutable {
                    for (_, demand) in steps.iter_mut() {
                        *demand = PlaceDemand::Mutable;
                    }
                }
                steps.reverse();
            } else {
                self.scratch.place_steps.truncate(probes);
            }
        }
        (probes, self.scratch.place_calls.len())
    }

    pub(in crate::names::types::body) fn take_place_demand(
        &mut self,
        site: Site,
    ) -> Option<PlaceDemand> {
        let steps = &mut self.scratch.place_steps;
        let &(next, demand) = steps.last()?;
        if next != site {
            return None;
        }
        steps.pop();
        Some(demand)
    }

    pub(in crate::names::types::body) fn finish_place_demand(
        &mut self,
        (probes, start): (usize, usize),
        mutable: bool,
    ) -> Result<()> {
        self.scratch.place_steps.truncate(probes);
        if mutable {
            for index in start..self.scratch.place_calls.len() {
                match self.scratch.place_calls[index] {
                    PlaceCall::Index(place) => self.select_mutable_index(place)?,
                    PlaceCall::Range {
                        operation,
                        subject,
                        slice,
                        region,
                    } => {
                        let (site, PendingOp::Known(Operation::IndexRange(_, first, count))) =
                            self.scratch.operations[operation]
                        else {
                            unreachable!()
                        };
                        let op = self.range_index_operation(
                            site,
                            (subject, slice, region),
                            (first, count),
                            true,
                        )?;
                        self.scratch.operations[operation].1 = op;
                    }
                    PlaceCall::Deref {
                        site,
                        step,
                        dependency,
                        receiver,
                        subject,
                        target,
                    } => {
                        let references = self.scratch.deref_steps[step].references();
                        let (item, signature, _, selected) =
                            self.invoke_deref(site, subject, true, Some(references))?;
                        let selected_target = selected.referent;
                        self.unify(target, selected_target, site)?;
                        self.scratch.deref_steps[step] = DerefStep::Trait {
                            item,
                            signature,
                            references,
                        };
                        self.retain_deref_place_types(
                            site,
                            subject,
                            (item, signature, references),
                        )?;
                        if let Some(dependency) = dependency {
                            self.scratch.callable_uses[dependency].1 = item;
                        }
                        if let Some((base, ty)) = receiver {
                            self.capture_receiver_access(
                                site,
                                base,
                                ty,
                                references,
                                closure::CaptureAccess::Mutable,
                            )?;
                        }
                    }
                }
            }
        } else if self.checker.inspect_source_types() {
            for index in start..self.scratch.place_calls.len() {
                if let PlaceCall::Deref {
                    site,
                    step,
                    subject,
                    ..
                } = self.scratch.place_calls[index]
                    && let DerefStep::Trait {
                        item,
                        signature,
                        references,
                    } = self.scratch.deref_steps[step]
                {
                    self.retain_deref_place_types(site, subject, (item, signature, references))?;
                }
            }
        }
        self.scratch.place_calls.truncate(start);
        Ok(())
    }

    pub(in crate::names::types::body) fn record_range_index(
        &mut self,
        site: Site,
        (subject, slice): (Term, Term),
        steps: (u32, u32),
        demand: Option<PlaceDemand>,
    ) -> Result<()> {
        let region = self.region_var(site, RegionOrigin::ExpressionBorrow);
        let op = self.range_index_operation(
            site,
            (subject, slice, region),
            steps,
            demand == Some(PlaceDemand::Mutable),
        )?;
        if demand == Some(PlaceDemand::Deferred) {
            self.scratch.place_calls.push(PlaceCall::Range {
                operation: self.scratch.operations.len(),
                subject,
                slice,
                region,
            });
        }
        self.scratch.operations.push((site, op));
        Ok(())
    }

    fn range_index_operation(
        &mut self,
        site: Site,
        (subject, slice, region): (Term, Term, Region),
        (first, count): (u32, u32),
        mutable: bool,
    ) -> Result<PendingOp> {
        let access = if mutable {
            closure::CaptureAccess::Mutable
        } else {
            closure::CaptureAccess::Read
        };
        self.capture_place_access(site, slice, access)?;
        let receiver = self.scratch.terms.structure(
            &mut self.checker.typed.types,
            Shape::Reference(mutable, region, subject),
            &[],
        );
        Ok(PendingOp::Known(Operation::IndexRange(
            receiver, first, count,
        )))
    }

    fn select_mutable_index(&mut self, place: IndexedPlace) -> Result<()> {
        let site = self.scratch.operations[place.operation].0;
        let (definition, method) = self.index_trait_method(site, true)?.ok_or_else(|| {
            self.checker
                .error(site, "operator requires its library trait implementation")
        })?;
        let (item, signature, result) = self.select_operator_call(
            site,
            (Operator::Index(true), definition, method),
            place.subject,
            Some(place.index),
            false,
        )?;
        let (_, Some(Shape::Reference(true, _, element))) = self.shape(result) else {
            return Err(self
                .checker
                .error(site, "indexing method requires a mutable reference result"));
        };
        self.unify(place.element, element, site)?;
        let PendingOp::Known(Operation::IndexCall(_, _, first, count)) =
            self.scratch.operations[place.operation].1
        else {
            unreachable!()
        };
        if count == 0 {
            self.capture_index_receiver(site, place.base, closure::CaptureAccess::Mutable)?;
        }
        self.scratch.operations[place.operation].1 =
            PendingOp::Known(Operation::IndexCall(item, signature, first, count));
        if let Some(dependency) = place.dependency {
            self.scratch.callable_uses[dependency].1 = item;
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn overloaded_index(
        &mut self,
        site: Site,
        (base_site, base): (Site, Term),
        (subject, index): (Term, Value),
        (first_deref, derefs): (u32, u32),
        demand: Option<PlaceDemand>,
        (place, reachable): (bool, bool),
    ) -> Result<Value> {
        let mutable = demand == Some(PlaceDemand::Mutable);
        let may_mutate = demand == Some(PlaceDemand::Deferred);
        let Some((definition, method)) = self.index_trait_method(site, mutable)? else {
            return Err(if mutable {
                self.missing_index_mut(site)
            } else {
                self.checker
                    .error(site, "indexing requires a known array type")
            });
        };
        if derefs == 0 {
            self.check_implicit_reference(site, base_site)?;
            let access = if mutable {
                closure::CaptureAccess::Mutable
            } else {
                closure::CaptureAccess::Read
            };
            self.capture_index_receiver(site, (base_site, base), access)?;
        }
        let executes = reachable && !index.diverges;
        let index_input = if let Some(shared) =
            self.shared_index_operand(site, definition, subject, index.term)?
        {
            let Syntax::Index(_, operand) = self.checker.syntax(site) else {
                unreachable!()
            };
            let operand = site.child(operand);
            let Some(Shape::Reference(false, _, referent)) = self.shape(shared).1 else {
                unreachable!()
            };
            let region = self.region_var(operand, RegionOrigin::CallArgument);
            let expected = self.scratch.terms.structure(
                &mut self.checker.typed.types,
                Shape::Reference(false, region, referent),
                &[],
            );
            self.coerce(index.term, expected, operand, site)?;
            expected
        } else {
            index.term
        };
        let choice = if self.shape(index_input).1.is_none() {
            self.lexical_implementation(site, subject, definition, method)?
        } else {
            None
        };
        if let Some(methods::LexicalSelection::Exact(choice)) = choice {
            let [Argument::Type(expected)] = self
                .checker
                .typed
                .types
                .arguments
                .get(choice.goal.arguments)
            else {
                unreachable!()
            };
            self.coerce(index_input, *expected, site, site)?;
        } else {
            self.select_numeric_index_input(site, (definition, subject), index_input)?;
        }
        // A nested callback may infer a captured index from the receiver.
        // Infer a local operand first, then relate it to storage in the
        // enclosing body through the ordinary captured-value coercion.
        // Numeric operands already constrain the available Index impls
        // and cannot introduce storage lifetimes. Keep that information.
        let captured = if self.scratch.capture_uses.is_some()
            && self
                .scratch
                .terms
                .variable_class(self.scratch.terms.find_root(index_input))
                == Some(Class::Any)
            && let Syntax::Index(_, index) = self.checker.syntax(site)
            && self.has_capture_place(site.child(index))
        {
            Some((site.child(index), self.scratch.terms.variable(Class::Any)))
        } else {
            None
        };
        let (item, signature, result) = self.select_operator_call(
            site,
            (Operator::Index(mutable), definition, method),
            subject,
            Some(captured.map_or(index_input, |(_, local)| local)),
            executes && !may_mutate,
        )?;
        if let Some((operand, local)) = captured {
            self.coerce(index_input, local, operand, site)?;
        }
        if let Some(Shape::Reference(_, _, element)) = self.shape(result).1
            && self.shape(element).1.is_none()
        {
            self.advance_callable_traits()?;
        }
        let (_, Some(Shape::Reference(_, _, element))) = self.shape(result) else {
            return Err(self
                .checker
                .error(site, "indexing method requires a reference result"));
        };
        if may_mutate {
            let dependency = self.record_place_call(site, item, executes);
            self.scratch
                .place_calls
                .push(PlaceCall::Index(IndexedPlace {
                    operation: self.scratch.operations.len(),
                    dependency,
                    base: (base_site, base),
                    subject,
                    index: index_input,
                    element,
                }));
        }
        self.scratch.operations.push((
            site,
            PendingOp::Known(Operation::IndexCall(item, signature, first_deref, derefs)),
        ));
        // The result of Index::index is a reference even when selecting the
        // receiver required no adjustments. Keep this separate from the
        // receiver dereference count used by lowering.
        self.scratch
            .indexed_references
            .get_or_insert_with(Box::default)
            .insert(site);
        self.check_guard_projection(site, element, place)?;
        Ok(Value {
            term: element,
            diverges: index.diverges || !place && self.is_never(element),
        })
    }

    /// rustc selects `Subject: Index<{integer}>` before it normalizes the
    /// output. An integer variable unifies only with an integer type, so
    /// the one implementation whose input can take the operand, such as
    /// `impl<T> Index<usize> for Chunk<T>` for `c[1]` beside
    /// `Index<Range<usize>>` for `c[1..2]`, fixes its numeric variables.
    /// With several such inputs the operand stays open. Check the hosted
    /// library's implementations too, before defaulting the literal.
    fn select_numeric_index_input(
        &mut self,
        site: Site,
        (definition, subject): (DefId, Term),
        input: Term,
    ) -> Result<()> {
        let root = self.scratch.terms.find_root(input);
        if root.concrete().is_some() {
            return Ok(());
        }
        let types = &self.checker.typed.types;
        let terms = &mut self.scratch.terms;
        let open = terms.open_terms(types, root);
        // Only numeric literal variables remain open: a general hole may
        // still be settled by a capture or a later operand.
        if open.iter().any(|&term| terms.shape(types, term).is_none()) {
            return Ok(());
        }
        self.prepare_trait_assumptions()?;
        if !self
            .scratch
            .trait_work
            .assumptions
            .matching(definition)
            .is_empty()
        {
            return Ok(());
        }
        let goal = Goal {
            definition,
            subject,
            lifetimes: store::List::EMPTY,
            arguments: vec![Argument::Type(root)],
            assumption_only: false,
            origin: None,
        };
        self.prove_body_trait(site, &goal)?;
        Ok(())
    }

    pub(in crate::names::types::body) fn can_index_through_receiver(
        &mut self,
        site: Site,
        subject: Term,
        index: Term,
    ) -> Result<bool> {
        let Some((definition, _)) = self.index_trait_method(site, false)? else {
            return Ok(false);
        };
        let direct = self.probe_operator_input(site, definition, subject, index)?;
        Ok(direct != Some(false)
            || self
                .probe_shared_index_operand(site, definition, subject, index)?
                .is_some())
    }

    fn shared_index_operand(
        &mut self,
        site: Site,
        definition: DefId,
        subject: Term,
        index: Term,
    ) -> Result<Option<Term>> {
        if !matches!(self.shape(index).1, Some(Shape::Reference(..))) {
            return Ok(None);
        }
        self.prepare_trait_assumptions()?;
        if self.probe_operator_input(site, definition, subject, index)? != Some(false) {
            return Ok(None);
        }
        self.probe_shared_index_operand(site, definition, subject, index)
    }

    fn probe_shared_index_operand(
        &mut self,
        site: Site,
        definition: DefId,
        subject: Term,
        index: Term,
    ) -> Result<Option<Term>> {
        let Some(Shape::Reference(mutable, region, referent)) = self.shape(index).1 else {
            return Ok(None);
        };
        // A shared reborrow is a coercion of the operand. An exact Index
        // implementation for the mutable reference takes precedence.
        if mutable {
            let shared = self.scratch.terms.structure(
                &mut self.checker.typed.types,
                Shape::Reference(false, region, referent),
                &[],
            );
            if self.probe_operator_input(site, definition, subject, shared)? == Some(true) {
                return Ok(Some(shared));
            }
        }
        // Indexing is a call. A unique shared input can supply a coercion
        // target for a key such as &String used with Index<&str>. The
        // operand's normal coercion still proves the adjustment and loan.
        if matches!(
            self.shape(referent).1,
            Some(Shape::Aggregate(..) | Shape::Array(..) | Shape::Reference(..))
        ) && let Some(expected) = self.infer_operator_input(site, definition, subject)?
            && matches!(self.shape(expected).1, Some(Shape::Reference(false, ..)))
        {
            return Ok(Some(expected));
        }
        Ok(None)
    }

    pub(in crate::names::types::body) fn probe_operator_input(
        &mut self,
        site: Site,
        definition: DefId,
        subject: Term,
        input: Term,
    ) -> Result<Option<bool>> {
        let goal = Goal {
            definition,
            subject,
            arguments: vec![Argument::Type(input)],
            lifetimes: store::List::EMPTY,
            assumption_only: false,
            origin: None,
        };
        let work = &mut self.scratch.trait_work;
        let terms = &mut self.scratch.terms;
        let mark = terms.checkpoint();
        let types = self.checker.typed.types.checkpoint();
        let revision = self.checker.type_publication_revision();
        let result = work
            .proof
            .prove(self.checker, site, terms, &work.assumptions, &goal, None);
        terms.resolve_checkpoint(mark, false);
        if revision == self.checker.type_publication_revision() {
            self.checker.typed.types.rewind(types);
        }
        result.map(|outcome| match outcome {
            Outcome::Proven(_) => Some(true),
            Outcome::Missing => Some(false),
            _ => None,
        })
    }

    fn capture_index_receiver(
        &mut self,
        site: Site,
        (base_site, base): (Site, Term),
        access: closure::CaptureAccess,
    ) -> Result<()> {
        let count = self
            .checker
            .typed
            .autoderefs
            .get(&site)
            .copied()
            .unwrap_or(0);
        self.capture_receiver_access(site, base_site, base, count, access)
    }

    fn deref_goal(&self, subject: Term, mutable: bool) -> Option<Goal> {
        let definition =
            self.checker
                .graph
                .role(if mutable { Role::DerefMut } else { Role::Deref })?;
        Some(Goal {
            definition,
            subject,
            lifetimes: store::List::EMPTY,
            arguments: Vec::new(),
            assumption_only: false,
            origin: None,
        })
    }

    pub(in crate::names::types::body) fn available_deref(
        &mut self,
        site: Site,
        subject: Term,
        mutable: bool,
    ) -> Result<bool> {
        let Some(goal) = self.deref_goal(subject, mutable) else {
            return Ok(false);
        };
        if !self
            .checker
            .typed
            .traits
            .schemas
            .contains_key(&goal.definition)
        {
            self.checker
                .demand_imported_declaration(goal.definition, site)?;
        }
        self.checker.require_trait_environment(goal.definition)?;
        let infer_target = self.checker.graph.has_source_sysroot()
            && matches!(self.shape(subject), (term, Some(Shape::Aggregate(..))) if term.concrete().is_none());
        let outcome = self.prove_body_trait(site, &goal)?;
        // A unique partial match can supply the target of an overloaded
        // place step. Its recorded callable still owes the full proof.
        Ok(matches!(outcome, Outcome::Proven(_))
            || infer_target && matches!(outcome, Outcome::Partial))
    }

    pub(in crate::names::types::body) fn coerce_deref_reference(
        &mut self,
        site: Site,
        source: Reference,
        mutable: bool,
        original: Option<(Term, u32)>,
    ) -> Result<Option<Term>> {
        if !self.available_deref(site, source.referent, mutable)? {
            return Ok(None);
        }
        let (item, signature, result, _) =
            self.invoke_deref(site, source.referent, mutable, None)?;
        let (signature, Some(Shape::Function { parameters, .. })) = self.shape(signature) else {
            unreachable!();
        };
        let receiver =
            self.scratch
                .terms
                .list_child(&self.checker.typed.types, signature, parameters, 0);
        let receiver =
            Reference::from_shape(self.shape(receiver).1).ok_or(Missing("reference shape"))?;
        self.require_predicate(site, Predicate::Region(source.region, receiver.region));
        if let Some(original) = original {
            self.capture_deref_coercion(site, original, receiver.region, mutable)?;
        }
        if !self.scratch.nonproducing.contains(&site) {
            self.record_callable(site, item);
        }
        let step = u32::try_from(self.scratch.deref_steps.len())?;
        self.scratch.deref_steps.push(DerefStep::Trait {
            item,
            signature,
            references: 1,
        });
        self.adjusted(site, Adjustment::DerefCall(step), result);
        Ok(Some(result))
    }

    pub(in crate::names::types::body) fn overloaded_deref(
        &mut self,
        site: Site,
        subject: Term,
        receiver: Option<(Site, Term)>,
        references: u32,
        demand: Option<PlaceDemand>,
        executes: bool,
    ) -> Result<Option<Term>> {
        if !(self.checker.for_lowir
            || self.checker.listing.types && self.checker.graph.has_source_sysroot())
        {
            return Ok(None);
        }
        let deferred = demand == Some(PlaceDemand::Deferred);
        let (owner, _) = self.shape(subject);
        let boxed = self.box_payload(site, owner)?;
        if boxed.is_none() && !self.available_deref(site, subject, false)? {
            return Ok(None);
        }
        let mutable = demand == Some(PlaceDemand::Mutable);
        if let Some((base, ty)) = receiver {
            if boxed.is_none()
                && references == 0
                && matches!(
                    self.checker.syntax(site),
                    Syntax::Field(..) | Syntax::Index(..)
                )
            {
                self.check_implicit_reference(site, base)?;
            } else {
                self.check_static_reference(site, base)?;
            }
            let access = if mutable {
                closure::CaptureAccess::Mutable
            } else {
                closure::CaptureAccess::Read
            };
            let box_place = boxed.is_some().then(|| self.checker.syntax(site));
            // Once field selection is known it can capture the payload
            // field directly instead of borrowing the whole allocation.
            let defer_field =
                matches!(box_place, Some(Syntax::Field(..))) && self.can_capture_box_field(base);
            if !defer_field {
                self.capture_receiver_access(site, base, ty, references, access)?;
                if matches!(
                    box_place,
                    Some(Syntax::Unary(..) | Syntax::Field(..) | Syntax::Index(..))
                ) {
                    self.capture_owned_deref_place(site, base, ty, references)?;
                }
            }
        }
        if let Some(payload) = boxed {
            self.scratch
                .deref_steps
                .push(DerefStep::OwnedBox { owner, references });
            return Ok(Some(payload));
        }
        if references != 0 && self.checker.inspect_source_types() {
            self.retain_universal_aliases(site);
        }
        let (item, signature, _, reference) =
            self.invoke_deref(site, subject, mutable, Some(references))?;
        let target = reference.referent;
        if !deferred {
            self.retain_deref_place_types(site, subject, (item, signature, references))?;
        }
        if deferred {
            let dependency = self.record_place_call(site, item, executes);
            self.scratch.place_calls.push(PlaceCall::Deref {
                site,
                step: self.scratch.deref_steps.len(),
                dependency,
                receiver,
                subject,
                target,
            });
        } else if executes {
            self.record_callable(site, item);
        }
        self.scratch.deref_steps.push(DerefStep::Trait {
            item,
            signature,
            references,
        });
        Ok(Some(target))
    }

    fn retain_deref_place_types(
        &mut self,
        site: Site,
        subject: Term,
        (item, signature, references): (Term, Term, u32),
    ) -> Result<()> {
        if !self.checker.inspect_source_types() {
            return Ok(());
        }
        let (
            signature,
            Some(Shape::Function {
                parameters, result, ..
            }),
        ) = self.shape(signature)
        else {
            unreachable!()
        };
        let expected =
            self.scratch
                .terms
                .list_child(&self.checker.typed.types, signature, parameters, 0);
        let Some(receiver) = Reference::from_shape(self.shape(expected).1) else {
            return Ok(());
        };
        let region = self.region_var(site, RegionOrigin::ExpressionBorrow);
        let borrow = self
            .scratch
            .terms
            .defer_structure(Shape::Reference(receiver.mutable, region, subject), &[]);
        if references != 0 {
            // A receiver reached through a reference reborrows the place
            // before applying the dereference method's own signature.
            self.retain_known_deref_types(site, [borrow, expected])?;
        }
        if let Some(subject) = self.shape(subject).0.concrete()
            && let Some(member) = self.checker.graph.role(Role::DerefTarget)
            && let Some(output) = Reference::from_shape(self.shape(result).1)
        {
            // Publish the selected item and the opened written result before
            // recording the receiver borrow. The place uses the checked target.
            self.retain_known_deref_types(site, [item])?;
            let types = &mut self.checker.typed.types;
            let target = types.intern(Shape::Projection(
                member,
                subject,
                store::List::EMPTY,
                store::List::EMPTY,
            ));
            types.intern(Shape::Reference(output.mutable, output.region, target));
        }
        if references != 0 {
            self.retain_known_deref_types(site, [signature])?;
        } else {
            self.retain_known_deref_types(site, [borrow])?;
        }
        self.scratch
            .region_coercions
            .push((site, borrow, expected, RegionCoercion::CallInput));
        Ok(())
    }

    fn retain_known_deref_types(
        &mut self,
        site: Site,
        terms: impl IntoIterator<Item = Term>,
    ) -> Result<()> {
        for term in terms {
            self.scratch
                .terms
                .finish_known(&mut self.checker.typed.types, term)
                .map_err(|failure| self.checker.error(site, failure.message()))?;
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn box_payload(
        &mut self,
        site: Site,
        owner: Term,
    ) -> Result<Option<Term>> {
        let (owner, shape) = self.shape(owner);
        let Some(Shape::Aggregate(def, _, _, arguments)) = shape else {
            return Ok(None);
        };
        if !self.checker.typed.aggregates.is_owned_box(def) {
            return Ok(None);
        }
        match self
            .scratch
            .terms
            .item_arguments(&self.checker.typed.types, owner, arguments)
            .first()
        {
            Some(&Argument::Type(payload)) => Ok(Some(payload)),
            _ => Err(self
                .checker
                .error(site, "owned box must have a payload type")),
        }
    }

    fn invoke_deref(
        &mut self,
        site: Site,
        subject: Term,
        mutable: bool,
        place_references: Option<u32>,
    ) -> Result<(Term, Term, Term, Reference)> {
        let goal = self
            .deref_goal(subject, mutable)
            .ok_or_else(|| self.checker.error(site, declarations::traits::UNSATISFIED))?;
        if !self
            .checker
            .typed
            .traits
            .schemas
            .contains_key(&goal.definition)
        {
            self.checker
                .demand_imported_declaration(goal.definition, site)?;
        }
        self.checker.require_trait_environment(goal.definition)?;
        let spelling = if mutable { "deref_mut" } else { "deref" };
        let method = self
            .checker
            .graph
            .names
            .find(spelling)
            .and_then(|name| {
                self.checker
                    .typed
                    .traits
                    .method_names
                    .get(&(goal.definition, name))
            })
            .copied()
            .ok_or_else(|| {
                self.checker
                    .error(site, "source dereference trait is missing its method")
            })?;
        let item = self
            .trait_declaration_use(
                (site, place_references.is_some(), false),
                method,
                goal,
                None,
                (false, None),
                None,
            )?
            .term;
        let defer_receiver = self.checker.inspect_source_types()
            && place_references.is_some_and(|references| references != 0);
        let (item, signature, result) =
            self.invoke_operator_with_receiver(site, item, false, defer_receiver)?;
        if self.shape(result).1.is_none() {
            self.advance_callable_traits()?;
        }
        let Some(reference) = Reference::from_shape(self.shape(result).1) else {
            return Err(self
                .checker
                .error(site, "dereference method requires a reference result"));
        };
        if reference.mutable != mutable {
            return Err(self.checker.error(
                site,
                "dereference method returns the wrong reference mutability",
            ));
        }
        if self
            .shape(subject)
            .0
            .concrete()
            .is_some_and(|ty| self.checker.typed.types.has_regions(ty))
        {
            // The implicit call uses the result opened in the receiver's scope.
            self.scratch.terms.select_item_signature(item, signature);
        }
        Ok((item, signature, result, reference))
    }

    pub(in crate::names::types::body) fn finish_deref_steps(
        &mut self,
        start: u32,
        count: u32,
    ) -> Result<u32> {
        let first = u32::try_from(self.checker.typed.deref_steps.len())?;
        for index in start..start + count {
            let step = match self.scratch.deref_steps[index as usize] {
                DerefStep::Trait {
                    item,
                    signature,
                    references,
                } => DerefStep::Trait {
                    item: self.finish_term(item)?,
                    signature: self.finish_term(signature)?,
                    references,
                },
                DerefStep::OwnedBox { owner, references } => {
                    let owner = self.finish_term(owner)?;
                    // Field substitution may have interned this box behind
                    // a pointer without completing its storage. A temporary
                    // receiver must retain the box's cleanup even when the
                    // method reads a Copy payload from it.
                    self.checker.prepare_result_application(owner)?;
                    DerefStep::OwnedBox { owner, references }
                }
            };
            self.checker.typed.deref_steps.push(step);
        }
        Ok(first)
    }

    fn record_place_call(&mut self, site: Site, item: Term, executes: bool) -> Option<usize> {
        if !executes || !self.retain_dependencies || self.scratch.nonproducing.contains(&site) {
            return None;
        }
        let index = self.scratch.callable_uses.len();
        let links = &mut self.checker.typed.links;
        self.scratch.callable_uses.push((links.len(), item));
        links.push((site, NodeLink::Callable(UNIT)));
        Some(index)
    }
}
