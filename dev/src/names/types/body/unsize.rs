use super::super::declarations::generics::Argument;
use super::super::store::List;
use super::{
    Body, Primitive, ReborrowTarget, Reference, ReferenceRelation, Relation, Result, Shape, Site,
    Syntax, Term, UnaryOp, raw_pointer, store,
};
use crate::names::source_bindings::Role;
use crate::names::types::store::length_words;

impl Body<'_, '_> {
    pub(super) fn reference_cast(
        &mut self,
        site: Site,
        operand: Site,
        (actual, from): (Term, Reference),
        (expected, to): (Term, Reference),
    ) -> Result<()> {
        self.complete_object_referents(from.referent, to.referent, site)?;
        let (left, from_shape) = self.shape(from.referent);
        let (right, to_shape) = self.shape(to.referent);
        let same_referent = left == right;
        let unsize_eligible = same_referent
            || self.scratch.terms.is_deferred_object(right)
            || matches!(
                (from_shape, to_shape),
                (Some(Shape::Slice(_)), Some(Shape::Slice(_)))
            )
            || can_widen_storage(from_shape, to_shape)
            || abstract_storage(from_shape, to_shape);
        let numeric_to_concrete =
            right.concrete().is_some() && self.term_has_numeric_variable(left) != Some(false);
        let coercion_eligible = !unsize_eligible
            && (from_shape.is_some()
                || self.scratch.terms.variable_class(left) == Some(super::Class::Any))
            && !numeric_to_concrete
            && !self.coercion_shapes_conflict(left, right, site)?;
        if !unsize_eligible && !coercion_eligible {
            return Err(self.checker.error(site, "operation requires a scalar type"));
        }
        if to.mutable && !from.mutable {
            return Err(self.checker.error(
                site,
                "cannot coerce a shared reference to a mutable reference",
            ));
        }
        let relation = self.relate_referents(from, to, site)?;
        // Two applications of the same struct can differ only in
        // their lifetimes. The ordinary reborrow checks those nested
        // regions, including invariance through a mutable reference.
        // Relating an open referent (or open non-numeric compound shape) to
        // the cast target can determine the source of a generic conversion.
        // An identity needs no adjustment.
        if !same_referent
            && !relation.unsize
            && !relation.nested_regions
            && self.scratch.terms.find_root(left) != self.scratch.terms.find_root(right)
        {
            let resolved_same = !numeric_to_concrete
                && self
                    .scratch
                    .terms
                    .finish_known(&mut self.checker.typed.types, left)
                    .map_err(|failure| self.checker.error(site, failure.message()))?
                    .zip(
                        self.scratch
                            .terms
                            .finish_known(&mut self.checker.typed.types, right)
                            .map_err(|failure| self.checker.error(site, failure.message()))?,
                    )
                    .is_some_and(|(l, r)| l == r);
            // A non-numeric coercion between two open compound terms (such as
            // `&(u8, ?T) as &(u8, ?U)`) has already been structurally unified
            // by `relate_referents` even though both sides keep distinct
            // `Entry::Shape` roots until finalization.
            let both_open_compound = left.concrete().is_none() && right.concrete().is_none();
            if !(resolved_same || coercion_eligible && both_open_compound) {
                return Err(self.checker.error(site, "incompatible types"));
            }
        }
        self.record_reborrow(
            operand,
            (actual, from),
            (expected, to),
            relation,
            ReborrowTarget::ExplicitCast,
        )?;
        if to.mutable
            && self.reborrow_source(self.regions.root) == site
            && self
                .return_type
                .is_some_and(|result| self.shape(result).0 == self.shape(expected).0)
        {
            self.record_reborrow(
                site,
                (expected, to),
                (expected, to),
                ReferenceRelation {
                    nested_regions: false,
                    unsize: false,
                },
                ReborrowTarget::ReturnedCast,
            )?;
        }
        Ok(())
    }

    pub(super) fn relate_abstract_storage(
        &mut self,
        site: Site,
        (from, to): (Term, Term),
        shapes: (Option<Shape<Term>>, Option<Shape<Term>>),
    ) -> Result<bool> {
        if !self.checker.for_lowir || from == to || !abstract_storage(shapes.0, shapes.1) {
            return Ok(false);
        }
        // An Unsize premise determines that the conversion is valid. Its
        // metadata is determined by the instantiated pointees during lowering.
        if !self.prove_unsize_relation(site, Role::Unsize, from, to)? {
            return Ok(false);
        }
        let from = self.finish_term(from)?;
        let to = self.finish_term(to)?;
        self.record_object_conversion(site, from, to);
        Ok(true)
    }

