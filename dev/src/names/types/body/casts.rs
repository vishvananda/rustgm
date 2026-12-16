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
        let closure_target = if self.checker.for_lowir && self.closure_expression(leaf).is_some() {
            Some(self.annotation(target)?)
        } else {
            None
        };
        let previous = self.cast_operand.replace(leaf);
        let source = self.expression(operand, closure_target, reachable)?;
        self.cast_operand = previous;
        let annotation = target;
        let target = match closure_target {
            Some(ty) => ty,
            None => self.annotation(target)?,
        };
        let (root, from) = self.shape(source.term);
        // Closure output loans must be visible before exporting the signature.
        if self.checker.for_lowir
            && matches!(from, Some(Shape::Reference(..)))
            && let Some(expected) = hint
            && matches!(self.checker.syntax(annotation), Syntax::InferType)
            && matches!(self.shape(expected).1, Some(Shape::Reference(..)))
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
            let operation = match (from, to) {
                (Some(Shape::Aggregate(..)), Some(Shape::Aggregate(..)))
                    if self.coerce_unsized_value((operand, site), root, target)? =>
                {
                    PendingOp::Known(Operation::Cast(Cast::Identity, root, target))
                }
                (Some(Shape::Reference(..)), Some(Shape::Reference(..)))
                    if self.checker.for_lowir =>
                {
                    let from = Reference::from_shape(from).ok_or(Missing("reference shape"))?;
                    let to = Reference::from_shape(to).ok_or(Missing("reference shape"))?;
                    self.reference_cast(site, operand, (root, from), (target, to))?;
                    PendingOp::Known(Operation::Cast(Cast::ReferenceUnsize, root, target))
                }
                (Some(Shape::Item(def, signature, ..)), Some(Shape::Function { .. })) => {
                    self.require_reifiable(def, operand)?;
                    self.record_callable(operand, root);
                    let signature = if safe_features {
                        self.safe_feature_signature(signature)
                    } else {
                        signature
                    };
                    if self.checker.inspect_semantics
                        && self.checker.typed.traits.method_traits.contains_key(&def)
                    {
                        self.relate(signature, target, Relation::FunctionPointer, site)?;
                    } else {
                        self.pointer_cast(site, signature, target)?;
                    }
                    if self.checker.for_regions {
                        let signature = self.finish_term(signature)?;
                        self.cast_item_regions(site, signature, target)?;
                    }
                    PendingOp::Known(Operation::Cast(Cast::FunctionPointer, source.term, target))
                }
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
            if self.checker.graph.has_source_sysroot()
                && matches!(operation, PendingOp::Cast(..))
                && let Some(Shape::Pointer(_, pointee)) = to
                && self
                    .scratch
                    .terms
                    .variable_class(self.scratch.terms.find_root(pointee))
                    .is_some()
            {
                let index = u32::try_from(self.scratch.operations.len())?;
                self.scratch
                    .inferred_pointer_casts
                    .get_or_insert_with(Box::default)
                    .push(index);
            }
            self.scratch.operations.push((site, operation));
        }
        Ok(Value {
            term: target,
            diverges: source.diverges,
        })
    }

    pub(super) fn finish_inferred_pointer_casts(&mut self) -> Result<()> {
        let Some(mut casts) = self.scratch.inferred_pointer_casts.take() else {
            return Ok(());
        };
        for index in casts.drain(..) {
            let (site, PendingOp::Cast(source, target)) = self.scratch.operations[index as usize]
            else {
                unreachable!();
            };
            let Some(Shape::Pointer(_, to)) = self.shape(target).1 else {
                unreachable!()
            };
            if let Some(Shape::Reference(_, _, from) | Shape::Pointer(_, from)) =
                self.shape(source).1
            {
                let (to, target_shape) = self.shape(to);
                // Surrounding uses can choose the slice shape while leaving
                // its element as an inference variable.
                if self.scratch.terms.variable_class(to).is_some()
                    || to.concrete().is_none()
                        && matches!(target_shape, Some(Shape::Slice(_)))
                        && matches!(self.shape(from).1, Some(Shape::Slice(_)))
                        && !self.coercion_shapes_conflict(from, to, site)?
                {
                    self.unify(to, from, site)?;
                }
            }
        }
        self.scratch.inferred_pointer_casts = Some(casts);
        Ok(())
    }

    fn pointer_cast(&mut self, site: Site, signature: Term, target: Term) -> Result<()> {
        if self.relate(signature, target, Relation::FunctionPointer, site)? {
            self.scratch.region_coercions.push((
                site,
                signature,
                target,
                if self.checker.for_regions {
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
        if self.checker.inspect_semantics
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
            (Shape::Aggregate(_, id, _, _), target)
                if self.checker.typed.aggregates.nominals[id as usize].is_enum
                    || self.checker.for_lowir && matches!(target, Shape::Primitive(Integer(_))) =>
            {
                if !self.checker.typed.aggregates.nominals[id as usize].integer_cast
                    || !matches!(target, Shape::Primitive(Integer(_)))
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
                    self.reborrow_raw_pointer(operand, source.into(), want_mutable, from.into());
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
}
