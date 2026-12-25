use crate::names::types::FactResult;
use crate::names::types::store::length_words;
use crate::names::{Kind, ModuleId, ROOT};

use super::super::store::{List, array_length};
use super::{
    Adjustment, AggregateOp, BlockFlavor, Body, Capability, CapabilityCause, Checker, Children,
    Class, DefId, DerefStep, IntType, Missing, Namespace, NodeLink, NonZeroU32, Operation,
    PendingAdjustment, PendingOp, Primitive, ReborrowKind, Reference, Region, RegionCoercion,
    RegionFact, RegionOrigin, Relation, Result, Shape, Site, Span, Syntax, Term, Terms, TypeId,
    UnaryOp, Value, closure, terms,
};
use crate::names::types::declarations::ArrayCount;
use crate::names::types::declarations::generics::{Argument, ConstArgument};

#[derive(Clone, Copy)]
pub(super) enum ValueDemand {
    Field { tuple: Site, index: usize },
    Discarded { tuple: Site, operand: Site },
    FieldBase(Site),
}

impl Body<'_, '_> {
    pub(super) fn tuple(
        &mut self,
        site: Site,
        list: Children,
        hint: Option<Term>,
        reachable: bool,
    ) -> Result<Value> {
        let file = self.checker.graph.modules.file(site.file);
        let children = file
            .arena
            .children(list)
            .filter(|node| file.configuration.is_active(*node));
        let expected = hint.and_then(|hint| {
            let (owner, shape) = self.shape(hint);
            let Some(Shape::Tuple(list)) = shape else {
                return None;
            };
            Some((owner, list))
        });
        let mut fields = Vec::new();
        let mut diverges = false;
        let demand = self.const_value_demand;
        let selected = match demand {
            Some(ValueDemand::Field { tuple, index }) if tuple == site => Some(index),
            _ => None,
        };
        let first_result = self.scratch.tuple_constant_results.len();
        for (index, node) in children.enumerate() {
            let child = site.child(node);
            let discarded = selected.is_some_and(|selected| index != selected);
            if discarded {
                self.const_value_demand = Some(ValueDemand::Discarded {
                    tuple: site,
                    operand: self.transparent(child),
                });
            }
            let hint = expected.and_then(|(owner, list)| {
                let types = &self.checker.typed.types;
                let terms = &self.scratch.terms;
                (index < terms.list_len(types, owner, list))
                    .then(|| terms.list_child(types, owner, list, index))
            });
            let staged = self.scratch.tuple_constant_results.len();
            let value = if let Some(hint) = hint {
                self.expect_tuple_field(child, hint, reachable && !diverges)
            } else {
                self.expression(child, None, reachable && !diverges)
            };
            if discarded {
                self.const_value_demand = demand;
            }
            let value = value?;
            let field = match hint {
                Some(hint) => hint,
                None if discarded && self.scratch.tuple_constant_results.len() != staged => {
                    self.discarded_constant_tuple_field(child, value.term)
                }
                None => value.term,
            };
            fields.push(field);
            diverges |= value.diverges;
        }
        let term = self.finish_tuple_constant_results(first_result, &fields)?;
        Ok(Value { term, diverges })
    }

    fn discarded_constant_tuple_field(&mut self, site: Site, actual: Term) -> Term {
        if !self.checker.inspect_traits || !self.const_query {
            return actual;
        }
        let (actual, shape) = self.shape(actual);
        let Some(ty) = actual.concrete().filter(|&ty| {
            matches!(shape, Some(Shape::Aggregate(..))) && self.checker.typed.types.has_regions(ty)
        }) else {
            return actual;
        };
        let summary = self.scratch.region_types.summary(&self.checker.typed, ty);
        if summary.free.as_slice() != [Region::Static] {
            return actual;
        }
        // The discarded temporary's storage can use a local slot. Keep the
        // selected constant's declared type and constrain the conversion.
        let slot = self.region_var(site, RegionOrigin::Inference);
        let expected =
            self.rewrite_region_type(ty, |region| (region == Region::Static).then_some(slot));
        self.scratch.region_coercions.push((
            site,
            actual,
            expected.into(),
            RegionCoercion::SameShape,
        ));
        expected.into()
    }

    fn expect_tuple_field(&mut self, site: Site, expected: Term, reachable: bool) -> Result<Value> {
        let mut projected = None;
        if let Some(projections) = &mut self.scratch.local_projections.pending
            && projections.record_operand(expected, site)
        {
            projected = Some(expected);
        }
        let (expected, shape) = self.shape(expected);
        if !self.checker.flow.loans || shape.is_some() {
            if self.scratch.retain_template
                && let Some(reference) = Reference::from_shape(shape)
                && reference.mutable
            {
                let value = self.expression(site, Some(expected), reachable)?;
                if self.shape(value.term).0 == expected
                    && matches!(
                        self.checker.syntax(self.reborrow_source(site)),
                        Syntax::Name | Syntax::Path(..) | Syntax::Field(..) | Syntax::Index(..)
                    )
                {
                    let fresh = self.fresh_reference_join(site, reference);
                    self.coerce(value.term, fresh, site, site)?;
                    self.coerce(fresh, expected, site, site)?;
                } else {
                    self.coerce(value.term, expected, site, site)?;
                }
                return Ok(value);
            }
            return self.expect(site, projected.unwrap_or(expected), site, reachable);
        }
        let value = self.expression(site, Some(expected), reachable)?;
        let (actual, from) = self.shape(value.term);
        // Inline closures see this hint while checking their body. A local
        // closure may still need it to finish inferring its return type.
        if self.aggregate_callable_context.is_some()
            && let Some(Shape::Closure(_, signature, ..)) = from
            && signature.concrete().is_none()
            && let Some(hint) = self.aggregate_closure_hint(expected)?
            && let Err(terms::Failure::Budget) = self
                .relate_callable_operand((signature, hint.signature), Relation::ClosureInference)
        {
            return Err(self.checker.error(site, terms::Failure::Budget.message()));
        }
        if self.coerce_callable_alias_subject((actual, from), expected, site)? {
            return Ok(value);
        }
        if self.shape(expected).1.is_none()
            && let Some(Shape::Reference(mutable, _, referent)) = from
        {
            // The first field moves the value into the newly inferred type.
            // Give that type a local lifetime so later fields can reborrow
            // into it without requiring the first field's input lifetime.
            let region = self.region_var(site, RegionOrigin::LocalInput);
            let target = self.scratch.terms.structure(
                &mut self.checker.typed.types,
                Shape::Reference(mutable, region, referent),
                &[],
            );
            return self.infer_local_input(site, expected, value, target, false);
        }
        self.coerce(value.term, expected, site, site)?;
        Ok(value)
    }

    pub(super) fn array(
        &mut self,
        site: Site,
        list: Children,
        hint: Option<Term>,
        reachable: bool,
    ) -> Result<Value> {
        let file = self.checker.graph.modules.file(site.file);
        let children = file
            .arena
            .children(list)
            .filter(|node| file.configuration.is_active(*node));
        let expected = self.element_hint(hint);
        let element = expected.unwrap_or_else(|| self.scratch.terms.variable(Class::Any));
        let mut infer_storage = expected
            .is_none_or(|hint| self.checker.for_lowir && self.shape(hint).1.is_none())
            && (self.checker.for_lowir || self.checker.flow.regions);
        let product_join = infer_storage && children.size_hint().1.is_some_and(|count| count > 1);
        let first_region = self.regions.next;
        let mark = self.scratch.join_operands.len();
        let mut common = None;
        let mut widened = false;
        let mut count = 0;
        let mut diverges = false;
        for node in children {
            let source = site.child(node);
            let reachable = reachable && !diverges;
            let value = if infer_storage {
                let value =
                    self.expression_with_expected(source, common.unwrap_or(element), reachable)?;
                if let Some(prior) = common {
                    if let Some(joined) =
                        self.join_array_storage(prior, value.term, site, widened)?
                    {
                        common = Some(joined);
                        widened = true;
                    }
                    self.scratch.join_operands.push((source, value.term));
                } else if !product_join
                    && matches!(self.shape(value.term).1,
                        Some(Shape::Reference(false, Region::Pending(id), _)) if id >= first_region)
                    && matches!(
                        self.checker.syntax(self.transparent(source)),
                        Syntax::Unary(UnaryOp::Borrow, _)
                    )
                {
                    // A single shared borrow already has a fresh lifetime.
                    // Reuse it as the element lifetime without a reborrow.
                    self.coerce(value.term, element, source, site)?;
                    infer_storage = false;
                } else if self.checker.for_lowir && self.array_join_candidate(site, value.term)?
                    || matches!(
                        self.shape(value.term).1,
                        Some(Shape::Item(..) | Shape::Closure(..) | Shape::Function { .. })
                    )
                {
                    // A later element can widen a reference, a function item
                    // or a closure to a common type.
                    common = Some(value.term);
                    self.scratch.join_operands.push((source, value.term));
                } else {
                    if let Some(reference) = Reference::from_shape(self.shape(value.term).1) {
                        // The array's reference elements need their own
                        // lifetime. Its first input may outlive the array.
                        let expected = self.fresh_reference_join(source, reference);
                        self.infer_local_input(source, element, value, expected, false)?;
                    } else if (product_join
                        || self.checker.graph.has_source_sysroot()
                            && matches!(self.shape(value.term).1, Some(Shape::Tuple(_))))
                        && let Some(storage) = self.array_element_storage(source, value.term)?
                    {
                        self.infer_local_input(source, element, value, storage, false)?;
                    } else {
                        self.coerce(value.term, element, source, site)?;
                    }
                    infer_storage = self.is_never(value.term);
                }
                value
            } else {
                let diagnostic = expected.map_or(site, |_| source);
                self.expect(source, element, diagnostic, reachable)?
            };
            diverges |= value.diverges;
            count += 1;
        }
        let element = if widened {
            common.ok_or(Missing("common type"))?
        } else if let Some(reference) =
            common.and_then(|term| Reference::from_shape(self.shape(term).1))
        {
            // Even when all candidates have the same reference type, the
            // array may store shorter borrows than the inputs. Use the same
            // lifetime as an inferred element that needed no widening search.
            let storage = self.fresh_reference_join(site, reference);
            self.unify(element, storage, site)?;
            storage
        } else {
            element
        };
        for index in mark..self.scratch.join_operands.len() {
            let (source, value) = self.scratch.join_operands[index];
            self.coerce(value, element, source, site)?;
        }
        self.scratch.join_operands.truncate(mark);
        Ok(self.array_value(element, count, diverges, hint))
    }

