use crate::names::source_bindings::Role;

use super::{
    Body, Class, ControlKind, DefId, ForCalls, IntType, Missing, NodeId, Operation, PendingOp,
    Primitive, Result, Shape, Site, Syntax, Term, UNIT, Value, declarations, store,
};
use store::List;

impl Body<'_, '_> {
    pub(super) fn slice_range_index_hint(&mut self, index: Site) -> Option<Term> {
        use crate::names::source_bindings::RangeForm;
        use declarations::generics::Argument;

        let Syntax::Range(inclusive, start, end) = self.checker.syntax(self.transparent(index))
        else {
            return None;
        };
        let form = RangeForm::written(inclusive, start.is_some(), end.is_some())?;
        if matches!(form, RangeForm::Full) {
            return None;
        }
        let definition = self.checker.graph.role(form.role())?;
        let template = self.checker.typed.definitions[definition.index()]?;
        let types = &mut self.checker.typed.types;
        let Shape::Aggregate(definition, nominal, lifetimes, _) = types.get(template) else {
            return None;
        };
        let endpoint = Primitive::Integer(IntType::Usize).ty().into();
        Some(self.scratch.terms.nominal(
            types,
            definition,
            nominal,
            lifetimes,
            &[Argument::Type(endpoint)],
        ))
    }

    pub(super) fn range_expr(
        &mut self,
        site: Site,
        inclusive: bool,
        [start, end]: [Option<Site>; 2],
        hint: Option<Term>,
        reachable: bool,
    ) -> Result<Value> {
        use crate::names::source_bindings::RangeForm;
        use declarations::generics::Argument;
        let graph = self.checker.graph;
        let Some(form) = RangeForm::written(inclusive, start.is_some(), end.is_some()) else {
            return Err(self
                .checker
                .error(site, "inclusive range expression requires an end"));
        };
        let definition = if graph.has_source_sysroot() {
            graph.role(form.role())
        } else {
            graph.range.as_deref().map(|(header, _)| header.definition)
        };
        let Some(template) = definition.and_then(|def| self.checker.typed.definitions[def.index()])
        else {
            return Err(self
                .checker
                .error(site, "range expression requires a source range declaration"));
        };
        let Shape::Aggregate(def, nominal, lifetimes, args) =
            self.checker.typed.types.get(template)
        else {
            return Err(self.checker.error(site, "invalid source range type"));
        };
        let aggregates = &self.checker.typed.aggregates;
        let variant = aggregates.nominals[nominal as usize].variants.start;
        let fields = aggregates.variants[variant as usize].fields.clone();
        if matches!(form, RangeForm::Full) {
            if !fields.is_empty() || args != List::EMPTY || lifetimes != List::EMPTY {
                return Err(self
                    .checker
                    .error(site, "source RangeFull requires an empty struct"));
            }
            return Ok(Value::new(template));
        }
        let [Argument::Type(formal)] = self.checker.typed.types.arguments.get(args) else {
            return Err(self
                .checker
                .error(site, "source range type requires one type parameter"));
        };
        let formal = formal.resolved_type()?;
        let desired = hint
            .and_then(|hint| self.range_element(def, hint))
            .unwrap_or_else(|| self.scratch.terms.variable(Class::Any));
        let join_regions = start.is_some() && end.is_some() && graph.has_source_sysroot();
        let mut diverges = false;
        for endpoint in [start, end].into_iter().flatten() {
            let value = self.expression_with_expected(endpoint, desired, reachable && !diverges)?;
            if join_regions
                && self.shape(desired).1.is_none()
                && let Some(actual) = self.scratch.terms.root(value.term).concrete()
                && self.checker.typed.types.has_regions(actual)
            {
                // Both endpoints coerce to the same element type. Infer its
                // lifetimes from both conversions instead of taking the
                // first endpoint's regions as fixed.
                let common = self.fresh_operand_regions(endpoint, actual)?;
                self.unify(desired, common.into(), endpoint)?;
            }
            self.coerce(value.term, desired, endpoint, endpoint)?;
            diverges |= value.diverges;
        }
        let element = self.scratch.terms.root(desired);
        let term = self.scratch.terms.nominal(
            &mut self.checker.typed.types,
            def,
            nominal,
            lifetimes,
            &[Argument::Type(element)],
        );
        if matches!(form, RangeForm::Inclusive) {
            self.source_inclusive_range(site, element, term, reachable && !diverges)?;
        } else if graph.has_source_sysroot() {
            let aggregates = &self.checker.typed.aggregates;
            if fields.len() != usize::from(start.is_some()) + usize::from(end.is_some())
                || fields
                    .into_iter()
                    .any(|field| aggregates.fields[field as usize].ty != formal)
            {
                return Err(self
                    .checker
                    .error(site, "source range requires one field per endpoint"));
            }
        }
        Ok(Value { term, diverges })
    }

