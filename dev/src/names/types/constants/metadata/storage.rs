use super::{
    AggregateOp, Cast, ConstantPointer, DefId, Error, Evaluation, LocationRoot, Missing,
    PointerAddress, Primitive, Range, Result, Shape, Site, StorageProjection, TypeId, Value,
    extend, store,
};
use crate::names::types::FactResult;
use crate::names::types::constants::ConstantPlace;

impl Evaluation<'_, '_> {
    pub(in crate::names::types) fn metadata_frame<T>(
        &mut self,
        count: usize,
        run: impl FnOnce(&mut Self, u32) -> Result<T>,
    ) -> Result<T> {
        let control = self
            .control
            .as_mut()
            .ok_or(Missing("constant evaluation control state"))?;
        let base = control.slots.len();
        let start = u32::try_from(base)?;
        let end = start
            .checked_add(u32::try_from(count)?)
            .ok_or_else(|| Error::internal("metadata frame exceeds slot range"))?;
        control.slots.resize(end as usize, Value::Unfilled);
        control.roots.resize(end as usize, None);
        let result = run(self, start);
        let control = self
            .control
            .as_mut()
            .ok_or(Missing("constant evaluation control state"))?;
        control.slots.truncate(base);
        control.roots.truncate(base);
        result
    }

    pub(in crate::names::types) fn metadata_slot(&self, slot: u32) -> FactResult<Value> {
        self.control
            .as_ref()
            .and_then(|control| control.slots.get(slot as usize))
            .copied()
            .ok_or(Missing("constant frame slot"))
    }

    pub(in crate::names::types) fn metadata_store_slot(
        &mut self,
        slot: u32,
        value: Value,
    ) -> FactResult<()> {
        self.control
            .as_mut()
            .ok_or(Missing("constant control stack"))?
            .slots[slot as usize] = value;
        Ok(())
    }

    pub(in crate::names::types) fn metadata_start_slot(
        &mut self,
        slot: u32,
        value: Value,
    ) -> FactResult<()> {
        let control = self
            .control
            .as_mut()
            .ok_or(Missing("constant control stack"))?;
        control.slots[slot as usize] = value;
        control.roots[slot as usize] = None;
        Ok(())
    }

    pub(in crate::names::types) fn metadata_end_slots(
        &mut self,
        slots: Range<usize>,
    ) -> FactResult<()> {
        let control = self
            .control
            .as_mut()
            .ok_or(Missing("constant control stack"))?;
        control.slots[slots.clone()].fill(Value::Unfilled);
        control.roots[slots].fill(None);
        Ok(())
    }

    pub(in crate::names::types) fn metadata_end_slot(&mut self, slot: u32) -> FactResult<()> {
        self.metadata_start_slot(slot, Value::Unfilled)
    }

    pub(in crate::names::types) fn metadata_share(&mut self, value: Value) -> Value {
        self.products.share(value);
        value
    }

    pub(in crate::names::types) fn metadata_load_place(
        &mut self,
        source: Site,
        place: ConstantPlace,
    ) -> Result<Value> {
        let value = self.pattern_place_value(place, source)?;
        if let Some(view) = self.selected_array_view(place) {
            return self.copy_const_array_range(source, value, view);
        }
        Ok(self.metadata_share(value))
    }

    pub(in crate::names::types) fn metadata_store_place(
        &mut self,
        source: Site,
        place: ConstantPlace,
        value: Value,
    ) -> Result<()> {
        self.write_const_place(source, place, value)
    }

    pub(in crate::names::types) fn metadata_local_place(
        &mut self,
        slot: u32,
        ty: TypeId,
    ) -> FactResult<ConstantPlace> {
        self.local_place(slot, ty)
    }

    pub(in crate::names::types) fn metadata_static_place(
        &mut self,
        source: Site,
        def: DefId,
    ) -> Result<ConstantPlace> {
        let ty = self.metadata_static_type(source, def)?;
        let origin = self.products.static_root(LocationRoot::ImportedStatic(def));
        let mut place = ConstantPlace::owned(Value::Unfilled);
        place.origin = Some(origin);
        place.ty = Some(ty);
        Ok(place)
    }

