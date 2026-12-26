use super::{
    Body, Cast, IntType, Literal, Missing, NEVER, NodeLink, Operation, PendingOp, Primitive,
    Reference, RegionCoercion, Relation, Result, Shape, Site, Syntax, Term, TypeId, UNIT, Value,
};

impl Body<'_, '_> {
    pub(super) fn cast(
        &mut self,
        site: Site,
        operand: Site,
        target: Site,
        hint: Option<Term>,
        reachable: bool,
    ) -> Result<Value> {
        let leaf = self.transparent(operand);
        // An array identity cast supplies the element type even for an
        // empty literal. The completed array types must still agree.
        let operand_hint = if matches!(
            self.checker.syntax(leaf),
            Syntax::Array(_) | Syntax::Repeat(..)
        ) || self.checker.for_lowir && self.closure_expression(leaf).is_some()
        {
            Some(self.annotation(target)?)
        } else {
            None
        };
        let previous = self.cast_operand.replace(leaf);
        let source = self.expression(operand, operand_hint, reachable)?;
        self.cast_operand = previous;
        let annotation = target;
        let target = match operand_hint {
            Some(ty) => ty,
            None => self.annotation(target)?,
        };
        let (root, from) = self.shape(source.term);
        // Closure output loans must be visible before exporting the signature.
        if self.checker.for_lowir
            && let Some(expected) = hint
            && matches!(self.checker.syntax(annotation), Syntax::InferType)
            && matches!(
                (from, self.shape(expected).1),
                (Some(Shape::Reference(..)), Some(Shape::Reference(..)))
                    | (Some(Shape::Aggregate(..)), Some(Shape::Aggregate(..)))
            )
        {
            self.unify(target, expected, site)?;
        }
        if root.concrete() == Some(NEVER) {
            self.coerce(root, target, operand, site)?;
        } else {
            let to = self.shape(target).1;
            let safe_features = if let Some(Shape::Function { unsafe_, .. }) = to {
                self.check_pointer_target_features(site, from, unsafe_)?
            } else {
                false
            };
            if self.checker.for_lowir
                && self.scratch.closure_body
                && self.scratch.terms.variable_class(root) == Some(super::Class::Any)
                && let Some(Shape::Reference(mutable, region @ super::Region::Pending(_), _)) = to
            {
                // A reference cast borrows the input for its result. Keep
                // that endpoint in the inferred signature while the caller
                // determines the source pointee and its deref adjustments.
                let referent = self.scratch.terms.variable(super::Class::Any);
                let input = self
                    .scratch
                    .terms
                    .defer_structure(Shape::Reference(mutable, region, referent), &[]);
                self.unify(root, input, site)?;
            }
            let operation = match (from, to) {
                (Some(Shape::Aggregate(..)), Some(Shape::Aggregate(..)))
                    if self.coerce_unsized_value((operand, site), root, target)? =>
                {
                    PendingOp::Known(Operation::Cast(Cast::Identity, root, target))
                }
                (Some(Shape::Reference(..)), Some(Shape::Reference(..)))
                    if self.checker.for_lowir =>
                {
                    self.cast_reference(site, operand, root, target, to)?
                }
                (Some(Shape::Item(def, signature, ..)), Some(Shape::Function { .. })) => self
                    .cast_item_pointer(
                        (site, operand),
                        (root, def, signature),
                        target,
                        safe_features,
                    )?,
                (Some(Shape::Function { .. }), Some(Shape::Function { .. })) => {
                    self.pointer_cast(site, root, target)?;
                    PendingOp::Known(Operation::Cast(Cast::FunctionPointer, source.term, target))
                }
                (Some(Shape::Closure(_, signature, _, env)), Some(Shape::Function { .. }))
                    if env == UNIT.into() =>
                {
                    self.demand_closure(operand, root, reachable, true);
                    self.pointer_cast(site, signature, target)?;
                    PendingOp::Known(Operation::Cast(Cast::FunctionPointer, source.term, target))
                }
                (None, Some(Shape::Primitive(Primitive::Char))) => {
                    let leaf = self.transparent(operand);
                    if let Syntax::Literal(id) = self.checker.syntax(leaf)
                        && self.checker.literal(leaf, id, |literal| -> Result<bool> {
                            Ok(matches!(literal, Literal::Integer(value)
                                if value.suffix.is_none() && u8::try_from(value.magnitude()).is_ok()))
                        })?
                    {
                        self.unify(source.term, Primitive::Integer(IntType::U8).ty().into(), site)?;
                    }
                    PendingOp::Cast(source.term, target)
                }
                _ => PendingOp::Cast(source.term, target),
            };
            if matches!(operation, PendingOp::Cast(..))
                && self.checker.for_lowir
                && (to.is_none() && matches!(from, Some(Shape::Item(..) | Shape::Aggregate(..)))
                    || from.is_none()
                        && matches!(
                            to,
                            Some(
                                Shape::Reference(..)
                                    | Shape::Aggregate(..)
                                    | Shape::Function { .. }
                                    | Shape::Pointer(..)
                            )
                        )
                    || matches!(
                        (from, to),
                        (Some(Shape::Aggregate(_, a, ..)), Some(Shape::Aggregate(_, b, ..)))
                            if a == b
                    ) && (root.concrete().is_none()
                        || self.scratch.terms.find_root(target).concrete().is_none())
                    || matches!(to, Some(Shape::Pointer(_, pointee))
                    if self.scratch.terms.find_root(pointee).concrete().is_none()
                        || matches!(
                            from,
                            Some(Shape::Reference(_, _, src) | Shape::Pointer(_, src))
                                if self.scratch.terms.find_root(src).concrete().is_none()
                        )))
            {
                let index = u32::try_from(self.scratch.operations.len())?;
                self.scratch.inferred_casts.ensure().push(index);
            }
            self.scratch.operations.push((site, operation));
        }
        Ok(Value {
            term: target,
            diverges: source.diverges,
        })
    }

