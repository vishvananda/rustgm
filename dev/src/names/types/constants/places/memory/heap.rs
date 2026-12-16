use super::super::super::products::{HeapAllocation, HeapState};
use super::{
    ConstantPointer, Evaluation, Extent, IntType, LocationRoot, Place, PointerAddress, Primitive,
    Result, Site, StorageProjection, Value, pop_value,
};

impl Evaluation<'_, '_> {
    pub(in crate::names::types::constants) fn const_allocate(
        &mut self,
        source: Site,
    ) -> Result<Value> {
        let align = pop_value(&mut self.values)?.bits();
        let size = u64::try_from(pop_value(&mut self.values)?.bits())?;
        let align = u32::try_from(align)
            .ok()
            .filter(|align| align.is_power_of_two())
            .ok_or_else(|| {
                self.checker
                    .error(source, "invalid alignment for constant heap allocation")
            })?;
        let image = self.new_uninitialized_image(size, source)?;
        let ty = Primitive::Integer(IntType::U8).ty();
        let temporary = self.active.is_empty() && !self.retaining_promotion;
        let mut backing = Place::owned(self.products.save_image(None, image, temporary)?);
        backing.ty = Some(ty);
        backing.writable = true;
        let Value::Reference(id) = self.products.storage(temporary).reference(backing) else {
            unreachable!()
        };
        self.products.set_heap_allocation(
            id,
            HeapAllocation {
                size: u32::try_from(size)?,
                align,
                state: HeapState::Live,
            },
        );
        let root = self.products.referent_root(id);
        let byte = self
            .products
            .location_child(root, StorageProjection::ByteOffset(ty, 0));
        let place = Place {
            origin: Some(byte),
            ty: Some(ty),
            writable: true,
            byte_addressed: true,
            ..Place::owned(Value::Unfilled)
        };
        let Value::Reference(referent) = self.products.storage(temporary).reference(place) else {
            unreachable!()
        };
        self.lifetimes.has_transient_borrows = true;
        Ok(self.constant_pointer(ConstantPointer {
            address: PointerAddress::Referent(referent),
            metadata: 0,
        }))
    }

    pub(in crate::names::types::constants) fn const_deallocate(
        &mut self,
        source: Site,
    ) -> Result<Value> {
        let align = pop_value(&mut self.values)?.bits();
        let size = pop_value(&mut self.values)?.bits();
        let pointer = pop_value(&mut self.values)?;
        let (id, extent, allocation) = self.const_heap_extent(pointer, source)?;
        if !align.is_power_of_two() || align > u128::from(u32::MAX) {
            return Err(self
                .checker
                .error(source, "invalid alignment for constant heap deallocation"));
        }
        if allocation.state == HeapState::Published {
            self.check_transfer_range(extent, 0, source)?;
            return Ok(Value::scalar(0));
        }
        if allocation.state == HeapState::Global {
            return Err(self.checker.error(
                source,
                "constant heap deallocation requires mutable storage",
            ));
        }
        if extent.offset != 0 {
            return Err(self.checker.error(
                source,
                "constant heap operation requires the base of a heap allocation",
            ));
        }
        if size != u128::from(extent.size) || align != u128::from(allocation.align) {
            return Err(self.checker.error(
                source,
                "constant heap deallocation layout does not match the allocation",
            ));
        }
        let Value::Image(image) = self.products.referent(id).value else {
            unreachable!()
        };
        if !self.products.image(image).shared {
            self.products.detach_image(image)?;
        }
        self.products.save_referent_value(id, Value::Unfilled);
        self.products.set_heap_allocation(
            id,
            HeapAllocation {
                state: HeapState::Freed,
                ..allocation
            },
        );
        Ok(Value::scalar(0))
    }

    pub(in crate::names::types::constants) fn const_make_global(
        &mut self,
        source: Site,
    ) -> Result<Value> {
        let pointer = pop_value(&mut self.values)?;
        let (id, extent, allocation) = self.const_heap_extent(pointer, source)?;
        if extent.offset != 0 {
            return Err(self.checker.error(
                source,
                "constant heap operation requires the base of a heap allocation",
            ));
        }
        if allocation.state.is_immutable() {
            return Err(self
                .checker
                .error(source, "constant heap allocation is already global"));
        }
        self.products.set_heap_allocation(
            id,
            HeapAllocation {
                state: HeapState::Global,
                ..allocation
            },
        );
        Ok(pointer)
    }

    fn const_heap_extent(
        &mut self,
        pointer: Value,
        source: Site,
    ) -> Result<(u32, Extent, HeapAllocation)> {
        let place = self.dereference_place(source, pointer)?;
        let extent = self.pointer_extent(place, Primitive::Integer(IntType::U8).ty())?;
        self.check_transfer_lifetime(extent, source)?;
        let root = extent.root.map(|root| self.products.location(root).root);
        if let Some(root @ LocationRoot::Referent(id)) = root
            && let Some(allocation) = self.products.heap_allocation(root)
        {
            return Ok((id, extent, allocation));
        }
        Err(self
            .checker
            .error(source, "constant heap operation requires a heap allocation"))
    }
}