    pub(in crate::names::types) fn metadata_static_type(
        &self,
        source: Site,
        def: DefId,
    ) -> Result<TypeId> {
        self.checker
            .typed
            .imported_statics
            .get(&def)
            .map(|info| info.ty)
            .ok_or_else(|| {
                self.checker
                    .error(source, "metadata const body requires a static declaration")
            })
    }

    pub(in crate::names::types) fn metadata_field_place(
        &mut self,
        source: Site,
        mut place: ConstantPlace,
        ty: TypeId,
        owner: TypeId,
        field: AggregateOp,
    ) -> Result<ConstantPlace> {
        self.project_raw_alignment(&mut place)?;
        if self.project_viewed_field_owner(source, &mut place, owner, field)? {
            return Ok(place);
        }
        self.project_pattern_place(place, ty, StorageProjection::Field(owner, field))
            .ok_or_else(|| {
                self.checker
                    .error(source, "constant field requires addressable storage")
            })
    }

    pub(in crate::names::types) fn metadata_index_place(
        &mut self,
        source: Site,
        place: ConstantPlace,
        index: u64,
        element: TypeId,
    ) -> Result<ConstantPlace> {
        if self.element_backed_slice(place) {
            return self.slice_element(place, index, element, source);
        }
        self.index_const_place(place, index, source)
    }

    pub(in crate::names::types) fn metadata_subslice_place(
        &mut self,
        source: Site,
        place: ConstantPlace,
        first: u64,
        trailing: u64,
    ) -> Result<ConstantPlace> {
        self.subslice_place(source, place, first, trailing)
    }

    pub(in crate::names::types) fn metadata_subarray_place(
        &mut self,
        source: Site,
        place: ConstantPlace,
        first: u64,
        ty: TypeId,
    ) -> Result<ConstantPlace> {
        let Shape::Array(_, length) = self.checker.typed.types.get(ty) else {
            return Err(self.checker.error(source, "invalid metadata subarray type"));
        };
        self.subarray_place(source, place, first, store::array_length(length))
    }

    pub(in crate::names::types) fn metadata_length(
        &mut self,
        source: Site,
        place: ConstantPlace,
    ) -> Result<u64> {
        self.constant_length(place, source)
    }

    pub(in crate::names::types) fn metadata_borrow_place(
        &mut self,
        source: Site,
        place: ConstantPlace,
        mutable: bool,
    ) -> Result<Value> {
        self.borrow_const_place(source, place, mutable)
    }

    pub(in crate::names::types) fn metadata_product_slots(
        &mut self,
        slots: impl Iterator<Item = u32> + Clone,
    ) -> FactResult<Value> {
        let values = &self
            .control
            .as_ref()
            .ok_or(Missing("constant control stack"))?
            .slots;
        for slot in slots.clone() {
            self.products.share(values[slot as usize]);
        }
        Ok(self
            .products
            .storage(false)
            .pack(None, slots.map(|slot| values[slot as usize])))
    }

    pub(in crate::names::types) fn metadata_pointer_cast(
        &mut self,
        source: Site,
        cast: Cast,
        from: TypeId,
        to: TypeId,
        value: Value,
    ) -> Result<Value> {
        let types = &self.checker.typed.types;
        match (types.get(from), types.get(to), value) {
            (
                Shape::Reference(..),
                Shape::Reference(..),
                Value::Pointer(_) | Value::Reference(_),
            ) if matches!(cast, Cast::ReferenceUnsize) => {
                Ok(self.convert_pointer_value(from, to, value)?)
            }
            (
                Shape::Pointer(..) | Shape::Reference(..),
                Shape::Pointer(..),
                Value::Pointer(_) | Value::Reference(_),
            ) => Ok(self.convert_pointer_value(from, to, value)?),
            (Shape::Primitive(Primitive::Integer(kind)), Shape::Pointer(..), Value::Scalar(_)) => {
                Ok(self.constant_pointer(ConstantPointer {
                    address: PointerAddress::Absolute(crate::numeric::low_word(extend(
                        value.bits(),
                        kind,
                    ))),
                    metadata: 0,
                }))
            }
            _ => Err(self
                .checker
                .error(source, "invalid metadata constant pointer cast")),
        }
    }
}
