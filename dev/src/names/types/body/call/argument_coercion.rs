use super::{
    ArgumentBorrows, ArgumentCoercion, Body, CallTemplate, Children, ClosureArgument, Missing,
    NonZeroU32, Primitive, ReborrowTarget, Region, RegionCoercion, Relation, Result, Shape, Site,
    Term, Value, declarations, store, terms,
};
use crate::names::types::FactResult;
use crate::names::types::body::regions::InputRegions;
use crate::source::output_index;

impl Body<'_, '_> {
    pub(super) fn check_call_arity(
        &self,
        site: Site,
        signature: Term,
        parameters: store::List,
        arguments: Children,
        receiver_count: usize,
        variadic: bool,
    ) -> Result<(usize, usize)> {
        let file = self.checker.graph.modules.file(site.file);
        let children = file.arena.children(arguments);
        let actual = if file.configuration.has_inactive_nodes() {
            children
                .filter(|&node| file.configuration.is_active(node))
                .count()
        } else {
            children.len()
        };
        let expected =
            self.scratch
                .terms
                .list_len(&self.checker.typed.types, signature, parameters);
        if actual + receiver_count < expected || !variadic && actual + receiver_count != expected {
            return Err(self.checker.error(site, "call argument count mismatch"));
        }
        Ok((actual, expected))
    }

    pub(super) fn variadic_argument(&mut self, arg: Site, reachable: bool) -> Result<Value> {
        let value = self.expression(arg, None, reachable)?;
        if let Some(shape) = self.shape(value.term).1 {
            self.check_variadic_argument(arg, shape)?;
        } else {
            self.scratch
                .pending_variadic_arguments
                .push((arg, value.term));
        }
        Ok(value)
    }

    pub(in crate::names::types::body) fn finish_variadic_arguments(&mut self) -> Result<()> {
        for index in 0..self.scratch.pending_variadic_arguments.len() {
            let (site, term) = self.scratch.pending_variadic_arguments[index];
            let ty = self.finish_term(term)?;
            self.check_variadic_argument(site, self.checker.typed.types.get(ty))?;
        }
        self.scratch.pending_variadic_arguments.clear();
        Ok(())
    }

    fn check_variadic_argument<T: Copy>(&self, arg: Site, shape: Shape<T>) -> Result<()> {
        use crate::literal::number::{FloatType, IntType};
        match shape {
            Shape::Primitive(
                Primitive::Bool
                | Primitive::Float(FloatType::F32)
                | Primitive::Integer(IntType::I8 | IntType::U8 | IntType::I16 | IntType::U16),
            ) => Err(self.checker.error(
                arg,
                "variadic argument requires an explicit C promotion cast",
            )),
            Shape::Item(..) => Err(self.checker.error(
                arg,
                "variadic function item requires an explicit function pointer cast",
            )),
            _ => Ok(()),
        }
    }

    pub(super) fn prepare_shared_trait_input(
        &mut self,
        site: Site,
        template: CallTemplate,
        actual: Term,
        expected: Term,
    ) -> Result<()> {
        // Later operands may shorten a shared Self taken either by value
        // or through &Self. Leave the inner lifetime open for the call.
        // The reference coercion still proves the complete argument.
        let (actual, expected) = match self.shape(expected).1 {
            None => (actual, expected),
            Some(Shape::Reference(false, _, target)) if self.shape(target).1.is_none() => {
                let Some(Shape::Reference(false, _, input)) = self.shape(actual).1 else {
                    return Ok(());
                };
                (input, target)
            }
            _ => return Ok(()),
        };
        let typed = &self.checker.typed;
        if typed.types.lists.get(template.parameters).len() > 1
            && typed.traits.method_traits.contains_key(&template.owner)
            && matches!(
                self.shape(actual).1,
                Some(Shape::Reference(false, Region::Bound { .. }, _))
            )
        {
            self.prepare_region_holes(actual, expected, site, InputRegions::TraitArgument)?;
        }
        Ok(())
    }