    fn cast_reference(
        &mut self,
        site: Site,
        operand: Site,
        root: Term,
        target: Term,
        to: Option<Shape<Term>>,
    ) -> Result<PendingOp> {
        let (actual, depth) = self.deref_coercion(root, target, Some((operand, site)))?;
        let actual = self.shape(actual);
        let (root, from) =
            self.coerce_reference_target((operand, site), actual, (target, to), (root, depth))?;
        let from = Reference::from_shape(from).ok_or(Missing("reference shape"))?;
        let to = Reference::from_shape(to).ok_or(Missing("reference shape"))?;
        self.reference_cast(site, operand, (root, from), (target, to))?;
        Ok(PendingOp::Known(Operation::Cast(
            Cast::ReferenceUnsize,
            root,
            target,
        )))
    }

    fn cast_item_pointer(
        &mut self,
        (site, operand): (Site, Site),
        (root, def, signature): (Term, super::DefId, Term),
        target: Term,
        safe_features: bool,
    ) -> Result<PendingOp> {
        self.require_reifiable(def, operand)?;
        self.record_callable(operand, root);
        let signature = if safe_features {
            self.safe_feature_signature(signature)
        } else {
            signature
        };
        if self.checker.listing.semantics
            && self.checker.typed.traits.method_traits.contains_key(&def)
        {
            self.relate(signature, target, Relation::FunctionPointer, site)?;
        } else {
            self.pointer_cast(site, signature, target)?;
        }
        if self.checker.flow.regions {
            let signature = self.finish_term(signature)?;
            self.cast_item_regions(site, signature, target)?;
        }
        Ok(PendingOp::Known(Operation::Cast(
            Cast::FunctionPointer,
            root,
            target,
        )))
    }

