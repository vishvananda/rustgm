use super::{
    Adjustment, Body, CallOperand, Cast, Kind, Operation, PendingOp, Primitive, RegionCoercion,
    Relation, Result, Shape, Site, Syntax, Term, TypeId, UnaryOp, Value, closure,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Metadata {
    Thin,
    Length,
    Vtable(TypeId),
    Unknown(Term),
}

impl Body<'_, '_> {
    pub(super) fn raw_pointer_join(
        &mut self,
        (left, lshape): (Term, Option<Shape<Term>>),
        (right, rshape): (Term, Option<Shape<Term>>),
        site: Site,
    ) -> Result<Option<Term>> {
        let (Some(Shape::Pointer(lm, from)), Some(Shape::Pointer(rm, to))) = (lshape, rshape)
        else {
            return Ok(None);
        };
        if lm != rm {
            return Ok(Some(if lm { right } else { left }));
        }
        Ok(
            (self.checker.for_lowir && from != to && self.prefers_wide_storage(from, to, site)?)
                .then_some(right),
        )
    }

    pub(super) fn discarded_raw_coercion(
        &mut self,
        site: Site,
        actual: Term,
        expected: Term,
    ) -> Result<bool> {
        let (from, to) = (self.shape(actual).1, self.shape(expected).1);
        let (
            Some(Shape::Reference(mutable, _, from) | Shape::Pointer(mutable, from)),
            Some(Shape::Pointer(want_mutable, to)),
        ) = (from, to)
        else {
            return Ok(false);
        };
        self.check_raw_mutability(mutable, want_mutable, site)?;
        let open_any = self
            .scratch
            .terms
            .variable_class(self.scratch.terms.find_root(from))
            == Some(super::Class::Any);
        let unsize = !open_any && self.relate_storage_unsizing(from, to, site)?;
        if !unsize {
            self.relate(from, to, Relation::Coerce, site)?;
        }
        let source = self.reborrow_source(site);
        let adjustment = if matches!(self.shape(actual).1, Some(Shape::Reference(..))) {
            if mutable {
                self.reborrow_raw_pointer(source, actual, want_mutable, from)?;
            }
            Adjustment::RawPointer
        } else if unsize {
            Adjustment::RawPointer
        } else {
            Adjustment::Equality
        };
        self.adjusted(source, adjustment, expected);
        Ok(true)
    }

    pub(super) fn raw_address(
        &mut self,
        site: Site,
        operand: Site,
        mutable: bool,
        reachable: bool,
    ) -> Result<Value> {
        let leaf = self.transparent(operand);
        let direct =
            matches!(self.checker.syntax(leaf), Syntax::Unary(UnaryOp::Deref, _)).then_some(leaf);
        let previous = self.raw_address_direct.replace(leaf);
        let place = if mutable {
            self.mutable_place(operand, None, reachable)
        } else {
            self.expression_in_context(operand, None, reachable, true)
        };
        self.raw_address_direct = previous;
        let place = place?;
        if self.is_never(place.term) {
            return Ok(place);
        }
        if !self.raw_addressable(leaf) {
            return Err(self
                .checker
                .error(site, "cannot take raw address of a temporary"));
        }
        self.capture_place_access(
            leaf,
            place.term,
            if mutable {
                closure::CaptureAccess::Mutable
            } else {
                closure::CaptureAccess::Read
            },
        )?;
        let mut readdress = false;
        if let Some(direct) = direct
            && let Some(&(last, PendingOp::Known(Operation::Dereference(pointer)))) =
                self.scratch.operations.last()
            && last == direct
            && let Some(Shape::Pointer(from_mutable, _)) = self.shape(pointer).1
        {
            if mutable && !from_mutable {
                return Err(self
                    .checker
                    .error(site, "raw address cannot strengthen pointer mutability"));
            }
            readdress = true;
        }
        let shape = Shape::Pointer(mutable, place.term);
        let term = if self.cast_operand == Some(site)
            || self.call_operand == Some(CallOperand::CountedMemoryInput)
        {
            // Keep the intermediate address in inference while the cast
            // or counted transfer selects the pointer type it needs.
            self.scratch.terms.defer_structure(shape, &[])
        } else {
            self.scratch
                .terms
                .structure(&mut self.checker.typed.types, shape, &[])
        };
        self.scratch.operations.push((
            site,
            PendingOp::Known(Operation::RawAddress { mutable, readdress }),
        ));
        Ok(Value { term, ..place })
    }

    fn raw_addressable(&self, mut site: Site) -> bool {
        loop {
            site = self.transparent(site);
            match self.checker.syntax(site) {
                Syntax::Unary(UnaryOp::Deref, _) => return true,
                Syntax::Field(base, _) | Syntax::Index(base, _) => {
                    if self.checker.typed.autoderefs.contains_key(&site) {
                        return true;
                    }
                    site = site.child(base);
                }
                Syntax::Name | Syntax::Path(..) => {
                    return self.checker.references.get(&site).is_some_and(|&def| {
                        matches!(
                            self.checker.graph.def(def).kind,
                            Kind::Local | Kind::Parameter | Kind::Static
                        )
                    });
                }
                _ => return false,
            }
        }
    }

    pub(super) fn check_raw_mutability(
        &self,
        mutable: bool,
        target: bool,
        site: Site,
    ) -> Result<()> {
        if target && !mutable {
            return Err(self
                .checker
                .error(site, "raw pointer coercion cannot strengthen mutability"));
        }
        Ok(())
    }

    pub(super) fn pointer_metadata(&mut self, mut ty: Term, site: Site) -> Result<Metadata> {
        for _ in 0..128 {
            let (root, shape) = self.shape(ty);
            match shape {
                Some(Shape::Slice(_) | Shape::Primitive(Primitive::Str)) => {
                    return Ok(Metadata::Length);
                }
                Some(Shape::Object(..)) => return Ok(Metadata::Vtable(root.resolved_type()?)),
                Some(Shape::Aggregate(_, nominal, ..)) => {
                    if self.checker.for_lowir
                        && self.checker.graph.has_source_sysroot()
                        && self.checker.status.aggregate_properties_ready
                        && let Some(ty) = root.concrete()
                        && self.checker.typed.types.thin_pointee(ty)
                    {
                        // A call result can introduce an application after
                        // the previous storage pass. Only its completed
                        // properties can supply the thin-pointer shortcut.
                        self.checker.prepare_application(ty)?;
                        if self.checker.typed.types.thin_pointee(ty) {
                            return Ok(Metadata::Thin);
                        }
                    }
                    let Some(tail) = self.checker.typed.aggregates.struct_tail(nominal) else {
                        return Ok(Metadata::Thin);
                    };
                    ty = self.nominal_field(site, root, tail)?;
                }
                Some(Shape::Tuple(fields)) => {
                    let types = &self.checker.typed.types;
                    let terms = &mut self.scratch.terms;
                    let length = terms.list_len(types, root, fields);
                    if length == 0 {
                        return Ok(Metadata::Thin);
                    }
                    ty = terms.list_child(types, root, fields, length - 1);
                }
                // A method can narrow a trait's `?Sized` parameter with a
                // local `Sized` requirement. Other methods keep unknown metadata.
                Some(Shape::Parameter(..) | Shape::Projection(..))
                    if root.concrete().is_some_and(|ty| {
                        self.checker.typed.types.sized(ty) || self.assumes_sized(ty)
                    }) =>
                {
                    return Ok(Metadata::Thin);
                }
                Some(Shape::Parameter(..) | Shape::Projection(..)) | None => {
                    return Ok(Metadata::Unknown(root));
                }
                _ => return Ok(Metadata::Thin),
            }
        }
        Err(self
            .checker
            .error(site, "aggregate coercion work budget exhausted"))
    }

    pub(super) fn raw_cast_kind(
        &mut self,
        site: Site,
        (source, from): (TypeId, Shape<TypeId>),
        (target, to): (TypeId, Shape<TypeId>),
    ) -> Result<Cast> {
        match (from, to) {
            (Shape::Reference(mutable, _, from), Shape::Pointer(want_mutable, to)) => {
                self.check_raw_mutability(mutable, want_mutable, site)?;
                let operand = self.raw_cast_operand(site);
                if let Shape::Array(element, _) | Shape::DependentArray(element, _) =
                    self.checker.typed.types.get(from)
                    && self.pointer_metadata(to.into(), site)? == Metadata::Thin
                    && !matches!(
                        self.checker.typed.types.get(to),
                        Shape::Array(..) | Shape::DependentArray(..)
                    )
                {
                    if self.relate(element.into(), to.into(), Relation::Coerce, site)? {
                        self.scratch.region_coercions.push((
                            operand,
                            element.into(),
                            to.into(),
                            RegionCoercion::RawElement(want_mutable),
                        ));
                    }
                } else {
                    self.relate_raw_pointees(
                        (source.into(), from.into()),
                        (target.into(), to.into()),
                        operand,
                        site,
                    )?;
                }
                if mutable {
                    self.reborrow_raw_pointer(operand, source.into(), want_mutable, from.into())?;
                }
                Ok(Cast::RawPointer)
            }
            (Shape::Pointer(mutable, from), Shape::Pointer(want_mutable, to)) => {
                let target_metadata = self.pointer_metadata(to.into(), site)?;
                if target_metadata != Metadata::Thin {
                    let source_metadata = self.pointer_metadata(from.into(), site)?;
                    if (source_metadata == Metadata::Thin
                        || matches!(
                            (source_metadata, target_metadata),
                            (Metadata::Vtable(_), Metadata::Vtable(_))
                        ))
                        && self.relate_storage_unsizing(from.into(), to.into(), site)?
                    {
                        self.check_raw_mutability(mutable, want_mutable, site)?;
                        self.scratch.region_coercions.push((
                            self.raw_cast_operand(site),
                            source.into(),
                            target.into(),
                            RegionCoercion::RawPointer,
                        ));
                    } else if source_metadata != target_metadata {
                        return Err(self
                            .checker
                            .error(site, "pointer cast cannot invent or change metadata"));
                    }
                }
                Ok(Cast::RawPointer)
            }
            (Shape::Primitive(Primitive::Integer(_)), Shape::Pointer(_, to)) => {
                if self.pointer_metadata(to.into(), site)? != Metadata::Thin {
                    return Err(self
                        .checker
                        .error(site, "integer cast requires a thin pointer target"));
                }
                Ok(Cast::IntegerToPointer)
            }
            (Shape::Pointer(_, from), Shape::Primitive(Primitive::Integer(_))) => {
                if self.pointer_metadata(from.into(), site)? != Metadata::Thin {
                    return Err(self
                        .checker
                        .error(site, "pointer-to-integer cast requires a thin pointer"));
                }
                Ok(Cast::PointerToInteger)
            }
            (Shape::Item(..) | Shape::Function { .. }, Shape::Pointer(_, to)) => {
                if self.pointer_metadata(to.into(), site)? != Metadata::Thin {
                    return Err(self
                        .checker
                        .error(site, "pointer cast cannot invent or change metadata"));
                }
                Ok(Cast::FunctionToPointer)
            }
            (Shape::Item(..) | Shape::Function { .. }, Shape::Primitive(Primitive::Integer(_))) => {
                Ok(Cast::FunctionToInteger)
            }
            (Shape::Primitive(Primitive::Bool | Primitive::Char), Shape::Pointer(..)) => {
                let Syntax::Cast(_, ty) = self.checker.syntax(site) else {
                    unreachable!()
                };
                Err(self
                    .checker
                    .error(site.child(ty), "operation requires a scalar type"))
            }
            _ => Err(self.checker.error(site, "operation requires a scalar type")),
        }
    }

    fn raw_cast_operand(&self, site: Site) -> Site {
        let Syntax::Cast(operand, _) = self.checker.syntax(site) else {
            unreachable!()
        };
        self.reborrow_source(site.child(operand))
    }
}
