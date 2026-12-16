use super::{
    Adjustment, AdjustmentPath, AggregateOp, BorrowKind, Builder, Cast, DereferenceUse,
    Instruction, NodeId, NonZeroU32, Place, ProjectionKind, ReadKind, ReborrowKind, Rvalue, Shape,
    TypeId, ValueId,
};
use crate::names::types::ir::build::BuildResult;
use crate::source::Missing;

impl Builder<'_> {
    pub(super) fn adjust_from(
        &mut self,
        source: NodeId,
        first: NonZeroU32,
        mut place: Option<Place>,
    ) -> BuildResult<()> {
        let mut captured =
            place.and_then(|_| self.captured_adjustment(source, AdjustmentPath::Reborrow));
        let mut from = if place.is_some() {
            self.ty(source)
        } else if let Some(input) = self.value {
            self.model.value(&self.body, input).ty
        } else {
            return Ok(());
        };
        let mut cursor = Some(first);
        while cursor.is_some() {
            let Some((adjustment, ty)) =
                self.scratch.facts.next_adjustment(self.typed, &mut cursor)
            else {
                break;
            };
            let ty = self.specialize(ty);
            let adjustment = match adjustment {
                Adjustment::Reborrow(borrow, unsize) => {
                    Adjustment::Reborrow(self.specialize(borrow), unsize)
                }
                adjustment => adjustment,
            };
            let kind = match adjustment {
                Adjustment::Never => continue,
                Adjustment::Reborrow(borrow, kind)
                    if place.is_some() || from != ty || kind == ReborrowKind::ReturnedCast =>
                {
                    let base = self.operand_place(place.take())?;
                    let types = &self.typed.types;
                    let mutable_object_tail = matches!(types.get(from), Shape::Reference(true, ..))
                        && matches!(types.get(ty), Shape::Reference(true, _, tail)
                            if matches!(types.get(tail), Shape::Aggregate(..))
                                && matches!(self.typed.aggregates.storage_tail(types, tail), Some(Shape::Object(..))));
                    let cast_address = kind == ReborrowKind::Cast && !mutable_object_tail;
                    let place = if let Some((mut place, mut ty, count)) = captured.take() {
                        for step in 0..count {
                            place = self.project_pointer(
                                source,
                                place,
                                ty,
                                DereferenceUse::reborrow(cast_address && step + 1 == count),
                            );
                            let Shape::Reference(_, _, referent) = types.get(ty) else {
                                unreachable!()
                            };
                            ty = referent;
                        }
                        place
                    } else {
                        self.project_pointer(
                            source,
                            base,
                            from,
                            DereferenceUse::reborrow(cast_address),
                        )
                    };
                    self.reborrow(source, place, borrow, ty);
                    from = ty;
                    continue;
                }
                Adjustment::DerefCall(index) => {
                    self.adjust_deref_call(source, from, index, place.take(), captured.take())?;
                    from = ty;
                    continue;
                }
                Adjustment::Unsize(path) => {
                    let input = if let Some(place) = place.take() {
                        self.read(source, from, place)
                    } else {
                        self.value.ok_or(Missing("lowered expression value"))?
                    };
                    let fields = self
                        .typed
                        .unsize_paths
                        .as_deref()
                        .ok_or(Missing("unsizing projection path"))?
                        .get(path);
                    self.unsize_value(source, input, (from, ty), fields)?;
                    from = ty;
                    continue;
                }
                _ if from == ty => continue,
                Adjustment::Reborrow(..) => unreachable!(),
                Adjustment::Dereference => {
                    if captured.is_some() {
                        // The environment already projects to the selected capture prefix.
                        from = ty;
                        continue;
                    }
                    let base = self.operand_place(place)?;
                    place = Some(self.project(source, base, from));
                    from = ty;
                    continue;
                }
                Adjustment::FunctionPointer | Adjustment::Equality | Adjustment::RawPointer => {
                    let input = if let Some(place) = place.take() {
                        self.read(source, from, place)
                    } else {
                        self.value.ok_or(Missing("lowered expression value"))?
                    };
                    if matches!(adjustment, Adjustment::RawPointer) {
                        Rvalue::Cast(Cast::RawPointer, input)
                    } else if matches!(adjustment, Adjustment::FunctionPointer)
                        && matches!(
                            self.typed.types.get(from),
                            Shape::Item(..) | Shape::Closure(..)
                        )
                    {
                        Rvalue::Reify(input)
                    } else {
                        Rvalue::Constrain(input)
                    }
                }
            };
            self.eval(source, ty, kind);
            from = ty;
        }
        if let Some(place) = place {
            self.read(source, from, place);
        }
        Ok(())
    }

    fn reborrow(&mut self, source: NodeId, place: Place, borrow: TypeId, target: TypeId) {
        let mutable = matches!(self.typed.types.get(borrow), Shape::Reference(true, ..));
        let value = self.eval(
            source,
            borrow,
            Rvalue::Borrow(place, BorrowKind::new(mutable)),
        );
        if mutable && self.typed.loan_profile {
            self.scratch.implicit_mutable.insert(value);
        }
        if borrow != target {
            self.eval(source, target, Rvalue::Constrain(value));
        }
    }

    fn unsize_value(
        &mut self,
        source: NodeId,
        value: ValueId,
        (from, to): (TypeId, TypeId),
        path: &[u32],
    ) -> BuildResult<ValueId> {
        let Some((&selected, rest)) = path.split_first() else {
            let (value, target) = match (self.typed.types.get(from), self.typed.types.get(to)) {
                (Shape::Pattern(base, _), Shape::Pattern(target, _)) => {
                    (self.eval(source, base, Rvalue::Constrain(value)), target)
                }
                _ => (value, to),
            };
            let cast = if matches!(self.typed.types.get(target), Shape::Reference(..)) {
                Cast::ReferenceUnsize
            } else {
                Cast::RawPointer
            };
            let value = self.eval(source, target, Rvalue::Cast(cast, value));
            return Ok(if target == to {
                value
            } else {
                self.eval(source, to, Rvalue::Constrain(value))
            });
        };
        let typed = self.typed;
        let Shape::Aggregate(_, nominal, ..) = typed.types.get(from) else {
            unreachable!()
        };
        let variant = typed.aggregates.nominals[nominal as usize].variants.start;
        let fields = typed.aggregates.variants[variant as usize].fields.clone();
        let owned =
            self.model.plan_destruction && self.model.storage_needs_drop(&typed.types, from);
        let storage = owned.then(|| self.temporary_local(source, value));
        let base = storage.map_or(Place::Temporary(value), Place::Local);
        let first = self.scratch.fields.len();
        for field in fields {
            let from_ty = typed.aggregates.field_type(from, field);
            let to_ty = typed.aggregates.field_type(to, field);
            let projection = self.projection(
                base,
                from_ty,
                ProjectionKind::Field {
                    owner: from,
                    selection: AggregateOp::Field(field),
                },
            );
            let place = Place::Projection(projection);
            let input = if owned {
                self.eval(
                    source,
                    from_ty,
                    Rvalue::Read(place, ReadKind::CoercionField),
                )
            } else {
                self.read(source, from_ty, place)
            };
            let input = if field == selected {
                self.unsize_value(source, input, (from_ty, to_ty), rest)?
            } else if from_ty != to_ty {
                self.eval(source, to_ty, Rvalue::Constrain(input))
            } else {
                input
            };
            self.scratch.fields.push((field, input));
        }
        self.make_aggregate(source, to, Some(variant), first)?;
        self.scratch.fields.truncate(first);
        if let Some(local) = storage {
            // The result owns all fields. Its former representation must
            // not invoke the destructor of the source instantiation.
            self.emit(source, Instruction::TransferTemporary(local));
        }
        self.value.ok_or(Missing("lowered expression value"))
    }
}