    pub(super) fn prefers_wide_storage(
        &mut self,
        left: Term,
        right: Term,
        site: Site,
    ) -> Result<bool> {
        if left == right {
            return Ok(false);
        }
        let (left, from) = self.shape(left);
        let (right, to) = self.shape(right);
        if left == right || !can_widen_storage(from, to) {
            return Ok(false);
        }
        if matches!(to, Some(Shape::Slice(_))) {
            return Ok(true);
        }
        Ok(matches!(
            self.pointer_metadata(right, site)?,
            raw_pointer::Metadata::Length | raw_pointer::Metadata::Vtable(_)
        ) && self.pointer_metadata(left, site)? == raw_pointer::Metadata::Thin)
    }

    pub(super) fn storage_join_candidate(&mut self, value: Term) -> bool {
        let Some(Shape::Reference(_, _, pointee) | Shape::Pointer(_, pointee)) =
            self.shape(value).1
        else {
            return false;
        };
        match self.shape(pointee).1 {
            Some(
                Shape::Array(..) | Shape::DependentArray(..) | Shape::Slice(_) | Shape::Object(..),
            ) => true,
            Some(Shape::Aggregate(_, _, _, arguments)) => arguments != List::EMPTY,
            _ => false,
        }
    }

    pub(super) fn borrow_referent_hint(
        &mut self,
        source: Site,
        referent: Option<Term>,
    ) -> Result<Option<Term>> {
        let Some(referent) = referent else {
            return Ok(None);
        };
        let (root, shape) = self.shape(referent);
        if matches!(shape, Some(Shape::Object(..)))
            || shape.is_none()
                && self.scratch.terms.has_deferred_objects()
                && self.scratch.terms.is_deferred_object(referent)
        {
            if self.checker.for_lowir && self.closure_expression(self.transparent(source)).is_some()
            {
                return self.object_closure_hint(source, referent);
            }
            return Ok(None);
        }
        if self.checker.graph.has_source_sysroot()
            && (matches!(shape, Some(Shape::Primitive(Primitive::Str)))
                || matches!(shape, Some(Shape::Aggregate(_, _, _, store::List::EMPTY)))
                    && root
                        .concrete()
                        .is_some_and(|ty| !self.checker.typed.types.sized(ty)))
        {
            // A sized result can be borrowed and deref-coerced to str or
            // a fixed unsized wrapper like CStr. Passing the target to a
            // producer such as `CString::new(text)?` forces the wrong output.
            return Ok(None);
        }
        if !matches!(shape, Some(Shape::Aggregate(_, _, _, args)) if args != store::List::EMPTY) {
            return Ok(Some(referent));
        }
        if self.checker.for_lowir
            && let Some(sized) = self.literal_tail_hint(source, referent)?
        {
            return Ok(Some(sized));
        }
        let mut tail = referent;
        for _ in 0..128 {
            match self.shape(tail).1 {
                Some(Shape::Aggregate(_, nominal, ..)) => {
                    let Some(field) = self.checker.typed.aggregates.struct_tail(nominal) else {
                        break;
                    };
                    tail = self.nominal_field(source, tail, field)?;
                }
                Some(Shape::Slice(_) | Shape::Object(..) | Shape::Primitive(Primitive::Str)) => {
                    return Ok(None);
                }
                _ => break,
            }
        }
        Ok(Some(referent))
    }