    fn array_element_storage(&mut self, site: Site, element: Term) -> Result<Option<Term>> {
        // A common array element can borrow for less time than the first
        // input. A constructor such as Some(x) can still be an inference
        // term after its generic arguments are known. Only settle it early
        // if an argument can contain a borrow. The constructor's own open
        // lifetime slots already provide fresh storage.
        let (element, shape) = self.shape(element);
        if let Some(Shape::Aggregate(_, _, _, args)) = shape {
            let types = &self.checker.typed.types;
            let terms = &self.scratch.terms;
            if element.concrete().is_none()
                && !terms
                    .item_arguments(types, element, args)
                    .iter()
                    .any(|arg| {
                        matches!(*arg, Argument::Type(t)
                        if terms.find_root(t).concrete().is_none_or(|ty| types.has_regions(ty)))
                    })
            {
                return Ok(None);
            }
            if let Some(ty) = self.finish_known_input(site, element)?
                && self.checker.typed.types.has_regions(ty)
            {
                let view = self.fresh_operand_regions(site, ty)?;
                return Ok((view != ty).then_some(view.into()));
            }
        }
        if self.checker.graph.has_source_sysroot() && matches!(shape, Some(Shape::Tuple(_))) {
            return self.fresh_tuple_storage(site, element);
        }
        Ok(None)
    }

    pub(super) fn joins_tuple_storage(&self, term: Term, shape: Option<Shape<Term>>) -> bool {
        self.checker.for_lowir
            && self.checker.flow.regions
            && matches!(shape, Some(Shape::Tuple(_)))
            && term
                .concrete()
                .is_none_or(|ty| self.checker.typed.types.has_regions(ty))
    }

    pub(super) fn fresh_tuple_storage(&mut self, site: Site, input: Term) -> Result<Option<Term>> {
        enum Task {
            Field(Term, u32),
            Build(Term, Shape<Term>, usize, NonZeroU32),
        }

        let (input, shape) = self.shape(input);
        if !matches!(shape, Some(Shape::Tuple(_))) {
            return Ok(None);
        }
        if let Some(ty) = input.concrete() {
            if !self.checker.typed.types.has_regions(ty) {
                return Ok(None);
            }
            let result = self.fresh_operand_regions(site, ty)?;
            return Ok((result != ty).then_some(result.into()));
        }
        // A literal may still contain an unsolved numeric field. Keep
        // that term open and freshen only the known borrowed components.

        let mut tasks = vec![Task::Field(input, 0)];
        let mut fields = Vec::new();
        let mut remaining = super::super::regions::LIMIT;
        let exhausted = "region contract work budget exhausted";
        while let Some(task) = tasks.pop() {
            remaining = remaining
                .checked_sub(1)
                .ok_or_else(|| self.checker.error(site, exhausted))?;
            match task {
                Task::Field(field, depth) => {
                    let (field, shape) = self.shape(field);
                    if let Some(ty) = field.concrete() {
                        let ty = if self.checker.typed.types.has_regions(ty) {
                            self.fresh_operand_regions_under(site, ty, depth)?
                        } else {
                            ty
                        };
                        fields.push(ty.into());
                        continue;
                    }
                    let (shape, list, result, depth) = match shape {
                        Some(shape @ Shape::Tuple(list)) => (shape, list, None, depth),
                        Some(
                            shape @ Shape::Function {
                                parameters, result, ..
                            },
                        ) => (shape, parameters, Some(result), depth + 1),
                        _ => {
                            let field = match Reference::from_shape(shape) {
                                Some(reference)
                                    if reference.region != Region::Erased
                                        && !matches!(reference.region, Region::Bound { depth: d, .. } if d < depth) =>
                                {
                                    self.fresh_reference_join(site, reference)
                                }
                                _ => field,
                            };
                            fields.push(field);
                            continue;
                        }
                    };
                    let types = &self.checker.typed.types;
                    let terms = &self.scratch.terms;
                    let count = terms.list_len(types, field, list);
                    if count + usize::from(result.is_some())
                        >= remaining.saturating_sub(tasks.len())
                    {
                        return Err(self.checker.error(site, exhausted));
                    }
                    tasks.push(Task::Build(field, shape, count, self.regions.next));
                    if let Some(result) = result {
                        tasks.push(Task::Field(result, depth));
                    }
                    for index in (0..count).rev() {
                        let child = terms.list_child(types, field, list, index);
                        tasks.push(Task::Field(child, depth));
                    }
                }
                Task::Build(original, mut shape, count, first) => {
                    if let Shape::Function { result, .. } = &mut shape {
                        *result = fields.pop().ok_or(Missing("field"))?;
                    }
                    let start = fields.len() - count;
                    let field = if first == self.regions.next {
                        original
                    } else {
                        self.scratch.terms.structure(
                            &mut self.checker.typed.types,
                            shape,
                            &fields[start..],
                        )
                    };
                    fields.truncate(start);
                    fields.push(field);
                }
            }
        }
        let result = fields.pop().ok_or(Missing("field"))?;
        Ok((result != input).then_some(result))
    }

    fn array_join_candidate(&mut self, site: Site, element: Term) -> Result<bool> {
        if self.storage_join_candidate(element) {
            return Ok(true);
        }
        if let Some(Shape::Aggregate(owner, ..)) = self.shape(element).1
            && self
                .checker
                .graph
                .role(crate::names::source_bindings::Role::CoerceUnsized)
                .is_some()
        {
            return self.result_can_widen(site, owner);
        }
        // A nongeneric wrapper may implement Deref. A later element
        // can supply its target, as in an array of &String and &str.
        Ok(
            matches!(self.shape(element).1, Some(Shape::Reference(_, _, inner))
            if matches!(self.shape(inner).1, Some(Shape::Aggregate(..)))
                && self.checker.graph.role(crate::names::source_bindings::Role::Deref).is_some()),
        )
    }

    fn join_array_storage(
        &mut self,
        left: Term,
        right: Term,
        site: Site,
        widened: bool,
    ) -> Result<Option<Term>> {
        if left == right {
            return Ok(None);
        }
        let (left, lshape) = self.shape(left);
        let (right, rshape) = self.shape(right);
        if left == right {
            return Ok(None);
        }
        if let (Some(lhs), Some(rhs)) =
            (Reference::from_shape(lshape), Reference::from_shape(rshape))
        {
            if let Some(target) = self.deref_branch_target(site, lhs, rhs)? {
                if widened && target.referent == lhs.referent && target.mutable == lhs.mutable {
                    return Ok(None);
                }
                return Ok(Some(self.fresh_reference_join(site, target)));
            }
            let thin_to_wide = self.prefers_wide_storage(lhs.referent, rhs.referent, site)?;
            let wide_to_thin = self.prefers_wide_storage(rhs.referent, lhs.referent, site)?;
            // Even when the pointee stays the same, independent borrows
            // need a common lifetime constrained by every element.
            if thin_to_wide || wide_to_thin || !widened && lhs.region != rhs.region {
                let joined = self.reference_join(lhs, rhs, site)?;
                if !widened || joined.referent != lhs.referent || joined.mutable != lhs.mutable {
                    return Ok(Some(self.fresh_reference_join(site, joined)));
                }
            }
            Ok(None)
        } else if matches!(lshape, Some(Shape::Aggregate(..)))
            && self.unsizing_result_hint(site, left, right)?
        {
            Ok(Some(right))
        } else if let Some(joined) = self.function_join(left, lshape, right, rshape) {
            Ok(Some(joined))
        } else {
            self.raw_pointer_join((left, lshape), (right, rshape), site)
        }
    }

    fn element_hint(&mut self, hint: Option<Term>) -> Option<Term> {
        match hint.and_then(|hint| self.shape(hint).1) {
            Some(Shape::Array(element, _) | Shape::DependentArray(element, _)) => Some(element),
            Some(Shape::Slice(element)) if self.checker.flow.loans => Some(element),
            _ => None,
        }
    }