    pub(super) fn settle_reference_argument(
        &mut self,
        (call, template, position): (Site, Option<CallTemplate>, usize),
        expected: Term,
        actual: Term,
    ) -> Result<()> {
        let hosted = self.checker.graph.has_source_sysroot();
        if expected.concrete().is_some() || !hosted && !self.checker.for_lowir {
            return Ok(());
        }
        let (Some(Shape::Reference(_, _, expected)), Some(Shape::Reference(_, _, actual))) =
            (self.shape(expected).1, self.shape(actual).1)
        else {
            return Ok(());
        };
        if self.shape(expected).1.is_none()
            && matches!(self.shape(actual).1, Some(Shape::Reference(..)))
        {
            // A known receiver can determine the argument through a bound.
            // Resolve that input before a nested borrow supplies its shape.
            if hosted {
                self.advance_callable_traits()?;
            }
            // In f(&S, &S::Item), the first operand can fix S. Resolve
            // its projection before &&S::Item infers an extra reference
            // for the second operand instead of a dereference coercion.
            if position != 0
                && self.checker.for_lowir
                && let Some(template) = template
                && let types = &self.checker.typed.types
                && let Some(&formal) = types.lists.get(template.parameters).get(position)
                && matches!(types.get(formal), Shape::Reference(false, _, target) if matches!(types.get(target), Shape::Projection(..)))
            {
                self.settle_call_equation(call)?;
            }
        }
        Ok(())
    }

    pub(super) fn settle_const_callable_argument(
        &mut self,
        expected: Term,
        actual: Term,
    ) -> Result<()> {
        if (self.initializer.is_some()
            || self.execution.const_function
            || self.const_query
            || self.inline_parent.is_some())
            && self.is_open_call_type_argument(expected)
            && matches!(self.shape(actual).1, Some(Shape::Item(..)))
        {
            self.advance_callable_traits()?;
        }
        Ok(())
    }

    pub(super) fn defer_object_argument(
        &mut self,
        argument: ArgumentCoercion,
        defer_source: bool,
    ) -> Result<bool> {
        if self.scratch.terms.has_deferred_objects()
            && let Some(Shape::Reference(_, _, target) | Shape::Pointer(_, target)) =
                self.shape(argument.expected).1
            && self.scratch.terms.is_deferred_object(target)
        {
            if let Some(Shape::Reference(_, _, from) | Shape::Pointer(_, from)) =
                self.shape(argument.actual).1
            {
                self.scratch
                    .terms
                    .infer_object_match(&self.checker.typed.types, from, target)
                    .map_err(|failure| self.checker.error(argument.site, failure.message()))?;
            }
            // Later operands can determine the target's arguments.
            return Ok(true);
        }
        // An indexed operand can still be waiting on its associated result
        // when the destination object is already known.
        Ok(defer_source && self.object_argument_source_pending(argument)?)
    }

    pub(super) fn infer_callable_object_input(&mut self, argument: ArgumentCoercion) -> Result<()> {
        let site = argument.site;
        let (
            Some(Shape::Reference(_, _, from) | Shape::Pointer(_, from)),
            Some(Shape::Reference(_, _, to) | Shape::Pointer(_, to)),
        ) = (
            self.shape(argument.actual).1,
            self.shape(argument.expected).1,
        )
        else {
            return Ok(());
        };
        self.infer_object_results(site, from, to)?;
        // The object may already be fixed while the closure still needs
        // its input type, for example a visitor pushing into a new Vec.
        let open_source = self.checker.for_lowir
            && matches!(self.shape(to).1, Some(Shape::Object(..)))
            && self.shape(from).0.concrete().is_none();
        if !open_source && !self.scratch.terms.is_deferred_object(to) {
            return Ok(());
        }
        let (actual, relation) = match self.shape(from).1 {
            Some(Shape::Closure(_, signature, ..)) => (signature, Relation::ClosureInference),
            Some(Shape::Item(_, signature, ..)) => (
                signature,
                Relation::CallableInference { inputs_only: false },
            ),
            _ => return Ok(()),
        };
        // A borrowed callable can determine an open object input or output,
        // as in `&dyn Fn(&[u8]) -> K`. Infer only types from its signature.
        // Erasure still proves every object bound after the call settles.
        if let Some(expected) = self.object_closure_hint(site, to)?
            && let Err(terms::Failure::Budget) =
                self.relate_callable_operand((actual, expected), relation)
        {
            return Err(self.checker.error(site, terms::Failure::Budget.message()));
        }
        Ok(())
    }

