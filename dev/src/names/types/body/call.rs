mod argument_coercion;
mod async_closure;
use super::*;
use crate::names::external::CallTrait;
use crate::names::external::MemoryOp;
use declarations::generics::Argument;
use methods::ReceiverInspection;
mod assumed;
mod atomic;
mod memory;
mod operators;
mod output;
pub(super) use assumed::BoundCallWork;
pub(super) use operators::{PlaceCall, PlaceDemand};

#[derive(Clone, Copy)]
pub(super) struct CallTemplate {
    item: Term,
    owner: DefId,
    parameters: store::List,
    arguments: store::List,
}

#[derive(Clone, Copy)]
enum ReferenceSelf {
    Other,
    Opened,
    Inferred,
    BorrowedInferred,
}

#[derive(Default)]
struct CalleeAdjustment {
    borrow: Option<Term>,
    dereferences: u32,
    demand: CalleeDemand,
    opened: Option<assumed::Opening>,
    operands: Option<Box<[Value]>>,
    deref_chain: super::CallDerefChain,
}

#[derive(Default)]
enum CalleeDemand {
    #[default]
    None,
    DereferencedItem(Term),
    Bound(TypeId),
    Closure(Term),
}

impl CalleeDemand {
    fn dereferenced_item(&self) -> Option<Term> {
        match *self {
            Self::DereferencedItem(item) => Some(item),
            _ => None,
        }
    }
}

struct ArgumentContext {
    trait_inputs: TraitCallInputs,
    projected_signature: bool,
    constructor_operand: bool,
    opaque_argument: Option<ReborrowTarget>,
    bound_receiver: bool,
    defer_reborrow: bool,
    defer_argument_borrows: bool,
    defer_operand_borrow: bool,
    later_borrows: LaterBorrows,
    open_const_context: bool,
    contextual_reference: bool,
    closure_input: Option<ClosureArgument>,
    captured_receiver: Option<(Term, Site)>,
    inferred_receiver: Option<(Site, Term)>,
    captured_inherent: bool,
    counted_memory: bool,
    template: Option<CallTemplate>,
    retained_borrows: Option<ArgumentBorrows>,
    parent_borrows: bool,
    object_arguments: usize,
    unsizing_result: Option<(Term, Term)>,
    indirect_signature: Option<Term>,
}

#[derive(Default)]
pub(super) struct ObjectArguments {
    in_call: Vec<ArgumentCoercion>,
    deferred: Vec<(ArgumentCoercion, bool)>,
}

#[derive(Clone, Copy)]
struct ArgumentCoercion {
    callee: Site,
    site: Site,
    index: usize,
    actual: Term,
    expected: Term,
    reborrow: ReborrowTarget,
    bound_input: bool,
    shared_result: bool,
}

#[derive(Clone, Copy)]
enum ClosureArgument {
    Local(ClosureId),
    Shared(ClosureId, u32),
}