    pub(super) fn finish_inferred_casts(&mut self) -> Result<()> {
        // Surrounding uses have had a chance to choose a cast target.
        // Apply the same fallback to a deferred closure's open output
        // before its caller proves bounds on that pointer.
        for index in 0..self.scratch.pending_closures.len() {
            if let Some((site, to, from)) = self.scratch.pending_closures[index]
                .result_pointee(&self.checker.typed.types, &self.scratch.terms)
            {
                self.unify(to, from.into(), site)?;
            }
        }
        let Some(mut casts) = self.scratch.inferred_casts.take() else {
            return Ok(());
        };
        for index in casts.drain(..) {
            let (site, PendingOp::Cast(source, target)) = self.scratch.operations[index as usize]
            else {
                unreachable!();
            };
            let (target_root, target_shape) = self.shape(target);
            if matches!(target_shape, Some(Shape::Reference(..)))
                && let (root, Some(Shape::Reference(..))) = self.shape(source)
                && let Syntax::Cast(operand, _) = self.checker.syntax(site)
            {
                let operation =
                    self.cast_reference(site, site.child(operand), root, target, target_shape)?;
                self.scratch.operations[index as usize].1 = operation;
                continue;
            }
            // A later use of a local can supply the destination of a cast
            // written as `as _`. Apply the same coercion as a written target
            // at the original operand, including its metadata adjustment.
            if let Some(Shape::Aggregate(_, to_id, ..)) = target_shape
                && let Syntax::Cast(operand, _) = self.checker.syntax(site)
            {
                let (root, source_shape) = self.shape(source);
                if let Some(Shape::Aggregate(_, from_id, ..)) = source_shape {
                    // Numeric literals fall back before checking this cast,
                    // but an open generic such as Default::default() can still
                    // take its type from the unsizing obligation.
                    let actual = match self
                        .scratch
                        .terms
                        .finish(&mut self.checker.typed.types, root)
                    {
                        Ok(ty) => ty.into(),
                        Err(super::terms::Failure::Unresolved) => root,
                        Err(failure) => return Err(self.checker.error(site, failure.message())),
                    };
                    if self.coerce_unsized_value((site.child(operand), site), actual, target)? {
                        self.scratch.operations[index as usize].1 =
                            PendingOp::Known(Operation::Cast(Cast::Identity, actual, target));
                    } else if from_id == to_id
                        && self.checker.graph.has_source_sysroot()
                        && self.term_has_numeric_variable(actual) == Some(false)
                        && !self.coercion_shapes_conflict(actual, target, site)?
                        && target_root
                            .concrete()
                            .is_none_or(|ty| self.checker.typed.types.sized(ty))
                    {
                        if self.relate(actual, target, Relation::Coerce, site)? {
                            self.record_shape_coercion(site.child(operand), actual, target);
                        }
                        self.scratch.operations[index as usize].1 =
                            PendingOp::Known(Operation::Cast(Cast::Identity, actual, target));
                    }
                    continue;
                }
                if source_shape.is_none()
                    && self.checker.graph.has_source_sysroot()
                    && self.scratch.terms.variable_class(root) == Some(super::Class::Any)
                    && target_root
                        .concrete()
                        .is_some_and(|ty| self.checker.typed.types.sized(ty))
                {
                    if self.relate(root, target, Relation::Coerce, site)? {
                        self.record_shape_coercion(site.child(operand), root, target);
                    }
                    self.scratch.operations[index as usize].1 =
                        PendingOp::Known(Operation::Cast(Cast::Identity, root, target));
                    continue;
                }
            }
            if let Some(Shape::Function { unsafe_, .. }) = target_shape
                && let (root, Some(from @ Shape::Item(def, signature, ..))) = self.shape(source)
                && let Syntax::Cast(operand, _) = self.checker.syntax(site)
            {
                // A surrounding application can fix the target of item as _.
                // Infer the item's arguments before proving its declared bounds.
                let safe_features =
                    self.check_pointer_target_features(site, Some(from), unsafe_)?;
                let operation = self.cast_item_pointer(
                    (site, site.child(operand)),
                    (root, def, signature),
                    target,
                    safe_features,
                )?;
                self.scratch.operations[index as usize].1 = operation;
                continue;
            }
            let Some(Shape::Pointer(want_mutable, to)) = target_shape else {
                continue;
            };
            self.infer_raw_pointer_cast(site, source, (want_mutable, to))?;
        }
        self.scratch.inferred_casts.restore(casts);
        Ok(())
    }

