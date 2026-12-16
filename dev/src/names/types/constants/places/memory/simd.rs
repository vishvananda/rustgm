use super::{Evaluation, IntType, PointerAddress, Result, Site, TypeId, Value};
use crate::names::types::constants::image::Image;
use crate::names::types::layout::simd::{Alignment, FixedVector};

impl Evaluation<'_, '_> {
    pub(in crate::names::types::constants) fn const_simd_contiguous(
        &mut self,
        source: Site,
        (vector_ty, vector): (TypeId, FixedVector),
        (pointer, alignment): (Value, Alignment),
        (input, values): (Value, Value),
        masks: (Value, IntType),
        write: bool,
    ) -> Result<Value> {
        const UNALIGNED: &str = "constant masked SIMD memory base is unaligned";

        let lanes = u64::from(vector.count);
        let mut last = None;
        for index in 0..lanes {
            if self.simd_mask_enabled(source, masks, index)? {
                last = Some(index);
            }
        }
        let align = match alignment {
            Alignment::Unaligned => 1,
            Alignment::Element => self.transfer_layout(vector.lane)?.align(),
            Alignment::Vector => self.transfer_layout(vector_ty)?.align(),
        };

        let alignment_site = self.memory_source.unwrap_or(source);
        let inactive = if write { Value::scalar(0) } else { input };
        if last.is_none() {
            if align == 1 {
                return Ok(inactive);
            }
            if let Value::Pointer(id) = pointer
                && let PointerAddress::Absolute(address) = self.products.pointer(id).address
            {
                return if address % u64::from(align) == 0 {
                    Ok(inactive)
                } else {
                    Err(self.checker.error(alignment_site, UNALIGNED))
                };
            }
        }
        let mut place = self.dereference_place(source, pointer)?;
        place.materialize_index(&mut self.products, &self.checker.typed.types)?;
        let extent = self.transfer_extent(place, vector.lane)?;
        if !extent.is_aligned(align) {
            return Err(self.checker.error(alignment_site, UNALIGNED));
        }
        let Some(last) = last else {
            return Ok(inactive);
        };
        let width = u64::from(vector.width);
        let bytes = (last + 1) * width;
        self.check_transfer_storage(place, extent, bytes, source, write)?;
        self.check_transfer_range(extent, bytes, source)?;

        // A typed array access can keep the backing product in its original storage.
        if extent.is_aligned(vector.width)
            && self
                .transfer_element(place, vector.lane, last, source)
                .is_ok()
        {
            let floor = self.tasks.len();
            if write {
                for index in 0..lanes {
                    if self.simd_mask_enabled(source, masks, index)? {
                        let lane = self.transfer_element(place, vector.lane, index, source)?;
                        let value = self.simd_value(source, values, index)?;
                        self.write_const_place(source, lane, value)?;
                    }
                }
                return Ok(Value::scalar(0));
            }
            return self.map_simd_values(source, vector, |this, index| {
                if !this.simd_mask_enabled(source, masks, index)? {
                    return this.simd_value(source, values, index);
                }
                let lane = this.transfer_element(place, vector.lane, index, source)?;
                this.load_transfer(lane, source);
                this.evaluate_tasks_above(source, false, floor)
            });
        }

        // Reinterpreted storage shares one image across the masked access.
        if write {
            self.edit_image(extent, place, source, |this, image, base| {
                for index in 0..lanes {
                    if this.simd_mask_enabled(source, masks, index)? {
                        let offset = base + usize::try_from(index * width)?;
                        let value = this.simd_value(source, values, index)?;
                        image.clear(offset, usize::try_from(width)?);
                        this.encode_image(image, offset, value, vector.lane, source, 0)?;
                    }
                }
                Ok(())
            })?;
            return Ok(Value::scalar(0));
        }

        let read = |this: &mut Self, image: &Image| {
            this.map_simd_values(source, vector, |this, index| {
                if !this.simd_mask_enabled(source, masks, index)? {
                    return this.simd_value(source, values, index);
                }
                let offset = usize::try_from(extent.offset + index * width)?;
                this.decode_image(image, offset, vector.lane, source, 0)
            })
        };
        let backing = self.image_root_value(extent, place, source)?;
        if let Value::Image(id) = backing {
            let image = self.products.detach_image(id)?;
            let result = read(self, &image);
            self.products.save_image(Some(id), image, false)?;
            result
        } else {
            let image = self.image_with_value(extent.size, backing, extent.ty, source)?;
            read(self, &image)
        }
    }
}