    fn literal_tail_hint(&mut self, source: Site, hint: Term) -> Result<Option<Term>> {
        let source = self.transparent(source);
        let Syntax::Struct(_, fields, None) = self.checker.syntax(source) else {
            return Ok(None);
        };
        let (hint, shape) = self.shape(hint);
        let Some(Shape::Aggregate(owner, nominal, regions, args)) = shape else {
            return Ok(None);
        };
        let aggregates = &self.checker.typed.aggregates;
        let Some(tail) = aggregates.struct_tail(nominal) else {
            return Ok(None);
        };
        let declared = aggregates.fields[tail as usize];
        let Shape::Parameter(parameter, _) = self.checker.typed.types.get(declared.ty) else {
            return Ok(None);
        };
        let Some(name) = declared.name else {
            return Ok(None);
        };
        let declaration = aggregates.nominals[nominal as usize].source;
        let terminal = self.nominal_field(source, hint, tail)?;
        let Some(Shape::Slice(element)) = self.shape(terminal).1 else {
            return Ok(None);
        };
        let mut length = None;
        let graph = self.checker.graph;
        let mut normalized_tail = String::new();
        let tail_name = crate::interner::normalize(
            graph
                .modules
                .file(declaration.file)
                .source
                .spelling(name.span()),
            &mut normalized_tail,
        );
        let mut normalized_field = String::new();
        for field in self
            .checker
            .children(source, fields)
            .filter_map(|site| graph.unwrapped(site))
        {
            let Syntax::FieldInit(name, value) = self.checker.syntax(field) else {
                continue;
            };
            let file = graph.modules.file(field.file);
            if crate::interner::normalize(file.source.spelling(name), &mut normalized_field)
                != tail_name
            {
                continue;
            }
            let value = self.transparent(field.child(value));
            if let Syntax::Array(elements) = self.checker.syntax(value) {
                let n = self
                    .checker
                    .children(value, elements)
                    .filter(|&site| self.checker.active(site))
                    .count() as u64;
                length = Some(length_words(n));
            }
            break;
        }
        let Some(length) = length else {
            return Ok(None);
        };
        let types = &mut self.checker.typed.types;
        let terms = &mut self.scratch.terms;
        let mut arguments = terms.item_arguments(types, hint, args).to_vec();
        let array = terms.structure(types, Shape::Array(element, length), &[]);
        for (slot, argument) in self.checker.generics.range(owner).zip(&mut arguments) {
            if self.checker.generics.parameters[slot].def == parameter {
                *argument = super::super::declarations::generics::Argument::Type(array);
                break;
            }
        }
        Ok(Some(
            terms.nominal(types, owner, nominal, regions, &arguments),
        ))
    }

    pub(super) fn relate_storage_unsizing(
        &mut self,
        from: Term,
        to: Term,
        site: Site,
    ) -> Result<bool> {
        if self.scratch.terms.root(from) == self.scratch.terms.root(to) {
            return Ok(false);
        }
        let types = &self.checker.typed.types;
        // Reuse closed, projection-free storage comparisons within this body.
        // The caller still records each value adjustment and its borrow.
        let mut closed = from.concrete().zip(to.concrete()).filter(|&(from, to)| {
            self.checker.for_lowir
                && self.checker.status.aggregate_properties_ready
                && matches!(types.get(from), Shape::Aggregate(..))
                && [from, to]
                    .into_iter()
                    .all(|ty| !types.has_parameters(ty) && !types.has_regions(ty))
        });
        if closed.is_some() && closed == self.scratch.last_unsizing {
            return Ok(true);
        }
        let mut left = from;
        let mut right = to;
        let mut prefixes = Vec::new();
        let mut lifetime_site = self.reborrow_source(site);
        if let Syntax::Unary(UnaryOp::Borrow | UnaryOp::BorrowMut, value) =
            self.checker.syntax(lifetime_site)
        {
            lifetime_site = self.transparent(lifetime_site.child(value));
        }
        for _ in 0..128 {
            self.complete_object_referents(left, right, site)?;
            let shapes = (self.shape(left).1, self.shape(right).1);
            let object = match shapes {
                (Some(Shape::Aggregate(_, nominal, ..)), Some(Shape::Aggregate(_, target, ..)))
                    if nominal == target =>
                {
                    if self.scratch.terms.root(left) == self.scratch.terms.root(right) {
                        return Ok(false);
                    }
                    let aggregates = &self.checker.typed.aggregates;
                    if aggregates.nominals[nominal as usize].projected_fields {
                        closed = None;
                    }
                    let Some(tail) = aggregates.struct_tail(nominal) else {
                        return Ok(false);
                    };
                    let first = aggregates.variants(nominal)[0].fields.start;
                    if let Syntax::Call(callee, arguments) = self.checker.syntax(lifetime_site)
                        && self.checker.references.get(&self.transparent(lifetime_site.child(callee)))
                            .and_then(|def| aggregates.constructors.get(def))
                            .is_some_and(|&(ty, _)| matches!(self.checker.typed.types.get(ty), Shape::Aggregate(_, id, ..) if id == nominal))
                        && let Some(operand) = self.checker.children(lifetime_site, arguments)
                            .filter_map(|argument| self.checker.graph.unwrapped(argument))
                            .nth((tail - first) as usize)
                    {
                        lifetime_site = self.reborrow_source(operand);
                    }
                    prefixes.push((left, right, nominal, first..tail));
                    left = self.nominal_field(site, left, tail)?;
                    right = self.nominal_field(site, right, tail)?;
                    continue;
                }
                (Some(Shape::Array(a, _) | Shape::DependentArray(a, _)), Some(Shape::Slice(b))) => {
                    self.relate(a, b, Relation::Coerce, site)?;
                    None
                }
                _ if self.relate_abstract_storage(site, (left, right), shapes)? => None,
                (_, Some(Shape::Object(..))) => self.shape(right).0.concrete(),
                _ => return Ok(false),
            };
            for (left, right, nominal, fields) in prefixes {
                if self.checker.for_lowir {
                    self.preserve_unsize_arguments(site, nominal, left, right)?;
                }
                for field in fields {
                    let left = self.nominal_field(site, left, field)?;
                    let right = self.nominal_field(site, right, field)?;
                    self.relate(left, right, Relation::Coerce, site)?;
                }
            }
            if let Some(object) = object {
                self.relate_object_storage_at(site, lifetime_site, left, object, false)?;
            } else if closed.is_some() {
                self.scratch.last_unsizing = closed;
            }
            return Ok(true);
        }
        Err(self
            .checker
            .error(site, "aggregate coercion work budget exhausted"))
    }