    pub(super) fn object_source_can_infer(&mut self, argument: ArgumentCoercion) -> bool {
        self.checker.for_lowir
            && matches!(self.shape(argument.actual).1, Some(Shape::Reference(_, _, referent))
                if matches!(self.shape(referent).1, Some(Shape::Aggregate(..) | Shape::Reference(..))))
    }

    pub(super) fn object_argument_source_pending(
        &mut self,
        argument: ArgumentCoercion,
    ) -> Result<bool> {
        if argument.actual.concrete().is_some()
            || !self.checker.graph.has_source_sysroot()
            || !self.checker.typed.types.has_object_types()
            || !matches!(self.shape(argument.expected).1, Some(Shape::Reference(_, _, target))
                if matches!(self.shape(target).1, Some(Shape::Object(..))))
        {
            return Ok(false);
        }
        // A method can return a reference to a still open trait input.
        // Relate the referents before trait selection so the expected
        // object can disambiguate the method's implementations.
        if let Some(Shape::Reference(_, _, referent)) = self.shape(argument.actual).1 {
            let input = match self.shape(referent).1 {
                None => Some(referent),
                // Borrowing the method result makes the reference itself
                // the implementor. Its pointee is still a dispatch input.
                Some(Shape::Reference(_, _, input)) if self.shape(input).1.is_none() => Some(input),
                _ => None,
            };
            if input.is_some_and(|input| self.pending_dispatch_input(input)) {
                return Ok(false);
            }
        }
        let ready = self
            .scratch
            .terms
            .finish_known(&mut self.checker.typed.types, argument.actual)
            .map_err(|failure| self.checker.error(argument.site, failure.message()))?;
        Ok(ready.is_none())
    }

    pub(super) fn finish_argument_coercion(
        &mut self,
        argument: ArgumentCoercion,
        (retained_borrows, parent_borrows): (Option<&mut ArgumentBorrows>, bool),
        closure_input: Option<ClosureArgument>,
    ) -> Result<()> {
        let ArgumentCoercion {
            callee,
            site,
            index,
            actual,
            expected,
            reborrow,
            bound_input,
            shared_result,
        } = argument;
        let start = self.scratch.region_coercions.len();
        let related = match closure_input {
            Some(ClosureArgument::StaticReference) => {
                self.record_shape_coercion(site, actual, expected);
                true
            }
            Some(ClosureArgument::Local(id)) => {
                self.relate_shared_closure_argument(id, site, actual, expected, true)?
            }
            Some(ClosureArgument::Shared(id, _)) => {
                self.relate_shared_closure_argument(id, site, actual, expected, false)?
            }
            None => false,
        };
        if !related
            && let Err(error) =
                self.coerce_call_argument(actual, expected, (callee, site), reborrow)
        {
            if self.projected_scalar_operand_conflicts(callee, index, actual, expected)? {
                use declarations::traits::projections::MISSING_VALIDATED_IMPLEMENTATION;
                return Err(self.checker.error(callee, MISSING_VALIDATED_IMPLEMENTATION));
            }
            return Err(error);
        }
        self.reopen_scoped_opaque_call(callee, false)?;
        if parent_borrows {
            let mut group = self
                .scratch
                .opaque_capture_uses
                .as_mut()
                .ok_or(Missing("opaque capture uses"))?
                .parent_arguments
                .take()
                .ok_or(Missing("opaque capture uses entry"))?;
            self.record_delayed_argument_borrows(&mut group, start)?;
            self.scratch
                .opaque_capture_uses
                .as_mut()
                .ok_or(Missing("opaque capture uses"))?
                .parent_arguments = Some(group);
        } else if let Some(borrows) = retained_borrows {
            self.record_delayed_argument_borrows(borrows, start)?;
        }
        if reborrow == ReborrowTarget::OpaqueTypeCapture
            && matches!(
                self.scratch.region_coercions.get(start),
                Some((_, _, _, RegionCoercion::SameShape))
            )
            && matches!(self.shape(actual).1, Some(Shape::Reference(..)))
        {
            self.retain_opaque_capture_operand(callee, start)?;
        }
        if self.explicit_projection_call(callee) {
            self.retain_captured_projection_use(site, expected);
        }
        if shared_result {
            // An operand can determine the lifetime of the associated
            // result. Keep its span on the resulting region requirement.
            for (_, _, _, kind) in &mut self.scratch.region_coercions[start..] {
                if matches!(kind, RegionCoercion::SameShape) {
                    *kind = RegionCoercion::ProjectedArgument;
                }
            }
        }
        if bound_input {
            self.scratch
                .terms
                .finish_known(&mut self.checker.typed.types, expected)
                .map_err(|failure| self.checker.error(site, failure.message()))?;
        }
        self.stage_call_coercion(start);
        Ok(())
    }