    fn array_value(
        &mut self,
        element: Term,
        count: u64,
        diverges: bool,
        hint: Option<Term>,
    ) -> Value {
        let length = length_words(count);
        if self.checker.inspect_traits
            && !self.const_query
            && let Some(expected) = hint
            && let (expected, Some(Shape::DependentArray(_, parameter))) = self.shape(expected)
            && let parameter @ ConstArgument::Infer(_) =
                ConstArgument::from_array_parameter(parameter)
        {
            let inferred = self.scratch.terms.const_root(parameter);
            if inferred.array() == Some(length) {
                return Value {
                    term: expected,
                    diverges,
                };
            }
            if self.checker.inspect_generics && matches!(inferred, ConstArgument::Infer(_)) {
                // The call's type relation will constrain the length. Keep
                // the operand in inference storage until its result family
                // has been applied to the inferred argument.
                let term = self
                    .scratch
                    .terms
                    .defer_structure(Shape::Array(element, length), &[]);
                return Value { term, diverges };
            }
        }
        let element = self.scratch.terms.root(element);
        let term = self.scratch.terms.structure(
            &mut self.checker.typed.types,
            Shape::Array(element, length),
            &[],
        );
        Value { term, diverges }
    }

    pub(super) fn repeat(
        &mut self,
        site: Site,
        operand: Site,
        length: Site,
        hint: Option<Term>,
        reachable: bool,
    ) -> Result<Value> {
        let count = if matches!(self.checker.syntax(length), Syntax::InferType) {
            match hint.and_then(|hint| self.shape(hint).1) {
                Some(Shape::Array(_, count)) => ArrayCount::Known(array_length(count)),
                Some(Shape::DependentArray(_, def)) => ArrayCount::Parameter(def),
                _ => {
                    return Err(self
                        .checker
                        .error(length, "array repeat length cannot be inferred"));
                }
            }
        } else {
            self.checker
                .repeat_length(length, self.rejects_const_captures())?
        };
        let inline = self.inline_repeat_operand(operand);
        let expected = self.element_hint(hint);
        if self.checker.flow.loans && count == ArrayCount::Known(0) {
            let result = self.empty_repeat(site, operand, expected, reachable)?;
            if let Some(inline) = inline {
                self.record_inline_repeat(inline, site)?;
            }
            return Ok(result);
        }
        let value = if let Some(expected) = expected {
            self.expect(operand, expected, operand, reachable)?
        } else {
            self.expression(operand, None, reachable)?
        };
        let element = if expected.is_none()
            && self.checker.flow.regions
            && count != ArrayCount::Known(0)
            && let Some(reference) = Reference::from_shape(self.shape(value.term).1)
        {
            // As for a list literal, later writes can shorten the lifetime
            // of the stored references independently of the initializer.
            let storage = self.fresh_reference_join(operand, reference);
            // An inferred repeat moves a mutable reference into a singleton.
            // A coercion here would silently turn that move into a reborrow.
            self.record_local_input(operand, value.term, storage, false)?;
            storage
        } else {
            expected.unwrap_or(value.term)
        };
        let deferred_inline = inline.is_some()
            && matches!(count, ArrayCount::Parameter(_))
            && self.checker.graph.has_source_sysroot();
        if let Some(inline) = inline
            && (deferred_inline || count == ArrayCount::Known(0))
        {
            self.record_inline_repeat(inline, site)?;
        }
        if count == ArrayCount::Known(0) && self.repeat_constant(operand) {
            self.scratch
                .operations
                .push((site, PendingOp::Known(Operation::ConstantRepeat)));
            return Ok(self.array_value(element, 0, false, hint));
        }
        if deferred_inline {
            self.scratch
                .operations
                .push((site, PendingOp::Known(Operation::ConstantRepeat)));
        }
        // A diverging expression can still be coerced to the expected
        // element type. Repetition requires Copy on that type as usual.
        if !matches!(count, ArrayCount::Known(0 | 1)) {
            self.scratch.repeat_operands.push((site, operand, element));
        }
        match count {
            ArrayCount::Known(count) => Ok(self.array_value(element, count, value.diverges, hint)),
            ArrayCount::Parameter(def) => {
                let term = self.scratch.terms.structure(
                    &mut self.checker.typed.types,
                    Shape::DependentArray(element, def),
                    &[],
                );
                Ok(Value {
                    term,
                    diverges: value.diverges && inline.is_none(),
                })
            }
        }
    }

    fn empty_repeat(
        &mut self,
        site: Site,
        operand: Site,
        expected: Option<Term>,
        reachable: bool,
    ) -> Result<Value> {
        let value = self.expression(operand, expected, reachable)?;
        let element = if let Some(expected) = expected {
            if matches!(
                self.shape(value.term).1,
                Some(Shape::Item(..) | Shape::Closure(..))
            ) && matches!(self.shape(expected).1, Some(Shape::Function { .. }))
            {
                self.coerce(value.term, expected, operand, operand)?;
            } else if !(self.is_never(value.term)
                || self.checker.for_lowir
                    && self.discarded_raw_coercion(operand, value.term, expected)?)
            {
                // The operand still executes, but supplies no values to the
                // array. Relate the types without transferring its regions.
                self.scratch
                    .terms
                    .relate(
                        &self.checker.typed.types,
                        value.term,
                        expected,
                        Relation::Coerce,
                        true,
                    )
                    .map_err(|error| self.checker.error(operand, error.message()))?;
                self.discarded_reference(operand, value.term, expected);
                let actual = self.scratch.terms.root(value.term);
                let expected = self.scratch.terms.root(expected);
                if actual != expected {
                    let source = self.reborrow_source(operand);
                    self.adjusted(source, Adjustment::Equality, expected);
                    if let (Some(actual), Some(expected)) = (actual.concrete(), expected.concrete())
                    {
                        self.compare_empty_repeat(operand, actual, expected, None);
                    } else {
                        self.scratch
                            .empty_repeats
                            .push((operand, actual, expected, None));
                    }
                }
            }
            expected
        } else {
            let next = self.regions.next;
            let element = self.empty_repeat_input(operand, value.term)?;
            if element != value.term {
                let source = self.reborrow_source(operand);
                self.adjusted(source, Adjustment::Equality, element);
                // Keep the comparison's existential regions in operand
                // order, even when the referent still needs inference.
                let first = (self.regions.next != next).then(|| self.empty_repeat_regions(operand));
                self.scratch
                    .empty_repeats
                    .push((operand, value.term, element, first));
            }
            element
        };
        let constant = self.repeat_constant(operand);
        if constant {
            self.scratch
                .operations
                .push((site, PendingOp::Known(Operation::ConstantRepeat)));
        }
        Ok(self.array_value(element, 0, value.diverges && !constant, None))
    }

    fn discarded_reference(&mut self, operand: Site, actual: Term, expected: Term) {
        let (actual, from) = self.shape(actual);
        let (expected, to) = self.shape(expected);
        if actual == expected {
            return;
        }
        let (Some(Shape::Reference(_, _, referent)), Some(Shape::Reference(false, ..))) =
            (from, to)
        else {
            return;
        };
        let source = self.reborrow_source(operand);
        let region = self.region_var(source, RegionOrigin::Inference);
        let borrow = self
            .scratch
            .terms
            .defer_structure(Shape::Reference(false, region, referent), &[]);
        // The operand's reborrow is consumed here. The array type carries
        // the expected element type but has no element to carry its loan.
        self.scratch
            .region_coercions
            .push((source, actual, borrow, RegionCoercion::Reborrow));
        self.adjusted(
            source,
            Adjustment::Reborrow(borrow, ReborrowKind::Shorten),
            borrow,
        );
    }

    pub(super) fn finish_repeats(&mut self) -> Result<()> {
        for i in 0..self.scratch.repeat_operands.len() {
            let (site, operand, element) = self.scratch.repeat_operands[i];
            let ty = self.finish_term(element)?;
            if !self.repeat_operand_is_copy(site, ty)? && !self.repeat_constant(operand) {
                let message = "repeated array element must implement Copy";
                if !self.scratch.retain_template {
                    return Err(self.checker.error(site, message));
                }
                self.require_capability(
                    site,
                    ty,
                    Capability::Copy,
                    CapabilityCause::RepeatOperand,
                )?;
            }
        }
        self.scratch.repeat_operands.clear();
        self.finish_empty_repeats()
    }

    fn finish_empty_repeats(&mut self) -> Result<()> {
        for i in 0..self.scratch.empty_repeats.len() {
            let (source, actual, expected, first) = self.scratch.empty_repeats[i];
            let actual = self.finish_term(actual)?;
            let expected = self.finish_term(expected)?;
            self.compare_empty_repeat(source, actual, expected, first);
        }
        self.scratch.empty_repeats.clear();
        Ok(())
    }

    fn empty_repeat_regions(&mut self, source: Site) -> NonZeroU32 {
        let Region::Pending(first) = self.region_var(source, RegionOrigin::Inference) else {
            unreachable!();
        };
        self.region_var(source, RegionOrigin::Inference);
        first
    }