    fn preserve_unsize_arguments(
        &mut self,
        site: Site,
        nominal: u32,
        left: Term,
        right: Term,
    ) -> Result<()> {
        let (left, Some(Shape::Aggregate(owner, _, _, left_args))) = self.shape(left) else {
            unreachable!()
        };
        let (right, Some(Shape::Aggregate(_, _, _, right_args))) = self.shape(right) else {
            unreachable!()
        };
        if left_args == List::EMPTY {
            return Ok(());
        }
        let typed = &mut self.checker.typed;
        let aggregates = &mut typed.aggregates;
        if !aggregates
            .unsizing_preserved_arguments
            .contains_key(&nominal)
        {
            let fields = aggregates.variants(nominal)[0].fields.clone();
            let (tail, prefix) = (fields.end - 1, fields.start..fields.end - 1);
            let mut permitted = typed
                .types
                .generic_inputs(aggregates.fields[tail as usize].ty);
            for field in prefix {
                let ty = aggregates.fields[field as usize].ty;
                if !permitted.is_empty() && typed.types.has_parameters(ty) {
                    for parameter in typed.types.generic_inputs(ty) {
                        permitted.remove(&parameter);
                    }
                }
            }
            let parameters = &self.checker.generics.parameters[self.checker.generics.range(owner)];
            let preserved = parameters
                .iter()
                .enumerate()
                .filter(|(_, parameter)| !permitted.contains(&parameter.def))
                .map(|(index, _)| crate::source::output_index(index))
                .collect::<std::result::Result<_, _>>()?;
            aggregates
                .unsizing_preserved_arguments
                .insert(nominal, preserved);
        }
        let count = aggregates.unsizing_preserved_arguments[&nominal].len();
        for index in 0..count {
            let typed = &self.checker.typed;
            let at = typed.aggregates.unsizing_preserved_arguments[&nominal][index] as usize;
            let terms = &mut self.scratch.terms;
            let before = terms.item_arguments(&typed.types, left, left_args)[at];
            let after = terms.item_arguments(&typed.types, right, right_args)[at];
            match (before, after) {
                (Argument::Type(a), Argument::Type(b)) => {
                    self.relate(a, b, Relation::Coerce, site)?;
                }
                (Argument::Const(a), Argument::Const(b)) => terms
                    .unify_consts(a, b)
                    .map_err(|error| self.checker.error(site, error.message()))?,
                _ => unreachable!(),
            }
        }
        Ok(())
    }
}

fn abstract_storage(from: Option<Shape<Term>>, to: Option<Shape<Term>>) -> bool {
    [from, to]
        .into_iter()
        .any(|shape| matches!(shape, Some(Shape::Parameter(..) | Shape::Projection(..))))
}

fn can_widen_storage(from: Option<Shape<Term>>, to: Option<Shape<Term>>) -> bool {
    match (from, to) {
        (Some(Shape::Aggregate(_, from, ..)), Some(Shape::Aggregate(_, to, ..))) => from == to,
        (Some(Shape::Array(..) | Shape::DependentArray(..)), Some(Shape::Slice(_)))
        | (_, Some(Shape::Object(..))) => true,
        _ => false,
    }
}