    fn infer_raw_pointer_cast(
        &mut self,
        site: Site,
        source: Term,
        (want_mutable, to): (bool, Term),
    ) -> Result<()> {
        let Some((source_is_ref, mutable, from)) = (match self.shape(source).1 {
            Some(Shape::Reference(mutable, _, from)) => Some((true, mutable, from)),
            Some(Shape::Pointer(mutable, from)) => Some((false, mutable, from)),
            _ => None,
        }) else {
            return Ok(());
        };
        let (from, source_shape) = self.shape(from);
        let (to, target_shape) = self.shape(to);
        // Complete an open pointee only after contextual inference.
        // An array-to-slice cast relates just the element types.
        if self.scratch.terms.variable_class(to).is_some() {
            self.unify(to, from, site)?;
        } else if self.scratch.terms.is_deferred_object(to) {
            self.complete_object_referents(from, to, site)?;
        } else if to.concrete().is_none() {
            let (left, right) = match (source_shape, target_shape) {
                (
                    Some(Shape::Array(element, _) | Shape::DependentArray(element, _)),
                    Some(Shape::Slice(target)),
                ) => (element, target),
                _ => (from, to),
            };
            if (self.term_has_numeric_variable(left) == Some(false)
                || self.scratch.terms.find_root(right).concrete().is_none())
                && !self.coercion_shapes_conflict(left, right, site)?
            {
                self.unify(right, left, site)?;
            }
        } else if from.concrete().is_none() && (!want_mutable || mutable) {
            self.infer_open_raw_source(
                site,
                source_is_ref,
                (from, source_shape),
                (to, target_shape),
            )?;
        }
        Ok(())
    }

    fn infer_open_raw_source(
        &mut self,
        site: Site,
        source_is_ref: bool,
        (from, source_shape): (Term, Option<Shape<Term>>),
        (to, target_shape): (Term, Option<Shape<Term>>),
    ) -> Result<()> {
        match (source_shape, target_shape) {
            (
                Some(Shape::Array(element, _) | Shape::DependentArray(element, _)),
                Some(Shape::Slice(target)),
            ) => {
                if self.term_has_numeric_variable(element) == Some(false)
                    && !self.coercion_shapes_conflict(element, target, site)?
                {
                    self.relate(element, target, Relation::Coerce, site)?;
                }
            }
            (Some(Shape::Array(element, _) | Shape::DependentArray(element, _)), _)
                if source_is_ref
                    && !matches!(
                        target_shape,
                        Some(Shape::Array(..) | Shape::DependentArray(..) | Shape::Slice(_))
                    )
                    && self.pointer_metadata(to, site)? == super::raw_pointer::Metadata::Thin =>
            {
                if self.term_has_numeric_variable(element) == Some(false)
                    && !self.coercion_shapes_conflict(element, to, site)?
                {
                    self.relate(element, to, Relation::Coerce, site)?;
                }
            }
            (Some(Shape::Aggregate(_, a, ..)), Some(Shape::Aggregate(_, b, ..)))
                if a == b
                    && self.term_has_numeric_variable(from) == Some(false)
                    && self.coercion_shapes_conflict(from, to, site)? =>
            {
                let _ = self.relate_storage_unsizing(from, to, site)?;
            }
            _ => {
                if self.term_has_numeric_variable(from) == Some(false)
                    && !self.coercion_shapes_conflict(from, to, site)?
                {
                    self.relate(from, to, Relation::Coerce, site)?;
                }
            }
        }
        Ok(())
    }