    fn compare_empty_repeat(
        &mut self,
        source: Site,
        actual: TypeId,
        expected: TypeId,
        first: Option<NonZeroU32>,
    ) {
        let types = &self.checker.typed.types;
        if actual == expected || !types.has_regions(actual) && !types.has_regions(expected) {
            return;
        }
        // Compare the operand and element in their own existential regions.
        // The consumed operand supplies no lifetime to the array. Callable
        // binders still participate in the comparison.
        let has_free = [actual, expected].into_iter().any(|ty| {
            !self
                .scratch
                .region_types
                .summary(&self.checker.typed, ty)
                .free
                .is_empty()
        });
        let fact = if has_free {
            RegionFact::DiscardedRepeat {
                body: self.regions.root,
                source,
                actual,
                expected,
                first: first.unwrap_or_else(|| self.empty_repeat_regions(source)),
            }
        } else {
            RegionFact::Coercion {
                body: self.regions.root,
                source,
                actual,
                expected,
                kind: RegionCoercion::SameShape,
            }
        };
        self.checker.typed.regions.push(fact);
    }

    fn repeat_operand(&self, mut operand: Site) -> Site {
        loop {
            let inner = match self.checker.syntax(operand) {
                Syntax::Group(inner) | Syntax::Attributed(_, _, inner) => inner,
                Syntax::Expansion(statements, Some(inner))
                    if self
                        .checker
                        .children(operand, statements)
                        .all(|child| !self.checker.active(child)) =>
                {
                    inner
                }
                _ => return operand,
            };
            operand = operand.child(inner);
        }
    }

    fn inline_repeat_operand(&self, operand: Site) -> Option<Site> {
        if !self.checker.for_lowir {
            return None;
        }
        let operand = self.repeat_operand(operand);
        matches!(
            self.checker.syntax(operand),
            Syntax::Block(BlockFlavor::Const, ..)
        )
        .then_some(operand)
    }

    fn record_inline_repeat(&mut self, inline: Site, repeat: Site) -> FactResult<()> {
        self.checker
            .typed
            .inline_constants
            .as_mut()
            .ok_or(Missing("inline constant table"))?
            .get_mut(&inline)
            .ok_or(Missing("inline constant"))?
            .repeat = Some(repeat.node);
        Ok(())
    }

    fn repeat_constant(&self, operand: Site) -> bool {
        let operand = self.repeat_operand(operand);
        self.inline_repeat_operand(operand).is_some()
            || matches!(
                self.checker.syntax(operand),
                Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
            ) && self
                .checker
                .references
                .get(&operand)
                .is_some_and(|&def| self.checker.graph.def(def).kind == Kind::Const)
    }

    pub(super) fn index(
        &mut self,
        site: Site,
        base: Site,
        index: Site,
        reachable: bool,
        place: bool,
    ) -> Result<Value> {
        let base_site = base;
        let demand = self.take_place_demand(site);
        let base = self.expression_in_context(base, None, reachable, true)?;
        let mut selected = None;
        let mut projected = None;
        let mut builtin_derefs = None;
        let graph = self.checker.graph;
        let builtin_range = graph.range.as_deref().map(|(range, _)| range.definition);
        if self.checker.for_lowir
            && !base.diverges
            && (graph.has_index_trait() || builtin_range.is_some())
        {
            let (mut subject, mut shape, mut references) = self.project_references(base.term)?;
            let source_index = self.checker.graph.source_index_trait(false).is_some();
            let mut sequence = is_index_sequence(shape);
            if !sequence && graph.has_index_trait()
                || source_index
                || sequence && builtin_range.is_some()
            {
                let hint = sequence
                    .then(|| self.slice_range_index_hint(index))
                    .flatten();
                let value = self.expression(index, hint, reachable)?;
                // The operand owns any dereferences it recorded. Only the
                // steps appended from here belong to this receiver.
                let first = u32::try_from(self.scratch.deref_steps.len())?;
                if source_index
                    && !sequence
                    && self
                        .checker
                        .graph
                        .role(crate::names::source_bindings::Role::Deref)
                        .is_some()
                {
                    self.prepare_trait_assumptions()?;
                    while shape.is_some()
                        && !self.can_index_through_receiver(site, subject, value.term)?
                    {
                        let count = u32::try_from(self.scratch.deref_steps.len())? - first;
                        let Some(target) = self.overloaded_deref(
                            site,
                            subject,
                            (count == 0).then_some((base_site, base.term)),
                            references,
                            demand,
                            reachable,
                        )?
                        else {
                            break;
                        };
                        if count >= 127 {
                            return Err(self
                                .checker
                                .error(site, "dereference recursion limit exceeded"));
                        }
                        (subject, shape, references) = self.project_references(target)?;
                        sequence = is_index_sequence(shape);
                        if sequence {
                            if !self.scalar_operator_operand(value.term)
                                && let Some(hint) = self.slice_range_index_hint(index)
                            {
                                self.coerce(value.term, hint, index, index)?;
                            }
                            break;
                        }
                    }
                }
                let derefs = u32::try_from(self.scratch.deref_steps.len())? - first;
                if references != 0 || derefs != 0 {
                    self.checker.typed.autoderefs.insert(site, references);
                }
                if sequence
                    && let Some(definition) = builtin_range
                    && let Some(Shape::Aggregate(def, nominal, lifetimes, _)) =
                        self.shape(value.term).1
                    && def == definition
                {
                    let usize_ty = Primitive::Integer(IntType::Usize).ty();
                    let expected = self.scratch.terms.nominal(
                        &mut self.checker.typed.types,
                        def,
                        nominal,
                        lifetimes,
                        &[Argument::Type(usize_ty.into())],
                    );
                    self.coerce(value.term, expected, index, index)?;
                    let (Shape::Array(element, _)
                    | Shape::DependentArray(element, _)
                    | Shape::Slice(element)) = shape.ok_or(Missing("aggregate shape"))?
                    else {
                        unreachable!()
                    };
                    let slice = self.scratch.terms.structure(
                        &mut self.checker.typed.types,
                        Shape::Slice(element),
                        &[],
                    );
                    if derefs == 0 {
                        self.project_capture(site, base_site, base.term, None, slice)?;
                    }
                    self.record_range_index(site, (subject, slice), (first, derefs), demand)?;
                    self.check_guard_projection(site, slice, place)?;
                    return Ok(Value {
                        term: slice,
                        diverges: value.diverges,
                    });
                }
                if !sequence || !self.scalar_operator_operand(value.term) {
                    return self.overloaded_index(
                        site,
                        (base_site, base.term),
                        (subject, value),
                        (first, derefs),
                        demand,
                        (place, reachable),
                    );
                }
                if derefs != 0 {
                    builtin_derefs = Some((first, derefs));
                }
                selected = Some(value);
            } else if references != 0 {
                self.checker.typed.autoderefs.insert(site, references);
            }
            projected = Some(shape);
        }
        let usize_ty = Primitive::Integer(IntType::Usize).ty();
        let index = if let Some(value) = selected {
            self.coerce(value.term, usize_ty.into(), index, index)?;
            value
        } else {
            self.expect(index, usize_ty.into(), index, reachable && !base.diverges)?
        };
        if self.is_never(base.term) {
            return Ok(base);
        }
        let shape = match projected {
            Some(shape) => shape,
            None => self.projected_shape(site, base.term)?.1,
        };
        let Some(
            Shape::Array(element, _) | Shape::DependentArray(element, _) | Shape::Slice(element),
        ) = shape
        else {
            return Err(self
                .checker
                .error(site, "indexing requires a known array type"));
        };
        let dynamic = matches!(shape, Some(Shape::Slice(_)));
        if let Some((first, count)) = builtin_derefs {
            self.scratch.operations.push((
                site,
                PendingOp::Known(Operation::IndexDeref(first, count, dynamic)),
            ));
        } else {
            if dynamic {
                self.scratch
                    .operations
                    .push((site, PendingOp::Known(Operation::IndexDynamic)));
            }
            self.project_capture(site, base_site, base.term, None, element)?;
            // The bounds check needs the array or slice even for a wildcard.
            self.capture_place_access(site, element, closure::CaptureAccess::Read)?;
        }
        self.check_guard_projection(site, element, place)?;
        Ok(Value {
            term: element,
            diverges: base.diverges || index.diverges || !place && self.is_never(element),
        })
    }

