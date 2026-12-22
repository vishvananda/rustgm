use super::{
    Adjustment, Body, Class, DefId, Missing, Predicate, Reference, Result, Shape, Site, Syntax,
    Term, declarations, store,
};
use crate::names::source_bindings::Role;
use declarations::generics::Argument;
use declarations::traits::{Goal, Outcome};

pub(in crate::names::types::body) struct UnsizingValue {
    source: Site,
    diagnostic: Site,
    actual: Term,
    expected: Term,
}

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn unsized_callable_argument_hint(
        &mut self,
        source: Site,
        parameter: Term,
        result: Term,
        target: Term,
    ) -> Result<Option<Term>> {
        if self
            .closure_expression(self.reborrow_source(source))
            .is_none()
            && !matches!(
                self.checker.syntax(self.transparent(source)),
                Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
            )
        {
            return Ok(None);
        }
        let (result, Some(Shape::Aggregate(_, head, _, arguments))) = self.shape(result) else {
            return Ok(None);
        };
        let (target, Some(Shape::Aggregate(_, target_head, _, target_arguments))) =
            self.shape(target)
        else {
            return Ok(None);
        };
        if head != target_head {
            return Ok(None);
        }
        let types = &self.checker.typed.types;
        let terms = &self.scratch.terms;
        let parameter = terms.find_root(parameter);
        let mut candidates = terms
            .item_arguments(types, result, arguments)
            .iter()
            .zip(terms.item_arguments(types, target, target_arguments))
            .filter_map(|(formal, actual)| {
                let (&Argument::Type(formal), &Argument::Type(actual)) = (formal, actual) else {
                    return None;
                };
                if terms.find_root(formal) != parameter {
                    return None;
                }
                let actual = terms.find_root(actual);
                let Some(Shape::Object(_, bounds)) = terms.shape(types, actual) else {
                    return None;
                };
                Some((actual, bounds))
            });
        let Some((object, _)) = candidates
            .next()
            .filter(|&(_, bounds)| candidates.all(|(_, other)| other == bounds))
        else {
            return Ok(None);
        };
        self.object_closure_hint(source, object)
    }

    pub(in crate::names::types::body) fn unsizing_result_hint(
        &mut self,
        site: Site,
        result: Term,
        hint: Term,
    ) -> Result<bool> {
        if !self.checker.for_lowir || self.checker.graph.role(Role::CoerceUnsized).is_none() {
            return Ok(false);
        }
        self.widening_result(site, result, hint, &mut 128)
    }

    fn widening_result(
        &mut self,
        site: Site,
        result: Term,
        hint: Term,
        remaining: &mut u32,
    ) -> Result<bool> {
        if *remaining == 0 {
            return Ok(false);
        }
        *remaining -= 1;
        let (result, from) = self.shape(result);
        let (target, to) = self.shape(hint);
        let (
            Some(Shape::Aggregate(owner, from, _, from_arguments)),
            Some(Shape::Aggregate(_, to, _, to_arguments)),
        ) = (from, to)
        else {
            return Ok(false);
        };
        if from != to || self.checker.typed.aggregates.struct_tail(from).is_none() {
            return Ok(false);
        }
        let terms = &self.scratch.terms;
        let types = &self.checker.typed.types;
        // Defer only when the result can still widen. Two slice arguments
        // already have the same width, and the hint can infer their element
        // type before the operands select the call's trait implementation.
        let count = terms
            .item_arguments(types, result, from_arguments)
            .len()
            .min(terms.item_arguments(types, target, to_arguments).len());
        for index in 0..count {
            let terms = &self.scratch.terms;
            let types = &self.checker.typed.types;
            let from = terms.item_arguments(types, result, from_arguments)[index];
            let to = terms.item_arguments(types, target, to_arguments)[index];
            let (Argument::Type(from), Argument::Type(to)) = (from, to) else {
                continue;
            };
            let (from, to) = (terms.find_root(from), terms.find_root(to));
            if from == to {
                continue;
            }
            // A record with a slice or object tail can be the pointee
            // itself. Its applied storage may still be pending here. Only
            // the enclosing pointer needs CoerceUnsized in this case.
            if let Some(Shape::Aggregate(_, id, ..)) = terms.shape(types, to)
                && !types.sized(self.checker.typed.aggregates.nominals[id as usize].ty)
                && self.unsized_result_tail(site, to)?
            {
                return self.result_can_widen(site, owner);
            }
            let terms = &self.scratch.terms;
            let types = &self.checker.typed.types;
            // Pin<Box<T>> can widen even though Box<dyn Trait> is sized.
            // Follow matching wrappers before using a result hint to
            // infer the producer's inputs. Every layer must support
            // CoerceUnsized, and the final coercion still needs a proof.
            if to.concrete().is_some_and(|ty| types.sized(ty))
                && matches!(
                    (terms.shape(types, from), terms.shape(types, to)),
                    (Some(Shape::Aggregate(_, a, ..)), Some(Shape::Aggregate(_, b, ..))) if a == b
                )
            {
                if self.widening_result(site, from, to, remaining)?
                    && self.result_can_widen(site, owner)?
                {
                    return Ok(true);
                }
                continue;
            }
            if let Some(to) = to.concrete() {
                if !types.sized(to)
                    && !matches!(
                        (terms.shape(types, from), types.get(to)),
                        (Some(Shape::Slice(_)), Shape::Slice(_))
                    )
                {
                    // A result that cannot widen takes an unsized hint now.
                    // A parameter's bounds can still make it sized here.
                    let unsized_tail = matches!(
                        self.checker.typed.aggregates.storage_tail(types, to),
                        Some(
                            Shape::Object(..)
                                | Shape::Slice(_)
                                | Shape::Primitive(store::Primitive::Str)
                        )
                    );
                    return if unsized_tail {
                        self.result_can_widen(site, owner)
                    } else {
                        Ok(true)
                    };
                }
            } else if matches!(terms.shape(types, to), Some(Shape::Slice(_)))
                && !matches!(terms.shape(types, from), Some(Shape::Slice(_)))
            {
                // A slice can have an unknown element while its unsized
                // shape is already known. Infer the producer's array first.
                return self.result_can_widen(site, owner);
            } else if terms.has_deferred_objects() && self.unsized_result_tail(site, to)? {
                // Keep the producer's operands sized while the enclosing
                // coercion supplies the target object's pending bounds.
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Only a result that implements `CoerceUnsized` can widen after the call.
    /// Any other result takes the hint first, as rustc's expected inputs do,
    /// and each argument then coerces to its input under that hint.
    pub(in crate::names::types::body) fn result_can_widen(
        &mut self,
        site: Site,
        owner: DefId,
    ) -> Result<bool> {
        let coerce = self
            .checker
            .graph
            .role(Role::CoerceUnsized)
            .ok_or(Missing("language item"))?;
        self.checker.has_nominal_candidate(site, coerce, owner)
    }

    fn unsized_result_tail(&mut self, site: Site, mut ty: Term) -> Result<bool> {
        for _ in 0..128 {
            let (root, shape) = self.shape(ty);
            if self.scratch.terms.is_deferred_object(root) {
                return Ok(true);
            }
            match shape {
                Some(
                    Shape::Slice(_) | Shape::Object(..) | Shape::Primitive(store::Primitive::Str),
                ) => {
                    return Ok(true);
                }
                Some(Shape::Aggregate(_, nominal, ..)) => {
                    let Some(field) = self.checker.typed.aggregates.struct_tail(nominal) else {
                        break;
                    };
                    ty = self.nominal_field(site, root, field)?;
                }
                Some(Shape::Tuple(fields)) => {
                    let types = &self.checker.typed.types;
                    let terms = &mut self.scratch.terms;
                    let Some(last) = terms.list_len(types, root, fields).checked_sub(1) else {
                        break;
                    };
                    ty = terms.list_child(types, root, fields, last);
                }
                _ => break,
            }
        }
        Ok(false)
    }

    pub(in crate::names::types::body) fn coerce_unsized_value(
        &mut self,
        (source, diagnostic): (Site, Site),
        actual: Term,
        expected: Term,
    ) -> Result<bool> {
        if !self.checker.for_lowir
            || self.checker.graph.role(Role::CoerceUnsized).is_none()
            || !self.coercion_shapes_conflict(actual, expected, diagnostic)?
        {
            return Ok(false);
        }
        self.widen_value((source, diagnostic), actual, expected)
    }

    pub(super) fn coerce_unsizing_value(
        &mut self,
        (source, diagnostic): (Site, Site),
        actual: Term,
        expected: Term,
    ) -> Result<bool> {
        if !self.checker.for_lowir
            || self.checker.graph.role(Role::CoerceUnsized).is_none()
            || !self.coercion_shapes_conflict(actual, expected, diagnostic)?
        {
            return Ok(false);
        }
        if self.open_numeric_unsizing(actual, expected) {
            // Keep the producer's type open until ordinary inference and
            // numeric fallback have determined the source of the coercion.
            self.scratch.unsizing_values.ensure().push(UnsizingValue {
                source,
                diagnostic,
                actual,
                expected,
            });
            return Ok(true);
        }
        self.widen_value((source, diagnostic), actual, expected)
    }

    fn open_numeric_unsizing(&mut self, actual: Term, expected: Term) -> bool {
        let (actual, Some(Shape::Aggregate(_, _, _, from))) = self.shape(actual) else {
            return false;
        };
        let (expected, Some(Shape::Aggregate(_, _, _, to))) = self.shape(expected) else {
            return false;
        };
        let terms = &self.scratch.terms;
        let types = &self.checker.typed.types;
        actual.concrete().is_none()
            && terms
                .item_arguments(types, actual, from)
                .iter()
                .zip(terms.item_arguments(types, expected, to))
                .any(|(&left, &right)| match (left, right) {
                    (Argument::Type(left), Argument::Type(right)) => {
                        matches!(
                            terms.variable_class(terms.find_root(left)),
                            Some(Class::Integer | Class::Float)
                        ) && matches!(
                            terms.shape(types, terms.find_root(right)),
                            Some(Shape::Object(..))
                        )
                    }
                    _ => false,
                })
    }

    pub(in crate::names::types::body) fn finish_unsizing_values(&mut self) -> Result<()> {
        let Some(mut values) = self.scratch.unsizing_values.take() else {
            return Ok(());
        };
        for UnsizingValue {
            source,
            diagnostic,
            actual,
            expected,
        } in values.drain(..)
        {
            let actual = self
                .scratch
                .terms
                .finish(&mut self.checker.typed.types, actual)
                .map_err(|failure| self.checker.error(diagnostic, failure.message()))?;
            self.coerce(actual.into(), expected, source, diagnostic)?;
        }
        if values.capacity() <= 256 {
            self.scratch.unsizing_values.restore(values);
        }
        Ok(())
    }

    fn widen_value(
        &mut self,
        (source, diagnostic): (Site, Site),
        actual: Term,
        expected: Term,
    ) -> Result<bool> {
        if self.scratch.terms.has_deferred_objects()
            && let (left, Some(Shape::Aggregate(from, _, _, a))) = self.shape(actual)
            && let (right, Some(Shape::Aggregate(to, _, _, b))) = self.shape(expected)
            && from == to
        {
            // Before proving CoerceUnsized, infer pending associated
            // results on the destination from the corresponding pointee.
            let terms = &self.scratch.terms;
            let types = &self.checker.typed.types;
            let mut candidates = terms
                .item_arguments(types, left, a)
                .iter()
                .zip(terms.item_arguments(types, right, b))
                .filter_map(|(&from, &to)| match (from, to) {
                    (Argument::Type(subject), Argument::Type(target))
                        if terms.is_deferred_object(target) =>
                    {
                        Some((subject, target))
                    }
                    _ => None,
                });
            if let Some((subject, target)) = candidates.next()
                && candidates.next().is_none()
            {
                self.infer_object_results(diagnostic, subject, target)?;
            }
        }
        if !self.prove_unsize_relation(source, Role::CoerceUnsized, actual, expected)? {
            return Ok(false);
        }
        let mut from = actual;
        let mut to = expected;
        let mut path = Vec::new();
        for _ in 0..128 {
            let (lower, upper) = (self.shape(from).1, self.shape(to).1);
            if let (Some(Shape::Aggregate(_, a, ..)), Some(Shape::Aggregate(_, b, ..))) =
                (lower, upper)
                && a == b
            {
                let (field, left, right) = self.unsize_wrapper_field(diagnostic, from, to, a)?;
                path.push(field);
                (from, to) = (left, right);
                continue;
            }
            self.unsize_pointer_field((source, diagnostic), (from, to), (lower, upper))?;
            let typed = &mut self.checker.typed;
            let path = typed
                .unsize_paths
                .get_or_insert_with(Box::default)
                .intern(&path);
            self.adjusted(source, Adjustment::Unsize(path), expected);
            return Ok(true);
        }
        Err(self
            .checker
            .error(diagnostic, "unsizing recursion limit exceeded"))
    }

    pub(in crate::names::types::body) fn prove_unsize_relation(
        &mut self,
        site: Site,
        role: Role,
        subject: Term,
        target: Term,
    ) -> Result<bool> {
        let Some(definition) = self.checker.graph.role(role) else {
            return Ok(false);
        };
        if !self.checker.typed.traits.schemas.contains_key(&definition) {
            self.checker.demand_imported_declaration(definition, site)?;
        }
        self.checker.require_trait_environment(definition)?;
        let goal = Goal {
            definition,
            subject,
            lifetimes: store::List::EMPTY,
            arguments: vec![Argument::Type(target)],
            assumption_only: role == Role::Unsize,
            origin: None,
        };
        Ok(matches!(
            self.prove_body_trait(site, &goal)?,
            Outcome::Proven(_)
        ))
    }

    fn unsize_wrapper_field(
        &mut self,
        site: Site,
        from: Term,
        to: Term,
        nominal: u32,
    ) -> Result<(u32, Term, Term)> {
        let aggregates = &self.checker.typed.aggregates;
        let fields = aggregates
            .struct_tail(nominal)
            .map(|_| aggregates.variants(nominal)[0].fields.clone())
            .ok_or_else(|| {
                self.checker
                    .error(site, "unsizing a value requires a struct")
            })?;
        let mut selected = None;
        for field in fields {
            let left = self.nominal_field(site, from, field)?;
            let right = self.nominal_field(site, to, field)?;
            let (left, shape) = self.shape(left);
            let right = self.scratch.terms.root(right);
            if left == right
                || matches!(shape, Some(Shape::Aggregate(def, ..))
                if self.checker.graph.role(Role::PhantomData) == Some(def))
            {
                continue;
            }
            if !self.coercion_shapes_conflict(left, right, site)? {
                self.unify(left, right, site)?;
                continue;
            }
            if selected.replace((field, left, right)).is_some() {
                return Err(self
                    .checker
                    .error(site, "unsizing a value requires a single coercible field"));
            }
        }
        selected.ok_or_else(|| {
            self.checker
                .error(site, "unsizing a value requires a single coercible field")
        })
    }

    fn unsize_pointer_field(
        &mut self,
        (source, diagnostic): (Site, Site),
        (from, to): (Term, Term),
        (lower, upper): (Option<Shape<Term>>, Option<Shape<Term>>),
    ) -> Result<()> {
        let (from, to, lower, upper) = match (lower, upper) {
            (Some(Shape::Pattern(left, constraint)), Some(Shape::Pattern(right, wanted)))
                if constraint == wanted =>
            {
                (left, right, self.shape(left).1, self.shape(right).1)
            }
            _ => (from, to, lower, upper),
        };
        // Validate the field conversion and retain any target vtable.
        match (lower, upper) {
            (Some(Shape::Reference(a, ar, _)), Some(Shape::Reference(b, br, _))) if !b || a => {
                self.relate_referents(
                    Reference::from_shape(lower).ok_or(Missing("reference shape"))?,
                    Reference::from_shape(upper).ok_or(Missing("reference shape"))?,
                    diagnostic,
                )?;
                self.require_predicate(source, Predicate::Region(ar, br));
            }
            (
                Some(Shape::Pointer(a, left) | Shape::Reference(a, _, left)),
                Some(Shape::Pointer(b, right)),
            ) if !b || a => {
                self.relate_raw_pointees((from, left), (to, right), source, diagnostic)?;
            }
            _ => {
                return Err(self
                    .checker
                    .error(diagnostic, "unsizing a value requires a pointer field"));
            }
        }
        Ok(())
    }
}