    /// Whether `term` contains an unresolved integer or float variable.
    /// Returns `None` if traversal exhausts its step budget so callers treat
    /// unknown graphs conservatively.
    pub(super) fn term_has_numeric_variable(&self, term: Term) -> Option<bool> {
        use super::declarations::generics::Argument;
        let types = &self.checker.typed.types;
        let terms = &self.scratch.terms;
        let root = terms.find_root(term);
        if root.concrete().is_some() {
            return Some(false);
        }
        if matches!(
            terms.variable_class(root),
            Some(super::Class::Integer | super::Class::Float)
        ) {
            return Some(true);
        }
        let mut queue = std::collections::VecDeque::new();
        let mut seen = super::HashSet::default();
        queue.push_back(root);
        seen.insert(root);
        let mut remaining = 4096u32;
        let enqueue = |child: Term,
                       queue: &mut std::collections::VecDeque<Term>,
                       seen: &mut super::HashSet<Term>|
         -> Option<bool> {
            let root = terms.find_root(child);
            if root.concrete().is_some() {
                return None;
            }
            if matches!(
                terms.variable_class(root),
                Some(super::Class::Integer | super::Class::Float)
            ) {
                return Some(true);
            }
            if seen.insert(root) {
                queue.push_back(root);
            }
            None
        };
        while let Some(current) = queue.pop_front() {
            remaining = remaining.checked_sub(1)?;
            if let Some(bounds) = terms.object_bound_terms(types, current) {
                for (bound, arguments) in bounds {
                    if let Some(result) = bound.result()
                        && let Some(found) = enqueue(result, &mut queue, &mut seen)
                    {
                        return Some(found);
                    }
                    for &arg in arguments {
                        if let Argument::Type(ty) = arg
                            && let Some(found) = enqueue(ty, &mut queue, &mut seen)
                        {
                            return Some(found);
                        }
                    }
                }
                continue;
            }
            match terms.shape(types, current) {
                Some(
                    Shape::Array(child, _)
                    | Shape::DependentArray(child, _)
                    | Shape::Slice(child)
                    | Shape::Pointer(_, child)
                    | Shape::Reference(_, _, child)
                    | Shape::Pattern(child, _),
                ) => {
                    if let Some(found) = enqueue(child, &mut queue, &mut seen) {
                        return Some(found);
                    }
                }
                Some(Shape::Tuple(fields)) => {
                    for index in 0..terms.list_len(types, current, fields) {
                        if let Some(found) = enqueue(
                            terms.list_child(types, current, fields, index),
                            &mut queue,
                            &mut seen,
                        ) {
                            return Some(found);
                        }
                    }
                }
                Some(
                    Shape::Aggregate(_, _, _, args)
                    | Shape::Opaque(_, _, _, args)
                    | Shape::Future(_, _, args)
                    | Shape::Item(_, _, args, _),
                ) => {
                    for &arg in terms.item_arguments(types, current, args) {
                        if let Argument::Type(ty) = arg
                            && let Some(found) = enqueue(ty, &mut queue, &mut seen)
                        {
                            return Some(found);
                        }
                    }
                }
                Some(Shape::Projection(_, subject, _, args)) => {
                    if let Some(found) = enqueue(subject, &mut queue, &mut seen) {
                        return Some(found);
                    }
                    for &arg in terms.item_arguments(types, current, args) {
                        if let Argument::Type(ty) = arg
                            && let Some(found) = enqueue(ty, &mut queue, &mut seen)
                        {
                            return Some(found);
                        }
                    }
                }
                Some(Shape::Function {
                    parameters, result, ..
                }) => {
                    if let Some(found) = enqueue(result, &mut queue, &mut seen) {
                        return Some(found);
                    }
                    for index in 0..terms.list_len(types, current, parameters) {
                        if let Some(found) = enqueue(
                            terms.list_child(types, current, parameters, index),
                            &mut queue,
                            &mut seen,
                        ) {
                            return Some(found);
                        }
                    }
                }
                Some(Shape::Closure(_, sig, _, env)) => {
                    if let Some(found) = enqueue(sig, &mut queue, &mut seen)
                        .or_else(|| enqueue(env, &mut queue, &mut seen))
                    {
                        return Some(found);
                    }
                }
                _ => {}
            }
        }
        Some(false)
    }