    pub(super) fn field(
        &mut self,
        site: Site,
        base: Site,
        name: Span,
        reachable: bool,
        place: bool,
    ) -> Result<Value> {
        let write = self.field_write == Some(site);
        let demand = self.take_place_demand(site);
        if write {
            self.field_write = Some(self.transparent(base));
        }
        let value = if self.const_query
            && !self.checker.status.aggregate_properties_ready
            && let tuple = self.transparent(base)
            && matches!(self.checker.syntax(tuple), Syntax::Tuple(_))
            && let Ok(index) = self
                .checker
                .graph
                .modules
                .file(site.file)
                .source
                .spelling(name)
                .parse()
        {
            let demand = self
                .const_value_demand
                .replace(ValueDemand::Field { tuple, index });
            let value = self.expression_in_context(base, None, reachable, true);
            self.const_value_demand = demand;
            value?
        } else if self.const_query
            && self.checker.inspect_traits
            && !self.checker.status.aggregate_properties_ready
        {
            let operand = self.transparent(base);
            let demand = self
                .const_value_demand
                .replace(ValueDemand::FieldBase(operand));
            let value = self.expression_in_context(base, None, reachable, true);
            self.const_value_demand = demand;
            value?
        } else {
            self.expression_in_context(base, None, reachable, true)?
        };
        if write {
            self.field_write = Some(site);
        }
        if self.is_never(value.term) {
            return Ok(value);
        }
        let name = self
            .checker
            .graph
            .modules
            .file(site.file)
            .source
            .spelling(name);
        let first = u32::try_from(self.scratch.deref_steps.len())?;
        let mut subject = value.term;
        let mut private_field = false;
        let (owner, shape, selection, count) = loop {
            let (mut owner, mut shape, mut references) = self.project_references(subject)?;
            if shape.is_none() && self.checker.for_lowir {
                self.settle_field_projections(site, owner)?;
                (owner, shape, references) = self.project_references(subject)?;
            }
            let count = u32::try_from(self.scratch.deref_steps.len())? - first;
            let selection = self.projected_field(owner, shape, name);
            if let Ok(selection) = selection {
                if matches!(selection, AggregateOp::Field(index)
                    if !self.checker.graph.allows(self.checker.typed.aggregates.fields[index as usize].access, self.module))
                {
                    private_field = true;
                } else {
                    if references != 0 || count != 0 {
                        // Place consumers use the entry to distinguish a
                        // projection through borrowed storage from an owned one.
                        self.checker.typed.autoderefs.insert(site, references);
                    }
                    break (owner, shape, selection, count);
                }
            }
            if shape.is_some()
                && let Some(target) = self.overloaded_deref(
                    site,
                    owner,
                    (count == 0).then_some((base, value.term)),
                    references,
                    demand,
                    reachable && !value.diverges,
                )?
            {
                if count >= 127 {
                    return Err(self
                        .checker
                        .error(site, "dereference recursion limit exceeded"));
                }
                subject = target;
                continue;
            }
            if private_field {
                return Err(self.checker.error(site, "aggregate field is private"));
            }
            if let Some(error) = self.unresolved_callable_result(owner) {
                return Err(error);
            }
            return Err(self.checker.error(
                site,
                selection
                    .err()
                    .ok_or(Missing("field selection diagnostic"))?,
            ));
        };
        if write
            && self.checker.typed.autoderefs.contains_key(&site)
            && let Some(union) = self.union_write.take()
        {
            self.require_unsafe(union, "union field access requires an unsafe context")?;
        }
        let term = match selection {
            AggregateOp::TupleField(index) => {
                let Some(Shape::Tuple(list)) = shape else {
                    unreachable!()
                };
                self.scratch.terms.list_child(
                    &self.checker.typed.types,
                    owner,
                    list,
                    index as usize,
                )
            }
            AggregateOp::Field(index) => {
                let field = self.checker.typed.aggregates.fields[index as usize];
                let Some(Shape::Aggregate(_, id, _, _)) = shape else {
                    unreachable!()
                };
                if self.checker.for_lowir
                    && self.checker.typed.aggregates.nominals[id as usize].is_union
                {
                    if self.checker.typed.aggregates.destructors.contains_key(&id) {
                        self.scratch
                            .union_destructor_fields
                            .get_or_insert_with(Default::default)
                            .insert(site);
                    }
                    if write {
                        self.union_write = Some(site);
                    } else if self.raw_address_direct != Some(site) {
                        self.require_unsafe(site, "union field access requires an unsafe context")?;
                    }
                }
                if self.checker.flow.regions {
                    self.nominal_field(site, owner, index)?
                } else {
                    field.ty.into()
                }
            }
            AggregateOp::Constructor(_) => unreachable!(),
        };
        if count == 0 {
            self.select(site, selection);
            self.project_capture(site, base, value.term, Some(selection), term)?;
        } else {
            if let DerefStep::OwnedBox { references, .. } = self.scratch.deref_steps[first as usize]
                && self.can_capture_box_field(base)
            {
                let single = count == 1 && self.checker.typed.autoderefs.get(&site) == Some(&0);
                let access = if demand == Some(super::call::PlaceDemand::Mutable) {
                    closure::CaptureAccess::Mutable
                } else {
                    closure::CaptureAccess::Read
                };
                self.capture_box_field(
                    (site, base),
                    value.term,
                    (references, single),
                    (owner, selection, term),
                    access,
                )?;
            }
            self.scratch.operations.push((
                site,
                PendingOp::Known(Operation::FieldDeref(selection, first, count)),
            ));
        }
        self.check_guard_projection(site, term, place)?;
        Ok(Value {
            term,
            diverges: value.diverges || !place && self.is_never(term),
        })
    }