    pub(super) fn record_delayed_argument_borrows(
        &mut self,
        borrows: &mut ArgumentBorrows,
        first: usize,
    ) -> FactResult<()> {
        let scratch = &mut *self.scratch;
        for index in first..scratch.region_coercions.len() {
            let (_, _, _, kind) = scratch.region_coercions[index];
            if !matches!(kind, RegionCoercion::Reborrow | RegionCoercion::SameShape) {
                continue;
            }
            // Argument evaluation can contain nested calls. Index only the
            // coercions owned by this argument, after evaluation finished.
            let delayed = scratch.delayed_argument_borrows.ensure();
            delayed.push((output_index(index)?, None));
            let next = NonZeroU32::new(output_index(delayed.len())?)
                .ok_or(Missing("representable nonzero slot"))?;
            if let Some(previous) = borrows.last.replace(next) {
                delayed[previous.get() as usize - 1].1 = Some(next);
            } else {
                borrows.first = Some(next);
            }
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn publish_call_argument_borrows(
        &mut self,
        mut next: Option<NonZeroU32>,
    ) -> Result<()> {
        while let Some(index) = next {
            let (index, following) = self
                .scratch
                .delayed_argument_borrows
                .get()
                .ok_or(Missing("delayed argument borrows"))?[index.get() as usize - 1];
            let (source, term, ..) = self.scratch.region_coercions[index as usize];
            self.scratch
                .terms
                .finish_known(&mut self.checker.typed.types, term)
                .map_err(|failure| self.checker.error(source, failure.message()))?;
            next = following;
        }
        Ok(())
    }

    /// rustc resolves an open input with the pending obligations before it
    /// coerces a borrowed argument to it: `[String]: Join<?S>` selects
    /// `Join<&str>`, and `&String` then dereferences. The same holds for an
    /// open referent: `A: Borrow<?K>` selects `K = A` before `&Value<A>`
    /// coerces to `&?K`. Only a referent that can dereference, a reference or
    /// a nominal type once the crate has `Deref`, coerces differently from
    /// unifying with the open input.
    pub(super) fn settle_borrowed_input(
        &mut self,
        site: Site,
        expected: Term,
        actual: Term,
    ) -> Result<()> {
        let open = match self.shape(expected).1 {
            None => true,
            Some(Shape::Reference(_, _, referent)) => self.shape(referent).1.is_none(),
            Some(_) => false,
        };
        if !open || !self.checker.has_trait_predicates() {
            return Ok(());
        }
        let Some(Shape::Reference(mutable, region, referent)) = self.shape(actual).1 else {
            return Ok(());
        };
        if self.checker.for_lowir && self.shape(expected).1.is_none() {
            self.advance_borrowed_dispatch(site, expected, mutable, Some(region))?;
        }
        let derefs = match self.shape(referent).1 {
            Some(Shape::Reference(..)) => true,
            Some(Shape::Aggregate(..)) => self
                .checker
                .graph
                .role(crate::names::source_bindings::Role::Deref)
                .is_some(),
            _ => false,
        };
        if derefs {
            self.advance_callable_traits()?;
        }
        Ok(())
    }

    pub(super) fn call_argument_value(
        &mut self,
        site: Site,
        expected: Term,
        reachable: bool,
        later_input: bool,
    ) -> Result<Value> {
        self.relate_closure_input_view(site, expected)?;
        let mutable = matches!(self.shape(expected).1, Some(Shape::Reference(true, ..)));
        let place_scope = mutable.then(|| self.begin_place_demand(site, true));
        let value = if !later_input || self.shape(expected).1.is_some() {
            let context = self.begin_item_context(site, expected, false);
            let value = self.expression(site, Some(expected), reachable)?;
            self.item_context = context;
            value
        } else {
            let value = self.expression(site, Some(expected), reachable)?;
            if matches!(self.shape(value.term).1, Some(Shape::Item(..))) {
                self.advance_callable_traits()?;
            }
            value
        };
        if let Some(scope) = place_scope {
            self.finish_place_demand(scope, true)?;
        }
        Ok(value)
    }

    pub(in crate::names::types::body) fn finish_call_argument_borrows(&mut self) -> Result<()> {
        self.finish_selected_argument_borrows(false)
    }

    pub(in crate::names::types::body) fn finish_selected_argument_borrows(
        &mut self,
        opaque_result: bool,
    ) -> Result<()> {
        let pending = if opaque_result {
            let Some(borrows) = self.scratch.opaque_result_borrows.get_mut() else {
                return Ok(());
            };
            borrows
        } else {
            &mut self.scratch.deferred_call_borrows
        };
        for start in pending.drain(..) {
            let (site, actual, _, kind) = self.scratch.region_coercions[start as usize];
            let reborrow = matches!(kind, RegionCoercion::Reborrow)
                .then(|| self.scratch.region_coercions[start as usize + 1].1);
            for term in std::iter::once(actual).chain(reborrow) {
                self.scratch
                    .terms
                    .finish_known(&mut self.checker.typed.types, term)
                    .map_err(|failure| self.checker.error(site, failure.message()))?;
            }
        }
        Ok(())
    }

    pub(super) fn stage_call_coercion(&mut self, start: usize) {
        let end = self.scratch.region_coercions.len();
        if self.checker.for_lowir && start != end {
            self.scratch.call_coercions.push(start..end);
        }
    }

    pub(super) fn finish_call_constraints(
        &mut self,
        coercions: usize,
        indirect: Option<usize>,
        executes: bool,
    ) -> Result<()> {
        self.finish_call_coercions(coercions, executes);
        if let Some(start) = indirect {
            self.finish_indirect_call_contracts(start, !self.checker.for_lowir || executes)?;
        }
        Ok(())
    }

    pub(super) fn finish_call_coercions(&mut self, start: usize, executes: bool) {
        let ranges = &mut self.scratch.call_coercions;
        if !executes && let Some(first) = ranges.get(start) {
            // Keep operand evaluation and structural type checks, including
            // callable binders. A plain reborrow only relates the lifetimes
            // of the reference passed to the call.
            let coercions = &mut self.scratch.region_coercions;
            let terms = &mut self.scratch.terms;
            let types = &self.checker.typed.types;
            let mut write = first.start;
            let mut read = write;
            for range in &ranges[start..] {
                coercions.copy_within(read..range.start, write);
                write += range.start - read;
                for index in range.clone() {
                    let (_, actual, expected, kind) = coercions[index];
                    let actual = terms.root(actual);
                    let expected = terms.root(expected);
                    let same_referent = matches!(
                        (terms.shape(types, actual), terms.shape(types, expected)),
                        (Some(Shape::Reference(_, _, from)), Some(Shape::Reference(_, _, to)))
                            if terms.root(from) == terms.root(to)
                    );
                    if !same_referent
                        || !matches!(
                            kind,
                            RegionCoercion::Reborrow
                                | RegionCoercion::SameShape
                                | RegionCoercion::ProjectedArgument
                        )
                    {
                        coercions[write] = coercions[index];
                        write += 1;
                    }
                }
                read = range.end;
            }
            let end = coercions.len();
            coercions.copy_within(read..end, write);
            coercions.truncate(write + end - read);
        }
        ranges.truncate(start);
    }
}