#[derive(Default)]
pub(super) struct ArgumentBorrows {
    pub(super) first: Option<NonZeroU32>,
    last: Option<NonZeroU32>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TraitCallInputs {
    None,
    Ordinary,
    SharedResult { by_value_receiver: bool },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LaterBorrows {
    Unchecked,
    Ordinary,
    Deferred,
}

struct CallInputPlan {
    receiver: Option<methods::SelectedReceiver>,
    signature: Term,
    parameters: store::List,
    result: Term,
    variadic: bool,
    callable: Option<Term>,
    operand: (Term, Option<Shape<Term>>),
    argument_count: usize,
    fixed_count: usize,
    offset: usize,
    hint: Option<Term>,
    constructor: bool,
    constructor_operand: bool,
    scoped_opaque: bool,
    opaque_argument: Option<ReborrowTarget>,
    has_opaque_borrow: bool,
    has_trait_context: bool,
    bound_call: bool,
    reborrow_bound_receiver: bool,
    reference_self: ReferenceSelf,
    settle_after_self: Option<Term>,
    relates_operand_lifetimes: bool,
    borrowed_result_inputs: usize,
    defer_constructor_borrows: bool,
    captured_inherent: bool,
    call_template: Option<CallTemplate>,
    closure_input: Option<ClosureArgument>,
    unsize_result: bool,
    indirect: bool,
}

struct CheckedCallInputs {
    diverges: bool,
    call_terms: Option<Vec<(Site, Term)>>,
    trait_inputs: Option<NonZeroU32>,
    retain_result_arguments: bool,
    compound_borrows: bool,
    parent_arguments: Option<bool>,
    argument_context: ArgumentContext,
}
impl Body<'_, '_> {
    pub(super) fn call(
        &mut self,
        site: Site,
        callee: Site,
        arguments: Children,
        hint: Option<Term>,
        reachable: bool,
    ) -> Result<Value> {
        let callee_source = self.transparent(callee);
        if self.scratch.trait_work.header_receiver_signature.is_none()
            || !matches!(
                self.checker.syntax(callee_source),
                Syntax::Qualified(_, Some(_), _)
            )
        {
            self.prepare_trait_assumptions()?;
        }
        let previous = self.direct_callee.replace(callee_source);
        let place_scope = self.checker.for_lowir
            && self.checker.graph.has_source_sysroot()
            && self
                .checker
                .graph
                .role(crate::names::source_bindings::Role::Deref)
                .is_some();
        let place_scope = place_scope.then(|| self.begin_place_demand(callee, false));
        let previous_hint = if self.checker.inspect_semantics || self.checker.for_lowir {
            std::mem::replace(&mut self.constructor_hint, hint.map(|ty| (site, ty)))
        } else {
            None
        };
        let callee = if self.checker.for_lowir
            && let Some(closure) = self.closure_expression(callee_source)
        {
            self.direct_closure_callee(callee, closure, arguments, reachable)
        } else {
            self.expression_in_context(
                callee,
                None,
                reachable,
                self.closure_lexical.is_some() || place_scope.is_some(),
            )
        };
        self.constructor_hint = previous_hint;
        self.direct_callee = previous;
        let callee = callee?;
        if self.shape(callee.term).1.is_none() && self.checker.has_trait_predicates() {
            self.advance_callable_traits()?;
        }
        self.publish_invocation_projections(site, callee_source);
        self.call_value(
            site,
            callee_source,
            callee,
            arguments,
            (hint, reachable),
            (None, place_scope),
        )
    }

    pub(super) fn call_value(
        &mut self,
        site: Site,
        callee_source: Site,
        callee: Value,
        arguments: Children,
        (hint, reachable): (Option<Term>, bool),
        (dot, place_scope): (
            Option<(
                methods::SelectedReceiver,
                Option<Term>,
                std::ops::Range<u32>,
            )>,
            Option<(usize, usize)>,
        ),
    ) -> Result<Value> {
        let (receiver, constructor_input, deref_steps) = dot
            .map_or((None, None, 0..0), |(receiver, constructor, steps)| {
                (Some(receiver), constructor, steps)
            });
        let tracked = self.item_call_binding(callee_source, callee.term);
        let bound_call = self.inspects_bound_call(callee.term);
        let reborrow_bound_receiver =
            bound_call && receiver.is_some_and(|r| r.dereferences != 0 && r.borrow.is_some());
        let (mut signature, mut shape) = self.shape(callee.term);
        let (reference_self, inferred_capture) =
            self.inspect_path_call(receiver.is_none(), (signature, shape), hint, bound_call);
        let borrowed_inferred_self = matches!(reference_self, ReferenceSelf::BorrowedInferred);
        let reference_self_path = matches!(reference_self, ReferenceSelf::Opened);
        let template = self
            .checker
            .for_regions
            .then(|| self.scratch.template_signatures.get(&signature).copied())
            .flatten();
        let original_operand = signature;
        let lookup_borrow =
            receiver.filter(|receiver| receiver.inspection.retains_inherent_lookup());
        (signature, shape) =
            self.prepare_dot_call(site, signature, shape, receiver, reborrow_bound_receiver)?;
        let callable = matches!(shape, Some(Shape::Item(..))).then_some(signature);
        let borrowed_result_inputs = self.borrowed_pointer_result_inputs(signature, shape);
        let deferred_pointer = borrowed_result_inputs > 1;
        let captured_inherent = self.inspects_captured_inherent_call(shape);
        let relates_operand_lifetimes =
            receiver.is_none() && self.call_relates_operand_lifetimes(shape);
        let constructor = self.call_has_constructor_context(callee_source);
        let has_trait_context = self.call_has_trait_context(shape);
        let constructor_operand =
            constructor && self.call_operand == Some(CallOperand::ContextualInput(site));
        let defer_constructor_borrows = constructor_operand
            && matches!(shape, Some(Shape::Item(_, _, store::List::EMPTY, regions))
                if regions != store::List::EMPTY);
        let call_template = self.call_template(callable, shape, template, has_trait_context);
        let scoped_opaque = matches!(shape, Some(Shape::Item(def, ..)) if self.inspects_callable_opaque_return(def));
        let (operand, adjustment) = self.select_call_operand(
            site,
            callee.term,
            (signature, shape),
            (arguments, reachable && !callee.diverges),
            place_scope,
        )?;
        let (
            (signature, parameters, result, variadic),
            (projected, settle_after_self, default_opaque_receiver, opaque_dispatch),
        ) = self.prepare_call_signature(
            (site, callee_source),
            (callee.term, original_operand, template),
            (operand, &adjustment, callable),
            (receiver, lookup_borrow, constructor_input),
            (bound_call, reborrow_bound_receiver, reference_self_path),
        )?;
        let async_call = self.async_closure_result(operand, adjustment.borrow, result);
        let result = async_call.unwrap_or(result);
        let offset = usize::from(receiver.is_some());
        let (argument_count, fixed_count) =
            self.check_call_arity(site, signature, parameters, arguments, offset, variadic)?;
        let hint = hint.filter(|_| !projected);
        let closure_input = self.closure_argument_context(operand.1);
        let (late_result, unsize_result) =
            self.defer_call_result_hint(site, result, hint, closure_input.is_some())?;
        let argument_dispatch = hint
            .filter(|_| argument_count != 0)
            .and_then(|hint| self.take_operand_dispatch(callee_source, result, hint));
        let projection_hint = argument_dispatch.is_none()
            && self.defer_projected_result_hint((site, callee_source), result, hint);
        self.apply_call_result_context(
            site,
            callee_source,
            callable,
            result,
            hint.filter(|_| argument_dispatch.is_none() && !late_result && !projection_hint),
            constructor,
        )?;
        if let Some(capture) = inferred_capture.zip(callable) {
            self.retain_call_capture(site, arguments, capture)?;
        }
        let indirect_start = (callable.is_none() && self.checker.generics.has_nominal_traits())
            .then(|| self.start_indirect_call(site, result))
            .transpose()?;
        let opaque_argument = self.opaque_call_argument(constructor, hint, result);
        let opaque_borrow = receiver
            .filter(|r| r.inspection == ReceiverInspection::OpaqueCapture)
            .map(|r| (r, self.scratch.method_calls.len()));
        let constructor =
            constructor && self.record_constructor_call(site, callee_source, callable);
        let returned_field = self.begin_returned_field(callable, operand.1);
        let call_coercions = self.scratch.call_coercions.len();
        if let Some(receiver) = receiver {
            self.expect_method_receiver(site, receiver, callable.unwrap(), signature, parameters)?;
        }
        let CheckedCallInputs {
            diverges,
            call_terms,
            trait_inputs,
            retain_result_arguments,
            compound_borrows,
            parent_arguments,
            mut argument_context,
        } = self.check_call_inputs(
            (site, callee_source),
            (arguments, reachable),
            (callee.diverges, tracked.is_some()),
            &adjustment,
            CallInputPlan {
                receiver,
                signature,
                parameters,
                result,
                variadic,
                callable,
                operand,
                argument_count,
                fixed_count,
                offset,
                hint,
                constructor,
                constructor_operand,
                scoped_opaque,
                opaque_argument,
                has_opaque_borrow: opaque_borrow.is_some(),
                has_trait_context,
                bound_call,
                reborrow_bound_receiver,
                reference_self,
                settle_after_self,
                relates_operand_lifetimes,
                borrowed_result_inputs,
                defer_constructor_borrows,
                captured_inherent,
                call_template,
                closure_input,
                unsize_result,
                indirect: indirect_start.is_some(),
            },
        )?;
        self.apply_late_call_result_context(
            (site, callee_source),
            (callable, result),
            hint.filter(|_| late_result && argument_dispatch.is_none() && !projection_hint),
            (unsize_result, constructor),
        )?;
        self.retain_call_arguments(site, tracked.zip(call_terms), closure_input, result);
        let executes = reachable && !diverges;
        let borrows = self.finish_argument_borrows(
            callee_source,
            parent_arguments,
            &mut argument_context,
            executes,
        )?;
        if let Some((receiver, index)) = opaque_borrow {
            self.remember_opaque_receiver_borrow(site, result, receiver, index, borrows);
        }
        self.finish_call_constraints(call_coercions, indirect_start, executes)?;
        self.finish_call_argument_context(
            (site, callee_source),
            (trait_inputs, operand.1, argument_count + offset),
            (callable, result, hint, constructor),
            argument_dispatch,
        )?;
        self.settle_call_receiver(
            (site, callee_source),
            (signature, parameters, result),
            (callable, receiver),
            (constructor, returned_field),
        )?;
        if default_opaque_receiver {
            self.finish_default_opaque_receiver(callee_source, callable.unwrap(), result)?;
        }
        let (signature, result) = self.finish_call_result(
            (site, callee_source),
            callable,
            (signature, result),
            hint,
            (projected, borrowed_inferred_self),
            (opaque_dispatch, borrows.filter(|_| compound_borrows)),
        )?;
        if projection_hint {
            self.apply_late_call_result_context(
                (site, callee_source),
                (callable, result),
                hint,
                (unsize_result, constructor),
            )?;
        }
        self.retain_call_signature(
            site,
            signature,
            reference_self_path,
            argument_context.contextual_reference
                && !constructor_operand
                && !matches!(reference_self, ReferenceSelf::Inferred),
        )?;
        if receiver.is_some_and(|r| r.inspection == ReceiverInspection::OpaqueBodyCall) {
            self.remember_opaque_body_call(callee_source, callable.unwrap(), signature, borrows);
        }
        let (adjustment, callable) =
            self.async_closure_dependencies(adjustment, callable, result, async_call.is_some());
        self.record_call(
            (site, callee_source),
            signature,
            adjustment,
            callable,
            (executes, deferred_pointer, deref_steps),
            (
                borrows,
                scoped_opaque.then_some((callee_source, result)),
                retain_result_arguments.then_some(result),
            ),
        )?;
        Ok(Value {
            term: result,
            diverges: diverges || self.is_never(result),
        })
    }

    fn prepare_call_signature(
        &mut self,
        (site, callee_source): (Site, Site),
        (callee, original_operand, template): (Term, Term, Option<TypeId>),
        (operand, adjustment, callable): (
            (Term, Option<Shape<Term>>),
            &CalleeAdjustment,
            Option<Term>,
        ),
        (receiver, lookup_borrow, constructor_input): (
            Option<methods::SelectedReceiver>,
            Option<methods::SelectedReceiver>,
            Option<Term>,
        ),
        (bound_call, reborrow_bound_receiver, reference_self_path): (bool, bool, bool),
    ) -> Result<(
        (Term, store::List, Term, bool),
        (
            bool,
            Option<Term>,
            bool,
            Option<super::traits::OpaqueDispatch>,
        ),
    )> {
        let ((signature, shape), projected) = self.open_call_signature(
            site,
            operand,
            (callee_source, original_operand),
            template,
            (
                reborrow_bound_receiver,
                adjustment.demand.dereferenced_item(),
                adjustment.opened.is_some(),
            ),
            receiver,
        )?;
        self.publish_opened_callable(site, callable, signature, bound_call)?;
        if let Some(receiver) = lookup_borrow {
            self.retain_inherent_receiver(site, signature, receiver, constructor_input)?;
        }
        let (parameters, result, unsafe_, variadic) =
            self.checked_call_signature(site, signature, shape)?;
        if matches!(shape, Some(Shape::Function { abi, .. }) if abi.is_ffi_unwind()) {
            // Even in the abort profile a foreign exception can leave
            // this expression before the enclosing frame terminates it.
            self.scratch.transfer_seen = true;
            if self.propagates_unwind {
                self.check_ffi_unwind_call(site, callable)?;
            }
        }
        let settle_after_self =
            self.prepare_trait_path_call(callee_source, callable, reference_self_path)?;
        let default_opaque_receiver = receiver.is_some_and(|receiver| {
            matches!(receiver.inspection, ReceiverInspection::OpaqueDefault(_))
        });
        let opaque_dispatch = (!default_opaque_receiver)
            .then(|| self.opaque_call_dispatch(callee_source, callable))
            .flatten();
        let feature_call = self.checker.typed.target_features.is_some()
            && self.check_call_target_features(site, callee, unsafe_)?;
        if unsafe_ && !feature_call {
            self.check_call_safety(site, callable)?;
        }
        if bound_call {
            self.retain_universal_aliases(site);
        }
        Ok((
            (signature, parameters, result, variadic),
            (
                projected,
                settle_after_self,
                default_opaque_receiver,
                opaque_dispatch,
            ),
        ))
    }

    fn check_call_inputs(
        &mut self,
        (site, callee_source): (Site, Site),
        (arguments, reachable): (Children, bool),
        (mut diverges, track_terms): (bool, bool),
        adjustment: &CalleeAdjustment,
        plan: CallInputPlan,
    ) -> Result<CheckedCallInputs> {
        let CallInputPlan {
            receiver,
            signature,
            parameters,
            result,
            variadic,
            callable,
            operand,
            argument_count,
            fixed_count,
            offset,
            hint,
            constructor,
            constructor_operand,
            scoped_opaque,
            opaque_argument,
            has_opaque_borrow,
            has_trait_context,
            bound_call,
            reborrow_bound_receiver,
            reference_self,
            settle_after_self,
            relates_operand_lifetimes,
            borrowed_result_inputs,
            defer_constructor_borrows,
            captured_inherent,
            call_template,
            closure_input,
            unsize_result,
            indirect,
        } = plan;
        let borrowed_inferred_self = matches!(reference_self, ReferenceSelf::BorrowedInferred);
        let reference_self_path = matches!(reference_self, ReferenceSelf::Opened);
        let deferred_pointer = borrowed_result_inputs > 1;
        let file = self.checker.graph.modules.file(site.file);
        let args = file
            .arena
            .children(arguments)
            .filter(|&arg| file.configuration.is_active(arg));
        let mut call_terms = track_terms.then(|| Vec::with_capacity(argument_count));
        let mut trait_inputs = None;
        let (retain_result_arguments, compound_borrows) = self.call_result_borrows(
            site,
            callee_source,
            result,
            scoped_opaque || receiver.is_some(),
        );
        let parent_arguments = self.begin_parent_opaque_arguments(callee_source);
        let counted_memory = self.counted_memory_call(operand.1);
        let retain_borrows = has_opaque_borrow
            || adjustment.opened.is_some()
            || scoped_opaque
            || receiver.is_some_and(|r| r.inspection == ReceiverInspection::OpaqueBodyCall)
            || retain_result_arguments
            || compound_borrows
            || self
                .scratch
                .local_projections
                .captured_signature_calls
                .as_ref()
                .is_some_and(|calls| calls.sites.contains_key(&callee_source));
        let mut argument_context = ArgumentContext {
            trait_inputs: self.trait_call_inputs(has_trait_context, operand.1),
            projected_signature: self.checker.inspect_traits
                && matches!(operand.1,
                Some(Shape::Item(def, _, _, regions)) if regions != store::List::EMPTY
                    && self.checker.has_projected_signature(def)),
            constructor_operand,
            opaque_argument,
            bound_receiver: reborrow_bound_receiver,
            defer_reborrow: receiver.is_none()
                && self.defer_call_reborrows(
                    bound_call || reference_self_path,
                    has_trait_context,
                    callable,
                ),
            defer_argument_borrows: retain_borrows
                || parent_arguments.is_some()
                || receiver.is_none()
                    && (relates_operand_lifetimes
                        && self.call_retains_normalized_family_result(operand.1)
                        || self.defer_result_operand_borrows(
                            (hint, result),
                            callee_source,
                            operand,
                        )),
            defer_operand_borrow: borrowed_inferred_self
                || deferred_pointer
                || relates_operand_lifetimes
                || self.checker.inspect_traits && borrowed_result_inputs != 0
                || defer_constructor_borrows,
            later_borrows: LaterBorrows::Unchecked,
            open_const_context: has_trait_context && self.has_competing_const_bound(callee_source),
            contextual_reference: false,
            closure_input,
            captured_receiver: receiver
                .and_then(|receiver| self.inferred_captured_receiver(site, receiver)),
            inferred_receiver: callable
                .filter(|_| borrowed_inferred_self)
                .map(|item| (site, item)),
            captured_inherent,
            counted_memory: counted_memory.is_some(),
            template: call_template,
            retained_borrows: retain_borrows.then(ArgumentBorrows::default),
            parent_borrows: parent_arguments.is_some(),
            object_arguments: self
                .scratch
                .object_arguments
                .as_ref()
                .map_or(0, |args| args.in_call.len()),
            unsizing_result: hint
                .filter(|_| unsize_result)
                .map(|target| (result, target)),
            indirect_signature: callable.is_none().then_some(operand.0),
        };
        let mut preview = call_template.is_some() && signature.concrete().is_none();
        for (index, arg) in args.enumerate() {
            let arg = site.child(arg);
            if preview
                && index + 1 < argument_count
                && self.closure_expression(self.reborrow_source(arg)).is_some()
            {
                preview = false;
                let later = file
                    .arena
                    .children(arguments)
                    .filter(|&arg| file.configuration.is_active(arg))
                    .zip(offset..fixed_count)
                    .skip(index + 1);
                for (later, position) in later {
                    self.infer_callback_context(
                        site.child(later),
                        signature,
                        parameters,
                        position,
                    )?;
                }
            }
            if variadic && index + offset >= fixed_count {
                let value = self.variadic_argument(arg, reachable && !diverges)?;
                diverges |= value.diverges;
                if let Some(terms) = &mut call_terms {
                    terms.push((arg, value.term));
                }
                continue;
            }
            let parameter = self.scratch.terms.list_child(
                &self.checker.typed.types,
                signature,
                parameters,
                index + offset,
            );
            let value = self.infer_call_argument(
                (callee_source, arg),
                parameter,
                index + offset,
                (
                    reachable && !diverges,
                    adjustment.operands.as_deref().map(|values| values[index]),
                ),
                &mut argument_context,
            )?;
            if index + 1 < argument_count
                && !constructor
                && !has_trait_context
                && !relates_operand_lifetimes
            {
                self.defer_later_call_borrows(value.term, operand.1, &mut argument_context);
            }
            if index == 0 {
                self.first_call_argument(
                    (callee_source, arg),
                    (value.term, parameter),
                    (operand.1, callable, signature),
                    (reference_self, settle_after_self, has_trait_context),
                )?;
            }
            trait_inputs = self.retain_checked_call_input(
                (site, arg),
                (parameter, value),
                (indirect, has_trait_context || constructor),
                (call_template, index + offset),
                trait_inputs,
            )?;
            diverges |= value.diverges;
            if let Some(terms) = &mut call_terms {
                terms.push((arg, value.term));
            }
        }
        self.check_atomic_order(site, receiver.is_some(), operand.1, arguments)?;
        if let Some(op) = counted_memory {
            self.record_null_arguments(site, op, signature, arguments);
        }
        self.check_simd_immediate(site, operand.1, arguments)?;
        Ok(CheckedCallInputs {
            diverges,
            call_terms,
            trait_inputs,
            retain_result_arguments,
            compound_borrows,
            parent_arguments,
            argument_context,
        })
    }

    // A later &mut local fixes an invariant referent before the callback
    // body needs it. Read only the existing type here. Evaluate arguments
    // and form loans in their source order.
    fn infer_callback_context(
        &mut self,
        source: Site,
        signature: Term,
        parameters: store::List,
        position: usize,
    ) -> Result<()> {
        if let Syntax::Unary(UnaryOp::BorrowMut, local) = self.checker.syntax(source)
            && let Some(def) = self.checker.references.get(&source.child(local))
            && let Some(&actual) = self.scratch.locals.get(def)
            && self.shape(actual).1.is_some()
        {
            let input = self.scratch.terms.list_child(
                &self.checker.typed.types,
                signature,
                parameters,
                position,
            );
            if let Some(Shape::Reference(true, _, ty)) = self.shape(input).1
                && self.is_open_call_type_argument(ty)
            {
                self.unify(ty, actual, source)?;
            }
        }
        Ok(())
    }

    fn retain_checked_call_input(
        &mut self,
        (call, arg): (Site, Site),
        (parameter, value): (Term, Value),
        (indirect, retain_trait_inputs): (bool, bool),
        (template, position): (Option<CallTemplate>, usize),
        inputs: Option<NonZeroU32>,
    ) -> Result<Option<NonZeroU32>> {
        if indirect && let Some(parameter) = parameter.concrete() {
            let source = if value.diverges {
                call
            } else {
                self.constructor_operand_path(arg).unwrap_or(arg)
            };
            self.stage_nominal_type_contracts(source, parameter)?;
        }
        if self.checker.for_lowir && (retain_trait_inputs || self.object_call_input(parameter)) {
            let source_parameter = template
                .and_then(|template| self.call_argument_source(template, position))
                .unwrap_or(parameter);
            return Ok(self.record_trait_call_input(arg, source_parameter, value.term, inputs));
        }
        Ok(inputs)
    }

    fn check_simd_immediate(
        &self,
        site: Site,
        callee: Option<Shape<Term>>,
        arguments: Children,
    ) -> Result<()> {
        let Some(Shape::Item(def, ..)) = callee else {
            return Ok(());
        };
        let Some(position) = self
            .checker
            .graph
            .source_intrinsic(def)
            .and_then(|op| op.simd_immediate())
        else {
            return Ok(());
        };
        let argument = self
            .checker
            .children(site, arguments)
            .nth(position)
            .unwrap();
        let index = self.transparent(argument);
        let constant = match self.checker.syntax(index) {
            Syntax::Literal(_) | Syntax::Block(BlockFlavor::Const, ..) => true,
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..) => {
                self.checker.references.get(&index).is_some_and(|&def| {
                    let def = self.checker.graph.def(def);
                    def.namespace == Namespace::Value
                        && matches!(def.kind, Kind::Const | Kind::Generic)
                }) || self.checker.associated_values.contains_key(&index)
            }
            _ => false,
        };
        if !constant {
            let message = if position == 2 {
                "SIMD shuffle indices must be a constant operand"
            } else {
                "SIMD lane index must be a constant operand"
            };
            return Err(self.checker.error(index, message));
        }
        Ok(())
    }

    fn closure_argument_context(&self, shape: Option<Shape<Term>>) -> Option<ClosureArgument> {
        self.late_closure_argument_owner(shape)
            .map(ClosureArgument::Local)
            .or_else(|| {
                self.shared_closure_argument_owner(shape)
                    .map(|id| ClosureArgument::Shared(id, self.shared_input_count()))
            })
    }

    fn retain_call_arguments(
        &mut self,
        site: Site,
        tracked: Option<(DefId, Vec<(Site, Term)>)>,
        closure_input: Option<ClosureArgument>,
        result: Term,
    ) {
        if let Some(ClosureArgument::Shared(closure, previous)) = closure_input {
            self.retain_shared_result_inputs(closure, previous, result);
        }
        if let Some((def, terms)) = tracked {
            self.remember_item_call(def, site, &terms);
        }
    }

    fn finish_argument_borrows(
        &mut self,
        source: Site,
        parent: Option<bool>,
        arguments: &mut ArgumentContext,
        executes: bool,
    ) -> Result<Option<NonZeroU32>> {
        self.finish_object_inputs(arguments, executes)?;
        self.finish_parent_opaque_arguments(parent);
        let first = arguments
            .retained_borrows
            .as_ref()
            .and_then(|borrows| borrows.first);
        if let Some(call) = self
            .scratch
            .local_projections
            .captured_signature_calls
            .as_mut()
            .and_then(|calls| calls.sites.get_mut(&source))
        {
            call.argument_borrows = first;
        }
        Ok(first)
    }

    fn finish_object_inputs(
        &mut self,
        arguments: &mut ArgumentContext,
        executes: bool,
    ) -> Result<()> {
        let Some(work) = &self.scratch.object_arguments else {
            return Ok(());
        };
        let first = arguments.object_arguments;
        let end = work.in_call.len();
        for index in first..end {
            let argument = self.scratch.object_arguments.as_ref().unwrap().in_call[index];
            let ready = self
                .scratch
                .terms
                .finish_known(&mut self.checker.typed.types, argument.expected)
                .map_err(|failure| self.checker.error(argument.site, failure.message()))?;
            if !arguments.parent_borrows
                && arguments.retained_borrows.is_none()
                && (ready.is_none() || self.object_argument_source_pending(argument)?)
            {
                self.scratch
                    .object_arguments
                    .as_mut()
                    .unwrap()
                    .deferred
                    .push((argument, executes));
            } else {
                if ready.is_none() {
                    self.finish_term(argument.expected)?;
                }
                self.finish_argument_coercion(
                    argument,
                    (
                        arguments.retained_borrows.as_mut(),
                        arguments.parent_borrows,
                    ),
                    None,
                )?;
            }
        }
        self.scratch
            .object_arguments
            .as_mut()
            .unwrap()
            .in_call
            .truncate(first);
        Ok(())
    }

    pub(super) fn finish_deferred_object_arguments(&mut self) -> Result<()> {
        let Some(mut work) = self.scratch.object_arguments.take() else {
            return Ok(());
        };
        for (argument, executes) in work.deferred.drain(..) {
            self.finish_term(argument.expected)?;
            let start = self.scratch.call_coercions.len();
            self.finish_argument_coercion(argument, (None, false), None)?;
            self.finish_call_coercions(start, executes);
        }
        if work.in_call.capacity() <= 256 && work.deferred.capacity() <= 256 {
            self.scratch.object_arguments = Some(work);
        }
        Ok(())
    }

    fn finish_call_argument_context(
        &mut self,
        (site, source): (Site, Site),
        (trait_inputs, operand, arity): (Option<NonZeroU32>, Option<Shape<Term>>, usize),
        (callable, result, hint, constructor): (Option<Term>, Term, Option<Term>, bool),
        dispatch: Option<super::traits::Obligation>,
    ) -> Result<()> {
        self.scratch.trait_work.finish_call_inputs(
            source,
            constructor.then_some(site),
            trait_inputs,
        );
        self.record_quantified_call_inputs(site, source, operand, arity);
        if let Some(dispatch) = dispatch {
            self.settle_operand_dispatch(dispatch, result)?;
            self.apply_call_result_context(site, source, callable, result, hint, constructor)?;
        }
        Ok(())
    }

    fn settle_call_receiver(
        &mut self,
        (site, source): (Site, Site),
        (signature, parameters, result): (Term, store::List, Term),
        (callable, receiver): (Option<Term>, Option<methods::SelectedReceiver>),
        (constructor, returned_field): (bool, Option<super::projections::ReturnedFieldStart>),
    ) -> Result<()> {
        self.retain_direct_nominal_inputs(
            site,
            (signature, parameters, result),
            callable.filter(|_| !constructor),
            returned_field,
        );
        self.settle_projected_call(site, source, (receiver, callable), signature)?;
        if let Some(receiver) =
            receiver.filter(|r| r.inspection == ReceiverInspection::InherentConditions)
            && let Some(item) = callable
        {
            self.prove_inherent_call_conditions(
                source,
                item,
                (receiver.base, receiver.borrow.unwrap()),
            )?;
        }
        Ok(())
    }

    fn finish_call_result(
        &mut self,
        (site, source): (Site, Site),
        callable: Option<Term>,
        (signature, result): (Term, Term),
        hint: Option<Term>,
        (projected, borrowed_inferred_self): (bool, bool),
        (opaque_dispatch, borrows): (Option<super::traits::OpaqueDispatch>, Option<NonZeroU32>),
    ) -> Result<(Term, Term)> {
        let source_result = self.checker.for_lowir
            && self
                .scratch
                .local_projections
                .pending
                .as_ref()
                .is_some_and(|work| {
                    let terms = &self.scratch.terms;
                    let types = &self.checker.typed.types;
                    let open = terms.shape(types, terms.find_root(result)).is_none();
                    work.call_result_needs_input_proof(types, terms, source, open)
                        || site != source
                            && work.call_result_needs_input_proof(types, terms, site, open)
                });
        if source_result {
            // The callable's predicates can determine the arguments of
            // its pending associated result before the next expression.
            self.advance_callable_traits()?;
        }
        if self.checker.for_lowir {
            self.settle_callable_results(source)?;
            if site != source {
                self.settle_callable_results(site)?;
            }
        }
        if projected && !source_result {
            self.advance_callable_traits()?;
        }
        if self.checker.for_lowir {
            self.infer_dispatch_result(source, result)?;
        }
        if let Some(item) = callable {
            self.prove_completed_callable_inputs(source, item)?;
            if self.checker.for_lowir
                && (self.scratch.terms.root(result).concrete().is_none()
                    || self.checker.typed.traits.inferred_impl_parameters.is_some()
                    || self.checker.graph.has_source_sysroot()
                        && self.checker.has_associated_equations())
            {
                self.infer_call_output_equations(source, item, result)?;
            }
        }
        if self.checker.typed.types.has_object_types() {
            self.settle_object_call_result(source)?;
        }
        if let Some(item) = callable
            && (borrowed_inferred_self || self.closure_lexical.is_some())
            && hint.is_some_and(|hint| self.shape(hint).1.is_none())
        {
            self.prove_captured_call_result(source, item, result)?;
        }
        if let Some(item) = callable
            && let Some(selected) =
                self.finish_scoped_opaque_call(source, item, signature, borrows)?
        {
            return Ok(selected);
        }
        if let Some((dispatch, item)) = opaque_dispatch.zip(callable)
            && let Some(selected) = self.refine_opaque_call(source, item, signature, dispatch)?
        {
            return Ok(selected);
        }
        if self.inspects_receiver_call(site)
            && let Some(item) = callable
        {
            self.retain_opaque_receiver_callable((site, source), item, (signature, result))?;
        }
        let result = self
            .explicit_async_closure_result(callable, signature, result)
            .unwrap_or(result);
        Ok((signature, result))
    }

    pub(super) fn inspects_receiver_call(&self, site: Site) -> bool {
        self.checker.inspect_generics
            && self
                .direct_receiver
                .as_ref()
                .is_some_and(|context| context.source == site)
    }

    fn check_call_arity(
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

    fn variadic_argument(&mut self, arg: Site, reachable: bool) -> Result<Value> {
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

    pub(super) fn finish_variadic_arguments(&mut self) -> Result<()> {
        for index in 0..self.scratch.pending_variadic_arguments.len() {
            let (site, term) = self.scratch.pending_variadic_arguments[index];
            let ty = self.finish_term(term)?;
            self.check_variadic_argument(site, self.checker.typed.types.get(ty))?;
        }
        self.scratch.pending_variadic_arguments.clear();
        Ok(())
    }

    fn check_variadic_argument<T>(&self, arg: Site, shape: Shape<T>) -> Result<()> {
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

    fn first_call_argument(
        &mut self,
        (callee, arg): (Site, Site),
        (value, parameter): (Term, Term),
        (operand, callable, signature): (Option<Shape<Term>>, Option<Term>, Term),
        (reference_self, settle_after_self, trait_context): (ReferenceSelf, Option<Term>, bool),
    ) -> Result<()> {
        if matches!(reference_self, ReferenceSelf::Inferred) {
            self.open_inferred_reference_self(arg, value);
        }
        let item = settle_after_self.or_else(|| self.memory_write_target(operand, callable, arg));
        self.settle_first_argument(callee, item)?;
        if trait_context {
            self.settle_nominal_reference_input(arg, parameter, signature, callable)?;
        }
        Ok(())
    }

    fn opaque_call_argument(
        &mut self,
        constructor: bool,
        hint: Option<Term>,
        result: Term,
    ) -> Option<ReborrowTarget> {
        if !self.checker.inspect_generics {
            return None;
        }
        if constructor && self.inspects_opaque_result_context(hint) {
            Some(ReborrowTarget::OpaqueResultArgument)
        } else if matches!(self.shape(result).1, Some(Shape::Opaque(_, _, _, arguments))
            if arguments != store::List::EMPTY)
        {
            Some(ReborrowTarget::OpaqueTypeCapture)
        } else {
            None
        }
    }

    fn defer_result_operand_borrows(
        &mut self,
        (hint, result): (Option<Term>, Term),
        source: Site,
        operand: (Term, Option<Shape<Term>>),
    ) -> bool {
        // The result's storage can open local slots before the operand
        // adjustments are materialized. Keep the borrows in the term graph.
        (self.checker.inspect_generics
            && hint.is_some()
            && matches!(self.shape(result), (term, Some(Shape::Tuple(_)))
                if term.concrete().is_none_or(|ty| self.checker.typed.types.has_regions(ty))))
            || self.deferred_const_dispatch
            || self.is_scoped_projected_call(source, operand)
    }

    fn is_scoped_projected_call(
        &self,
        site: Site,
        (item, shape): (Term, Option<Shape<Term>>),
    ) -> bool {
        if !self.checker.inspect_traits {
            return false;
        }
        if self.has_deferred_folded_item(site) {
            return true;
        }
        let Some(Shape::Item(def, _, arguments, regions)) = shape else {
            return false;
        };
        if regions != store::List::EMPTY
            && (self.checker.header_receiver_input(def).is_some()
                || self.checker.inherited_header_input(def).is_some()
                || self.checker.has_captured_subject_equations(def))
        {
            return true;
        }
        if regions == store::List::EMPTY {
            if !self.qualified_self_projection(site, def) {
                return false;
            }
            let arguments =
                self.scratch
                    .terms
                    .item_arguments(&self.checker.typed.types, item, arguments);
            return self.self_projection_has_regions(arguments);
        }
        self.checker.has_projected_signature(def)
            && !self.checker.typed.traits.method_traits.contains_key(&def)
            && !self.checker.inherent.methods.contains_key(&def)
    }

    fn qualified_self_projection(&self, source: Site, def: DefId) -> bool {
        matches!(
            self.checker.syntax(source),
            Syntax::Qualified(_, Some(_), _)
        ) && self.has_callable_result_capture(def)
    }

    fn self_projection_has_regions(&self, arguments: &[Argument]) -> bool {
        matches!(arguments.first(), Some(Argument::Type(ty)) if ty.concrete().is_some_and(|ty|
            self.checker.typed.types.has_regions(ty)))
    }

    fn call_relates_operand_lifetimes(&self, shape: Option<Shape<Term>>) -> bool {
        // A lifetime contract uses the completed item inputs. Keep their
        // borrows together until all of the call's constraints are ready.
        self.checker.inspect_traits
            && matches!(shape, Some(Shape::Item(def, _, store::List::EMPTY, lifetimes))
                if lifetimes != store::List::EMPTY
                    && !self.checker.parameterized(def)
                    && self.checker.owner_predicates(def).iter()
                        .any(|&(_, predicate)| matches!(predicate, Predicate::Region(..))))
    }

    fn call_retains_normalized_family_result(&self, shape: Option<Shape<Term>>) -> bool {
        let Some(Shape::Item(def, ..)) = shape else {
            return false;
        };
        let typed = &self.checker.typed;
        if self.checker.inspect_generics
            && let Some(source) = self.checker.graph.def(def).site
            && let Some((original, _)) = typed.normalized_node(source)
            && let Shape::Item(_, signature, ..) = typed.types.get(original)
        {
            matches!(typed.types.get(signature), Shape::Function { result, .. }
                if self.checker.borrowed_family_projection(result))
        } else {
            false
        }
    }

    fn defer_later_call_borrows(
        &mut self,
        argument: Term,
        callable: Option<Shape<Term>>,
        context: &mut ArgumentContext,
    ) {
        if self.checker.inspect_generics
            && matches!(self.shape(argument).1, Some(Shape::Opaque(_, _, regions, _))
                if regions != store::List::EMPTY)
        {
            context.later_borrows = LaterBorrows::Deferred;
            return;
        }
        if self.checker.inspect_traits
            && context.later_borrows == LaterBorrows::Unchecked
            && let Some(Shape::Item(def, ..)) = callable
            && matches!(self.shape(argument), (term, Some(Shape::Reference(..)))
                if term.concrete().is_none())
        {
            // If the callable relates its operand lifetimes, keep later
            // borrows pending. Both answers are valid for the rest of the call.
            let relates_operands = self
                .checker
                .owner_predicates(def)
                .iter()
                .any(|&(_, predicate)| matches!(predicate, Predicate::Region(..)));
            context.later_borrows = if relates_operands {
                LaterBorrows::Deferred
            } else {
                LaterBorrows::Ordinary
            };
        }
    }

    fn checked_call_signature(
        &self,
        site: Site,
        signature: Term,
        shape: Option<Shape<Term>>,
    ) -> Result<(store::List, Term, bool, bool)> {
        match shape {
            Some(Shape::Function {
                abi: store::Abi::Custom,
                ..
            }) => Err(self
                .checker
                .error(site, "custom ABI functions require assembly calls")),
            Some(Shape::Function {
                parameters,
                result,
                unsafe_,
                variadic,
                ..
            }) => Ok((parameters, result, unsafe_, variadic)),
            Some(Shape::Aggregate(..) | Shape::Primitive(_)) => Err(self
                .checker
                .error(site, "call requires a known function type")),
            _ if signature.concrete() == Some(UNIT) => Err(self
                .checker
                .error(site, "call requires a known function type")),
            _ => Err(self
                .checker
                .error(site, "call requires a known function signature")),
        }
    }

    fn retain_direct_nominal_inputs(
        &mut self,
        site: Site,
        (signature, parameters, result): (Term, store::List, Term),
        direct: Option<Term>,
        mut returned_field: Option<super::projections::ReturnedFieldStart>,
    ) {
        if !self.checker.typed.aggregates.has_projected_fields
            || !self.checker.generics.has_nominal_traits()
        {
            return;
        }
        if direct.is_none() {
            return;
        }
        let count = self
            .scratch
            .terms
            .list_len(&self.checker.typed.types, signature, parameters);
        let mut first = None;
        let mut additional = None;
        for index in 0..=count {
            let input = if index == 0 {
                result
            } else {
                self.scratch.terms.list_child(
                    &self.checker.typed.types,
                    signature,
                    parameters,
                    index - 1,
                )
            };
            if index == 0
                && let Some(start) = returned_field.take()
                && self.retain_returned_field(site, input, start)
            {
                continue;
            }
            let Some(input) = self.projected_nominal_formation(input) else {
                continue;
            };
            if first == Some(input) {
                continue;
            } else if first.is_none() {
                first = Some(input);
            } else if !additional
                .get_or_insert_with(crate::fasthash::HashSet::default)
                .insert(input)
            {
                continue;
            }
            self.scratch.generic_items.push((site, input));
        }
    }

    fn retain_call_capture(
        &mut self,
        site: Site,
        arguments: Children,
        (expected, item): (Reference, Term),
    ) -> Result<()> {
        let source = self
            .checker
            .children(site, arguments)
            .find(|&argument| self.checker.active(argument))
            .unwrap_or(site);
        self.retain_inferred_trait_result(source, expected);
        self.scratch
            .terms
            .finish_known(&mut self.checker.typed.types, item)
            .map_err(|failure| self.checker.error(site, failure.message()))?;
        Ok(())
    }

    fn infer_call_argument(
        &mut self,
        (callee_source, source): (Site, Site),
        parameter: Term,
        index: usize,
        (reachable, pretyped): (bool, Option<Value>),
        context: &mut ArgumentContext,
    ) -> Result<Value> {
        let trait_call = context.trait_inputs != TraitCallInputs::None;
        let trait_input = (trait_call || context.constructor_operand)
            && self.is_open_call_type_argument(parameter);
        let borrowed_trait_input = trait_call
            && self.checker.inspect_semantics
            && matches!(self.checker.syntax(self.transparent(source)),
                Syntax::Unary(op, _) if matches!(op, UnaryOp::Borrow | UnaryOp::BorrowMut))
            && matches!(self.shape(parameter).1, Some(Shape::Reference(_, _, referent))
                if self.is_open_call_type_argument(referent));
        let captured_nominal = context.captured_inherent
            && matches!(self.shape(parameter).1, Some(Shape::Aggregate(_, _, regions, _))
                if regions != store::List::EMPTY);
        let projected_nominal = context.projected_signature
            && matches!(self.shape(parameter).1, Some(Shape::Aggregate(_, _, regions, _))
                if regions != store::List::EMPTY);
        let inferred_bound_input = context.bound_receiver
            && matches!(self.shape(parameter).1, Some(Shape::Reference(_, _, referent))
                if self.shape(referent).1.is_none());
        let defer_later_borrows = context.later_borrows == LaterBorrows::Deferred;
        let defer_scoped_borrow = context.defer_argument_borrows
            && matches!(self.shape(parameter).1, Some(Shape::Reference(..)));
        // These scalar borrows stay inside an operand call. The counted
        // transfer sees only its resulting pointer or integer value.
        let defer_memory_borrow = self.call_operand == Some(CallOperand::CountedMemoryInput)
            && !trait_call
            && matches!(self.shape(parameter).1, Some(Shape::Reference(_, _, referent))
                if matches!(self.shape(referent).1, Some(Shape::Primitive(_))));
        let opaque_argument = context.opaque_argument.filter(|target| {
            *target != ReborrowTarget::OpaqueTypeCapture
                || self.is_open_call_type_argument(parameter)
        });
        let reborrow = opaque_argument.unwrap_or_else(|| {
            self.call_argument_coercion(
                trait_input,
                context.defer_reborrow
                    || defer_later_borrows
                    || defer_scoped_borrow
                    || defer_memory_borrow,
                context.defer_operand_borrow,
            )
        });
        let shared_result = matches!(context.trait_inputs, TraitCallInputs::SharedResult { .. });
        let projected_receiver = index == 0
            && matches!(
                context.trait_inputs,
                TraitCallInputs::SharedResult {
                    by_value_receiver: true
                }
            );
        let start_counted_input = context.counted_memory && self.call_operand.is_none();
        if start_counted_input {
            self.call_operand = Some(CallOperand::CountedMemoryInput);
        }
        let hint = if let Some((result, target)) = context.unsizing_result {
            self.unsized_callable_argument_hint(source, parameter, result, target)?
        } else {
            None
        };
        let value = self.expect_call_argument(
            (callee_source, source, index),
            parameter,
            (reachable, pretyped),
            (
                trait_call && index != 0,
                trait_input || borrowed_trait_input || captured_nominal || projected_nominal,
                defer_later_borrows || defer_scoped_borrow || defer_memory_borrow,
            ),
            reborrow,
            context.inferred_receiver.filter(|_| index == 0),
            (
                shared_result,
                projected_receiver,
                context.template,
                context.closure_input,
                (context.retained_borrows.as_mut(), context.parent_borrows),
            ),
            (hint, context.captured_receiver, context.indirect_signature),
        );
        if start_counted_input {
            self.call_operand = None;
        }
        let value = value?;
        if let Some(ClosureArgument::Local(closure)) = context.closure_input {
            self.retain_late_closure_argument(closure, source, value.term)?;
        }
        if context.open_const_context && matches!(self.shape(parameter).1, Some(Shape::Array(..))) {
            // The array operand supplies the value use of the explicit
            // constant application in this caller's binder.
            self.retain_universal_aliases(source);
            context.open_const_context = false;
        }
        if inferred_bound_input {
            // Retain the input that determined the method's own parameter
            // before publishing the selected callable.
            self.scratch
                .terms
                .finish_known(&mut self.checker.typed.types, parameter)
                .map_err(|failure| self.checker.error(source, failure.message()))?;
        }
        context.contextual_reference |= self.checker.inspect_semantics
            && reborrow == ReborrowTarget::TraitArgument
            && matches!(self.shape(value.term).1, Some(Shape::Reference(..)));
        Ok(value)
    }

    fn inspects_captured_inherent_call(&self, shape: Option<Shape<Term>>) -> bool {
        self.checker.inspect_semantics
            && matches!(shape, Some(Shape::Item(def, _, store::List::EMPTY, regions))
                if regions != store::List::EMPTY && self.checker.inherent.methods.contains_key(&def))
    }

    fn trait_call_inputs(
        &self,
        has_trait_context: bool,
        shape: Option<Shape<Term>>,
    ) -> TraitCallInputs {
        if !has_trait_context {
            TraitCallInputs::None
        } else if let Some(Shape::Item(def, ..)) = shape
            && self
                .checker
                .typed
                .traits
                .results
                .as_ref()
                .is_some_and(|results| results.method_shares_result_input(def))
        {
            TraitCallInputs::SharedResult {
                by_value_receiver: matches!(self.method_receiver_shape(def), Some((_, 0))),
            }
        } else {
            TraitCallInputs::Ordinary
        }
    }

    fn object_call_input(&mut self, parameter: Term) -> bool {
        if !self.checker.typed.types.has_object_types() {
            return false;
        }
        match self.shape(parameter).1 {
            Some(Shape::Object(..)) => true,
            Some(Shape::Reference(_, _, referent)) => {
                matches!(self.shape(referent).1, Some(Shape::Object(..)))
                    || self.scratch.terms.is_deferred_object(referent)
            }
            _ => false,
        }
    }

    fn record_constructor_call(
        &mut self,
        site: Site,
        source: Site,
        callable: Option<Term>,
    ) -> bool {
        if let Some(context) = &mut self.direct_receiver
            && context.source == site
        {
            context.constructor = callable;
        }
        let prove_nominal_bounds = self.checker.generics.has_nominal_traits();
        if prove_nominal_bounds && !(self.initializer.is_some() && self.regions.root == site) {
            debug_assert_eq!(source.file, site.file);
            self.scratch
                .nominal_formation_sites
                .entry(source)
                .or_default()
                .expression
                .get_or_insert(site.node);
        }
        prove_nominal_bounds
    }

    fn constructor_operand_path(&self, argument: Site) -> Option<Site> {
        let argument = self.transparent(argument);
        let Syntax::Call(callee, _) = self.checker.syntax(argument) else {
            return None;
        };
        let callee = self.transparent(argument.child(callee));
        self.call_has_constructor_context(callee).then_some(callee)
    }

    fn borrowed_pointer_result_inputs(&self, signature: Term, shape: Option<Shape<Term>>) -> usize {
        if !self.checker.inspect_semantics || signature.concrete().is_none() {
            return 0;
        }
        let Some(Shape::Function {
            binders: 1..,
            result,
            parameters,
            ..
        }) = shape
        else {
            return 0;
        };
        // When a pointer returns one of its inputs, the invocation opens
        // their shared binder before its reborrow types are finalized.
        let types = &self.checker.typed.types;
        let Some(Shape::Reference(_, region @ Region::Bound { depth: 0, .. }, _)) =
            result.concrete().map(|ty| types.get(ty))
        else {
            return 0;
        };
        types
            .lists
            .get(parameters)
            .iter()
            .filter(|&&input| {
                matches!(types.get(input), Shape::Reference(_, input, _) if input == region)
            })
            .take(2)
            .count()
    }

    fn expect_method_receiver(
        &mut self,
        site: Site,
        receiver: methods::SelectedReceiver,
        item: Term,
        signature: Term,
        parameters: store::List,
    ) -> Result<()> {
        let parameter =
            self.scratch
                .terms
                .list_child(&self.checker.typed.types, signature, parameters, 0);
        let start = self.scratch.region_coercions.len();
        self.convert_method_receiver(site, receiver, item, (signature, parameter))?;
        self.stage_call_coercion(start);
        Ok(())
    }

    fn retain_inherent_receiver(
        &mut self,
        site: Site,
        signature: Term,
        receiver: methods::SelectedReceiver,
        constructor: Option<Term>,
    ) -> Result<()> {
        // The selected signature and a direct constructor can settle before
        // the autoref probe enters the semantic table.
        let conditions = receiver.inspection == ReceiverInspection::InherentConditions;
        for term in std::iter::once(signature).chain(constructor.filter(|_| !conditions)) {
            self.scratch
                .terms
                .finish_known(&mut self.checker.typed.types, term)
                .map_err(|failure| self.checker.error(site, failure.message()))?;
        }
        if self.inspects_receiver_call(site)
            && let (_, Some(Shape::Function { result, .. })) = self.shape(signature)
            && let Some(result) = self.scratch.terms.root(result).concrete()
        {
            self.retain_opaque_receiver_static_view(result);
        }
        if !conditions && receiver.inspection != ReceiverInspection::OpaqueCapture {
            let base = self.scratch.terms.root(receiver.base);
            if receiver.inspection == ReceiverInspection::InherentConstructor
                && receiver.borrow == Some(true)
            {
                self.retain_receiver_shape(base, false);
            }
            self.retain_receiver_shape(base, receiver.borrow.unwrap());
        }
        Ok(())
    }

    pub(super) fn call_has_constructor_context(&self, source: Site) -> bool {
        (self.checker.generics.has_nominal_traits() || self.checker.inspect_semantics)
            && self
                .checker
                .references
                .get(&source)
                .is_some_and(|def| self.checker.typed.aggregates.constructors.contains_key(def))
    }

    fn capture_call_operand(
        &mut self,
        call: Site,
        callee: Term,
        adjustment: &CalleeAdjustment,
    ) -> Result<()> {
        if self.scratch.capture_uses.is_none() {
            return Ok(());
        }
        let Syntax::Call(source, _) = self.checker.syntax(call) else {
            return Ok(());
        };
        use super::closure::CaptureAccess;
        let access = match adjustment.borrow.map(|borrow| self.shape(borrow).1) {
            Some(Some(Shape::Reference(true, ..))) => CaptureAccess::Mutable,
            Some(_) => CaptureAccess::Read,
            None => CaptureAccess::Consume,
        };
        let source = call.child(source);
        self.capture_receiver_access(call, source, callee, adjustment.dereferences, access)
    }

    fn select_call_operand(
        &mut self,
        site: Site,
        provisional: Term,
        (mut operand, mut shape): (Term, Option<Shape<Term>>),
        (arguments, reachable): (Children, bool),
        place_scope: Option<(usize, usize)>,
    ) -> Result<((Term, Option<Shape<Term>>), CalleeAdjustment)> {
        if let Some(projections) = &mut self.scratch.local_projections.pending {
            projections.record_invocation(provisional, site);
        }
        let mut adjustment = CalleeAdjustment::default();
        let first = self.scratch.deref_steps.len() as u32;
        let graph = self.checker.graph;
        let callable_bounds = graph.callable_output_member().is_some()
            || graph
                .role(crate::names::source_bindings::Role::AsyncFnOnceOutput)
                .is_some();
        loop {
            if self.checker.for_lowir && matches!(shape, Some(Shape::Opaque(..))) && callable_bounds
            {
                if operand.concrete().is_none() {
                    self.advance_callable_traits()?;
                }
                if let Some(subject) = self
                    .scratch
                    .terms
                    .finish_known(&mut self.checker.typed.types, operand)
                    .map_err(|failure| self.checker.error(site, failure.message()))?
                {
                    (operand, shape) = self.shape(subject.into());
                    self.prepare_opaque_contract(site, subject)?;
                }
            }
            if matches!(shape, Some(Shape::Object(..)))
                && let Some(subject) = operand.concrete()
            {
                self.prepare_object_contract(subject);
            }
            if callable_bounds
                && let Some(subject) = operand.concrete()
                && let Some((candidates, boxed)) =
                    self.call_operand_candidates(site, subject, shape)?
            {
                let (selected, operands) =
                    self.select_bound_signature(site, candidates, arguments, reachable)?;
                if boxed {
                    self.validate_boxed_call(site, subject, selected)?;
                }
                let (signature, mut bound) = self.open_bound_call(site, subject, selected)?;
                bound.dereferences = adjustment.dereferences;
                bound.deref_chain = adjustment.deref_chain;
                bound.operands = operands;
                adjustment = bound;
                (operand, shape) = self.shape(signature);
                break;
            }
            if let Some(Shape::Reference(_, _, referent)) = shape {
                adjustment.dereferences += 1;
                (operand, shape) = self.shape(referent);
            } else if place_scope.is_some() && matches!(shape, Some(Shape::Aggregate(..))) {
                let Syntax::Call(callee, _) = self.checker.syntax(site) else {
                    unreachable!()
                };
                let chain = &mut adjustment.deref_chain;
                if chain.count == 128 || adjustment.dereferences > u16::MAX as u32 {
                    return Err(self
                        .checker
                        .error(site, "dereference recursion limit exceeded"));
                }
                let initial = (chain.count == 0).then_some((site.child(callee), provisional));
                let Some(target) = self.overloaded_deref(
                    site,
                    operand,
                    initial,
                    adjustment.dereferences,
                    Some(PlaceDemand::Deferred),
                    reachable,
                )?
                else {
                    break;
                };
                chain.first = first;
                chain.count += 1;
                adjustment.dereferences = 0;
                (operand, shape) = self.shape(target);
            } else {
                break;
            }
        }
        if let Some(Shape::Closure(id, _, _, env)) = shape {
            let kind = self.checker.typed.known_closure_kind(id).ok_or_else(|| {
                self.checker
                    .error(site, "captured place requires a known type")
            })?;
            if kind == CallTrait::Once && adjustment.deref_chain.count != 0 {
                return Err(self
                    .checker
                    .error(site, "cannot move a non-Copy value out of a reference"));
            }
            adjustment.demand = CalleeDemand::Closure(operand);
            if env != UNIT.into() {
                self.scratch
                    .captured_calls
                    .get_or_insert_with(Box::default)
                    .insert(site, operand);
            }
            if kind != CallTrait::Once {
                self.borrow_closure_call(site, operand, env, kind, &mut adjustment);
            }
        } else if (adjustment.dereferences != 0 || adjustment.deref_chain.count != 0)
            && matches!(shape, Some(Shape::Item(..)))
        {
            adjustment.demand = CalleeDemand::DereferencedItem(operand);
        }
        if let Some(scope) = place_scope {
            let borrow = adjustment
                .borrow
                .and_then(|borrow| Reference::from_shape(self.shape(borrow).1));
            self.finish_place_demand(scope, borrow.is_some_and(|borrow| borrow.mutable))?;
            if adjustment.deref_chain.count != 0 {
                self.finish_call_deref_chain(site, provisional, operand, borrow, &mut adjustment)?;
                return Ok(((operand, shape), adjustment));
            }
        }
        self.capture_call_operand(site, provisional, &adjustment)?;
        Ok(((operand, shape), adjustment))
    }

    fn call_operand_candidates(
        &mut self,
        site: Site,
        subject: TypeId,
        shape: Option<Shape<Term>>,
    ) -> Result<Option<(assumed::BoundCandidates, bool)>> {
        match shape {
            Some(Shape::Projection(member, ..)) => {
                self.prepare_local_result_contract(site, subject, member)?;
                Ok(self
                    .bound_call_signatures(site, subject)?
                    .map(|candidates| (candidates, false)))
            }
            Some(
                Shape::Parameter(..) | Shape::Reference(..) | Shape::Opaque(..) | Shape::Object(..),
            ) => Ok(self
                .bound_call_signatures(site, subject)?
                .map(|candidates| (candidates, false))),
            Some(Shape::Aggregate(..)) if self.checker.graph.has_source_sysroot() => Ok(self
                .boxed_call_signatures(site, subject.into())?
                .map(|candidates| (candidates, true))),
            _ => Ok(None),
        }
    }

    fn finish_call_deref_chain(
        &mut self,
        site: Site,
        base: Term,
        operand: Term,
        borrow: Option<Reference>,
        adjustment: &mut CalleeAdjustment,
    ) -> Result<()> {
        let chain = &mut adjustment.deref_chain;
        chain.references = u16::try_from(adjustment.dereferences).map_err(|_| {
            self.checker
                .error(site, "dereference recursion limit exceeded")
        })?;
        let Some(DerefStep::OwnedBox { references, .. }) =
            self.scratch.deref_steps.get(chain.first as usize).copied()
        else {
            return Ok(());
        };
        let Syntax::Call(callee, _) = self.checker.syntax(site) else {
            unreachable!()
        };
        let (access, target) = match borrow {
            Some(borrow) if borrow.mutable => (closure::CaptureAccess::Mutable, borrow.referent),
            Some(borrow) => (closure::CaptureAccess::Read, borrow.referent),
            None => (closure::CaptureAccess::Read, operand),
        };
        self.capture_owned_deref_receiver(
            site,
            site.child(callee),
            base,
            references,
            target,
            access,
        )
    }

    fn borrow_closure_call(
        &mut self,
        site: Site,
        operand: Term,
        env: Term,
        kind: CallTrait,
        adjustment: &mut CalleeAdjustment,
    ) {
        if env == UNIT.into()
            && adjustment.dereferences == 0
            && adjustment.deref_chain.count == 0
            && let Syntax::Call(callee, _) = self.checker.syntax(site)
            && let source = site.child(callee)
            && matches!(
                self.checker.syntax(self.transparent(source)),
                Syntax::Closure { .. }
            )
        {
            self.checker
                .typed
                .contracts
                .promotion_inputs
                .push((self.checker.typed.body_facts.len() as u32, source));
        }
        let region = self.region_var(site, RegionOrigin::ExpressionBorrow);
        adjustment.borrow = Some(self.scratch.terms.structure(
            &mut self.checker.typed.types,
            Shape::Reference(kind == CallTrait::Mutable, region, operand),
            &[],
        ));
    }

    fn record_call(
        &mut self,
        (site, source): (Site, Site),
        signature: Term,
        adjustment: CalleeAdjustment,
        callable: Option<Term>,
        (executes, deferred_pointer, deref_steps): (bool, bool, std::ops::Range<u32>),
        (borrows, opaque, retained_result): (
            Option<NonZeroU32>,
            Option<(Site, Term)>,
            Option<Term>,
        ),
    ) -> Result<()> {
        if (self.checker.graph.has_source_sysroot()
            || !self.checker.graph.source_intrinsics.is_empty())
            && let Some(item) = callable
            && let (_, Some(Shape::Item(def, ..))) = self.shape(item)
        {
            let graph = self.checker.graph;
            let reflection = graph
                .source_intrinsic(def)
                .is_some_and(|op| op.requires_const_evaluation());
            if reflection
                && self.inline_parent.is_none()
                && self.initializer.is_none()
                && !(self.const_query && !self.const_function)
                && (self.scratch.closure_body
                    || self.scratch.closure_contract_owner.is_none_or(|owner| {
                        !graph.policy_flag(owner, crate::names::api_policy::COMPTIME)
                    }))
            {
                return Err(self.checker.error(
                    site,
                    "comptime functions can only be called at compile time",
                ));
            }
            if !reflection
                && graph.policy_flag(def, crate::names::api_policy::COMPTIME)
                && self.inline_parent.is_none()
                && !self.const_function
                && !self.const_query
                && self.initializer.is_none()
            {
                return Err(self.checker.error(
                    site,
                    "comptime functions can only be called at compile time",
                ));
            }
            if executes
                && self
                    .checker
                    .graph
                    .policy_flag(def, crate::names::api_policy::PROMOTABLE)
                && self.checker.graph.def(def).site.is_none()
            {
                self.checker.demand_imported_body(def, site)?;
            }
            if self.checker.graph.is_source_transmute(def) {
                self.scratch.transmute_calls.push((site, signature));
            }
        }
        if let Some((source, result)) = opaque {
            self.remember_opaque_producer(source, (callable.unwrap(), signature, result), borrows);
        } else if let (Some(borrows), Some(result)) = (borrows, retained_result) {
            self.retain_opaque_call((site, source), callable, (signature, result), borrows)?;
        }
        self.remember_assumed_call(site, signature, &adjustment, borrows);
        let bound = executes
            && self.retain_dependencies
            && matches!(adjustment.demand, CalleeDemand::Bound(_));
        if executes {
            match adjustment.demand {
                CalleeDemand::Closure(closure) => self.demand_closure(site, closure, true, false),
                CalleeDemand::DereferencedItem(item) => {
                    let item = self.scratch.terms.root(item);
                    if let Some(subject) = item.concrete() {
                        if self.retain_dependencies {
                            self.checker
                                .typed
                                .links
                                .push((site, NodeLink::Callable(subject)));
                        }
                    } else {
                        self.record_callable(site, item);
                    }
                }
                CalleeDemand::Bound(subject) => {
                    if self.retain_dependencies {
                        if self.scratch.retain_template
                            && self.checker.typed.types.has_parameters(subject)
                        {
                            // The subject can be an interior reference layer.
                            // Its identity is a separate input to instance discovery.
                            self.scratch.template_types.push(subject);
                        }
                        self.checker
                            .typed
                            .links
                            .push((site, NodeLink::BoundCallable(subject)));
                        if self.checker.graph.source_options.generated_bodies
                            && let Some((frame, _)) = self.suspension.block_capture()
                        {
                            self.checker
                                .typed
                                .generated_bound_calls
                                .get_or_insert_with(Box::default)
                                .insert(site, frame);
                        }
                    }
                }
                CalleeDemand::None => {
                    if let Some(item) = callable {
                        if let (root, Some(Shape::Item(def, ..))) = self.shape(item)
                            && root.concrete().is_none()
                            && let Some(op) = self.checker.graph.memory_op(def)
                        {
                            if matches!(op, MemoryOp::Read | MemoryOp::ReadUnaligned)
                                && let Some(local) = &mut self.local_initializer
                                && local.source == site
                            {
                                // The destination local owns the region slots
                                // introduced by storing the read's result.
                                local.read = Some(item);
                            } else {
                                self.publish_memory_callable(site, item)?;
                            }
                        }
                        self.record_callable(site, item);
                    }
                }
            }
        }
        let operation = if adjustment.deref_chain.count != 0 {
            Operation::new_deref_call(signature, adjustment.borrow, adjustment.deref_chain)
        } else if deref_steps.is_empty() {
            Operation::new_call(signature, adjustment.borrow, adjustment.dereferences)
        } else {
            Operation::MethodDeref(
                signature,
                deref_steps.start,
                deref_steps.end - deref_steps.start,
            )
        };
        let pending = if bound {
            PendingOp::BoundCall(operation)
        } else {
            PendingOp::Known(operation)
        };
        self.scratch.operations.push((site, pending));
        if deferred_pointer {
            self.deferred_pointer_result = Some(site);
        }
        Ok(())
    }

    pub(super) fn publish_memory_callable(&mut self, site: Site, item: Term) -> Result<()> {
        self.scratch
            .terms
            .finish_known(&mut self.checker.typed.types, item)
            .map_err(|failure| self.checker.error(site, failure.message()))?;
        Ok(())
    }

    fn memory_write_target(
        &self,
        shape: Option<Shape<Term>>,
        item: Option<Term>,
        target: Site,
    ) -> Option<Term> {
        let Some(Shape::Item(def, ..)) = shape else {
            return None;
        };
        if matches!(
            self.checker.graph.memory_op(def),
            Some(MemoryOp::Write | MemoryOp::WriteUnaligned)
        ) && matches!(
            self.checker.syntax(self.transparent(target)),
            Syntax::Unary(UnaryOp::RawMut, _) | Syntax::Name | Syntax::Path(..)
        ) {
            // A pointer place fixes the write's storage type. Settle it
            // before a nested call supplies the value to be transferred.
            item
        } else {
            None
        }
    }

    fn counted_memory_call(&self, shape: Option<Shape<Term>>) -> Option<MemoryOp> {
        let Some(Shape::Item(def, ..)) = shape else {
            return None;
        };
        self.checker.graph.memory_op(def).filter(|op| {
            matches!(
                op,
                MemoryOp::Copy | MemoryOp::CopyNonoverlapping | MemoryOp::WriteBytes
            )
        })
    }

    fn settle_first_argument(&mut self, site: Site, item: Option<Term>) -> Result<()> {
        if let Some(item) = item {
            self.scratch
                .terms
                .finish_known(&mut self.checker.typed.types, item)
                .map_err(|failure| self.checker.error(site, failure.message()))?;
        }
        Ok(())
    }

    fn call_result_borrows(
        &mut self,
        site: Site,
        source: Site,
        result: Term,
        scoped: bool,
    ) -> (bool, bool) {
        let compound = self.has_scoped_opaque_call(source);
        let retain = !scoped
            && !compound
            && (self.retains_opaque_call_arguments(site, result)
                || self.owned_opaque_constructor(site));
        (retain, compound)
    }

    pub(super) fn finish_call_operation(
        &mut self,
        site: Site,
        operation: Operation<Term>,
        bound: bool,
        scoped_signature: &mut Option<TypeId>,
    ) -> Result<Operation<TypeId>> {
        let (signature, borrow, dereferences) = operation.call();
        let mut signature = self.finish_term(signature)?;
        if !self.checker.typed.types.function_io_sized(signature)
            && !self.checker.permits_unsized_parameters(signature)
            && *scoped_signature != Some(signature)
        {
            if !self.scoped_call_storage(signature) {
                return Err(self
                    .checker
                    .error(site, "call parameters and result must be sized"));
            }
            *scoped_signature = Some(signature);
        }
        let borrow = borrow.map(|ty| self.finish_term(ty)).transpose()?;
        if let Some(&closure) = self
            .scratch
            .captured_calls
            .as_ref()
            .and_then(|calls| calls.get(&site))
        {
            let closure = self.finish_term(closure)?;
            let types = &mut self.checker.typed.types;
            let Shape::Function { binders, .. } = types.get(signature) else {
                unreachable!()
            };
            signature = super::closure::prepend_receiver(
                types,
                signature,
                borrow.unwrap_or(closure),
                binders,
            );
            if self.scratch.retain_template && types.has_parameters(signature) {
                self.scratch.template_types.push(signature);
            }
        }
        if bound {
            self.checker
                .typed
                .bound_call_receivers
                .get_or_insert_with(Box::default)
                .insert(site, (signature, borrow));
        }
        if let Operation::MethodDeref(_, first, count) = operation {
            return Ok(Operation::MethodDeref(
                signature,
                self.finish_deref_steps(first, count)?,
                count,
            ));
        }
        if let Some(mut chain) = operation.call_deref_chain() {
            chain.first = self.finish_deref_steps(chain.first, u32::from(chain.count))?;
            return Ok(Operation::new_deref_call(signature, borrow, chain));
        }
        Ok(Operation::new_call(signature, borrow, dereferences))
    }

    fn scoped_call_storage(&self, signature: TypeId) -> bool {
        let types = &self.checker.typed.types;
        if !self.checker.graph.has_source_sysroot() || !types.has_parameters(signature) {
            return false;
        }
        let Shape::Function {
            parameters, result, ..
        } = types.get(signature)
        else {
            unreachable!()
        };
        let values = types.lists.get(parameters).iter().copied().chain([result]);
        self.scoped_storage_formation(values.map(|ty| (ty, true)))
    }

    fn borrow_call_operand(&mut self, site: Site, operand: Term, mutable: bool) -> Term {
        let region = self.region_var(
            site,
            if self.checker.inspect_generics {
                RegionOrigin::ExpressionBorrow
            } else {
                RegionOrigin::Inference
            },
        );
        self.scratch.terms.structure(
            &mut self.checker.typed.types,
            Shape::Reference(mutable, region, operand),
            &[],
        )
    }

    fn open_call_signature(
        &mut self,
        site: Site,
        (signature, shape): (Term, Option<Shape<Term>>),
        (callee_source, original_operand): (Site, Term),
        template: Option<TypeId>,
        (defer_receiver, dereferenced_item, already_opened): (bool, Option<Term>, bool),
        receiver: Option<methods::SelectedReceiver>,
    ) -> Result<((Term, Option<Shape<Term>>), bool)> {
        if already_opened {
            return Ok(((signature, shape), false));
        }
        if receiver.is_some_and(|receiver| receiver.inspection == ReceiverInspection::OpaqueSelf)
            && let Some(Shape::Item(_, opened, ..)) = shape
        {
            return Ok((self.shape(opened), false));
        }
        if let Some(invocation) = receiver.and_then(methods::SelectedReceiver::family_invocation) {
            return Ok((self.shape(invocation), true));
        }
        if let Some(regions) = receiver.and_then(methods::SelectedReceiver::opened_regions) {
            let item = self.finish_term(signature)?;
            let (term, shape) = self.shape(item.into());
            return Ok((
                self.call_regions_with_receiver(site, term, shape, Some(regions))?,
                matches!(regions, methods::OpenedReceiver::Binders(_)),
            ));
        }
        if self.checker.inspect_traits
            && let Some(opened) =
                self.open_deferred_folded_item(site, callee_source, signature, shape)?
        {
            return Ok((self.shape(opened), false));
        }
        if let Some(scope) = self.open_checked_family_path(site, callee_source, signature, shape)? {
            return Ok((scope, false));
        }
        if let Some(opened) = self.open_parent_opaque_call(callee_source, signature, shape)? {
            return Ok((self.shape(opened), false));
        }
        match self.prepare_scoped_opaque_call(site, callee_source, signature, shape)? {
            super::traits::QualifiedOpaqueCall::Opened(opened) => {
                return Ok((self.shape(opened), false));
            }
            super::traits::QualifiedOpaqueCall::Inferred => {}
            super::traits::QualifiedOpaqueCall::Ordinary => {
                if let Some(written) =
                    self.prepare_qualified_opaque_invocation(callee_source, signature, shape)?
                {
                    let opened = self.call_regions(site, signature, Some(written))?;
                    self.retain_qualified_opaque_callable(callee_source, signature, opened.1)?;
                    return Ok((opened, false));
                }
            }
        }
        let assumed_family = self.checker.inspect_generics
            && matches!(shape, Some(Shape::Item(..)))
            && self
                .scratch
                .local_projections
                .pending
                .as_mut()
                .is_some_and(|work| work.open_assumed_family_call(callee_source, site));
        let projected = self
            .scratch
            .trait_work
            .projected_call(callee_source, dereferenced_item.unwrap_or(original_operand));
        // A borrowed item can still need the projected slot at invocation.
        // Other adjusted operands already carry their specialized signature.
        let template = dereferenced_item
            .filter(|_| projected.is_some())
            .and_then(|item| self.scratch.template_signatures.get(&item).copied())
            .or(template);
        let opened = if self.checker.for_regions {
            if let Some(base) = template {
                let defer_receiver = defer_receiver
                    || receiver.is_some_and(|receiver| {
                        matches!(
                            receiver.inspection,
                            ReceiverInspection::AssociatedOutput
                                | ReceiverInspection::OpaqueProducer
                                | ReceiverInspection::OpaqueLookup
                        )
                    });
                let opened_binders = match receiver.map(|receiver| receiver.inspection) {
                    Some(methods::ReceiverInspection::CapturedFamily(slots)) => Some(slots),
                    _ => None,
                };
                self.open_generic_call(
                    site,
                    signature,
                    shape,
                    base,
                    (
                        defer_receiver,
                        projected,
                        opened_binders,
                        receiver
                            .is_some_and(|r| r.inspection == ReceiverInspection::OpaqueBodyCall),
                    ),
                )?
            } else {
                self.call_regions(site, signature, shape)?
            }
        } else if let Some(Shape::Item(_, signature, ..) | Shape::Closure(_, signature, ..)) = shape
        {
            self.shape(signature)
        } else {
            (signature, shape)
        };
        if assumed_family {
            // The premise established the symbolic item at this invocation.
            // Operand borrows belong to the call's subsequent value checking.
            self.scratch
                .terms
                .finish_known(&mut self.checker.typed.types, signature)
                .map_err(|failure| self.checker.error(callee_source, failure.message()))?;
        }
        Ok((opened, projected.is_some()))
    }

    fn open_checked_family_path(
        &mut self,
        site: Site,
        source: Site,
        item: Term,
        shape: Option<Shape<Term>>,
    ) -> Result<Option<(Term, Option<Shape<Term>>)>> {
        let Some(Shape::Item(def, signature, arguments, captures)) = shape else {
            return Ok(None);
        };
        if !self.checker.inspect_generics
            || !self
                .scratch
                .local_projections
                .pending
                .as_mut()
                .is_some_and(|work| work.checked_borrowed_family_path(source))
        {
            return Ok(None);
        }
        if let Some(signature) = self
            .scratch
            .terms
            .finish_known(&mut self.checker.typed.types, signature)
            .map_err(|failure| self.checker.error(site, failure.message()))?
            && !self.checker.typed.types.contains_projection(signature)
        {
            let shape = Some(Shape::Item(def, signature.into(), arguments, captures));
            return self.call_regions(site, item, shape).map(Some);
        }
        Ok(None)
    }

    fn defer_call_result_hint(
        &mut self,
        site: Site,
        result: Term,
        hint: Option<Term>,
        closure_input: bool,
    ) -> Result<(bool, bool)> {
        let unsize = if let Some(hint) = hint {
            self.unsizing_result_hint(site, result, hint)?
        } else {
            false
        };
        Ok((
            unsize || closure_input && self.defer_closure_result_hint(result, hint),
            unsize,
        ))
    }

    fn defer_projected_result_hint(
        &mut self,
        (site, callee): (Site, Site),
        result: Term,
        hint: Option<Term>,
    ) -> bool {
        self.checker.for_lowir
            && !self.checker.inspect_traits
            && self.checker.graph.has_source_sysroot()
            && hint
                .and_then(Term::concrete)
                .is_some_and(|hint| self.checker.typed.types.has_regions(hint))
            && self
                .scratch
                .local_projections
                .pending
                .as_ref()
                .is_some_and(|work| {
                    work.has_call_projections(site) || work.has_call_projections(callee)
                })
            && matches!(self.shape(result), (term, Some(Shape::Aggregate(..))) if term.concrete().is_none())
    }

    fn apply_late_call_result_context(
        &mut self,
        (site, callee): (Site, Site),
        (callable, result): (Option<Term>, Term),
        hint: Option<Term>,
        (unsize, constructor): (bool, bool),
    ) -> Result<()> {
        if unsize && let Some(hint) = hint {
            if self.checker.graph.has_source_sysroot() && self.shape(result).0.concrete().is_none()
            {
                // A trait argument can fix the sized result before the
                // enclosing expression widens it.
                self.advance_callable_traits()?;
            }
            if self.coercion_shapes_conflict(result, hint, site)? {
                return Ok(());
            }
        }
        self.apply_call_result_context(site, callee, callable, result, hint, constructor)
    }

    fn apply_call_result_context(
        &mut self,
        site: Site,
        callee_source: Site,
        callable: Option<Term>,
        result: Term,
        hint: Option<Term>,
        constructor: bool,
    ) -> Result<()> {
        let Some(hint) = hint else { return Ok(()) };
        if self.uses_defining_result_context(hint, callable) {
            // The body relates the recursive result after checking the
            // operands and completing this call's captured arguments.
            return Ok(());
        }
        let hint_shape = self.shape(hint).1;
        if hint_shape.is_none() {
            return Ok(());
        }
        let result_shape = self.shape(result).1;
        if constructor
            && matches!((result_shape, hint_shape),
                (Some(Shape::Aggregate(a, ..)), Some(Shape::Aggregate(b, ..))) if a == b)
            && self.scoped_constructor_context(hint).is_some()
        {
            self.scratch.generic_items.push((site, result));
        }
        if self.checker.inspect_semantics
            && constructor
            && callable.is_some_and(|item| item.concrete().is_some())
        {
            // The direct item's application is complete. The expression
            // consuming its result owns any lifetime coercion to the hint.
            return Ok(());
        }
        if result_shape.is_some()
            && !matches!((result_shape, hint_shape),
                (Some(Shape::Aggregate(a, _, _, args)), Some(Shape::Aggregate(b, _, _, _)))
                if a == b && args != store::List::EMPTY)
        {
            return Ok(());
        }
        let target = if self.checker.for_lowir
            && result_shape.is_none()
            && let Some(Shape::Reference(mutable, _, referent)) = hint_shape
            && matches!(self.shape(referent).1, Some(Shape::Slice(_)))
        {
            // A generic result selects the slice shape from the context.
            // Its borrow has its own lifetime, which the enclosing coercion
            // relates to the expected reference.
            let region = self.region_var(site, RegionOrigin::Inference);
            self.scratch.terms.structure(
                &mut self.checker.typed.types,
                Shape::Reference(mutable, region, referent),
                &[],
            )
        } else if self.checker.for_lowir
            && result_shape.is_none()
            && matches!(hint_shape, Some(Shape::Array(_, [0, 0])))
        {
            // Select the empty array's element shape before checking the
            // callee, while leaving its inferred regions for the eventual
            // result coercion.
            self.pattern_input(site, hint, 0, false)?
        } else if constructor {
            self.constructor_type_arguments(result_shape, hint)
                .unwrap_or(hint)
        } else {
            hint
        };
        let result = self.opaque_call_context(site, callable, result)?;
        let diagnostic = if self.checker.for_lowir
            && !constructor
            && matches!(result_shape, Some(Shape::Aggregate(..)))
            && super::super::regions::tail_expression(self.checker.graph, self.regions.root) == site
        {
            self.regions.root
        } else {
            site
        };
        if !constructor && result_shape.is_some() {
            // A nominal result hint fills open arguments. The expression
            // consuming the result checks variance of its known arguments.
            self.relate(result, target, Relation::Coerce, diagnostic)?;
        } else {
            self.unify(result, target, diagnostic)?;
        }
        if let Some(item) = callable {
            // Scoped constructors retain their opened types before the
            // operand adds region facts. Other inspection calls can leave
            // the instance to the body's ordinary finalization.
            if self.checker.inspect_semantics
                && constructor
                && (self.const_query
                    || !self.checker.inspect_traits
                    || matches!(self.shape(item).1, Some(Shape::Item(_, _, _, regions))
                        if regions != store::List::EMPTY))
            {
                self.scratch
                    .terms
                    .finish_known(&mut self.checker.typed.types, item)
                    .map_err(|failure| self.checker.error(site, failure.message()))?;
            }
            if self.retain_dependencies {
                self.select_constructor_lifetimes(callee_source, item, hint);
            }
        }
        Ok(())
    }

    fn retain_call_signature(
        &mut self,
        site: Site,
        signature: Term,
        reference_self: bool,
        contextual_reference: bool,
    ) -> Result<()> {
        if reference_self
            || self.checker.inspect_semantics
                && contextual_reference
                && self.scratch.trait_work.has_universal_aliases()
        {
            // Publish the opened signature before dispatch proof. Its item
            // and reborrow can settle with the remaining adjustments.
            self.scratch
                .terms
                .finish_known(&mut self.checker.typed.types, signature)
                .map_err(|failure| self.checker.error(site, failure.message()))?;
        }
        Ok(())
    }

    fn prepare_dot_call(
        &mut self,
        site: Site,
        item: Term,
        shape: Option<Shape<Term>>,
        receiver: Option<methods::SelectedReceiver>,
        reborrow_bound_receiver: bool,
    ) -> Result<(Term, Option<Shape<Term>>)> {
        // The original item still supplies the generic opening template
        // if inspection can already finish its application.
        let Some(receiver) = receiver.filter(|receiver| {
            receiver.borrow_term.is_none()
                && !matches!(
                    receiver.inspection,
                    ReceiverInspection::OpaqueProducer
                        | ReceiverInspection::OpaqueLookup
                        | ReceiverInspection::OpaqueBodyCall
                )
                && !reborrow_bound_receiver
        }) else {
            return Ok((item, shape));
        };
        let Some(Shape::Item(def, signature, ..)) = shape else {
            return Ok((item, shape));
        };
        if !self.checker.inspect_semantics
            || item.concrete().is_some()
            || self.has_trait_opaque_result(def)
        {
            return Ok((item, shape));
        }
        let defer_item = receiver.inspection.delays_item()
            || self
                .checker
                .inherent
                .methods
                .get(&def)
                .is_some_and(|&owner| {
                    self.checker
                        .owner_predicates(owner)
                        .iter()
                        .any(|&(_, predicate)| {
                            matches!(predicate, super::super::regions::Predicate::Trait(_))
                        })
                });
        // Lookup supplies the signature. Keep the item pending with the
        // receiver's generic items when inspection still needs their evidence.
        let input = if defer_item { signature } else { item };
        let known = self
            .scratch
            .terms
            .finish_known(&mut self.checker.typed.types, input)
            .map_err(|failure| self.checker.error(site, failure.message()))?;
        Ok(match known {
            Some(ty) if !defer_item => self.shape(ty.into()),
            _ => (item, shape),
        })
    }

    fn prepare_trait_path_call(
        &mut self,
        source: Site,
        callable: Option<Term>,
        reference_self_path: bool,
    ) -> Result<Option<Term>> {
        let Some(item) = callable.filter(|_| self.checker.inspect_semantics) else {
            return Ok(None);
        };
        self.retain_header_receiver_item(source);
        match self.checker.syntax(source) {
            Syntax::Qualified(_, Some(_), _) if !reference_self_path => {
                let Some(Shape::Item(def, _, list, lifetimes)) = self.shape(item).1 else {
                    unreachable!();
                };
                if self.has_trait_opaque_result(def) {
                    return Ok(None);
                }
                let arguments =
                    self.scratch
                        .terms
                        .item_arguments(&self.checker.typed.types, item, list);
                if self.projected_path_has_type_captures(source, def, arguments)
                    || lifetimes == store::List::EMPTY
                        && self.has_callable_result_capture(def)
                        && self.self_projection_has_regions(arguments)
                    || lifetimes != store::List::EMPTY
                        && (self.checker.header_receiver_input(def).is_some()
                            || self.checker.inherited_header_input(def).is_some())
                {
                    // Type-check operands using the caller projection. The
                    // dispatch proof publishes its own Self before the item.
                    return Ok(None);
                }
                if lifetimes == store::List::EMPTY
                    && matches!(arguments, [declarations::generics::Argument::Type(subject)]
                        if subject.concrete().is_some_and(|ty| self.checker.has_scoped_constant_target(def, ty)))
                {
                    // The const target's selection stays with the body's
                    // pending dispatch. Later borrow adjustments can settle
                    // after the callable has retained that selection.
                    self.deferred_const_dispatch = true;
                    return Ok(None);
                }
                // A written Self can settle the callable before its operands.
                self.scratch
                    .terms
                    .finish_known(&mut self.checker.typed.types, item)
                    .map_err(|failure| self.checker.error(source, failure.message()))?;
            }
            Syntax::Path(..) if self.call_has_named_trait_capture(item) => {
                // A trait-only path can infer Self from the first operand.
                return Ok(Some(item));
            }
            _ => {}
        }
        Ok(None)
    }

    fn start_indirect_call(&mut self, site: Site, result: Term) -> Result<usize> {
        let start = self.scratch.trait_work.staged_contracts();
        if let Some(result) = result.concrete() {
            self.stage_nominal_type_contracts(site, result)?;
            // The inspector records formation of the result value as well
            // as the function pointer's signature contract.
            if self.checker.inspect_semantics
                && self
                    .checker
                    .generics
                    .has_nominal_trait_bounds(Some(self.checker.typed.types.get(result)))
            {
                self.scratch.generic_items.push((site, result.into()));
            }
        }
        Ok(start)
    }

    fn inspect_path_call(
        &mut self,
        path_call: bool,
        (item, shape): (Term, Option<Shape<Term>>),
        hint: Option<Term>,
        bound_call: bool,
    ) -> (ReferenceSelf, Option<Reference>) {
        if !self.checker.inspect_semantics || !path_call {
            return (ReferenceSelf::Other, None);
        }
        let reference_self = self.call_reference_self(item, shape);
        let capture = if !bound_call && let Some(Shape::Item(def, signature, _, regions)) = shape {
            hint.and_then(|hint| self.inferred_trait_result_capture(def, signature, regions, hint))
        } else {
            None
        };
        (reference_self, capture)
    }

    fn call_reference_self(&mut self, item: Term, shape: Option<Shape<Term>>) -> ReferenceSelf {
        let Some(Shape::Item(def, _, arguments, _)) = shape else {
            return ReferenceSelf::Other;
        };
        if !self.checker.typed.traits.method_traits.contains_key(&def) {
            return ReferenceSelf::Other;
        }
        let Some((_, depth)) = self.method_receiver_shape(def) else {
            return ReferenceSelf::Other;
        };
        let argument = self
            .scratch
            .terms
            .item_arguments(&self.checker.typed.types, item, arguments)
            .first()
            .copied();
        let Some(declarations::generics::Argument::Type(subject)) = argument else {
            return ReferenceSelf::Other;
        };
        match (depth, self.shape(subject).1) {
            (0, Some(Shape::Reference(_, Region::Pending(_), _))) => ReferenceSelf::Opened,
            (0, None) => ReferenceSelf::Inferred,
            (_, None) => ReferenceSelf::BorrowedInferred,
            _ => ReferenceSelf::Other,
        }
    }

    fn settle_nominal_reference_input(
        &mut self,
        site: Site,
        parameter: Term,
        signature: Term,
        item: Option<Term>,
    ) -> Result<()> {
        if self.checker.inspect_semantics
            && signature.concrete().is_none()
            && let Some(item) = item
            && let Some(Shape::Reference(_, _, referent)) = self.shape(parameter).1
            && matches!(self.shape(referent).1, Some(Shape::Aggregate(_, _, _, args))
                if args != store::List::EMPTY)
        {
            // The operand supplied an application for the open referent.
            // Complete the selected item before its opened call signature.
            for term in [item, signature] {
                self.scratch
                    .terms
                    .finish_known(&mut self.checker.typed.types, term)
                    .map_err(|failure| self.checker.error(site, failure.message()))?;
            }
        }
        Ok(())
    }

    fn call_has_trait_context(&self, shape: Option<Shape<Term>>) -> bool {
        let Some(Shape::Item(def, ..)) = shape else {
            return false;
        };
        if self.checker.inspect_traits && self.checker.has_conditional_result(def) {
            return true;
        }
        self.checker.has_trait_predicates()
            && (self.checker.typed.traits.method_traits.contains_key(&def)
                || self
                    .checker
                    .owner_predicates(def)
                    .iter()
                    .any(|&(_, predicate)| matches!(predicate, Predicate::Trait(_))))
    }

    fn defer_call_reborrows(
        &mut self,
        bound_inputs: bool,
        has_trait_context: bool,
        item: Option<Term>,
    ) -> bool {
        if bound_inputs {
            return true;
        }
        if !self.checker.inspect_semantics || !has_trait_context {
            return false;
        }
        let Some(item) = item else { return false };
        let (_, Some(Shape::Item(def, _, _, lifetimes))) = self.shape(item) else {
            return false;
        };
        // A lifetime-bearing application with a caller proof can keep
        // its reborrow types as terms until that proof settles.
        !self.checker.typed.traits.method_traits.contains_key(&def)
            && (self.has_written_callable_lifetimes(lifetimes)
                || self.checker.inspect_traits
                    && lifetimes != store::List::EMPTY
                    && self.scratch.trait_work.has_universal_aliases())
    }

    fn call_argument_coercion(
        &self,
        trait_input: bool,
        defer_reborrow: bool,
        borrowed_inferred_self: bool,
    ) -> ReborrowTarget {
        if defer_reborrow {
            return ReborrowTarget::DeferredArgument;
        }
        if trait_input {
            return ReborrowTarget::TraitArgument;
        }
        if borrowed_inferred_self {
            ReborrowTarget::InferredReceiverArgument
        } else {
            ReborrowTarget::Result
        }
    }

    pub(super) fn is_open_call_type_argument(&mut self, parameter: Term) -> bool {
        let terms = &mut self.scratch.terms;
        let parameter = terms.root(parameter);
        terms.is_generic_argument(parameter)
    }

    fn check_call_safety(&mut self, site: Site, _: Option<Term>) -> Result<()> {
        if self.checker.graph.format_operands(site).is_some() {
            // Expansion checked every bytecode reference against the generated argument array.
            return Ok(());
        }
        self.require_unsafe(site, "call to unsafe function requires an unsafe context")
    }

    fn check_ffi_unwind_call(&mut self, site: Site, callable: Option<Term>) -> Result<()> {
        if let Some(item) = callable {
            let Some(Shape::Item(def, ..)) = self.shape(item).1 else {
                return Ok(());
            };
            if !self
                .checker
                .library
                .is_some_and(|library| library.imports.contains_key(&def))
                && !self
                    .checker
                    .typed
                    .imported_foreign_unwind
                    .as_ref()
                    .is_some_and(|imports| imports.contains(&def))
            {
                return Ok(());
            }
        }
        self.checker.typed.requires_unwind = true;
        if let Some(attributes) = &mut self.checker.attributes {
            attributes.ffi_unwind_call(self.checker.graph, site, callable.is_some())?;
        }
        Ok(())
    }

    fn call_template(
        &self,
        item: Option<Term>,
        shape: Option<Shape<Term>>,
        signature: Option<TypeId>,
        has_trait_context: bool,
    ) -> Option<CallTemplate> {
        let quantified = (self.checker.for_lowir || self.checker.inspect_generics)
            && self.checker.typed.contracts.quantifiers.is_some();
        if !quantified && !(self.checker.for_lowir && has_trait_context) {
            return None;
        }
        let Shape::Item(def, _, arguments, _) = shape? else {
            return None;
        };
        let Shape::Function { parameters, .. } = self.checker.typed.types.get(signature?) else {
            return None;
        };
        Some(CallTemplate {
            item: item?,
            owner: self.generic_owner(def),
            parameters,
            arguments,
        })
    }

    fn call_argument_source(&self, template: CallTemplate, position: usize) -> Option<Term> {
        let def = self.call_type_parameter(template, position)?;
        let types = &self.checker.typed.types;
        let arguments = self
            .scratch
            .terms
            .item_arguments(types, template.item, template.arguments);
        // Match the argument that the predicate was instantiated with.
        // The opened signature can shift its free lifetimes under a binder.
        match self.function_argument(template.owner, arguments, def)? {
            declarations::generics::Argument::Type(ty) => Some(ty),
            _ => None,
        }
    }

    fn call_type_parameter(&self, template: CallTemplate, position: usize) -> Option<DefId> {
        let types = &self.checker.typed.types;
        let parameter = *types.lists.get(template.parameters).get(position)?;
        match types.get(parameter) {
            Shape::Parameter(def, _) => Some(def),
            _ => None,
        }
    }

    fn expect_call_argument(
        &mut self,
        (callee, site, index): (Site, Site, usize),
        expected: Term,
        (reachable, pretyped): (bool, Option<Value>),
        (later_input, trait_input, defer_borrow): (bool, bool, bool),
        reborrow: ReborrowTarget,
        inferred_receiver: Option<(Site, Term)>,
        (
            shared_result_input,
            projected_receiver,
            template,
            closure_input,
            (retained_borrows, parent_borrows),
        ): (
            bool,
            bool,
            Option<CallTemplate>,
            Option<ClosureArgument>,
            (Option<&mut ArgumentBorrows>, bool),
        ),
        (result_hint, captured_receiver, indirect_signature): (
            Option<Term>,
            Option<(Term, Site)>,
            Option<Term>,
        ),
    ) -> Result<Value> {
        // Keep the operand borrow and its adjustment as inference terms
        // until the call's items and signatures have been completed.
        let operand = if defer_borrow
            || matches!(
                reborrow,
                ReborrowTarget::InferredReceiverArgument | ReborrowTarget::OpaqueResultArgument
            ) {
            Some(CallOperand::DeferredBorrow(self.transparent(site)))
        } else if self.checker.inspect_semantics && trait_input {
            Some(CallOperand::ContextualInput(self.transparent(site)))
        } else {
            self.call_operand
        };
        let previous = std::mem::replace(&mut self.call_operand, operand);
        let callback = if pretyped.is_none()
            && let Some(template) = template
            && let Some(closure) = self.closure_expression(self.reborrow_source(site))
        {
            self.callable_argument_signature(callee, template, index)?
                .map(|hint| (closure, hint))
        } else {
            None
        };
        let hint = callback
            .as_ref()
            .map(|(_, hint)| hint.signature)
            .or(result_hint)
            .unwrap_or(expected);
        let contextual_operand = template.is_some()
            && match self.shape(expected).1 {
                Some(Shape::Tuple(_) | Shape::Array(..) | Shape::Aggregate(..)) => true,
                // A borrow expression passes the expected referent to the
                // closure. Keep its callable bound in scope through the borrow.
                Some(Shape::Reference(..)) => self.checker.graph.has_source_sysroot(),
                _ => false,
            };
        let context = if contextual_operand {
            template.map(|template| (callee, template))
        } else {
            self.aggregate_callable_context
        };
        let previous_context = std::mem::replace(&mut self.aggregate_callable_context, context);
        let previous_callback = self.consuming_callback;
        if let Some((closure, hint)) = &callback
            && hint.consuming
        {
            self.consuming_callback = Some(*closure);
        }
        let value = match pretyped {
            Some(value) => Ok(value),
            None => self.call_argument_value(site, hint, reachable, later_input),
        };
        self.aggregate_callable_context = previous_context;
        self.consuming_callback = previous_callback;
        self.call_operand = previous;
        let value = value?;
        if let Some(signature) = indirect_signature {
            self.retain_indirect_projection_scope(site, signature, value.term);
        }
        self.settle_reference_argument(expected, value.term)?;
        if trait_input {
            self.settle_const_callable_argument(expected, value.term)?;
        }
        if let Some(template) = template.filter(|_| index != 0) {
            self.infer_comparison_call_input(callee, template, value.term, expected)?;
        }
        if let Some(template) =
            template.filter(|_| self.checker.typed.contracts.quantifiers.is_some())
            && let Some(parameter) = self.call_type_parameter(template, index)
            && matches!(self.shape(value.term).1, Some(Shape::Item(..)))
            && self.is_open_call_type_argument(expected)
        {
            self.infer_quantified_argument_context(
                callee,
                site,
                template.owner,
                (parameter, expected),
                (template.item, template.arguments),
            )?;
        }
        if self.checker.for_lowir
            && let Some(template) = template
        {
            self.infer_shared_callback_tuple(site, (template, index), value.term, expected)?;
            if self.is_open_call_type_argument(expected) {
                self.infer_callable_operand_inputs(
                    (callee, site),
                    (template, index),
                    value.term,
                    callback.as_ref().map(|(_, hint)| hint.signature),
                )?;
            } else {
                self.infer_borrowed_closure_inputs((callee, site), (template, index), value.term)?;
            }
            self.infer_projected_operand_regions(site, (template, index), value.term, expected)?;
        }
        if let Some(receiver) = captured_receiver {
            self.infer_captured_receiver_operand(site, receiver, value.term, expected)?;
        }
        let bound_input = inferred_receiver
            .is_some_and(|(call, item)| self.retain_inferred_bound_self(call, item, value.term));
        // A named call gets the Self constraints from its first operand.
        let reborrow = if projected_receiver
            && matches!(self.shape(value.term).1, Some(Shape::Aggregate(..)))
        {
            ReborrowTarget::ProjectedReceiver
        } else {
            reborrow
        };
        let coercion = ArgumentCoercion {
            callee,
            site,
            index,
            actual: value.term,
            expected,
            reborrow,
            bound_input,
            shared_result: shared_result_input,
        };
        if self.defer_object_argument(coercion, closure_input.is_none())? {
            self.scratch
                .object_arguments
                .get_or_insert_with(Box::default)
                .in_call
                .push(coercion);
        } else {
            self.finish_argument_coercion(
                coercion,
                (retained_borrows, parent_borrows),
                closure_input,
            )?;
        }
        Ok(value)
    }

    fn infer_projected_operand_regions(
        &mut self,
        source: Site,
        (template, position): (CallTemplate, usize),
        actual: Term,
        expected: Term,
    ) -> Result<()> {
        if !self.checker.graph.has_source_sysroot() {
            return Ok(());
        }
        let Some(actual) = self.scratch.terms.root(actual).concrete() else {
            return Ok(());
        };
        let expected = self.scratch.terms.root(expected);
        let types = &self.checker.typed.types;
        if !types.has_regions(actual)
            || !matches!(types.get(actual), Shape::Aggregate(..))
            || self.scratch.terms.variable_class(expected) != Some(Class::Any)
        {
            return Ok(());
        }
        let Some(parameter) = self.call_type_parameter(template, position) else {
            return Ok(());
        };
        if !self
            .checker
            .owner_predicates(template.owner)
            .iter()
            .any(|&(_, predicate)| {
                let Predicate::ProjectionEq(left, right) = predicate else {
                    return false;
                };
                [left, right].iter().any(|&ty| {
                    matches!(types.get(ty), Shape::Projection(_, subject, ..)
                if matches!(types.get(subject), Shape::Parameter(def, _) if def == parameter))
                })
            })
        {
            return Ok(());
        }
        // An associated equality can constrain the regions of the inferred
        // argument. The ordinary operand coercion proves its selected view.
        let view = self.fresh_operand_regions(source, actual)?;
        self.unify(expected, view.into(), source)
    }
}
