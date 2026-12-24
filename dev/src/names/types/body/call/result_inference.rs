use super::super::closure::{CallableHint, ContextualCallable};
use super::super::generics::function_argument;
use super::{
    Argument, Body, CallTemplate, CallTrait, Class, DefId, Missing, Predicate, Region,
    RegionOrigin, Relation, Result, Shape, Site, Syntax, Term, TraitDispatch, TypeId, declarations,
    store, terms,
};
use crate::names::source_bindings::Role;
use crate::names::types::regions::quantified::Id as QuantifierId;
use declarations::{
    generics::{ConstArgument, rebase_callable_types, substitute::Substitute},
    traits::projections::ProjectionInputs,
};

type OutputEquation = (TypeId, TypeId, Option<(Term, bool)>, bool);

/// The clause of a quantified associated equality, as in `F: Fn(&T) -> X`.
fn quantified_equation(
    typed: &crate::names::types::TypedCrate,
    predicate: Predicate,
) -> Option<QuantifierId> {
    match predicate {
        Predicate::ForAll(id)
            if matches!(typed.quantified(id).predicate, Predicate::ProjectionEq(..)) =>
        {
            Some(id)
        }
        _ => None,
    }
}

/// Whether an associated equality's result `right` names an open callee
/// parameter that the operand's settled result fixes: the parameter itself,
/// perhaps behind one reference, a projection of its inputs, or a structured
/// result naming it, as in `Item = &'a [E]`, which rustc unifies.
fn fixes_open_parameter(
    types: &crate::names::types::Types,
    right: TypeId,
    open_parameter: &impl Fn(DefId) -> bool,
) -> bool {
    let (target, reference) = match types.get(right) {
        Shape::Reference(_, _, pointee) => (pointee, true),
        _ => (right, false),
    };
    match types.get(target) {
        Shape::Parameter(destination, _) => open_parameter(destination),
        Shape::Projection(..) if !reference && !types.has_regions(right) => {
            types.generic_inputs(right).into_iter().any(open_parameter)
        }
        Shape::Aggregate(..)
        | Shape::Tuple(..)
        | Shape::Array(..)
        | Shape::DependentArray(..)
        | Shape::Slice(_) => {
            !types.has_regions(target)
                && !types.contains_projection(target)
                && types
                    .type_parameters(target)
                    .into_iter()
                    .any(open_parameter)
        }
        _ => false,
    }
}

/// A plain associated equality that the structural match leaves to
/// normalization: its projection names lifetimes, such as the call's own in
/// `F: Call<&'b T, Out = X>`, or, outside a callable output, another
/// projection, as in `F: Call<*const Self::Output, Out = X>`. Only the call's
/// instantiated predicates carry its lifetime arguments; a written predicate
/// still names the callee's lifetime parameters.
fn normalized_equation(
    types: &crate::names::types::Types,
    (callable_output, specialized): (Option<DefId>, bool),
    left: TypeId,
) -> bool {
    let Shape::Projection(member, _, lifetimes, arguments) = types.get(left) else {
        return false;
    };
    let regions = lifetimes != store::List::EMPTY || types.has_regions(left);
    types.arguments.family_arguments(arguments) == (store::List::EMPTY, store::List::EMPTY)
        && (regions && specialized
            || !regions
                && callable_output != Some(member)
                && types.arguments.get(arguments).iter().any(|&argument| {
                    matches!(argument, Argument::Type(ty)
                        if ty.concrete().is_some_and(|ty| types.contains_projection(ty)))
                }))
}

/// Replaces each argument term that inference has settled by its type.
fn finish_known_arguments(
    (terms, types): (&mut terms::Terms, &mut crate::names::types::Types),
    graph: &crate::names::types::Graph,
    source: Site,
    arguments: &mut [Argument],
) -> Result<()> {
    for argument in arguments {
        match argument {
            Argument::Type(term) => {
                if let Some(known) = terms
                    .finish_known(types, *term)
                    .map_err(|failure| graph.type_diagnostic(source, failure.message()))?
                {
                    *term = known.into();
                }
            }
            Argument::Const(value) => *value = terms.const_root(*value),
        }
    }
    Ok(())
}