    fn projected_field(
        &mut self,
        owner: Term,
        shape: Option<Shape<Term>>,
        name: &str,
    ) -> std::result::Result<AggregateOp, &'static str> {
        match shape {
            Some(Shape::Tuple(list)) => name
                .parse::<u32>()
                .ok()
                .filter(|&index| {
                    (index as usize)
                        < self
                            .scratch
                            .terms
                            .list_len(&self.checker.typed.types, owner, list)
                })
                .map(AggregateOp::TupleField)
                .ok_or("tuple field index is out of range"),
            Some(Shape::Aggregate(_, id, _, _))
                if !self.checker.typed.aggregates.nominals[id as usize].is_enum =>
            {
                let variant = self.checker.typed.aggregates.nominals[id as usize]
                    .variants
                    .start;
                self.field_name(variant, name)
                    .map(AggregateOp::Field)
                    .ok_or("unknown aggregate field")
            }
            _ => Err("field access requires a known aggregate type"),
        }
    }

    fn select(&mut self, site: Site, selection: AggregateOp) {
        self.scratch
            .operations
            .push((site, PendingOp::Known(Operation::Aggregate(selection))));
    }

    fn projected_shape(&mut self, site: Site, base: Term) -> Result<(Term, Option<Shape<Term>>)> {
        let (owner, shape, count) = self.project_references(base)?;
        if count != 0 {
            self.checker.typed.autoderefs.insert(site, count);
        }
        Ok((owner, shape))
    }

    pub(super) fn project_references(
        &mut self,
        base: Term,
    ) -> Result<(Term, Option<Shape<Term>>, u32)> {
        let mut result = self.shape(base);
        let mut count = 0;
        let mut advanced = false;
        loop {
            match result.1 {
                Some(Shape::Reference(_, _, referent)) => {
                    count += 1;
                    result = self.shape(referent);
                }
                None if !advanced && self.checker.has_trait_predicates() => {
                    self.advance_callable_traits()?;
                    advanced = true;
                    result = self.shape(result.0);
                }
                _ => break,
            }
        }
        Ok((result.0, result.1, count))
    }

    pub(super) fn field_name(&mut self, variant: u32, name: &str) -> Option<u32> {
        self.checker.field_by_name(variant, name)
    }

    pub(super) fn check_field_access(
        &self,
        site: Site,
        access: crate::names::Access,
    ) -> Result<()> {
        if self.checker.graph.allows(access, self.module) {
            Ok(())
        } else {
            Err(self.checker.error(site, "aggregate field is private"))
        }
    }

    fn associated_record(&mut self, path: Site) -> Result<Option<(Term, DefId)>> {
        if let Some(variant) = self.associated_variant(path, Namespace::Type)? {
            return Ok(Some(variant));
        }
        if !self
            .checker
            .associated_types
            .get(&path)
            .is_some_and(|&(def, _)| {
                matches!(
                    self.checker.graph.def(def).kind,
                    Kind::SelfType | Kind::Generic
                )
            })
        {
            return Ok(None);
        }
        // A supertrait's Self::Record or a parameter's T::Record can
        // normalize to a struct. Use the same obligations and arguments
        // as a type annotation, even when no result type was expected.
        let application = self.annotation(path)?;
        let Some(Shape::Aggregate(owner, nominal, ..)) = self.shape(application).1 else {
            return Ok(None);
        };
        Ok(
            (!self.checker.typed.aggregates.nominals[nominal as usize].is_enum)
                .then_some((application, owner)),
        )
    }

    // A variant names its own constructor. Aliases and Self supply an
    // applied struct type with the declaration's sole record variant.
    fn record_declaration(&self, def: DefId) -> Option<(DefId, TypeId, u32)> {
        let typed = &self.checker.typed;
        if let Some(&(ty, variant)) = typed.aggregates.constructors.get(&def) {
            return Some((def, ty, variant));
        }
        let ty = typed.definitions[def.index()]?;
        let Shape::Aggregate(_, id, _, _) = typed.types.get(ty) else {
            return None;
        };
        let nominal = &typed.aggregates.nominals[id as usize];
        (!nominal.is_enum).then_some((def, ty, nominal.variants.start))
    }

    pub(super) fn record_constructor(
        &mut self,
        site: Site,
        (path, hint): (Site, Option<Term>),
        fields: Children,
        base: Option<Site>,
        reachable: bool,
    ) -> Result<Value> {
        let mut def = self.checker.references.get(&path).copied();
        let selected = if def.is_none() {
            self.associated_record(path)?
        } else {
            None
        };
        if let Some((_, variant)) = selected {
            self.checker.references.insert(path, variant);
            def = Some(variant);
        }
        if self.const_query
            && let Some(def) = def
        {
            if self.checker.graph.def(def).kind == crate::names::Kind::Alias {
                self.checker
                    .complete_alias(def, &mut Terms::default(), &mut Vec::new())?;
            }
            let subject = selected.and_then(|(owner, _)| owner.concrete());
            self.checker.require_const_constructor(def, path, subject)?;
        }
        let typed = &self.checker.typed;
        let aggregates = &typed.aggregates;
        let resolved = def.and_then(|def| self.record_declaration(def));
        let Some((constructor, ty, index)) = resolved else {
            return Err(self
                .checker
                .error(site, "aggregate path requires a resolved constructor"));
        };
        let variant = &aggregates.variants[index as usize];
        let Shape::Aggregate(owner, nominal, _, parameters) = typed.types.get(ty) else {
            unreachable!()
        };
        let graph = self.checker.graph;
        if graph.foreign_non_exhaustive(if aggregates.nominals[nominal as usize].is_enum {
            constructor
        } else {
            owner
        }) {
            return Err(self
                .checker
                .error(site, "cannot construct a foreign non-exhaustive variant"));
        }
        let is_union = aggregates.nominals[nominal as usize].is_union;
        if base.is_some() {
            if is_union {
                return Err(self
                    .checker
                    .error(site, "functional update requires a struct"));
            }
            if aggregates.nominals[nominal as usize].is_enum {
                return Err(self.checker.error(site, "struct update requires a struct"));
            }
        }
        let file = self.checker.graph.modules.file(site.file);
        let active_fields = || {
            file.arena
                .children(fields)
                .filter(|node| file.configuration.is_active(*node))
        };
        if is_union && active_fields().take(2).count() != 1 {
            return Err(self
                .checker
                .error(site, "union initializer requires exactly one field"));
        }

        let range = variant.fields.clone();
        let projected_fields = aggregates.has_projected_fields;
        let owner_projected = aggregates.nominals[nominal as usize].projected_fields;
        let hint = if self.checker.for_lowir
            && parameters != List::EMPTY
            && let Some(expected) = hint
            && self.pointer_metadata(expected, site)? == super::raw_pointer::Metadata::Length
        {
            None
        } else {
            hint
        };
        let initializer_reference = self.constant_record_reference(site, ty);
        let self_path = def.is_some_and(|def| graph.def(def).kind == Kind::SelfType);
        let ty = if self
            .checker
            .graph
            .expansion
            .as_ref()
            .is_some_and(|expanded| expanded.optional_environment.contains_key(&path))
        {
            self.optional_environment_type(ty).into()
        } else if let Some((owner, _)) = selected {
            // The qualifier fixed the aggregate's arguments. Only the
            // field layout comes from the declaration above.
            owner
        } else if parameters != List::EMPTY && self_path {
            // Self already names the impl's applied type. Opening fresh
            // arguments here would let fields choose an unrelated instance
            // and leave projections of a local record unconstrained.
            self.checker.check_self_arguments(path)?;
            // A default argument may name a projection fixed by the
            // impl's bounds, e.g. Row<S> where S: Store<Item = A>.
            let term = Term::from(self.normalize_required_type(site, ty)?);
            self.scratch.generic_items.push((path, term));
            term
        } else if self.checker.flow.regions {
            if let Some(def) =
                def.filter(|&def| self.checker.graph.def(def).kind == crate::names::Kind::Alias)
            {
                let term = self.alias_value(path, def, false)?;
                self.scratch.generic_items.push((path, term));
                term
            } else {
                // Complete field types that consume associated results before
                // publishing the enclosing record application.
                let defer_fields = self.checker.inspect_traits
                    && projected_fields
                    && parameters != List::EMPTY
                    && !owner_projected
                    && range
                        .clone()
                        .any(|field| self.projected_nominal_field(field));
                self.nominal_application(
                    path,
                    ty,
                    self.regions.root,
                    super::generics::NominalValue::Record {
                        literal: site,
                        expected: hint,
                        defer_fields,
                        borrowed_initializer: initializer_reference.is_some(),
                    },
                )?
            }
        } else {
            ty.into()
        };
        if self.checker.inspect_source_types() && self_path {
            self.scratch.nodes.push((path, ty));
        }
        if let (Some((mutable, region)), Some(record)) = (initializer_reference, ty.concrete()) {
            self.checker
                .typed
                .types
                .intern(Shape::Reference(mutable, region, record));
        }
        let enclosing = self
            .enclosing_record
            .filter(|&(operand, _)| operand == site && hint == Some(ty))
            .map(|(_, owner)| owner);
        if (projected_fields && self.projected_nominal_formation(ty).is_some())
            || self.const_query
                && self.associated_initializer()
                && self.checker.generics.has_nominal_traits()
        {
            self.scratch
                .nominal_formation_sites
                .entry(path)
                .or_default()
                .expression = Some(site.node);
        }
        if let Some(hint) = hint
            && matches!(self.shape(ty).1, Some(Shape::Aggregate(def, _, _, args))
                if args != super::super::store::List::EMPTY
                && matches!(self.shape(hint).1, Some(Shape::Aggregate(other, _, _, _)) if def == other))
        {
            self.unify(ty, hint, site)?;
        }
        let mut selected = vec![None; if is_union { 0 } else { range.len() }];
        let mut diverges = false;
        for field in active_fields() {
            let field = self
                .checker
                .graph
                .unwrapped(site.child(field))
                .ok_or(Missing("active syntax node"))?;
            let Syntax::FieldInit(name, value) = self.checker.syntax(field) else {
                unreachable!()
            };
            let name = file.source.spelling(name);
            let index = self
                .field_name(index, name)
                .ok_or_else(|| self.checker.error(field, "unknown aggregate field"))?;
            if !is_union
                && let Some(previous) = selected[(index - range.start) as usize].replace(field)
            {
                return Err(self.checker.error(previous, "duplicate field initializer"));
            }
            diverges |= self.check_record_field(
                field,
                field.child(value),
                index,
                ty,
                enclosing,
                (
                    projected_fields,
                    initializer_reference.is_some(),
                    reachable && !diverges,
                ),
            )?;
        }
        for (field, selected) in range.clone().zip(&selected) {
            if selected.is_some() {
                continue;
            }
            if base.is_none() {
                return Err(self
                    .checker
                    .error(site, "missing aggregate field initializer"));
            }
            self.check_field_access(
                site,
                self.checker.typed.aggregates.fields[field as usize].access,
            )?;
            if self.checker.for_lowir
                && self.checker.graph.has_source_sysroot()
                && !self.const_query
            {
                self.scratch.inherited_fields.ensure().push((site, field));
            }
        }
        if let Some(base) = base {
            let value = self.expression_in_context(base, Some(ty), reachable && !diverges, true)?;
            self.check_record_update(site, base, value.term, ty, range, &selected)?;
            diverges |= value.diverges;
        }
        if self.checker.typed.aggregates.nominals[nominal as usize].projected_fields
            && let Some(expected) = hint
            && matches!((self.shape(ty).1, self.shape(expected).1),
                (Some(Shape::Aggregate(actual, ..)), Some(Shape::Aggregate(expected, ..)))
                    if actual != expected)
        {
            self.unify(ty, expected, site)?;
        }
        self.select(site, AggregateOp::Constructor(index));
        Ok(Value { term: ty, diverges })
    }

    fn check_record_update(
        &mut self,
        site: Site,
        base: Site,
        actual: Term,
        expected: Term,
        fields: std::ops::Range<u32>,
        supplied: &[Option<Site>],
    ) -> Result<()> {
        if self.checker.flow.regions
            && let (_, Some(Shape::Aggregate(left, _, from, _))) = self.shape(actual)
            && let (_, Some(Shape::Aggregate(right, _, to, _))) = self.shape(expected)
            && left == right
            && from != to
        {
            // Check that the base has the right record type. Only inherited
            // fields transfer borrows from the base to the new value.
            self.relate(actual, expected, Relation::Coerce, base)?;
            for (field, init) in fields.clone().zip(supplied) {
                if init.is_some() {
                    continue;
                }
                let source = self.nominal_field(base, actual, field)?;
                let target = self.nominal_field(site, expected, field)?;
                if source != target && self.relate(source, target, Relation::Coerce, base)? {
                    self.scratch.region_coercions.push((
                        base,
                        source,
                        target,
                        RegionCoercion::SameShape,
                    ));
                }
            }
        } else {
            self.coerce(actual, expected, base, base)?;
        }
        self.capture_record_update(site, base, actual, fields, supplied)
    }

    fn check_record_field(
        &mut self,
        field: Site,
        operand: Site,
        index: u32,
        ty: Term,
        enclosing: Option<Term>,
        (projected_fields, constant_reference, reachable): (bool, bool, bool),
    ) -> Result<bool> {
        let field_ty = self.checker.typed.aggregates.fields[index as usize];
        self.check_field_access(field, field_ty.access)?;
        let first_adjustment = self.scratch.adjustments.len();
        let (field_type, opened) = if self.checker.flow.regions {
            self.initialize_nominal_field(field, ty, index, enclosing)?
        } else {
            (field_ty.ty.into(), false)
        };
        let storage = opened.then(|| self.begin_record_field_storage());
        let defer = self.deferred.field_borrow;
        self.deferred.field_borrow |= opened;
        let previous_record = self.enclosing_record;
        if self.checker.inspect_traits
            && projected_fields
            && ty.concrete().is_none()
            && self.projected_nominal_field(index)
        {
            self.enclosing_record = Some((self.transparent(operand), ty));
        }
        // Earlier fields can determine the inputs of a closure stored in
        // a generic field. Use the record's own bounds while checking that
        // initializer, then restore the surrounding call's context.
        let previous_context = self.aggregate_callable_context;
        if previous_context.is_none()
            && self.checker.for_lowir
            && matches!(
                self.checker.typed.types.get(field_ty.ty),
                Shape::Parameter(..)
            )
            && self
                .closure_expression(self.reborrow_source(operand))
                .is_some()
        {
            self.aggregate_callable_context = self.record_callable_context(field, ty);
        }
        let value = self.expect(operand, field_type, operand, reachable);
        self.aggregate_callable_context = previous_context;
        self.enclosing_record = previous_record;
        self.deferred.field_borrow = defer;
        let value = value?;
        if constant_reference {
            // Keep this field's checked reborrow in the record's scope
            // before another field can form a dependent constructor.
            self.retain_constant_record_field(operand, field_type, first_adjustment)?;
        }
        if let Some(storage) = storage {
            self.scratch
                .terms
                .finish_known(&mut self.checker.typed.types, ty)
                .map_err(|failure| self.checker.error(field, failure.message()))?;
            self.retain_record_field_storage(ty, index, storage)?;
        } else if enclosing.is_some()
            && self
                .body_projected_record_result()
                .is_some_and(|record| record.field == index && record.path != List::EMPTY)
        {
            self.finish_term(ty)?;
        }
        if projected_fields {
            self.place_nested_record_formation(field, operand, field_type, value.term);
        }
        if self.checker.inspect_source_types() {
            self.scratch.nodes.push((field, field_type));
        }
        self.select(field, AggregateOp::Field(index));
        Ok(value.diverges)
    }

    fn constant_record_reference(&self, literal: Site, schema: TypeId) -> Option<(bool, Region)> {
        if !self.checker.inspect_traits {
            return None;
        }
        let member = self.initializer?;
        let typed = &self.checker.typed;
        if !typed
            .traits
            .constants
            .as_ref()?
            .has_scoped_initializer(member)
        {
            return None;
        }
        let root = self.transparent(self.regions.root);
        let Syntax::Unary(UnaryOp::Borrow | UnaryOp::BorrowMut, operand) =
            self.checker.syntax(root)
        else {
            return None;
        };
        if self.transparent(root.child(operand)) != literal {
            return None;
        }
        let Shape::Reference(mutable, region, referent) =
            typed.types.get(typed.definitions[member.index()]?)
        else {
            return None;
        };
        match (typed.types.get(schema), typed.types.get(referent)) {
            (
                Shape::Aggregate(def, _, _, List::EMPTY),
                Shape::Aggregate(owner, _, _, List::EMPTY),
            ) if def == owner => Some((mutable, region)),
            _ => None,
        }
    }

    fn retain_constant_record_field(
        &mut self,
        operand: Site,
        field: Term,
        first: usize,
    ) -> Result<()> {
        match self.shape(field).1 {
            Some(Shape::Reference(..)) => {
                let field_source = self.reborrow_source(operand);
                for index in first..self.scratch.adjustments.len() {
                    let (source, adjustment, _) = self.scratch.adjustments[index];
                    if (source == operand || source == field_source)
                        && let PendingAdjustment::RegionReborrow(borrow)
                        | PendingAdjustment::Value(Adjustment::Reborrow(borrow, _)) = adjustment
                    {
                        self.scratch
                            .terms
                            .finish_known(&mut self.checker.typed.types, borrow)
                            .map_err(|failure| self.checker.error(source, failure.message()))?;
                    }
                }
            }
            Some(Shape::Aggregate(_, _, _, arguments)) if arguments != List::EMPTY => {
                self.retain_universal_aliases(self.transparent(operand));
            }
            _ => {}
        }
        Ok(())
    }

    fn place_nested_record_formation(
        &mut self,
        field: Site,
        operand: Site,
        expected: Term,
        actual: Term,
    ) {
        let operand = self.transparent(operand);
        let Syntax::Struct(path, ..) = self.checker.syntax(operand) else {
            return;
        };
        let Some(expected) = self.projected_nominal_formation(expected) else {
            return;
        };
        let Some(Shape::Aggregate(def, _, regions, _)) = self.shape(expected).1 else {
            return;
        };
        if matches!(self.shape(actual).1, Some(Shape::Aggregate(other, _, actual_regions, _))
            if def == other && regions == actual_regions)
        {
            // Field coercion has equated the arguments. The shared application
            // is formed at the input declared by the containing record.
            debug_assert_eq!(operand.file, field.file);
            self.scratch
                .nominal_formation_sites
                .entry(operand.child(path))
                .or_default()
                .expression = Some(field.node);
        }
    }

    pub(super) fn qualified_value(
        &mut self,
        site: Site,
        ty: Site,
        path: Site,
        place: bool,
        reachable: bool,
    ) -> Result<Value> {
        self.with_constant_qualifier(site, |body| {
            let owner = body.written_qualifier(site, ty)?;
            body.value_for_subject(site, ty, path, owner, (true, place, reachable))
        })
    }

    pub(super) fn value_for_subject(
        &mut self,
        site: Site,
        prefix: Site,
        path: Site,
        owner: Term,
        (annotation, place, reachable): (bool, bool, bool),
    ) -> Result<Value> {
        if let Some(value) = self.builtin_inherent_value(site, path, owner)? {
            return Ok(value);
        }
        let applied = matches!(self.checker.syntax(path), Syntax::Applied(..))
            || matches!(self.checker.syntax(path), Syntax::Path(_, segments)
                if self.checker.children(path, segments).any(|segment| matches!(self.checker.syntax(segment), Syntax::Applied(..))));
        if let Some(name) = self.method_name(path)
            && let Some(constructor) = self.variant_def(site, owner, name, Namespace::Value)?
        {
            if applied {
                return Err(self
                    .checker
                    .error(path, "qualified variant does not accept generic arguments"));
            }
            return self.selected_variant(site, owner, constructor, place);
        }
        if let Some(value) = self.constant_with_prefix(
            site,
            prefix,
            path,
            owner,
            (
                annotation,
                super::constant::ConstantContext::Expression { reachable },
                None,
            ),
        )? {
            return Ok(value);
        }
        if let Some(value) = self.primitive_associated_value(site, path, owner)? {
            return Ok(value);
        }
        if let Some(value) = self.manually_drop_method(site, path, owner)? {
            return Ok(value);
        }
        if self.names_inherent_methods()
            && let Some(nominal) = self.inherent_receiver_head(owner)
            && let Some(method) = self.inherent_qualified(
                site,
                prefix,
                path,
                nominal,
                Some(owner),
                (annotation, None),
            )?
        {
            return Ok(method);
        }
        if let Some(method) = self.implicit_trait_value(site, prefix, path, owner)? {
            return Ok(method);
        }
        self.check_missing_trait_method(site)?;
        if applied {
            return Err(self
                .checker
                .error(path, "qualified variant does not accept generic arguments"));
        }
        let graph = self.checker.graph;
        let name = match self.checker.syntax(path) {
            Syntax::Name => graph.modules.file(site.file).name(path.node),
            _ => return Err(self.checker.error(site, "unsupported qualified value path")),
        };
        if self.slice_inherent(name).is_some()
            && matches!(
                self.shape(owner).1,
                Some(Shape::Array(..) | Shape::DependentArray(..))
            )
        {
            return Err(self.checker.error(site, "missing value resolution"));
        }
        self.variant_value(site, owner, name, place)
    }

    pub(super) fn alias_associated_value(
        &mut self,
        site: Site,
        alias: DefId,
        place: bool,
    ) -> Result<Value> {
        let Syntax::Path(_, segments) = self.checker.syntax(site) else {
            unreachable!()
        };
        let mut segments = self.checker.children(site, segments).rev();
        let path = segments.next().ok_or(Missing("path segment"))?;
        let prefix = segments.next().ok_or(Missing("path segment"))?;
        self.check_associated_qualifiers(segments)?;
        let subject = self.alias_associated_subject(site, alias)?;
        if let Some(value) = self.primitive_associated_value(site, path, subject)? {
            return Ok(value);
        }
        if let Some(value) = self.builtin_inherent_value(site, path, subject)? {
            return Ok(value);
        }
        if let Some(value) = self.manually_drop_method(site, path, subject)? {
            return Ok(value);
        }
        if let Some(name) = self.method_name(path)
            && let Some(def) = self.variant_def(site, subject, name, Namespace::Value)?
        {
            self.reject_alias_variant_arguments(path)?;
            return self.selected_variant(site, subject, def, place);
        }
        if self.names_inherent_methods()
            && let Some(nominal) = self.inherent_receiver_head(subject)
            && let Some(method) =
                self.inherent_qualified(site, prefix, path, nominal, Some(subject), (false, None))?
        {
            return Ok(method);
        }
        if let Some(method) = self.implicit_trait_value(site, prefix, path, subject)? {
            return Ok(method);
        }
        self.check_missing_trait_method(site)?;
        if self.checker.for_lowir
            && (matches!(self.shape(subject).1, Some(Shape::Parameter(..)))
                || self.checker.graph.slice_length.is_some_and(|length| {
                    self.method_name(path) == Some(self.checker.graph.def(length.method).name)
                }) && matches!(self.shape(subject).1, Some(Shape::Array(..))))
        {
            return Err(self.checker.error(site, "missing value resolution"));
        }
        Err(self
            .checker
            .error(site, "aggregate path requires a resolved constructor"))
    }

    fn variant_value(
        &mut self,
        site: Site,
        owner: Term,
        name: crate::names::NameId,
        place: bool,
    ) -> Result<Value> {
        let def = self
            .variant_def(site, owner, name, Namespace::Value)?
            .ok_or_else(|| {
                self.checker
                    .error(site, "aggregate path requires a resolved constructor")
            })?;
        self.selected_variant(site, owner, def, place)
    }

    pub(super) fn variant_def(
        &mut self,
        site: Site,
        owner: Term,
        name: crate::names::NameId,
        namespace: Namespace,
    ) -> Result<Option<DefId>> {
        let Some(Shape::Aggregate(def, ..)) = self.shape(owner).1 else {
            return Ok(None);
        };
        self.checker
            .named_variant(site, def, name, self.module, namespace)
    }

    fn alias_associated_subject(&mut self, site: Site, alias: DefId) -> Result<Term> {
        let subject = self.alias_value(site, alias, true)?;
        self.normalize_associated_qualifier(site, subject)
    }

    pub(super) fn written_qualifier(&mut self, site: Site, ty: Site) -> Result<Term> {
        let subject = self.annotation(ty)?;
        self.normalize_associated_qualifier(site, subject)
    }

    fn normalize_associated_qualifier(&mut self, site: Site, subject: Term) -> Result<Term> {
        let Some(ty) = self.scratch.terms.root(subject).concrete() else {
            return Ok(subject);
        };
        let types = &self.checker.typed.types;
        if self.checker.for_lowir
            && matches!(types.get(ty), Shape::Projection(..))
            && !types.has_regions(ty)
            && self
                .checker
                .closed_trait(self.checker.projection_goal(ty).1)
        {
            // Projection types carry a conservative parameter flag. The
            // qualifier can use the selected head when its inputs are closed.
            return self
                .checker
                .normalize_projected_storage(site, ty)
                .map(Into::into);
        }
        if types.contains_projection(ty) && !types.has_parameters(ty) {
            return self.normalize_required_type(site, ty).map(Into::into);
        }
        Ok(subject)
    }

    pub(super) fn associated_variant(
        &mut self,
        path: Site,
        namespace: Namespace,
    ) -> Result<Option<(Term, DefId)>> {
        let owner = match namespace {
            Namespace::Type => self
                .checker
                .associated_types
                .get(&path)
                .map(|&(owner, _)| owner),
            _ => self.checker.associated_values.get(&path).copied(),
        };
        match owner.map(|owner| (owner, self.checker.graph.def(owner).kind)) {
            Some((owner, Kind::SelfType)) => self.self_variant(path, owner, namespace),
            Some((owner, Kind::Alias)) => self.alias_variant(path, owner, namespace),
            _ => Ok(None),
        }
    }

    fn alias_variant(
        &mut self,
        site: Site,
        owner: DefId,
        namespace: Namespace,
    ) -> Result<Option<(Term, DefId)>> {
        let Syntax::Path(_, segments) = self.checker.syntax(site) else {
            return Ok(None);
        };
        let mut segments = self.checker.children(site, segments).rev();
        let (Some(variant), Some(_)) = (segments.next(), segments.next()) else {
            return Ok(None);
        };
        self.check_associated_qualifiers(segments)?;
        let subject = self.alias_associated_subject(site, owner)?;
        let selected = self
            .method_name(variant)
            .map(|name| self.variant_def(site, subject, name, namespace))
            .transpose()?
            .flatten();
        if selected.is_some() {
            self.reject_alias_variant_arguments(variant)?;
        }
        Ok(selected.map(|def| (subject, def)))
    }

    /// The alias segment of `Alias::<A>::Variant` carries the enum's
    /// arguments; the variant segment takes none.
    fn reject_alias_variant_arguments(&self, variant: Site) -> Result<()> {
        if let Syntax::Applied(_, arguments, _, _) = self.checker.syntax(variant)
            && self.checker.children(variant, arguments).len() != 0
        {
            return Err(self.checker.error(
                variant,
                "qualified variant does not accept generic arguments",
            ));
        }
        Ok(())
    }

    pub(super) fn self_variant(
        &mut self,
        site: Site,
        owner: DefId,
        namespace: Namespace,
    ) -> Result<Option<(Term, DefId)>> {
        let Syntax::Path(_, segments) = self.checker.syntax(site) else {
            return Ok(None);
        };
        let mut segments = self.checker.children(site, segments).rev();
        let (Some(variant), Some(prefix)) = (segments.next(), segments.next()) else {
            return Ok(None);
        };
        self.checker.check_self_arguments(prefix)?;
        self.check_associated_qualifiers(segments)?;
        let Some(target) = self.checker.typed.definitions[owner.index()] else {
            return Ok(None);
        };
        let subject = Term::from(target);
        Ok(self
            .method_name(variant)
            .map(|name| self.variant_def(site, subject, name, namespace))
            .transpose()?
            .flatten()
            .map(|def| (subject, def)))
    }

    pub(super) fn optional_environment_value(&mut self, site: Site, place: bool) -> Result<Value> {
        let def = self.checker.references[&site];
        let (template, _) = self.checker.typed.aggregates.constructors[&def];
        let option = self.optional_environment_type(template);
        self.selected_variant(site, option.into(), def, place)
    }

    fn optional_environment_type(&mut self, template: TypeId) -> TypeId {
        let types = &mut self.checker.typed.types;
        let Shape::Aggregate(owner, nominal, regions, _) = types.get(template) else {
            unreachable!();
        };
        let text = types.intern(Shape::Reference(false, Region::Static, Primitive::Str.ty()));
        let args = types
            .arguments
            .intern(&[super::super::declarations::generics::Argument::Type(
                text.into(),
            )]);
        types.intern(Shape::Aggregate(owner, nominal, regions, args))
    }

    pub(super) fn selected_variant(
        &mut self,
        site: Site,
        owner: Term,
        def: DefId,
        place: bool,
    ) -> Result<Value> {
        self.checker.references.insert(site, def);
        if self.const_query {
            let context = self.scratch.terms.root(owner).concrete();
            self.checker.require_const_constructor(def, site, context)?;
        }
        if !self.checker.flow.regions {
            return self.path(site, None, place, true);
        }
        self.check_constructor_value(site, def)?;
        self.record_unit_constructor(site, def);
        let term = self.selected_constructor(site, def, owner)?;
        if self.checker.requests.bodies {
            self.checker
                .typed
                .links
                .push((site, NodeLink::Binding(def)));
        }
        Ok(Value {
            term,
            diverges: false,
        })
    }

    pub(super) fn record_unit_constructor(&mut self, site: Site, def: DefId) {
        if self.checker.listing.types
            && matches!(
                self.checker.graph.def(def).kind,
                Kind::Constructor | Kind::Variant
            )
            && let Some(&(_, variant)) = self.checker.typed.aggregates.constructors.get(&def)
            && matches!(
                self.checker.typed.aggregates.variants[variant as usize].form,
                crate::syntax::items::Shape::Unit
            )
        {
            self.scratch.operations.push((
                site,
                PendingOp::Known(Operation::Aggregate(AggregateOp::Constructor(variant))),
            ));
        }
    }

    pub(super) fn check_constructor_value(&self, site: Site, def: DefId) -> Result<()> {
        let graph = self.checker.graph;
        if matches!(
            graph.def(def).kind,
            crate::names::Kind::Constructor | crate::names::Kind::Variant
        ) && graph.foreign_non_exhaustive(def)
        {
            Err(self
                .checker
                .error(site, "foreign non-exhaustive constructor is private"))
        } else {
            Ok(())
        }
    }

    pub(super) fn check_privacy(&mut self, site: Site, ty: TypeId) -> Result<()> {
        if !self.checker.status.private_nominal {
            return Ok(());
        }
        let typed = &self.checker.typed;
        let graph = self.checker.graph;
        let module = self.module;
        let visited = &mut self.checker.accessible_types;
        let work = &mut self.scratch.privacy;
        work.push(ty);
        while let Some(ty) = work.pop() {
            if !visited.insert((module, ty)) {
                continue;
            }
            match typed.types.get(ty) {
                Shape::Aggregate(def, _, _, _) => {
                    if !graph.allows(graph.def(def).access, module) {
                        return Err(graph
                            .type_diagnostic(site, "semantic type or associated item is private"));
                    }
                }
                Shape::Tuple(list) => work.extend_from_slice(typed.types.lists.get(list)),
                Shape::Array(child, _)
                | Shape::Slice(child)
                | Shape::Pointer(_, child)
                | Shape::Reference(_, _, child)
                | Shape::Item(_, child, ..) => work.push(child),
                Shape::Function {
                    parameters, result, ..
                } => {
                    work.push(result);
                    work.extend_from_slice(typed.types.lists.get(parameters));
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub(super) fn owner_module(checker: &Checker<'_>, def: DefId) -> ModuleId {
        checker.graph.scope(checker.graph.def(def).scope).module
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn record_private_nominals(&mut self) {
        self.status.private_nominal = self.typed.types.shapes.iter().any(|&shape| match shape {
            Shape::Aggregate(def, _, _, _) => self
                .graph
                .def(def)
                .access
                .0
                .is_some_and(|module| module != ROOT),
            _ => false,
        });
    }
}

fn is_index_sequence(shape: Option<Shape<Term>>) -> bool {
    matches!(
        shape,
        Some(Shape::Array(..) | Shape::DependentArray(..) | Shape::Slice(_))
    )
}