    fn source_inclusive_range(
        &mut self,
        site: Site,
        element: Term,
        result: Term,
        executes: bool,
    ) -> Result<()> {
        use crate::names::source_bindings::Role;
        use declarations::generics::Argument;
        use declarations::generics::substitute::Substitute;

        let invalid = "invalid source RangeInclusive constructor signature";
        let graph = self.checker.graph;
        let Some(def) = graph.role(Role::RangeInclusiveNew) else {
            return Err(self
                .checker
                .error(site, "inclusive range requires its source constructor"));
        };
        let Some(item) = self.checker.typed.definitions[def.index()] else {
            return Err(self.checker.error(site, invalid));
        };
        let types = &mut self.checker.typed.types;
        let Shape::Item(_, template, ..) = types.get(item) else {
            return Err(self.checker.error(site, invalid));
        };
        let Shape::Function { parameters, .. } = types.get(template) else {
            return Err(self.checker.error(site, invalid));
        };
        let [first, second] = types.lists.get(parameters) else {
            return Err(self.checker.error(site, invalid));
        };
        let Shape::Parameter(parameter, _) = types.get(*first) else {
            return Err(self.checker.error(site, invalid));
        };
        if first != second {
            return Err(self.checker.error(site, invalid));
        }
        let terms = &mut self.scratch.terms;
        let input = Argument::Type(element);
        let signature = Substitute::new(types, terms, graph, site, |def| {
            (def == parameter).then_some(input)
        })
        .apply_callable(template, false, &mut self.scratch.call_substitution)?;
        let Some(Shape::Function {
            result: returned,
            binders: 0,
            unsafe_: false,
            abi: store::Abi::Rust,
            variadic: false,
            ..
        }) = self.shape(signature).1
        else {
            return Err(self.checker.error(site, invalid));
        };
        self.unify(returned, result, site)?;
        let item = self
            .scratch
            .terms
            .item(def, signature, List::EMPTY, &[input]);
        if executes {
            self.record_callable(site, item);
            if graph.policy_flag(def, crate::names::api_policy::PROMOTABLE)
                && graph.def(def).site.is_none()
            {
                self.checker.demand_imported_body(def, site)?;
            }
        }
        self.scratch.operations.push((
            site,
            PendingOp::Known(Operation::OperatorCall(item, signature)),
        ));
        Ok(())
    }

    fn range_element(&mut self, expected: DefId, term: Term) -> Option<Term> {
        let (root, Some(Shape::Aggregate(definition, _, _, arguments))) = self.shape(term) else {
            return None;
        };
        if definition != expected {
            return None;
        }
        let types = &self.checker.typed.types;
        let args = if root.concrete().is_some() {
            types.arguments.get(arguments)
        } else {
            self.scratch.terms.deferred_arguments(arguments)
        };
        match args {
            [declarations::generics::Argument::Type(element)] => Some(*element),
            _ => unreachable!(),
        }
    }