impl Body<'_, '_> {
    pub(super) fn call_has_trait_context(&self, shape: Option<Shape<Term>>) -> bool {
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

    pub(super) fn trait_dispatch(
        &self,
        has_trait_context: bool,
        path: bool,
        callee_source: Site,
    ) -> TraitDispatch {
        if !has_trait_context {
            TraitDispatch::None
        } else if path && self.checker.for_lowir && self.path_supplies_self(callee_source) {
            TraitDispatch::ExplicitSelf
        } else {
            TraitDispatch::Inferred
        }
    }

    // Use both sides of a closure's argument list for contextual types.
    // Visit a call's open families only when a closure needs those inputs.
    pub(super) fn preview_callback_inputs(
        &mut self,
        (site, callee): (Site, Site),
        (arguments, arg, index): (super::Children, Site, usize),
        plan: &super::CallInputPlan,
        preview: &mut bool,
    ) -> Result<()> {
        let earlier = self
            .scratch
            .local_projections
            .pending
            .as_deref()
            .filter(|work| index != 0 && work.has_pending_families());
        let later = *preview && index + 1 < plan.argument_count;
        if earlier.is_none() && !later
            || self.closure_expression(self.reborrow_source(arg)).is_none()
        {
            return Ok(());
        }
        if let Some(work) = earlier {
            work.infer_family_inputs(self.checker, &mut self.scratch.terms, (site, callee))?;
        }
        if later {
            *preview = false;
            let file = self.checker.graph.modules.file(site.file);
            let operands = file
                .arena
                .children(arguments)
                .filter(|&child| file.configuration.is_active(child))
                .zip(plan.offset..plan.fixed_count)
                .skip(index + 1);
            for (operand, position) in operands {
                self.infer_callback_context(
                    site.child(operand),
                    plan.signature,
                    plan.parameters,
                    position,
                )?;
            }
        }
        Ok(())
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
        if let Syntax::Unary(super::UnaryOp::BorrowMut, local) = self.checker.syntax(source)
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

    pub(in crate::names::types::body) fn shared_callback_output(&self, expected: Term) -> bool {
        let Some((_, template)) = self.aggregate_callable_context else {
            return false;
        };
        let types = &self.checker.typed.types;
        let terms = &self.scratch.terms;
        let expected = terms.find_root(expected);
        let predicates = self.checker.owner_predicates(template.owner);
        if predicates.len() < 2 {
            return false;
        }
        let args = terms.item_arguments(types, template.item, template.arguments);
        let source_output = self.checker.graph.role(Role::FnOnceOutput);
        // Built-in call traits carry the result in a signature, while
        // the original core declarations use FnOnce::Output equations.
        predicates
            .iter()
            .filter_map(|&(_, predicate)| {
                let result = match predicate {
                    Predicate::Trait(bound)
                        if self.checker.graph.call_trait(bound.definition).is_some() =>
                    {
                        let [Argument::Type(input)] = types.arguments.get(bound.arguments) else {
                            return None;
                        };
                        let Shape::Function { result, .. } = types.get(input.concrete()?) else {
                            return None;
                        };
                        result
                    }
                    Predicate::ProjectionEq(projection, result)
                        if matches!(types.get(projection),
                            Shape::Projection(member, ..) if Some(member) == source_output) =>
                    {
                        result
                    }
                    _ => return None,
                };
                let Shape::Parameter(formal, _) = types.get(result) else {
                    return None;
                };
                let Argument::Type(output) =
                    self.function_argument(template.owner, args, formal)?
                else {
                    return None;
                };
                (terms.find_root(output) == expected).then_some(())
            })
            .nth(1)
            .is_some()
    }

    pub(super) fn infer_shared_tuple(
        &mut self,
        source: Site,
        (template, position): (CallTemplate, usize),
        actual: Term,
        expected: Term,
        local: bool,
    ) -> Result<()> {
        if !self.checker.graph.has_source_sysroot() {
            return Ok(());
        }
        let (actual, shape) = self.shape(actual);
        if !self.joins_tuple_storage(actual, shape) {
            return Ok(());
        }
        // A first insertion can infer a pair's type before a later insert
        // supplies a shorter borrow. Captured storage is assigned regions
        // in the enclosing body by infer_captured_receiver_operand.
        if local && position != 0 && self.shape(expected).1.is_none() {
            let types = &self.checker.typed.types;
            if types
                .lists
                .get(template.parameters)
                .first()
                .is_some_and(|&receiver| matches!(types.get(receiver), Shape::Reference(true, ..)))
                && let Some(view) = self.fresh_tuple_storage(source, actual)?
            {
                return self.unify(expected, view, source);
            }
        }
        if !self.is_open_call_type_argument(expected) {
            return Ok(());
        }
        let Some(formal) = self.call_type_parameter(template, position) else {
            return Ok(());
        };
        let Some(output) = self.checker.graph.role(Role::FnOnceOutput) else {
            return Ok(());
        };
        let types = &self.checker.typed.types;
        let shared = self
            .checker
            .owner_predicates(template.owner)
            .iter()
            .any(|&(_, predicate)| {
                let Predicate::ProjectionEq(left, right) = predicate else {
                    return false;
                };
                [(left, right), (right, left)].into_iter().any(|(projection, result)| {
                matches!(types.get(projection), Shape::Projection(member, ..) if member == output)
                    && matches!(types.get(result), Shape::Parameter(def, _) if def == formal)
            })
            });
        // A supplied value and a callback result can both constrain the
        // same generic type. Do not fix its regions from the first value.
        if shared && let Some(view) = self.fresh_tuple_storage(source, actual)? {
            self.unify(expected, view, source)?;
        }
        Ok(())
    }

    pub(super) fn infer_comparison_call_input(
        &mut self,
        site: Site,
        template: CallTemplate,
        actual: Term,
        expected: Term,
    ) -> Result<()> {
        if !self.checker.for_lowir
            || !matches!(
                self.checker.syntax(site),
                Syntax::MethodCall(..) | Syntax::GenericMethodCall(..)
            )
        {
            return Ok(());
        }
        let (item, Some(Shape::Item(method, _, arguments, _))) = self.shape(template.item) else {
            return Ok(());
        };
        let graph = self.checker.graph;
        let Some(&(definition, _)) = self.checker.typed.traits.method_traits.get(&method) else {
            return Ok(());
        };
        if graph.role(Role::PartialOrd) != Some(definition)
            && graph.role(Role::PartialEq) != Some(definition)
        {
            return Ok(());
        }
        let Some(Shape::Reference(false, _, to)) = self.shape(expected).1 else {
            return Ok(());
        };
        if self.shape(to).1.is_some() {
            return Ok(());
        }
        let Some(Shape::Reference(_, _, from)) = self.shape(actual).1 else {
            return Ok(());
        };
        if !matches!(self.shape(from).1, Some(Shape::Reference(..))) {
            return Ok(());
        }
        let terms = &self.scratch.terms;
        let [Argument::Type(subject), Argument::Type(rhs), ..] =
            *terms.item_arguments(&self.checker.typed.types, item, arguments)
        else {
            return Ok(());
        };
        if terms.find_root(rhs) != terms.find_root(to)
            || terms.find_root(subject).concrete().is_none()
        {
            return Ok(());
        }
        // Check the written operand first. A weaker reference view is
        // useful only when that application has no matching implementation.
        self.infer_comparison_referent(site, definition, subject, from, to)
    }

    pub(super) fn infer_projected_operand_regions(
        &mut self,
        source: Site,
        (template, position): (CallTemplate, usize),
        actual: Term,
        expected: Term,
        captured: Option<Site>,
    ) -> Result<()> {
        let actual = self.scratch.terms.root(actual);
        let expected = self.scratch.terms.root(expected);
        let types = &self.checker.typed.types;
        if self.scratch.terms.variable_class(expected) != Some(Class::Any)
            || actual
                .concrete()
                .map_or(captured.is_none(), |ty| !types.has_regions(ty))
        {
            return Ok(());
        }
        // Another operand can determine the lifetime in C::Input once
        // the impl is selected. Coerce a shared borrow to that lifetime,
        // including inside a wrapper. The argument coercion enforces the
        // declared variance of the wrapper's arguments.
        if let Some(actual) = actual.concrete()
            && matches!(
                types.get(actual),
                Shape::Reference(false, ..) | Shape::Aggregate(..) | Shape::Tuple(..)
            )
            && let Some(&formal) = types.lists.get(template.parameters).get(position)
            && matches!(types.get(formal), Shape::Projection(..))
        {
            let view = self.fresh_operand_regions(source, actual)?;
            return self.unify(expected, view.into(), source);
        }
        let eligible = match self.scratch.terms.shape(types, actual) {
            Some(Shape::Aggregate(..)) => {
                captured.is_some() || self.checker.graph.has_source_sysroot()
            }
            // The elements of a constant array can retain a longer
            // borrow than a projection on another operand needs.
            Some(Shape::Array(..)) => true,
            Some(Shape::Opaque(..)) => captured.is_some(),
            _ => false,
        };
        if !eligible {
            return Ok(());
        }
        let Some(parameter) = self.call_type_parameter(template, position) else {
            return Ok(());
        };
        let mut selected = Vec::new();
        let mut projected = false;
        'bounds: for &(_, predicate) in self.checker.owner_predicates(template.owner) {
            let Predicate::ProjectionEq(left, right) = predicate else {
                continue;
            };
            for (ty, result) in [(left, right), (right, left)] {
                let Shape::Projection(member, subject, regions, args) = types.get(ty) else {
                    continue;
                };
                if !matches!(types.get(subject), Shape::Parameter(def, _) if def == parameter) {
                    continue;
                }
                projected = true;
                if captured.is_none() {
                    break 'bounds;
                }
                // Several associated bounds can constrain the same operand.
                // Select the ones that infer parameters of the enclosing
                // trait or impl. A method's own parameters can be transient.
                if regions == store::List::EMPTY
                    && args == store::List::EMPTY
                    && let Shape::Parameter(dest, _) = types.get(result)
                    && let Some(owner) = self.checker.generics.parameter_owner(dest)
                    && owner != template.owner
                {
                    selected.push(member);
                }
            }
        }
        if !projected {
            return Ok(());
        }
        // A mutable method may infer the captured container's element
        // through a bound such as I: IntoIterator<Item = T>. A borrow
        // used only by the iterator can expire at the call.
        if let Some(owner) = captured
            && !selected.is_empty()
            && let Some(operand) = self
                .scratch
                .terms
                .finish_known(&mut self.checker.typed.types, actual)
                .map_err(|failure| self.checker.error(source, failure.message()))?
        {
            let mut stored = Vec::new();
            for member in selected {
                let projection = self.checker.typed.types.intern(Shape::Projection(
                    member,
                    operand,
                    store::List::EMPTY,
                    store::List::EMPTY,
                ));
                let item = self.normalize_scoped_requirement(source, projection, (None, 0))?;
                stored.extend_from_slice(
                    &self
                        .scratch
                        .region_types
                        .summary(&self.checker.typed, item)
                        .free,
                );
            }
            self.infer_storage_write(owner, source, actual, expected, Some(&stored))?;
            if self.scratch.terms.root(expected) != expected {
                return Ok(());
            }
        }
        let Some(actual) = actual.concrete() else {
            return Ok(());
        };
        // An associated equality can constrain the regions of the inferred
        // argument. The ordinary operand coercion proves its selected view.
        let view = self.fresh_operand_regions(source, actual)?;
        self.unify(expected, view.into(), source)
    }

    /// rustc selects a call's pending obligations before it checks a closure
    /// operand (`check_argument_types`). A callable output such as `F:
    /// FnMut(&T) -> K` then fixes `K` through an earlier operand's premise
    /// before the closure reads its `&K` input, as in `|kx, ky| kx.cmp(ky)`.
    pub(super) fn settle_closure_operand_equations(
        &mut self,
        callee: Site,
        template: CallTemplate,
    ) -> Result<()> {
        if !self.checker.for_lowir || self.checker.typed.traits.results.is_none() {
            return Ok(());
        }
        let (item, Some(Shape::Item(def, _, arguments, _))) = self.shape(template.item) else {
            return Ok(());
        };
        let predicates: Vec<_> = match self.scratch.generic_predicates.get(&(callee, def)) {
            Some(predicates) => predicates.clone(),
            None => self
                .checker
                .owner_predicates(def)
                .iter()
                .map(|&(_, predicate)| predicate)
                .collect(),
        };
        self.infer_normalized_call_equations(callee, def, (item, arguments), &predicates, true)
    }

    pub(super) fn operand_callable_context(
        &mut self,
        callee: Site,
        template: Option<CallTemplate>,
        expected: Term,
        callback: bool,
    ) -> Option<(Site, CallTemplate)> {
        // A borrow expression passes the expected referent to the
        // closure. Keep its callable bound in scope through the borrow.
        let contextual_operand = template.is_some()
            && matches!(
                self.shape(expected).1,
                Some(
                    Shape::Tuple(_)
                        | Shape::Array(..)
                        | Shape::Aggregate(..)
                        | Shape::Reference(..)
                )
            );
        if contextual_operand || callback {
            template.map(|template| (callee, template))
        } else {
            self.aggregate_callable_context
        }
    }

    pub(super) fn callable_argument_signature(
        &mut self,
        callee: Site,
        template: CallTemplate,
        position: usize,
    ) -> Result<Option<CallableHint>> {
        let Some(formal) = self.call_type_parameter(template, position) else {
            return Ok(None);
        };
        self.instantiate_callable_hint(callee, template, false, |_, parameter| parameter == formal)
    }

    pub(in crate::names::types::body) fn record_callable_context(
        &mut self,
        field: Site,
        record: Term,
    ) -> Option<(Site, CallTemplate)> {
        let (item, Some(Shape::Aggregate(owner, _, _, arguments))) = self.shape(record) else {
            return None;
        };
        Some((
            field,
            CallTemplate {
                item,
                owner,
                arguments,
                parameters: store::List::EMPTY,
            },
        ))
    }

    pub(in crate::names::types::body) fn aggregate_closure_hint(
        &mut self,
        hint: Term,
    ) -> Result<Option<CallableHint>> {
        let Some((callee, template)) = self.aggregate_callable_context else {
            return Ok(None);
        };
        let types = &self.checker.typed.types;
        let terms = &self.scratch.terms;
        let hint = terms.find_root(hint);
        if hint.concrete().is_some() || terms.shape(types, hint).is_some() {
            return Ok(None);
        }
        self.instantiate_callable_hint(callee, template, false, |body, formal| {
            let types = &body.checker.typed.types;
            let terms = &body.scratch.terms;
            let arguments = terms.item_arguments(types, template.item, template.arguments);
            matches!(body.function_argument(template.owner, arguments, formal),
                Some(Argument::Type(term)) if terms.find_root(term) == hint)
        })
    }

    fn instantiate_callable_hint(
        &mut self,
        callee: Site,
        template: CallTemplate,
        quantified_only: bool,
        subject: impl Fn(&Self, DefId) -> bool,
    ) -> Result<Option<CallableHint>> {
        let types = &self.checker.typed.types;
        let terms = &self.scratch.terms;
        let specialized = match terms.shape(types, terms.find_root(template.item)) {
            Some(Shape::Item(def, ..)) => self.scratch.generic_predicates.get(&(callee, def)),
            _ => None,
        };
        let predicates = specialized
            .iter()
            .flat_map(|predicates| predicates.iter().copied())
            .chain(
                self.checker
                    .owner_predicates(template.owner)
                    .iter()
                    .filter(|_| specialized.is_none())
                    .map(|&(_, predicate)| predicate),
            );
        let Some((signature, binders)) = self.checker.contextual_call_signature(
            predicates,
            |ty| matches!(types.get(ty), Shape::Parameter(def, _) if subject(self, def)),
        ) else {
            return Ok(None);
        };
        let projected_signature = match signature {
            ContextualCallable::Function(ty, _) => types.contains_projection(ty),
            ContextualCallable::Source {
                parameters, result, ..
            } => {
                types.contains_projection(result)
                    || types
                        .lists
                        .get(parameters)
                        .iter()
                        .any(|&ty| types.contains_projection(ty))
            }
        };
        if quantified_only && binders == 0 && !projected_signature {
            // An ordinary output equality already participates in the
            // call's inference worklist. Its operands need no extra preview
            // unless the callable signature contains a projection whose own
            // inputs depend on this callable's signature.
            return Ok(None);
        }
        let kind = signature.kind();
        let signature = self.contextual_callable_type(signature, binders);
        let types = &self.checker.typed.types;
        if binders == 0
            && !types.has_regions(signature)
            && !types.has_parameters(signature)
            && !types.contains_projection(signature)
        {
            // Every invocation sees the same signature. The call still
            // checks the trait predicate against the actual operand.
            return Ok(Some(CallableHint {
                signature: signature.into(),
                kind,
            }));
        }
        let mut actuals = self
            .scratch
            .terms
            .item_arguments(types, template.item, template.arguments)
            .to_vec();
        for argument in &mut actuals {
            if let Argument::Type(ty) = argument
                && let Some(known) = self
                    .scratch
                    .terms
                    .finish_known(&mut self.checker.typed.types, *ty)
                    .map_err(|failure| self.checker.error(callee, failure.message()))?
            {
                *ty = known.into();
            }
        }
        let projected = self.checker.typed.types.contains_projection(signature);
        let instantiated = if projected {
            // The callable predicate may use an associated input even when
            // its owner's ordinary signature contains no projection.
            self.instantiate_callable_predicate_type(callee, template.owner, signature, &actuals)?
        } else {
            self.apply_function_arguments(callee, template.owner, signature, &actuals)?
        };
        self.advance_closure_input_traits(callee, instantiated)?;
        if projected && self.checker.for_lowir && !self.checker.inspect_traits {
            // A selected parent can determine a callback input through
            // its own premises. Use the shape before checking the body,
            // also when that shape is still partly open.
            self.settle_call_equation(callee)?;
        }
        let instantiated = self
            .scratch
            .terms
            .finish_known(&mut self.checker.typed.types, instantiated)
            .map_err(|failure| self.checker.error(callee, failure.message()))?
            .map_or(instantiated, Into::into);
        let normalized = self.normalize_callable_type(callee, instantiated, false)?;
        self.normalize_callable_context(callee, normalized)
            .map(|signature| Some(CallableHint { signature, kind }))
    }

    fn advance_closure_input_traits(&mut self, site: Site, signature: Term) -> Result<()> {
        if signature.concrete().is_some()
            || !self.checker.for_lowir && !self.checker.graph.has_source_sysroot()
        {
            return Ok(());
        }
        let (signature, Some(Shape::Function { parameters, .. })) = self.shape(signature) else {
            return Ok(());
        };
        let count = self
            .scratch
            .terms
            .list_len(&self.checker.typed.types, signature, parameters);
        for index in 0..count {
            let types = &mut self.checker.typed.types;
            let terms = &mut self.scratch.terms;
            let input = terms.list_child(types, signature, parameters, index);
            if terms
                .finish_known(types, input)
                .map_err(|failure| self.checker.error(site, failure.message()))?
                .is_none()
            {
                // The closure receives its own inference scope. Give the
                // outer body's obligations a chance to determine the input.
                if self.checker.for_lowir && self.shape(input).1.is_none() {
                    self.advance_borrowed_dispatch(site, input, true, None)?;
                }
                self.advance_callable_traits()?;
                if self.checker.for_lowir && self.shape(input).1.is_none() {
                    // An earlier argument can select T through a trait
                    // premise. Resolve T's associated input before the
                    // closure body infers it from its first use.
                    self.infer_pending_operand_equations(None)?;
                    self.settle_field_projections(site, input)?;
                }
                break;
            }
        }
        Ok(())
    }

    // The result context can already fix F in Mapped<F> while the
    // output B in F: FnMut(&Row) -> Result<B, E> remains open. Forward
    // a caller's parameter in this case as well as under a reference.
    pub(super) fn infer_known_callable_inputs(
        &mut self,
        (callee, source): (Site, Site),
        (template, position): (CallTemplate, usize),
        mut operand: Term,
    ) -> Result<()> {
        if !self.checker.graph.has_source_sysroot() {
            return Ok(());
        }
        let (formal, depth) = {
            let types = &self.checker.typed.types;
            let Some(&parameter) = types.lists.get(template.parameters).get(position) else {
                return Ok(());
            };
            let mut referent = parameter;
            let mut depth = 0;
            while let Shape::Reference(_, _, inner) = types.get(referent) {
                referent = inner;
                depth += 1;
            }
            let Shape::Parameter(formal, _) = types.get(referent) else {
                return Ok(());
            };
            (formal, depth)
        };
        for _ in 0..depth {
            let Some(Shape::Reference(_, _, referent)) = self.shape(operand).1 else {
                return Ok(());
            };
            operand = referent;
        }
        let (operand, shape) = self.shape(operand);
        if matches!(shape, Some(Shape::Parameter(..)))
            && let Some(parameter) = operand.concrete()
        {
            return self.infer_forwarded_callable_arguments(
                (callee, source),
                (template, formal),
                parameter,
                depth != 0,
            );
        }
        if depth == 0 {
            return Ok(());
        }
        let signature = match shape {
            Some(Shape::Closure(_, signature, ..))
                if self.scratch.terms.find_root(signature).concrete().is_none() =>
            {
                signature
            }
            // The referent is the callable type parameter itself, so a
            // function item, a typed closure or an opaque callable
            // determines the bound's result as it does by value.
            Some(Shape::Item(..) | Shape::Closure(..) | Shape::Opaque(..)) => {
                return self.infer_callable_value_inputs(
                    (callee, source),
                    (template, Some(formal)),
                    operand,
                    None,
                );
            }
            _ => return Ok(()),
        };
        // A borrow of a stored closure does not type a closure expression at
        // this call. Feed the same contextual signature to its shared terms
        // before generic completion. Even an unquantified output can bind an
        // open result inside the closure before its owner is finalized.
        // The call still owes the full callable proof.
        let Some(CallableHint {
            signature: expected,
            ..
        }) = self.instantiate_callable_hint(callee, template, false, |_, parameter| {
            parameter == formal
        })?
        else {
            return Ok(());
        };
        if let Err(terms::Failure::Budget) =
            self.relate_callable_operand((signature, expected), Relation::ClosureInference)
        {
            return Err(self.checker.error(source, terms::Failure::Budget.message()));
        }
        Ok(())
    }

    pub(super) fn infer_callable_operand_inputs(
        &mut self,
        (callee, source): (Site, Site),
        (template, position): (CallTemplate, usize),
        operand: Term,
        preview: Option<Term>,
    ) -> Result<()> {
        let formal = self.call_type_parameter(template, position);
        if self.checker.graph.has_source_sysroot()
            && let Some(formal) = formal
        {
            // Passing &mut f by value can forward f's FnMut signature.
            // Preview its inputs and result just as for f itself. The
            // original reference must still satisfy the full call bound.
            let (value, shape) = self.shape(operand);
            // An operand of type &F can supply the same argument types
            // as a borrowed formal. A later adapter may need F's output
            // before its own associated type can be resolved.
            let borrowed = matches!(shape, Some(Shape::Reference(..)));
            let (value, shape) = if let Some(Shape::Reference(_, _, ty)) = shape {
                let referent = self.shape(ty);
                // In map(&read), the output parameter of FnMut is absent
                // from Map's type arguments. Relate it to the stored
                // closure's signature while those terms are still shared.
                if matches!(referent.1, Some(Shape::Closure(..))) {
                    return self.infer_callable_value_inputs(
                        (callee, source),
                        (template, Some(formal)),
                        referent.0,
                        preview,
                    );
                }
                referent
            } else {
                (value, shape)
            };
            if matches!(shape, Some(Shape::Parameter(..)))
                && let Some(parameter) = value.concrete()
            {
                return self.infer_forwarded_callable_arguments(
                    (callee, source),
                    (template, formal),
                    parameter,
                    borrowed,
                );
            }
        }
        self.infer_callable_value_inputs((callee, source), (template, formal), operand, preview)
    }

    /// Previews the signature of a callable operand of the call's type
    /// parameter `formal` against that parameter's callable bound.
    fn infer_callable_value_inputs(
        &mut self,
        (callee, source): (Site, Site),
        (template, formal): (CallTemplate, Option<DefId>),
        operand: Term,
        preview: Option<Term>,
    ) -> Result<()> {
        let (operand, shape) = self.shape(operand);
        let source_sysroot = self.checker.graph.has_source_sysroot();
        if source_sysroot
            && shape.is_none()
            && let Some(formal) = formal
            && let Syntax::Cast(_, annotation) = self.checker.syntax(source)
            && matches!(
                self.checker.syntax(source.child(annotation)),
                Syntax::InferType
            )
            && let Some(CallableHint { signature, .. }) =
                self.instantiate_callable_hint(callee, template, false, |_, parameter| {
                    parameter == formal
                })?
        {
            // A stored adapter can acquire the target of `item as _` from
            // a later use. Its pointer result can then determine an open
            // call argument, as for the mapped item of Iterator::map.
            self.scratch
                .deferred_callable_inference
                .ensure()
                .push((source, operand, signature));
            return Ok(());
        }
        let infer_closure = source_sysroot && matches!(shape, Some(Shape::Closure(..)));
        // Even a fully determined opaque operand can constrain an open
        // consumer through the argument and result types of its public bound.
        let public_opaque = matches!(shape, Some(Shape::Opaque(..)));
        let fixed_item = source_sysroot
            && operand.concrete().is_some()
            && matches!(shape, Some(Shape::Item(..)));
        if operand.concrete().is_some() && !infer_closure && !public_opaque && !fixed_item
            || !infer_closure && !matches!(shape, Some(Shape::Item(..) | Shape::Opaque(..)))
        {
            return Ok(());
        }
        if matches!(shape, Some(Shape::Item(def, signature, ..))
            if self.checker.typed.aggregates.constructors.contains_key(&def)
                && (!self.checker.graph.has_source_sysroot() || signature.concrete().is_some()))
        {
            // A settled constructor already has its nominal result.
            // Other source constructors can still infer it from the bound.
            return Ok(());
        }
        let expected = if let Some(preview) = preview.filter(|_| infer_closure) {
            // A closure with a complete signature can still determine the
            // enclosing call's type arguments. Reuse the signature that
            // supplied its contextual input types.
            preview
        } else {
            let Some(formal) = formal else {
                return Ok(());
            };
            // The output of a nullary initializer can be the input of
            // the next closure. Its body needs that type before method
            // lookup, even when the initializer is a concrete item.
            let initializer = fixed_item
                && matches!(shape, Some(Shape::Item(_, signature, ..))
                if matches!(self.shape(signature).1, Some(Shape::Function {
                    binders: 0, parameters: store::List::EMPTY, ..
                })));
            let Some(CallableHint { signature, .. }) = self.instantiate_callable_hint(
                callee,
                template,
                fixed_item && !initializer,
                |_, parameter| parameter == formal,
            )?
            else {
                return Ok(());
            };
            signature
        };
        // Leave already determined signatures to the ordinary callable proof.
        if (fixed_item || infer_closure && operand.concrete().is_some())
            && expected.concrete().is_some()
        {
            return Ok(());
        }
        let actual = match shape {
            Some(Shape::Item(_, signature, ..) | Shape::Closure(_, signature, ..)) => signature,
            Some(Shape::Opaque(id, _, regions, arguments)) => {
                let Some((signature, _)) = self.infer_opaque_operand_signature(
                    source,
                    id,
                    regions,
                    arguments,
                    operand.concrete().is_some(),
                )?
                else {
                    return Ok(());
                };
                signature
            }
            _ => unreachable!(),
        };
        // The public signatures can constrain types while the caller still
        // owes the complete call-trait and region proofs.
        let kind = if infer_closure {
            Relation::ClosureInference
        } else {
            Relation::CallableInference { inputs_only: false }
        };
        let relation = self.relate_callable_operand((actual, expected), kind);
        let source_callable = self.checker.for_lowir && source_sysroot;
        let relation = if matches!(relation, Err(terms::Failure::Mismatch))
            && matches!(shape, Some(Shape::Item(def, ..))
            if self.checker.typed.traits.method_traits.contains_key(&def)
                || source_callable && !fixed_item
                    && self.scratch.local_projections.pending.as_deref().is_some_and(|work| {
                        work.has_call_projections(self.transparent(source))
                    })) {
            // The input can settle an item argument on which its result
            // projection depends. The ordinary call-trait proof still
            // opens the item binder and checks the result in the caller.
            self.relate_callable_operand(
                (actual, expected),
                Relation::CallableInference { inputs_only: true },
            )
        } else {
            relation
        };
        if let Err(terms::Failure::Budget) = relation {
            return Err(self.checker.error(source, terms::Failure::Budget.message()));
        }
        if relation.is_ok()
            && self.checker.for_lowir
            && matches!(shape, Some(Shape::Item(..)))
            && matches!(self.shape(expected).1, Some(Shape::Function { result, .. })
                if self.scratch.terms.find_root(result).concrete().is_none())
            && matches!(self.shape(actual).1, Some(Shape::Function { binders, .. }) if binders != 0)
        {
            // When every binder slot in the item's result is fixed by the
            // caller's inputs, lift its shape into the caller before the
            // enclosing call settles opaque return obligations.
            let checkpoint = self.scratch.terms.checkpoint();
            let inferred = self.scratch.terms.infer_callback_result(
                &mut self.checker.typed.types,
                actual,
                expected,
            );
            self.scratch
                .terms
                .resolve_checkpoint(checkpoint, inferred.is_ok());
            if let Err(terms::Failure::Budget) = inferred {
                return Err(self.checker.error(source, terms::Failure::Budget.message()));
            }
            // Matching inputs can succeed while a borrowed result cannot
            // yet leave the item's binder. An enclosing call can supply
            // the missing result type after this preview.
            self.scratch
                .deferred_callable_inference
                .ensure()
                .push((source, actual, expected));
        }
        if relation.is_ok() {
            match shape {
                // A contextual signature can settle a function item's
                // generic inputs before the enclosing call checks its bounds.
                Some(Shape::Item(..)) if !fixed_item => {
                    self.settle_callable_results(self.transparent(source))?;
                }
                Some(Shape::Opaque(id, _, regions, arguments)) if operand.concrete().is_none() => {
                    self.infer_opaque_output_equations(source, id, regions, arguments)?;
                }
                Some(Shape::Item(..) | Shape::Opaque(..) | Shape::Closure(..)) => {}
                _ => unreachable!(),
            }
        }
        Ok(())
    }

    fn infer_forwarded_callable_arguments(
        &mut self,
        (callee, source): (Site, Site),
        (template, formal): (CallTemplate, DefId),
        parameter: TypeId,
        borrowed: bool,
    ) -> Result<()> {
        let types = &self.checker.typed.types;
        let terms = &self.scratch.terms;
        let actuals = terms.item_arguments(types, template.item, template.arguments);
        let infer_const = actuals
            .iter()
            .any(|arg| matches!(arg, Argument::Const(ConstArgument::Infer(_))));
        if !infer_const && !actuals.iter().any(|&arg| {
            matches!(arg, Argument::Type(ty) if terms.find_root(ty).concrete().is_none())
        }) {
            return Ok(());
        }
        let Some(actual) = self.forwarded_callable_signature(source, parameter)? else {
            return Ok(());
        };
        // A reference tied to a callback input cannot be projected outside
        // its binder. Its referent can still determine a call argument.
        let Some(Shape::Function {
            binders, result, ..
        }) = self.shape(actual).1
        else {
            return Ok(());
        };
        // An aggregate output can carry a type parameter that no input
        // names directly, as in a forwarded Result<Batch<A, Q>, E>.
        let infer_type = borrowed
            || matches!(
                self.shape(result).1,
                Some(Shape::Reference(..) | Shape::Aggregate(..))
            );
        if !infer_const && !infer_type && binders == 0 {
            return Ok(());
        }
        let Some(CallableHint {
            signature: expected,
            ..
        }) = self.instantiate_callable_hint(callee, template, true, |_, parameter| {
            parameter == formal
        })?
        else {
            return Ok(());
        };
        if expected.concrete().is_some() {
            return Ok(());
        }
        let types = &self.checker.typed.types;
        let terms = &mut self.scratch.terms;
        let checkpoint = terms.checkpoint();
        let relation = terms.relate(
            types,
            actual,
            expected,
            Relation::CallableInference { inputs_only: false },
            true,
        );
        // Only carry solutions independent of the callback's bound regions
        // out of the preview. The full callable and lifetime proofs still run.
        let mut consts = Vec::new();
        let mut inferred = Vec::new();
        if relation.is_ok() {
            // The predicate passed to find can constrain a literal nested
            // inside the item tuple even if the predicate returns bool.
            inferred.extend(terms.numeric_solutions(&checkpoint));
            let count = terms
                .item_arguments(types, template.item, template.arguments)
                .len();
            for index in 0..count {
                let argument =
                    terms.item_arguments(types, template.item, template.arguments)[index];
                match argument {
                    Argument::Type(var) if infer_type && var.concrete().is_none() => {
                        if let Some(value) = terms.find_root(var).concrete() {
                            inferred.push((var, value));
                        }
                    }
                    Argument::Const(var @ ConstArgument::Infer(_)) => {
                        let value = terms.const_root(var);
                        if !matches!(value, ConstArgument::Infer(_)) {
                            consts.push((var, value));
                        }
                    }
                    _ => {}
                }
            }
        }
        terms.resolve_checkpoint(checkpoint, false);
        if matches!(relation, Err(terms::Failure::Budget)) {
            return Err(self.checker.error(source, terms::Failure::Budget.message()));
        }
        for (var, value) in consts {
            terms
                .unify_consts(var, value)
                .map_err(|failure| self.checker.error(source, failure.message()))?;
        }
        for (var, value) in inferred {
            // A caller lifetime sits one binder farther out in the callback.
            // Discard solutions that would let a callback-local borrow escape.
            if let Some([value]) = rebase_callable_types(
                &mut self.checker.typed.types,
                &mut self.scratch.substitutions,
                [value],
                u32::from(binders != 0),
            ) {
                self.relate(var, value.into(), Relation::TraitEqual, source)?;
            }
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn relate_callable_operand(
        &mut self,
        (actual, expected): (Term, Term),
        relation: Relation,
    ) -> std::result::Result<(), terms::Failure> {
        let terms = &mut self.scratch.terms;
        let checkpoint = terms.checkpoint();
        let result = terms.relate(&self.checker.typed.types, actual, expected, relation, true);
        terms.resolve_checkpoint(checkpoint, result.is_ok());
        result
    }

    pub(in crate::names::types::body) fn finish_deferred_callable_inference(
        &mut self,
    ) -> Result<()> {
        let Some(pending) = self.scratch.deferred_callable_inference.take() else {
            return Ok(());
        };
        for (source, actual, expected) in *pending {
            // A callable bound alone cannot select the cast target.
            if self.shape(actual).1.is_none() {
                continue;
            }
            match self.relate_callable_operand(
                (actual, expected),
                Relation::CallableInference { inputs_only: false },
            ) {
                Ok(()) => self.settle_callable_results(self.transparent(source))?,
                Err(terms::Failure::Budget) => {
                    return Err(self.checker.error(source, terms::Failure::Budget.message()));
                }
                Err(_) => {}
            }
        }
        Ok(())
    }

    fn infer_opaque_output_equations(
        &mut self,
        source: Site,
        id: store::OpaqueId,
        regions: store::List,
        arguments: store::List,
    ) -> Result<()> {
        let Some(output) = self.checker.graph.role(Role::FnOnceOutput) else {
            return Ok(());
        };
        let declaration = self
            .checker
            .typed
            .opaque_returns
            .as_ref()
            .ok_or(Missing("opaque return table"))?
            .get(id);
        if declaration.parent.is_some() || arguments == store::List::EMPTY {
            return Ok(());
        }
        // The enclosing call may have supplied inputs that were still open
        // when the opaque producer's operands were checked. Use its captured
        // arguments to infer the producer's result from this body's premises.
        let mut substitution = None;
        let count = self.checker.owner_predicates(id.owner).len();
        for index in 0..count {
            let Predicate::ForAll(clause) = self.checker.owner_predicates(id.owner)[index].1 else {
                continue;
            };
            let clause = self.checker.typed.quantified(clause);
            let Predicate::ProjectionEq(left, right) = clause.predicate else {
                continue;
            };
            let crate_data = &self.checker.typed;
            let types = &crate_data.types;
            if !matches!(types.get(left), Shape::Projection(member, ..) if member == output) {
                continue;
            }
            let Shape::Parameter(formal, _) = types.get(right) else {
                continue;
            };
            let terms = &mut self.scratch.terms;
            let generics = &self.checker.generics;
            let captured = terms.deferred_arguments(arguments);
            let Some(Argument::Type(result)) =
                function_argument(generics, None, None, id.owner, captured, formal)
            else {
                continue;
            };
            if terms.find_root(result).concrete().is_some() {
                continue;
            }
            if substitution.is_none() {
                let declaration = crate_data
                    .opaque_returns
                    .as_ref()
                    .ok_or(Missing("opaque return table"))?
                    .get(id);
                substitution = Some((
                    captured.to_vec(),
                    declaration.region_arguments(types.region_lists.get(regions)),
                ));
            }
            let (actuals, lifetimes) = substitution
                .as_mut()
                .ok_or(Missing("opaque output substitution"))?;
            let types = &mut self.checker.typed.types;
            finish_known_arguments((terms, types), self.checker.graph, source, actuals)?;
            let argument =
                |formal| function_argument(generics, None, None, id.owner, actuals, formal);
            if !types
                .generic_inputs(left)
                .into_iter()
                .all(|formal| match argument(formal) {
                    Some(Argument::Type(term)) => term.concrete().is_some(),
                    Some(Argument::Const(value)) => value.is_closed(),
                    None => false,
                })
            {
                continue;
            }
            let Some(projection) =
                Substitute::new(types, terms, self.checker.graph, source, argument)
                    .with_region_captures(lifetimes)
                    .reuse(&mut self.scratch.call_substitution, |substitute| {
                        substitute.apply_at_depth(left, 1)
                    })?
                    .concrete()
            else {
                continue;
            };
            if lifetimes.contains(&Region::Erased)
                && self.scratch.region_types.any_free_region(
                    &self.checker.typed,
                    projection,
                    |region| region == Region::Erased,
                )
            {
                continue;
            }
            self.prepare_trait_assumptions()?;
            let mut actual = [projection];
            self.scratch.trait_work.assumptions.normalize_equations(
                self.checker,
                source,
                &mut actual,
                1,
            )?;
            let types = &mut self.checker.typed.types;
            if !types.contains_projection(actual[0])
                && let Some([actual]) =
                    rebase_callable_types(types, &mut self.scratch.substitutions, actual, 1)
            {
                // An output that mentions the quantified input cannot
                // determine an argument outside that binder. The actual
                // producer call still owes its full quantified proof.
                self.relate(result, actual.into(), Relation::Equal, source)?;
                self.infer_opaque_result_dependencies(source, id.owner, formal, actuals)?;
            }
        }
        Ok(())
    }

    fn infer_opaque_result_dependencies(
        &mut self,
        source: Site,
        owner: DefId,
        result: DefId,
        arguments: &[Argument],
    ) -> Result<()> {
        // Learning the callback result can expose a second associated type
        // used by the producer's return. Reuse the current call arguments.
        let count = self.checker.owner_predicates(owner).len();
        for index in 0..count {
            let Predicate::ProjectionEq(left, right) =
                self.checker.owner_predicates(owner)[index].1
            else {
                continue;
            };
            let types = &self.checker.typed.types;
            if matches!(types.get(left), Shape::Projection(_, subject, store::List::EMPTY, store::List::EMPTY)
                if matches!(types.get(subject), Shape::Parameter(parameter, _) if parameter == result))
                && matches!(types.get(right), Shape::Parameter(parameter, _)
                    if matches!(self.function_argument(owner, arguments, parameter), Some(Argument::Type(term))
                        if self.scratch.terms.find_root(term).concrete().is_none()))
            {
                self.constrain_call_projection(
                    source,
                    owner,
                    (left, right, false, false),
                    arguments,
                )?;
            }
        }
        Ok(())
    }

    pub(super) fn infer_opaque_operand_signature(
        &mut self,
        source: Site,
        id: store::OpaqueId,
        regions: store::List,
        arguments: store::List,
        closed: bool,
    ) -> Result<Option<(Term, CallTrait)>> {
        let typed = &self.checker.typed;
        let declaration = typed
            .opaque_returns
            .as_ref()
            .ok_or(Missing("opaque return table"))?
            .get(id);
        // A trait method's result is refined by dispatch. Inherent
        // results already carry their parent's arguments in place.
        if declaration.trait_result
            || (declaration.parent.is_some() && !self.checker.graph.has_source_sysroot())
        {
            return Ok(None);
        }
        let selected = self.checker.contextual_call_signature(
            declaration.bounds.iter().map(|&(_, predicate)| predicate),
            |ty| {
                // Each clause describes this declaration with its captures at
                // the depth of that clause's binder.
                matches!(typed.types.get(ty), Shape::Opaque(owner, ..) if owner == id)
            },
        );
        let Some((signature, binders)) = selected else {
            return Ok(None);
        };
        let kind = match signature {
            ContextualCallable::Function(_, kind) | ContextualCallable::Source { kind, .. } => kind,
        };
        let signature = self.contextual_callable_type(signature, binders);
        let typed = &mut self.checker.typed;
        let terms = &mut self.scratch.terms;
        let actuals = if closed {
            typed.types.arguments.get(arguments)
        } else {
            terms.deferred_arguments(arguments)
        }
        .to_vec();
        let declaration = typed
            .opaque_returns
            .as_ref()
            .ok_or(Missing("opaque return table"))?
            .get(id);
        let parent = declaration.parent;
        let regions = declaration.region_arguments(typed.types.region_lists.get(regions));
        let generics = &self.checker.generics;
        let mut pending = Vec::new();
        let actual = Substitute::new(
            &mut typed.types,
            terms,
            self.checker.graph,
            source,
            |parameter| function_argument(generics, None, parent, id.owner, &actuals, parameter),
        )
        .with_region_captures(&regions)
        .collect_projections(&mut pending)
        .apply_callable(signature, false, &mut self.scratch.call_substitution)?;
        self.resolve_call_projections(source, actual, pending, false, ProjectionInputs::Fixed)
            .map(|signature| Some((signature, kind)))
    }

    // A closure can return an opaque value with a still-unknown capture.
    // Its parent goal supplies trait inputs, but the call's associated
    // equality can be the only constraint on another capture. Revisit
    // only those sites once the regular trait worklist stops advancing.
    pub(in crate::names::types::body) fn infer_pending_operand_equations(
        &mut self,
        pending: Option<&[super::super::traits::Obligation]>,
    ) -> Result<bool> {
        if self.scratch.generic_items.is_empty() || self.checker.typed.opaque_returns.is_none() {
            return Ok(false);
        }
        let terms = &self.scratch.terms;
        let mut sites = crate::fasthash::HashSet::default();
        let mut receivers = crate::fasthash::HashSet::default();
        let parked = pending
            .is_none()
            .then_some(&self.scratch.trait_work)
            .into_iter()
            .flat_map(super::super::traits::TraitWork::parked_obligations);
        for (site, goal) in pending.unwrap_or_default().iter().chain(parked) {
            let root = terms.find_root(goal.subject);
            if root.concrete().is_none()
                && matches!(
                    terms.shape(&self.checker.typed.types, root),
                    Some(
                        Shape::Opaque(..)
                            | Shape::Aggregate(..)
                            | Shape::Tuple(..)
                            | Shape::Item(..)
                    )
                )
            {
                sites.insert(*site);
                if matches!(
                    terms.shape(&self.checker.typed.types, root),
                    Some(Shape::Opaque(..))
                ) {
                    receivers.insert(root);
                }
            }
        }
        if sites.is_empty() {
            return Ok(false);
        }
        let mut progress = false;
        for index in 0..self.scratch.generic_items.len() {
            let (site, item) = self.scratch.generic_items[index];
            let (item, Some(Shape::Item(def, signature, arguments, _))) = self.shape(item) else {
                continue;
            };
            // Dispatch is recorded at the method call, while the producer's
            // equality belongs to the callee that returned this receiver.
            // A different call of the same producer has its own captures.
            let produces_receiver = !receivers.is_empty()
                && matches!(self.shape(signature).1,Some(Shape::Function{result,..})
                    if receivers.contains(&self.scratch.terms.find_root(result)));
            if !sites.contains(&site) && !produces_receiver {
                continue;
            }
            let predicates = self.scratch.generic_predicates.get(&(site, def));
            let declared = self.checker.owner_predicates(def);
            let equations: Vec<_> = predicates
                .iter()
                .flat_map(|predicates| predicates.iter().copied())
                .chain(
                    declared
                        .iter()
                        .filter(|_| predicates.is_none())
                        .map(|&(_, p)| p),
                )
                .filter(|predicate| matches!(predicate, Predicate::ProjectionEq(..)))
                .collect();
            progress |= self.infer_operand_equations(site, def, (item, arguments), &equations)?;
        }
        Ok(progress)
    }

    fn infer_operand_equations(
        &mut self,
        site: Site,
        def: DefId,
        (item, arguments): (Term, store::List),
        predicates: &[Predicate],
    ) -> Result<bool> {
        if self.checker.typed.opaque_returns.is_none() {
            return Ok(false);
        }
        let terms = &self.scratch.terms;
        let types = &self.checker.typed.types;
        let actuals = terms.item_arguments(types, item, arguments);
        // A projection of a closed, ordinary operand is already handled
        // by call-result inference. Leave it off the open-equation path.
        if !predicates.iter().any(|&predicate| {
            let Predicate::ProjectionEq(left, _) = predicate else {
                return false;
            };
            let Shape::Projection(_, subject, store::List::EMPTY, inputs) = types.get(left) else {
                return false;
            };
            let Shape::Parameter(parameter, _) = types.get(subject) else {
                return false;
            };
            let Some(Argument::Type(ty)) = self.function_argument(def, actuals, parameter) else {
                return false;
            };
            let root = terms.find_root(ty);
            match terms.shape(types, root) {
                Some(Shape::Opaque(..)) => true,
                Some(Shape::Aggregate(..) | Shape::Tuple(..) | Shape::Item(..)) => {
                    root.concrete().is_none() && inputs != store::List::EMPTY
                }
                _ => false,
            }
        }) {
            return Ok(false);
        }
        let mut actuals = actuals.to_vec();
        finish_known_arguments(
            (&mut self.scratch.terms, &mut self.checker.typed.types),
            self.checker.graph,
            site,
            &mut actuals,
        )?;
        let mut progress = false;
        for &predicate in predicates {
            if let Predicate::ProjectionEq(left, right) = predicate {
                progress |= self.infer_open_operand_equation(site, def, &actuals, (left, right))?;
            }
        }
        Ok(progress)
    }

    // A public opaque equality can expose the parameter directly.
    // Otherwise use the same preview as an open implementation premise.
    // The call still proves the complete trait and equation.
    fn infer_open_operand_equation(
        &mut self,
        source: Site,
        def: DefId,
        actuals: &[Argument],
        (left, right): (TypeId, TypeId),
    ) -> Result<bool> {
        let types = &self.checker.typed.types;
        let Shape::Projection(member, subject, store::List::EMPTY, inputs) = types.get(left) else {
            return Ok(false);
        };
        let Shape::Parameter(formal, _) = types.get(subject) else {
            return Ok(false);
        };
        let Some(Argument::Type(operand)) = self.function_argument(def, actuals, formal) else {
            return Ok(false);
        };
        let terms = &self.scratch.terms;
        if types.arguments.family_arguments(inputs) != (store::List::EMPTY, store::List::EMPTY) {
            return Ok(false);
        }
        let Some(capture) = self.checker.opaque_result_capture(
            terms,
            operand,
            member,
            types.arguments.get(inputs),
            |p| self.function_argument(def, actuals, p),
        ) else {
            let root = terms.find_root(operand);
            // A specialized predicate already contains this invocation's
            // lifetimes. A producer or adapter can need its full error type
            // (for example Mark<&'i T>) to infer a remaining capture.
            // A written predicate still names the callee's own lifetimes.
            let specialized = matches!(
                terms.shape(types, root),
                Some(Shape::Opaque(..) | Shape::Aggregate(..) | Shape::Tuple(..))
            ) && self.scratch.generic_predicates.contains_key(&(source, def));
            // A settled opaque operand can forward its output through
            // another projection (e.g. impl Action<I, Output = F::Output>).
            // Preview it once the caller has supplied its input.
            let preview = match terms.shape(types, root) {
                Some(Shape::Opaque(..)) if root.concrete().is_some() => {
                    if let Shape::Parameter(parameter, _) = types.get(right)
                        && let Some(Argument::Type(output)) =
                            self.function_argument(def, actuals, parameter)
                    {
                        terms.variable_class(terms.find_root(output)) == Some(Class::Any)
                    } else {
                        false
                    }
                }
                Some(
                    Shape::Opaque(..) | Shape::Aggregate(..) | Shape::Tuple(..) | Shape::Item(..),
                ) => root.concrete().is_none(),
                _ => false,
            };
            if preview
                && (specialized || !types.has_regions(left) && !types.has_regions(right))
                && !self.checker.typed.traits.method_traits.contains_key(&def)
                && !self.checker.inherent.methods.contains_key(&def)
                && (matches!(types.get(right), Shape::Parameter(..))
                    || specialized
                        && matches!(
                            types.get(right),
                            Shape::Aggregate(..) | Shape::Reference(..) | Shape::Tuple(..)
                        )
                        && !types.contains_projection(right))
                && inputs != store::List::EMPTY
            {
                // The implementation's premises can connect a callback's
                // signature to the associated result of a tuple or adapter.
                return declarations::traits::TraitProof::infer_open_condition_equation(
                    self.checker,
                    source,
                    &mut self.scratch.terms,
                    &self.scratch.trait_work.assumptions,
                    [left, right],
                    (def, &[], actuals),
                );
            }
            return Ok(false);
        };
        // An equality such as F: Parser<I, Error = E> can connect two
        // still-open slots. Either the operand or a later use of E can
        // determine their common type. The direct equality has matched
        // the caller's exact trait inputs. An empty slot can inherit the
        // capture's borrows with the type, including the error lifetime.
        let capture = terms.find_root(capture);
        if let Shape::Parameter(destination, _) = types.get(right)
            && let Some(Argument::Type(target)) = self.function_argument(def, actuals, destination)
            && terms.variable_class(terms.find_root(target)) == Some(Class::Any)
            && terms.find_root(target) != capture
            && (terms.variable_class(capture) == Some(Class::Any)
                || capture
                    .concrete()
                    .is_some_and(|ty| !types.contains_projection(ty)))
        {
            self.relate(target, capture, Relation::Equal, source)?;
            return Ok(true);
        }
        if terms.variable_class(capture) != Some(Class::Any) {
            return Ok(false);
        }
        let generics = &self.checker.generics;
        let method = self.checker.typed.traits.method_traits.get(&def).copied();
        let implementation = self.checker.inherent.methods.get(&def).copied();
        let Some(ty) = Substitute::new(
            &mut self.checker.typed.types,
            &mut self.scratch.terms,
            self.checker.graph,
            source,
            |p| function_argument(generics, method, implementation, def, actuals, p),
        )
        .apply_reusing(right, &mut self.scratch.call_substitution)?
        .concrete() else {
            return Ok(false);
        };
        let mut result = [ty];
        self.scratch.trait_work.assumptions.normalize_equations(
            self.checker,
            source,
            &mut result,
            0,
        )?;
        let [ty] = result;
        let types = &self.checker.typed.types;
        // Only an instantiated predicate can provide the caller's regions.
        if types.contains_projection(ty)
            || (types.has_regions(ty)
                && !self.scratch.generic_predicates.contains_key(&(source, def)))
        {
            return Ok(false);
        }
        self.relate(capture, ty.into(), Relation::Equal, source)?;
        Ok(true)
    }

    /// The callee's associated equalities infer its open type arguments.
    /// An equality whose subject another equality determines, as `G` in
    /// `P: Elem<Item = G>, G: Elem<Item = Opt<N>>`, applies once that
    /// argument settles, so repeat while a pass settles another argument, as
    /// rustc's fulfillment does until no obligation makes progress. Each
    /// repetition settles at least one more argument.
    pub(super) fn infer_call_output_equations(
        &mut self,
        source: Site,
        item: Term,
        result: Term,
    ) -> Result<()> {
        let mut open = self.open_call_arguments(item);
        loop {
            self.infer_call_output_equations_once(source, item, result)?;
            let remaining = self.open_call_arguments(item);
            if remaining == 0 || remaining >= open {
                return Ok(());
            }
            open = remaining;
        }
    }

    /// The number of the call's type arguments that inference has not settled.
    fn open_call_arguments(&mut self, item: Term) -> usize {
        let (item, Some(Shape::Item(_, _, arguments, _))) = self.shape(item) else {
            return 0;
        };
        let terms = &self.scratch.terms;
        terms
            .item_arguments(&self.checker.typed.types, item, arguments)
            .iter()
            .filter(|&&argument| {
                matches!(argument, Argument::Type(ty) if terms.find_root(ty).concrete().is_none())
            })
            .count()
    }

    // An adapter may have a known head but still depend on a
    // callback's result. A tuple result already exposes its fields,
    // even if some of the fields have yet to settle.
    fn producer_inputs_ready(&self, root: Term) -> bool {
        let terms = &self.scratch.terms;
        let types = &self.checker.typed.types;
        let shape = |term| terms.shape(types, terms.find_root(term));
        let Some(Shape::Aggregate(_, _, _, arguments)) = shape(root) else {
            return false;
        };
        terms.item_arguments(types, root, arguments).iter().all(|&arg| match arg {
            Argument::Type(ty) => match shape(ty) {
                Some(Shape::Closure(_, signature, ..)) => matches!(
                    shape(signature), Some(Shape::Function { result, .. }) if shape(result).is_some()
                ),
                Some(_) => true,
                None => false,
            },
            Argument::Const(value) => value.is_closed(),
        })
    }

    fn projected_result_ready(
        &self,
        def: DefId,
        actuals: &[Argument],
        result: Term,
        mut predicates: impl Iterator<Item = Predicate>,
        refers_to_result: &impl Fn(TypeId) -> bool,
    ) -> bool {
        let types = &self.checker.typed.types;
        // A known producer head can relate a collection's item to
        // its own open element. Use that shape before a later insertion
        // supplies a narrower type, such as an array instead of a slice.
        let projected_input = |formal| match self.function_argument(def, actuals, formal) {
            Some(Argument::Type(ty)) => {
                let terms = &self.scratch.terms;
                let root = terms.find_root(ty);
                root.concrete().is_some() || self.producer_inputs_ready(root)
            }
            Some(Argument::Const(value)) => value.is_closed(),
            None => false,
        };
        self.checker.for_lowir
            && result.concrete().is_none()
            && matches!(
                self.scratch.terms.shape(types, result),
                Some(Shape::Aggregate(..))
            )
            && predicates.any(|predicate| {
                let Predicate::Trait(required) = predicate else {
                    return false;
                };
                refers_to_result(required.subject)
                    && required.contains_projection(types)
                    && types.arguments.get(required.arguments).iter().all(
                        |&argument| match argument {
                            Argument::Type(ty) => ty.concrete().is_some_and(|ty| {
                                !types.contains_projection(ty)
                                    || types.generic_inputs(ty).into_iter().all(projected_input)
                            }),
                            Argument::Const(_) => true,
                        },
                    )
            })
    }

    fn infer_call_output_equations_once(
        &mut self,
        source: Site,
        item: Term,
        result: Term,
    ) -> Result<()> {
        if self.checker.typed.traits.results.is_none() {
            return Ok(());
        }
        let (item, Some(Shape::Item(def, _, arguments, _))) = self.shape(item) else {
            return Ok(());
        };
        let written = self.checker.owner_predicates(def);
        let specialized = self.scratch.generic_predicates.get(&(source, def));
        let predicates = || {
            specialized
                .iter()
                .flat_map(|predicates| predicates.iter().copied())
                .chain(
                    written
                        .iter()
                        .filter(|_| specialized.is_none())
                        .map(|&(_, predicate)| predicate),
                )
        };
        let types = &self.checker.typed.types;
        let actuals = self.scratch.terms.item_arguments(types, item, arguments);
        let result = self.scratch.terms.find_root(result);
        let infer_partial_nominal = self.checker.typed.traits.inferred_impl_parameters.is_some();
        let infer_arguments = self.checker.for_lowir
            && predicates().any(|predicate| {
                matches!(predicate, Predicate::ProjectionEq(..))
                    || quantified_equation(&self.checker.typed, predicate).is_some()
            })
            && actuals.iter().any(|&argument| {
                matches!(argument, Argument::Type(ty) if self.scratch.terms.find_root(ty).concrete().is_none())
            });
        if result.concrete().is_some() && !infer_partial_nominal && !infer_arguments {
            return Ok(());
        }
        let refers_to_result = |ty| {
            result.concrete().is_none()
                && matches!(types.get(ty), Shape::Parameter(formal, _)
                if matches!(self.function_argument(def, actuals, formal),
                    Some(Argument::Type(ty)) if self.scratch.terms.find_root(ty) == result))
        };
        let open_parameter = |formal| {
            matches!(self.function_argument(def, actuals, formal),
            Some(Argument::Type(ty)) if self.scratch.terms.find_root(ty).concrete().is_none())
        };
        let settled_parameter = |formal| match self.function_argument(def, actuals, formal) {
            Some(Argument::Type(ty)) => self.scratch.terms.find_root(ty).concrete().is_some(),
            Some(Argument::Const(value)) => value.is_closed(),
            None => false,
        };
        let projected_result_premise =
            self.projected_result_ready(def, actuals, result, predicates(), &refers_to_result);
        let callable_output = self.checker.graph.callable_output_member();
        let written_lifetimes = specialized.is_none();
        let mut equations: Vec<_> = predicates()
            .filter_map(|predicate| {
                let Predicate::ProjectionEq(left, right) = predicate else {
                    return None;
                };
                let Shape::Projection(member, subject, lifetimes, arguments) = types.get(left)
                else {
                    return None;
                };
                if refers_to_result(right) || refers_to_result(subject) {
                    return Some((left, right, None, false));
                }
                // A returned container can hold the projected operand itself.
                // Keep P::Item = T connected to P in a result such as Option<P>
                // until a later pattern supplies its tuple arity.
                let terms = &self.scratch.terms;
                if infer_arguments
                    && arguments == store::List::EMPTY && lifetimes == store::List::EMPTY
                    && matches!(types.get(right), Shape::Parameter(..) | Shape::Projection(..))
                    && let Shape::Parameter(formal, _) = types.get(subject)
                    && let Some(Argument::Type(input)) = self.function_argument(def, actuals, formal)
                    && terms.variable_class(terms.find_root(input)) == Some(Class::Any)
                    && let Some(Shape::Aggregate(_, _, _, args)) = terms.shape(types, result)
                    && terms.item_arguments(types, result, args).iter().any(|&arg| {
                        matches!(arg, Argument::Type(ty) if terms.find_root(ty) == terms.find_root(input))
                    })
                {
                    return Some((left, right, None, false));
                }
                let (destination, reference) = match types.get(right) {
                    Shape::Reference(_, _, pointee) => (types.get(pointee), true),
                    shape => (shape, false),
                };
                let infer_destination =
                    infer_arguments && fixes_open_parameter(types, right, &open_parameter);
                let fixed_inputs = || {
                    types.arguments.family_arguments(arguments)
                        == (store::List::EMPTY, store::List::EMPTY)
                        && types
                            .arguments
                            .get(arguments)
                            .iter()
                            .all(|&argument| match argument {
                                Argument::Type(ty) => ty.concrete().is_some_and(|ty| {
                                    !types.has_regions(ty)
                                        && (!types.contains_projection(ty)
                                            || callable_output == Some(member))
                                }),
                                Argument::Const(value) => value.is_closed(),
                            })
                };
                if infer_arguments
                    && lifetimes == store::List::EMPTY
                    && let Shape::Parameter(formal, _) = types.get(subject)
                    && let Some(Argument::Type(operand)) =
                        self.function_argument(def, actuals, formal)
                    && self.checker.has_open_resumable_projection(
                        &self.scratch.terms,
                        member,
                        operand,
                    )
                {
                    // Generated projections share the frame's inference terms.
                    // Apply the call equation before numeric fallback.
                    return Some((left, right, Some((operand, false)), false));
                }
                if infer_arguments
                    && lifetimes == store::List::EMPTY
                    && match destination {
                        Shape::Aggregate(..)
                        | Shape::Tuple(..)
                        | Shape::Array(..)
                        | Shape::DependentArray(..)
                            if !reference
                                && !types.has_regions(right)
                                && (self.checker.graph.has_source_sysroot()
                                    || !types.contains_projection(right))
                                && types.has_parameters(right) =>
                        {
                            types.type_parameters(right).into_iter().any(open_parameter)
                        }
                        // A parameter, a projection or a structured result
                        // the operand's settled result can fix.
                        _ => infer_destination,
                    }
                    && match types.get(subject) {
                        Shape::Parameter(parent, _) => settled_parameter(parent),
                        Shape::Reference(_, region, inner)
                            if !written_lifetimes || region == Region::Static =>
                        {
                            matches!(
                                types.get(inner),
                                Shape::Parameter(parent, _) if settled_parameter(parent)
                            )
                        }
                        Shape::Projection(..)
                            if !types.has_regions(left) && arguments == store::List::EMPTY =>
                        {
                            // Normalize the receiver only after its own inputs are settled.
                            types
                                .generic_inputs(subject)
                                .into_iter()
                                .all(settled_parameter)
                        }
                        _ => false,
                    }
                    && fixed_inputs()
                {
                    // A settled operand or result can determine another type
                    // argument through its declared associated equality.
                    return Some((left, right, None, reference));
                }
                // A structured operand can still share inference terms with its
                // associated result. Keep the equation when that result is open
                // too, also when the trait takes the call's lifetimes, as in
                // serde's `S: DeserializeSeed<'a, Value = T>` with `S` an open
                // `PhantomData<_>`: the sole impl for that head fixes `T`.
                if !(infer_partial_nominal || infer_arguments)
                    || arguments != store::List::EMPTY
                        && !(callable_output == Some(member) && fixed_inputs())
                    || types.contains_projection(right) && !infer_arguments
                {
                    return None;
                }
                let root = self.structured_projection_operand(
                    (def, actuals),
                    (subject, member),
                    callable_output,
                    (written_lifetimes, infer_arguments, infer_destination),
                )?;
                Some((
                    left,
                    right,
                    Some((root, infer_destination)),
                    reference && infer_destination,
                ))
            })
            .collect();
        if infer_arguments {
            let predicates: Vec<_> = predicates().collect();
            let call = (item, arguments);
            self.infer_operand_equations(source, def, call, &predicates)?;
            self.infer_normalized_call_equations(source, def, call, &predicates, false)?;
        }
        self.retain_call_output_equations(source, &mut equations, written_lifetimes)?;
        if equations.is_empty() {
            if projected_result_premise {
                // A result bound can infer a collection's element type
                // as soon as its projected operand is known. Keep open
                // operands deferred until their callable arguments settle.
                self.advance_callable_traits()?;
            }
            return Ok(());
        }
        let actuals = self
            .scratch
            .terms
            .item_arguments(&self.checker.typed.types, item, arguments)
            .to_vec();
        self.advance_callable_traits()?;
        equations
            .into_iter()
            .try_for_each(|(left, right, subject, reference)| {
                self.constrain_call_projection(
                    source,
                    def,
                    (left, right, subject.is_some(), reference),
                    &actuals,
                )
            })?;
        if infer_arguments && self.checker.typed.traits.method_traits.contains_key(&def) {
            // An argument's associated equality can wake the dispatch proof,
            // which may determine the receiver before its next use.
            self.advance_callable_traits()?;
        }
        Ok(())
    }

    fn structured_projection_operand(
        &self,
        (def, actuals): (DefId, &[Argument]),
        (subject, member): (TypeId, DefId),
        callable_output: Option<DefId>,
        (written_lifetimes, infer_arguments, infer_destination): (bool, bool, bool),
    ) -> Option<Term> {
        let types = &self.checker.typed.types;
        let (formal, subject_ref) = match types.get(subject) {
            Shape::Parameter(formal, _) => (formal, false),
            Shape::Reference(_, region, referent)
                if !written_lifetimes || region == Region::Static =>
            {
                let Shape::Parameter(formal, _) = types.get(referent) else {
                    return None;
                };
                (formal, true)
            }
            _ => return None,
        };
        let Argument::Type(ty) = self.function_argument(def, actuals, formal)? else {
            return None;
        };
        let terms = &self.scratch.terms;
        let root = terms.find_root(ty);
        let structured = match terms.shape(types, root) {
            Some(Shape::Aggregate(..)) => true,
            // A borrowed collection, array, slice, or tuple can supply
            // a producer whose element is still open, such as
            // `IntoIterator<Item = Elem>` for `&[1, 2, 3]`.
            Some(Shape::Reference(_, _, referent)) => {
                !subject_ref
                    && infer_destination
                    && (terms.is_aggregate_reference(types, root)
                        || matches!(
                            terms.shape(types, terms.find_root(referent)),
                            Some(
                                Shape::Array(..)
                                    | Shape::DependentArray(..)
                                    | Shape::Slice(_)
                                    | Shape::Tuple(..)
                            )
                        ))
            }
            // The callback inputs can determine a generic function
            // item or function pointer's output before its type
            // arguments settle.
            Some(Shape::Item(..) | Shape::Function { .. }) => {
                !subject_ref && callable_output == Some(member) && infer_destination
            }
            // A tuple impl can expose an open element directly,
            // as in `(O, A, S): Invariants<Align = A>`, and a borrowed
            // array/slice/tuple subject (`&'a Iter: IntoIterator<Item = Elem>`)
            // can expose its element before numeric fallback.
            Some(
                Shape::Tuple(..) | Shape::Array(..) | Shape::DependentArray(..) | Shape::Slice(_),
            ) => infer_arguments,
            // A return-position impl Trait still exposes its
            // associated equalities when some captures are open.
            Some(Shape::Opaque(..)) => !subject_ref && infer_destination,
            _ => false,
        };
        (root.concrete().is_none() && structured).then_some(root)
    }

    /// An associated equality determines an open type argument once its
    /// projection's inputs are known, even when the structural match above
    /// cannot read them: a plain equality whose inputs name the call's
    /// lifetimes, as in `F: Call<&'b T, Out = X>`, or another projection, as
    /// in `F: Call<*const Self::Output, Out = X>`, and a quantified one, such
    /// as the callable output in `F: Fn(&T) -> X`. Normalize the projection,
    /// under its binder if it has one, through the caller's premises or an
    /// implementation; a result that does not mention the binder's lifetimes
    /// is the argument. Normalizing through a premise equates the call's
    /// lifetime arguments with the premise's, as rustc's unification does.
    /// The call still proves each whole clause afterwards.
    fn infer_normalized_call_equations(
        &mut self,
        source: Site,
        def: DefId,
        (item, arguments): (Term, store::List),
        predicates: &[Predicate],
        before_closure: bool,
    ) -> Result<()> {
        let trait_method = self.checker.typed.traits.method_traits.get(&def).copied();
        let implementation = self.checker.inherent.methods.get(&def).copied();
        let callable_output = self.checker.graph.callable_output_member();
        let specialized = self.scratch.generic_predicates.contains_key(&(source, def));
        let mut settled: Option<Vec<Argument>> = None;
        for &predicate in predicates {
            let crate_data = &self.checker.typed;
            let (left, right, binder) = match predicate {
                Predicate::ProjectionEq(left, right)
                    if normalized_equation(
                        &crate_data.types,
                        (callable_output, specialized),
                        left,
                    ) || matches!(
                        crate_data.types.get(left),
                        Shape::Projection(_, _, store::List::EMPTY, store::List::EMPTY)
                    ) && match crate_data.types.get(right) {
                        Shape::Reference(..) | Shape::Tuple(..) => true,
                        Shape::Aggregate(..) => specialized || !crate_data.types.has_regions(right),
                        // I: Values<Item = T> supplies the whole input of
                        // FnMut(T). A tuple pattern can read its fields
                        // before the call's usual output equations run.
                        Shape::Parameter(..) => before_closure,
                        _ => false,
                    } =>
                {
                    (left, right, None)
                }
                _ => {
                    let Some(id) = quantified_equation(crate_data, predicate) else {
                        continue;
                    };
                    let clause = crate_data.quantified(id);
                    let Predicate::ProjectionEq(left, right) = clause.predicate else {
                        continue;
                    };
                    (left, right, Some(clause.regions))
                }
            };
            let types = &self.checker.typed.types;
            // A bound like I: Values<Item = &'a T> fixes T before a
            // following callback reads a field of it. Infer the referent
            // alone. The full predicate checks the lifetime at the call.
            let (target, borrow) = match types.get(right) {
                Shape::Reference(mutable, _, ty) if binder.is_none() => (ty, Some(mutable)),
                _ => (right, None),
            };
            let formal = match types.get(target) {
                Shape::Parameter(formal, _) => Some(formal),
                // A callback can read just one element of an associated
                // tuple, as in I: IntoIterator<Item = (K, T)>. An instantiated
                // clause can also place a hole inside an aggregate or
                // lifetime-bearing result. Its ordinary lifetimes belong to
                // this call.
                Shape::Aggregate(..) | Shape::Tuple(..)
                    if binder.is_none()
                        && borrow.is_none()
                        && types.has_parameters(right)
                        && (specialized
                            || !types.has_regions(right)
                            || matches!(types.get(right), Shape::Tuple(..)))
                        && !types.contains_projection(right) =>
                {
                    None
                }
                _ => continue,
            };
            if binder.is_some_and(|regions| {
                regions == 0
                    || self.scratch.region_types.any_free_region(
                        &self.checker.typed,
                        left,
                        |region| !matches!(region, Region::Bound { depth: 0, .. }),
                    )
            }) {
                continue;
            }
            let depth = u32::from(binder.is_some());
            if settled.is_none() {
                let terms = &mut self.scratch.terms;
                let types = &mut self.checker.typed.types;
                let mut known = terms.item_arguments(types, item, arguments).to_vec();
                finish_known_arguments((terms, types), self.checker.graph, source, &mut known)?;
                settled = Some(known);
            }
            let actuals = settled.as_deref().unwrap_or_default();
            let generics = &self.checker.generics;
            let argument = |parameter| {
                function_argument(
                    generics,
                    trait_method,
                    implementation,
                    def,
                    actuals,
                    parameter,
                )
            };
            let known = |parameter| match argument(parameter) {
                Some(Argument::Type(term)) => term.concrete().is_some(),
                Some(Argument::Const(value)) => value.is_closed(),
                None => false,
            };
            let types = &mut self.checker.typed.types;
            if formal.is_some_and(known) {
                continue;
            }
            if !types.generic_inputs(left).into_iter().all(known) {
                // The key of an iterator's (K, T) item can still be a
                // numeric inference variable while T is already known.
                // Match a structured receiver without defaulting that key.
                if (matches!(types.get(right), Shape::Tuple(_))
                    || before_closure && binder.is_none() && formal.is_some() && borrow.is_none())
                    && let Shape::Projection(_, parent, store::List::EMPTY, store::List::EMPTY) =
                        types.get(left)
                    && let Shape::Parameter(parameter, _) = types.get(parent)
                    && let Some(Argument::Type(subject)) = argument(parameter)
                    && matches!(
                        self.scratch
                            .terms
                            .shape(types, self.scratch.terms.find_root(subject)),
                        Some(Shape::Aggregate(..))
                    )
                {
                    self.constrain_call_projection(
                        source,
                        def,
                        (left, right, true, false),
                        actuals,
                    )?;
                }
                continue;
            }
            let terms = &mut self.scratch.terms;
            let result = if let Some(formal) = formal {
                let Some(Argument::Type(result)) = argument(formal) else {
                    continue;
                };
                result
            } else {
                if types.generic_inputs(right).into_iter().all(known) {
                    continue;
                }
                Substitute::new(types, terms, self.checker.graph, source, argument)
                    .apply_reusing(right, &mut self.scratch.call_substitution)?
            };
            let Some(projection) =
                Substitute::new(types, terms, self.checker.graph, source, argument)
                    .reuse(&mut self.scratch.call_substitution, |substitute| {
                        substitute.apply_at_depth(left, depth)
                    })?
                    .concrete()
            else {
                continue;
            };
            let normal = self.normalize_scoped_requirement(source, projection, (None, depth))?;
            let types = &mut self.checker.typed.types;
            let normal = match (borrow, types.get(normal)) {
                (None, _) => normal,
                (Some(expected), Shape::Reference(actual, _, inner)) if actual == expected => inner,
                _ => continue,
            };
            if !types.contains_projection(normal)
                && let Some([normal]) =
                    rebase_callable_types(types, &mut self.scratch.substitutions, [normal], depth)
            {
                self.relate(result, normal.into(), Relation::Equal, source)?;
            }
        }
        Ok(())
    }

    fn retain_call_output_equations(
        &mut self,
        source: Site,
        equations: &mut Vec<OutputEquation>,
        written_lifetimes: bool,
    ) -> Result<()> {
        // A structural operand may already be complete. Its associated
        // equality can then infer a separate type argument.
        let mut failure = None;
        equations.retain_mut(|(left, right, subject, infer_referent)| {
            let Some((operand, infer_destination)) = *subject else {
                return true;
            };
            // An unspecialized bound still names the callee's lifetimes.
            // Only 'static can be used directly to infer the whole element
            // of Empty<_>. Referent inference and resumable outputs already
            // use the caller's terms.
            if written_lifetimes
                && !*infer_referent
                && self.scratch.region_types.any_free_region(
                    &self.checker.typed,
                    *right,
                    |region| region != Region::Static,
                )
                && !matches!(self.checker.typed.types.get(*left), Shape::Projection(member, ..)
                if self.checker.has_open_resumable_projection(
                    &self.scratch.terms, member, operand,
                ))
            {
                return false;
            }
            match self
                .scratch
                .terms
                .finish_known(&mut self.checker.typed.types, operand)
            {
                Ok(None) => true,
                Ok(Some(_)) => {
                    *subject = None;
                    infer_destination
                }
                Err(error) => {
                    failure.get_or_insert(error);
                    false
                }
            }
        });
        if let Some(failure) = failure {
            return Err(self.checker.error(source, failure.message()));
        }
        Ok(())
    }

    fn constrain_call_projection(
        &mut self,
        source: Site,
        def: DefId,
        (left, right, partial_parent, infer_referent): (TypeId, TypeId, bool, bool),
        actuals: &[Argument],
    ) -> Result<()> {
        let generics = &self.checker.generics;
        let method = self.checker.typed.traits.method_traits.get(&def).copied();
        let implementation = self.checker.inherent.methods.get(&def).copied();
        let source_callable = self.checker.graph.has_source_sysroot()
            && matches!(self.checker.typed.types.get(left), Shape::Projection(member, ..)
                if self.checker.graph.callable_output_member() == Some(member));
        let argument = |parameter| {
            function_argument(generics, method, implementation, def, actuals, parameter)
        };
        let projected_premise = self.checker.typed.types.contains_projection(right);
        let expected = if partial_parent && !infer_referent && !projected_premise {
            let term = Substitute::new(
                &mut self.checker.typed.types,
                &mut self.scratch.terms,
                self.checker.graph,
                source,
                argument,
            )
            .apply_reusing(right, &mut self.scratch.call_substitution)?;
            let ty = self
                .scratch
                .terms
                .finish_known(&mut self.checker.typed.types, term)
                .map_err(|failure| self.checker.error(source, failure.message()))?;
            if ty.is_some_and(|ty| self.checker.typed.types.contains_projection(ty)) {
                return Ok(());
            }
            ty
        } else {
            None
        };
        let mut pending = Vec::new();
        let (mut left, mut right) = Substitute::new(
            &mut self.checker.typed.types,
            &mut self.scratch.terms,
            self.checker.graph,
            source,
            argument,
        )
        .collect_projections(&mut pending)
        .reuse(&mut self.scratch.call_substitution, |substitute| {
            let left = substitute.apply(left)?;
            let right = match expected {
                Some(ty) => ty.into(),
                None => substitute.apply(right)?,
            };
            Ok((left, right))
        })?;
        let mut generic_subject = false;
        for request in &pending {
            if let Some(subject) = self
                .scratch
                .terms
                .finish_known(&mut self.checker.typed.types, request.subject)
                .map_err(|failure| self.checker.error(source, failure.message()))?
            {
                generic_subject |= self.checker.typed.types.has_parameters(subject);
                self.prepare_opaque_contract(source, subject)?;
            }
        }
        let mut deferred_object_results = Vec::new();
        if self.scratch.terms.has_deferred_objects() {
            for request in &pending {
                if request.regions == store::List::EMPTY
                    && request.arguments.is_empty()
                    && request.family.is_none()
                    && let Some(bound_result) = self.deferred_object_projection_target(
                        source,
                        request.member,
                        request.subject,
                    )?
                {
                    deferred_object_results.push((request.result, bound_result));
                }
            }
        }
        let nested_projections = pending.len() > 1;
        // Match the parent against the call's actual operands, then let its
        // associated result constrain the same inference terms as the call.
        self.resolve_call_projections(source, left, pending, false, ProjectionInputs::Infer)?;
        if projected_premise && self.checker.graph.has_source_sysroot()
            || nested_projections && self.checker.for_lowir
        {
            // This equality introduces new projection requests after the
            // signature's results were settled. Complete ready requests so
            // a known operand can constrain the other operand's open types.
            self.settle_call_equation(source)?;
        } else if generic_subject && self.checker.for_lowir {
            // A known subject naming the enclosing generics, such as a
            // closure written in a generic function, is not closed, so its
            // request waits for the body. Its implementation can already
            // settle the result the next expression reads.
            self.settle_callable_results(source)?;
        }
        if source_callable {
            // A callback can settle a generic argument to an associated
            // type before we apply the call's output equation.
            for term in [&mut left, &mut right] {
                if let Some(ty) = self
                    .scratch
                    .terms
                    .finish_known(&mut self.checker.typed.types, *term)
                    .map_err(|failure| self.checker.error(source, failure.message()))?
                    && self.checker.typed.types.contains_projection(ty)
                {
                    *term = self.normalize_required_type(source, ty)?.into();
                }
            }
        }
        let relation = if self.checker.for_lowir && partial_parent && !infer_referent {
            Relation::CallPremise
        } else if infer_referent {
            // This equation infers the referent from the caller. The full
            // predicate applies the callable's lifetime during validation.
            Relation::ProjectionResult
        } else {
            Relation::Equal
        };
        self.relate(left, right, relation, source)?;
        if !deferred_object_results.is_empty() {
            for (result, bound_result) in deferred_object_results {
                self.relate(result, bound_result, Relation::Equal, source)?;
            }
            if self.checker.graph.has_source_sysroot() {
                self.settle_call_equation(source)?;
            }
        }
        Ok(())
    }

    /// Reads an associated type binding directly from a deferred trait object,
    /// peeling forwarding wrapper impls such as `Box<dyn Iterator<Item = ?T>>`
    /// or `&mut dyn Iterator<Item = ?T>` so call equations can infer `?T`.
    fn deferred_object_projection_target(
        &mut self,
        source: Site,
        mut member: DefId,
        subject: Term,
    ) -> Result<Option<Term>> {
        let mut current = self.scratch.terms.find_root(subject);
        for _ in 0..16 {
            if self.scratch.terms.is_deferred_object(current) {
                let types = &self.checker.typed.types;
                let Some(bounds) = self.scratch.terms.object_bound_terms(types, current) else {
                    return Ok(None);
                };
                let mut found = None;
                for (bound, arguments) in bounds {
                    let store::ObjectBound::Equality(bound_member, inputs, result) = bound else {
                        continue;
                    };
                    if bound_member == member
                        && inputs.binders == 0
                        && inputs.lifetimes == store::List::EMPTY
                        && arguments.is_empty()
                        && found.replace(result).is_some_and(|prev| prev != result)
                    {
                        return Ok(None);
                    }
                }
                return Ok(found);
            }
            let Some((trait_def, _)) = self.checker.typed.types.projection_header(member) else {
                return Ok(None);
            };
            let shape = self.shape(current).1;
            if self.checker.metadata_work.is_some() {
                self.checker
                    .demand_impls_for_shape(source, trait_def, shape)?;
            }
            let Some(results) = self.checker.typed.traits.results.as_ref() else {
                return Ok(None);
            };
            let types = &self.checker.typed.types;
            let terms = &self.scratch.terms;
            let mut next = None;
            for implementation in &self.checker.typed.traits.implementations {
                if implementation.application.definition != trait_def
                    || self
                        .checker
                        .graph
                        .policy_flag(implementation.owner, crate::names::api_policy::NEGATIVE)
                {
                    continue;
                }
                let Some(assoc_def) = results
                    .members(implementation.owner)
                    .iter()
                    .find(|&&(decl, _)| decl == member)
                    .map(|&(_, def)| def)
                else {
                    continue;
                };
                let Some(assoc_ty) = self.checker.typed.definitions[assoc_def.index()] else {
                    continue;
                };
                let Shape::Projection(
                    next_member,
                    proj_subject,
                    store::List::EMPTY,
                    store::List::EMPTY,
                ) = types.get(assoc_ty)
                else {
                    continue;
                };
                let Shape::Parameter(param_def, _) = types.get(proj_subject) else {
                    continue;
                };
                let candidate = match (types.get(implementation.application.subject), shape) {
                    (Shape::Parameter(impl_param, _), _) if impl_param == param_def => {
                        (next_member != member).then_some((next_member, current))
                    }
                    (
                        Shape::Reference(impl_mut, _, impl_ref),
                        Some(Shape::Reference(actual_mut, _, actual_ref)),
                    ) if impl_mut == actual_mut
                        && matches!(types.get(impl_ref), Shape::Parameter(p, _) if p == param_def) =>
                    {
                        Some((next_member, terms.find_root(actual_ref)))
                    }
                    (
                        Shape::Aggregate(impl_def, _, _, impl_args),
                        Some(Shape::Aggregate(actual_def, _, _, actual_args)),
                    ) if impl_def == actual_def => {
                        let impl_slice = types.arguments.get(impl_args);
                        let actual_slice = terms.item_arguments(types, current, actual_args);
                        impl_slice
                            .iter()
                            .zip(actual_slice)
                            .find_map(|(&formal, &actual)| {
                                let (Argument::Type(formal), Argument::Type(actual)) =
                                    (formal, actual)
                                else {
                                    return None;
                                };
                                matches!(
                                    formal.concrete().map(|ty| types.get(ty)),
                                    Some(Shape::Parameter(p, _)) if p == param_def
                                )
                                .then_some((next_member, terms.find_root(actual)))
                            })
                    }
                    _ => None,
                };
                if let Some(step) = candidate
                    && next.replace(step).is_some_and(|prev| prev != step)
                {
                    return Ok(None);
                }
            }
            let Some((next_member, next_subject)) = next else {
                return Ok(None);
            };
            member = next_member;
            current = next_subject;
        }
        Ok(None)
    }
}

// Expected result types can constrain a call before or after checking its
// arguments. Keep the decision and the two applications in the same phase.
impl Body<'_, '_> {
    /// The expected type a call or method call takes from its context.
    /// A borrow `&expr` expected as a reference to a slice, `str` or trait
    /// object, or to a struct ending in one, gives an operand that is not a
    /// place only rustc's `ExpectRvalueLikeUnsized`. An array literal or a
    /// closure takes guidance from it. A call, whose result is sized, takes
    /// nothing (`only_has_type` is empty): neither expected inputs nor a
    /// result type. The borrow's coercion relates the result at the
    /// enclosing site: `&[a, b].concat()` derefs its `&Vec<u32>` to the
    /// `&[u32]` an argument expects.
    pub(in crate::names::types::body) fn call_expectation(
        &mut self,
        hint: Option<Term>,
    ) -> Option<Term> {
        let hint = hint?;
        let (root, shape) = self.shape(hint);
        let rvalue = match shape {
            Some(Shape::Slice(_) | Shape::Object(..) | Shape::Primitive(store::Primitive::Str)) => {
                true
            }
            Some(Shape::Aggregate(..)) => root.concrete().is_some_and(|ty| {
                matches!(
                    self.checker
                        .typed
                        .aggregates
                        .storage_tail(&self.checker.typed.types, ty),
                    Some(
                        Shape::Slice(_)
                            | Shape::Object(..)
                            | Shape::Primitive(store::Primitive::Str)
                    )
                )
            }),
            _ => false,
        };
        (!rvalue).then_some(hint)
    }

    pub(super) fn defer_call_result_hint(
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

    pub(super) fn defer_projected_result_hint(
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

    pub(super) fn apply_late_call_result_context(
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

    pub(super) fn apply_call_result_context(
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
        if self.checker.for_lowir
            && result_shape.is_none()
            && !self.scratch.pending_closures.is_empty()
            && matches!(
                hint_shape,
                Some(Shape::Reference(_, Region::Bound { .. }, _))
            )
        {
            // A callback can return a field of an inferred input. Let
            // its arguments supply that borrow before the caller shortens
            // it. Seeding the result here could also fix the field's type
            // and hide the obligation between the two lifetimes.
            return Ok(());
        }
        if constructor
            && matches!((result_shape, hint_shape),
                (Some(Shape::Aggregate(a, ..)), Some(Shape::Aggregate(b, ..))) if a == b)
            && self.scoped_constructor_context(hint).is_some()
        {
            self.scratch.generic_items.push((site, result));
        }
        if self.checker.listing.semantics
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
            && let Some(Shape::Reference(mutable, hint_region, referent)) = hint_shape
            && (matches!(self.shape(referent).1, Some(Shape::Slice(_)))
                || !constructor && matches!(hint_region, Region::Bound { depth: 0, .. }))
        {
            // The context supplies the reference shape. A callback can
            // still fix the generic result to a longer borrow, so leave
            // the lifetime for the enclosing coercion to check.
            let region = self.region_var(site, RegionOrigin::Inference);
            self.scratch.terms.structure(
                &mut self.checker.typed.types,
                Shape::Reference(mutable, region, referent),
                &[],
            )
        } else if self.checker.for_lowir
            && result_shape.is_none()
            && let Some(Shape::Aggregate(_, _, _, arguments)) = hint_shape
            && let Some(ty) = self.scratch.terms.root(hint).concrete()
            && self.checker.typed.types.has_regions(ty)
            && self.checker.typed.types.has_object_types()
            && self
                .checker
                .typed
                .types
                .arguments
                .get(arguments)
                .iter()
                .any(|&arg| {
                    let Argument::Type(input) = arg else {
                        return false;
                    };
                    matches!(
                        self.checker.typed.types.get(input.canonical_type()),
                        Shape::Object(Region::Bound { .. }, _)
                    )
                })
        {
            // An expected wrapper can choose the object type without
            // requiring its lifetime in the producer's implementation.
            // Let the enclosing coercion shorten the selected result.
            self.fresh_operand_regions(site, ty)?.into()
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
            && crate::names::types::regions::tail_expression(self.checker.graph, self.regions.root)
                == site
        {
            self.regions.root
        } else {
            site
        };
        if !constructor && result_shape.is_some() {
            if self.checker.flow.regions && self.checker.for_lowir {
                self.prepare_generic_result_regions(result, target, site)?;
            }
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
            if self.checker.listing.semantics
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

    /// rustc's expected inputs when `apply_call_result_context` leaves
    /// the result to the enclosing coercion. The formal result usually
    /// has a shape. When it matches the hint, each open
    /// variable it meets is bound only in the inputs that mention it,
    /// before their arguments are checked. An argument then coerces to its
    /// input under the expected element type: a `&Box<T>` argument derefs
    /// to the `&T` that a `&[T]` result requires. As in rustc, the probe
    /// relates only the two types and leaves the callee's bounds, `Sized`
    /// included, to the call. When it fails, the inputs stay formal and the
    /// enclosing coercion adjusts the result instead.
    pub(in crate::names::types::body) fn expected_input_bindings(
        &mut self,
        callable: Option<Term>,
        result: Term,
        hint: Term,
    ) -> Vec<(Term, TypeId)> {
        let result_shape = self.shape(result).1;
        let hint_shape = self.shape(hint).1;
        // A pending callback can leave the result variable open. Let
        // an argument sharing that variable coerce to the expected
        // slice before a default such as &[] fixes it to an array.
        // Binding only when an input needs it keeps receiver lifetimes
        // available to infer results that come solely from a callback.
        let slice_input = result_shape.is_none()
            && self.checker.for_lowir
            && !self.scratch.pending_closures.is_empty()
            && matches!(hint_shape, Some(Shape::Reference(_, Region::Bound { .. }, target))
                if matches!(self.shape(target).1, Some(Shape::Slice(_))));
        if result_shape.is_none() && !slice_input
            || hint_shape.is_none()
            || matches!((result_shape, hint_shape),
                (Some(Shape::Aggregate(a, _, _, args)), Some(Shape::Aggregate(b, ..)))
                if a == b && args != store::List::EMPTY)
            || self.uses_defining_result_context(hint, callable)
        {
            return Vec::new();
        }
        let mut bindings = Vec::new();
        let types = &self.checker.typed.types;
        if !self
            .scratch
            .terms
            .expected_result_bindings(types, (result, hint), &mut bindings)
            || bindings.iter().any(|&(_, ty)| {
                types.contains_projection(ty) || matches!(types.get(ty), Shape::Opaque(..))
            })
        {
            bindings.clear();
        }
        bindings
    }

    /// Bind the expected-input variables that this argument's input
    /// mentions. A binding takes fresh lifetimes: the expectation selects
    /// the input type, and the enclosing coercion still relates the call's
    /// result to the expected lifetimes. An input that would become a
    /// slice, `str` or object, as `Box::new`'s `T` expected as a trait
    /// object, is only an rvalue hint in rustc: it stays formal, and the
    /// argument keeps its own sized type.
    pub(in crate::names::types::body) fn apply_expected_input(
        &mut self,
        site: Site,
        parameter: Term,
        bindings: &[(Term, TypeId)],
    ) -> Result<()> {
        let input = self.scratch.terms.root(parameter);
        let types = &self.checker.typed.types;
        if bindings.iter().any(|&(variable, ty)| {
            self.scratch.terms.find_root(variable) == input
                && matches!(
                    self.checker.typed.aggregates.storage_tail(types, ty),
                    Some(
                        Shape::Object(..)
                            | Shape::Slice(_)
                            | Shape::Primitive(store::Primitive::Str)
                    )
                )
        }) {
            return Ok(());
        }
        for &(variable, ty) in bindings {
            let terms = &mut self.scratch.terms;
            let variable = terms.root(variable);
            if terms.variable_class(variable).is_none()
                || !terms
                    .mentions(&self.checker.typed.types, variable, parameter)
                    .map_err(|failure| self.checker.error(site, failure.message()))?
            {
                continue;
            }
            let ty = if self.checker.typed.types.has_regions(ty) {
                self.fresh_operand_regions(site, ty)?
            } else {
                ty
            };
            self.unify(variable, ty.into(), site)?;
        }
        Ok(())
    }

    pub(super) fn retain_call_signature(
        &mut self,
        site: Site,
        signature: Term,
        reference_self: bool,
        contextual_reference: bool,
    ) -> Result<()> {
        if reference_self
            || self.checker.listing.semantics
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
}