    fn pointer_cast(&mut self, site: Site, signature: Term, target: Term) -> Result<()> {
        if self.relate(signature, target, Relation::FunctionPointer, site)? {
            self.scratch.region_coercions.push((
                site,
                signature,
                target,
                if self.checker.flow.regions {
                    RegionCoercion::FunctionCast
                } else {
                    RegionCoercion::FunctionPointer
                },
            ));
        }
        Ok(())
    }

    pub(super) fn finish_known_cast(
        &mut self,
        site: Site,
        kind: Cast,
        source: Term,
        target: Term,
    ) -> Result<Operation<TypeId>> {
        let (actual, expected) = (self.finish_term(source)?, self.finish_term(target)?);
        if self.checker.listing.semantics
            && matches!(kind, Cast::FunctionPointer)
            && let Shape::Item(def, signature, ..) = self.checker.typed.types.get(actual)
            && ((self.checker.typed.traits.method_traits.contains_key(&def)
                && signature != expected)
                || (self.checker.inspect_generics
                    || self.checker.typed.traits.method_traits.contains_key(&def))
                    && matches!(
                        self.checker.typed.types.get(signature),
                        Shape::Function { binders: 1.., .. }
                    ))
        {
            self.scratch.region_coercions.push((
                site,
                actual.into(),
                expected.into(),
                RegionCoercion::FunctionPointer,
            ));
        }
        Ok(Operation::Cast(kind, actual, expected))
    }