    pub(super) fn for_expr(
        &mut self,
        site: Site,
        [pattern, value, body]: [NodeId; 3],
        reachable: bool,
        label: Option<DefId>,
    ) -> Result<Value> {
        let graph = self.checker.graph;
        let (into_iter, next, option) = if graph.has_source_sysroot() {
            let errors = (
                "for loop requires its source iterator methods",
                "source iterator method must belong to a trait",
            );
            let into_iter =
                self.checker
                    .source_trait_method(site, Role::IntoIterIntoIter, errors)?;
            let next = self
                .checker
                .source_trait_method(site, Role::IteratorNext, errors)?;
            let option = graph.role(Role::Option).ok_or_else(|| {
                self.checker
                    .error(site, "for loop requires its source Option type")
            })?;
            let some = graph.role(Role::OptionSome).ok_or_else(|| {
                self.checker
                    .error(site, "for loop requires its source Some variant")
            })?;
            if !self
                .checker
                .typed
                .aggregates
                .constructors
                .contains_key(&some)
            {
                self.checker.demand_imported_declaration(some, site)?;
            }
            (into_iter, next, option)
        } else {
            let (header, _) = *graph
                .iteration
                .as_deref()
                .ok_or(Missing("iteration protocol"))?;
            let option = graph
                .external_option
                .as_ref()
                .ok_or(Missing("external option"))?
                .0
                .definition;
            (
                (header.into_iterator.definition, header.into_iterator.method),
                (header.iterator.definition, header.iterator.method),
                option,
            )
        };
        let source = site.child(value);
        let input = self.expression(source, None, reachable)?;
        let executes = reachable && !input.diverges;
        let (conversion, conversion_sig, cursor) =
            self.implicit_trait_call(site, into_iter, input.term, executes)?;
        self.settle_pattern_input(cursor)?;
        // The two implicit calls have separate result projections.
        let next_site = if graph.has_source_sysroot() {
            site.child(body)
        } else {
            site
        };
        let (next, mut next_sig, mut result) =
            self.implicit_trait_call(next_site, next, cursor, executes)?;
        self.settle_pattern_input(result)?;
        if graph.has_source_sysroot()
            && let Some(signature) = self
                .scratch
                .terms
                .finish_known(&mut self.checker.typed.types, next_sig)
                .map_err(|failure| self.checker.error(next_site, failure.message()))?
        {
            if self.checker.typed.types.contains_projection(signature) {
                let signature = self.normalize_required_type(next_site, signature)?;
                let Shape::Function {
                    result: selected, ..
                } = self.checker.typed.types.get(signature)
                else {
                    unreachable!()
                };
                next_sig = signature.into();
                result = selected.into();
            }
            // Earlier result normalization can already have settled the
            // invocation. Its implicit item uses the same result ABI.
            self.scratch.terms.select_item_signature(next, next_sig);
        }
        let (result, shape) = self.shape(result);
        let Some(Shape::Aggregate(definition, _, _, arguments)) = shape else {
            return Err(self.checker.error(site, "iterator next must return Option"));
        };
        if definition != option {
            return Err(self.checker.error(site, "iterator next must return Option"));
        }
        let item = if result.concrete().is_some() {
            self.checker.typed.types.arguments.get(arguments)[0]
        } else {
            self.scratch.terms.deferred_arguments(arguments)[0]
        };
        let declarations::generics::Argument::Type(item) = item else {
            unreachable!()
        };
        let pattern = self.select_binding(site.child(pattern), item, false, None)?;
        let index = u32::try_from(self.scratch.for_calls.len())?;
        self.scratch.for_calls.push(ForCalls {
            conversion: (conversion, conversion_sig),
            next: (next, next_sig),
            pattern,
        });
        self.scratch
            .operations
            .push((site, PendingOp::Known(Operation::For(index))));
        self.push_control(site, ControlKind::ForBody, None, label);
        self.expect(site.child(body), UNIT.into(), site.child(body), executes)?;
        self.pop_control(label)?;
        Ok(Value {
            term: UNIT.into(),
            diverges: input.diverges,
        })
    }

    pub(super) fn finish_for(&mut self, index: u32) -> Result<u32> {
        let ForCalls {
            conversion,
            next,
            pattern,
        } = self.scratch.for_calls[index as usize];
        let conversion = (
            self.finish_term(conversion.0)?,
            self.finish_term(conversion.1)?,
        );
        let next = (self.finish_term(next.0)?, self.finish_term(next.1)?);
        let calls = &mut self.checker.typed.for_calls;
        let index = u32::try_from(calls.len())?;
        calls.push(ForCalls {
            conversion,
            next,
            pattern,
        });
        Ok(index)
    }
}