    pub(super) fn cast_kind(&mut self, site: Site, source: TypeId, target: TypeId) -> Result<Cast> {
        use Primitive::{Bool, Char, Float, Integer};
        let source_ty = self.checker.typed.types.get(source);
        let target_ty = self.checker.typed.types.get(target);
        if matches!(source_ty, Shape::Pointer(..))
            || matches!(target_ty, Shape::Pointer(..))
            || matches!(source_ty, Shape::Function { .. } | Shape::Item(..))
                && matches!(target_ty, Shape::Primitive(Integer(_)))
        {
            let kind = self.raw_cast_kind(site, (source, source_ty), (target, target_ty))?;
            if matches!(kind, Cast::PointerToInteger | Cast::IntegerToPointer)
                && let Some(attributes) = &mut self.checker.attributes
            {
                attributes.implicit_provenance_cast(
                    self.checker.graph,
                    site,
                    matches!(kind, Cast::PointerToInteger),
                )?;
            }
            if let Shape::Item(def, ..) = source_ty
                && matches!(kind, Cast::FunctionToInteger | Cast::FunctionToPointer)
            {
                self.require_reifiable(def, site)?;
                if self.retain_dependencies && !self.scratch.nonproducing.contains(&site) {
                    // Projection or operand inference can reveal a function item
                    // only when the cast is finalized.
                    self.checker
                        .typed
                        .links
                        .push((site, NodeLink::Callable(source)));
                }
            }
            return Ok(kind);
        }
        let kind = match (source_ty, target_ty) {
            // A placeholder target may acquire a reference type only after
            // inference. Apply the same loan and unsizing checks as for an
            // explicitly written reference target.
            (Shape::Reference(..), Shape::Reference(..)) if self.checker.for_lowir => {
                let Syntax::Cast(operand, _) = self.checker.syntax(site) else {
                    unreachable!()
                };
                let from = Reference::from_shape(self.shape(source.into()).1)
                    .ok_or(Missing("reference shape"))?;
                let to = Reference::from_shape(self.shape(target.into()).1)
                    .ok_or(Missing("reference shape"))?;
                self.reference_cast(
                    site,
                    site.child(operand),
                    (source.into(), from),
                    (target.into(), to),
                )?;
                Cast::ReferenceUnsize
            }
            (Shape::Aggregate(_, id, _, _), target_ty)
                if source != target
                    && (self.checker.typed.aggregates.nominals[id as usize].is_enum
                        || self.checker.for_lowir
                            && matches!(target_ty, Shape::Primitive(Integer(_)))) =>
            {
                if !self.checker.typed.aggregates.nominals[id as usize]
                    .variants_info
                    .integer_cast
                    || !matches!(target_ty, Shape::Primitive(Integer(_)))
                {
                    return Err(self.checker.error(
                        site,
                        "only eligible field-less enums can be cast to integers",
                    ));
                }
                Cast::EnumToInteger
            }
            (Shape::Primitive(a), Shape::Primitive(b)) => match (a, b) {
                (Integer(_), Integer(_)) => Cast::IntegerToInteger,
                (Integer(_), Float(_)) => Cast::IntegerToFloat,
                (Float(_), Integer(_)) => Cast::FloatToInteger,
                (Float(_), Float(_)) => Cast::FloatToFloat,
                (Bool, Bool) | (Char, Char) => Cast::Identity,
                (Bool, Integer(_)) => Cast::BoolToInteger,
                (Char, Integer(_)) => Cast::CharToInteger,
                (Integer(IntType::U8), Char) => Cast::U8ToChar,
                _ => return Err(self.checker.error(site, "invalid scalar cast")),
            },
            (Shape::Item(def, signature, ..), Shape::Function { .. }) => {
                self.require_reifiable(def, site)?;
                self.pointer_cast(site, signature.into(), target.into())?;
                Cast::FunctionPointer
            }
            (Shape::Function { .. }, Shape::Function { .. }) => {
                self.pointer_cast(site, source.into(), target.into())?;
                Cast::FunctionPointer
            }
            (Shape::Reference(mutable, _, from), Shape::Pointer(want_mutable, to))
                if (self.checker.for_lowir || self.checker.inspect_traits)
                    && (!want_mutable || mutable)
                    && from == to
                    && self.checker.typed.types.sized(from) =>
            {
                if mutable {
                    let Syntax::Cast(operand, _) = self.checker.syntax(site) else {
                        unreachable!();
                    };
                    let operand = self.reborrow_source(site.child(operand));
                    self.reborrow_raw_pointer(operand, source.into(), want_mutable, from.into())?;
                }
                Cast::RawPointer
            }
            (Shape::Pointer(_, from), Shape::Pointer(_, to))
                if (self.checker.for_lowir || self.checker.inspect_traits)
                    && from == to
                    && self.checker.typed.types.sized(from) =>
            {
                Cast::RawPointer
            }
            (Shape::Array(..), Shape::Array(..)) if source == target => Cast::Identity,
            _ if source == target
                && self.checker.graph.has_source_sysroot()
                && self.checker.typed.types.sized(source) =>
            {
                Cast::Identity
            }
            _ => return Err(self.checker.error(site, "invalid scalar cast")),
        };
        Ok(kind)
    }

    pub(super) fn finish_open_casts(&mut self, casts: &mut Vec<u32>, retry: bool) -> Result<()> {
        let inferred = &mut self.scratch.inferred_casts;
        match (retry, casts.is_empty()) {
            (true, true) => return Ok(()),
            (true, false) => inferred.ensure().extend_from_slice(casts),
            (false, _) => casts.extend(inferred.get().into_iter().flatten().copied()),
        }
        self.finish_inferred_casts()?;
        let (terms, ops) = (&self.scratch.terms, &self.scratch.operations);
        let open = |term| terms.find_root(term).concrete().is_none();
        casts.retain(|&i| matches!(ops[i as usize].1, PendingOp::Cast(s, t) if open(s) || open(t)));
        Ok(())
    }
}
