use super::{
    Evaluation, Primitive, Result, Sequence, Shape, Site, SourceIntrinsic, TypeId, Value,
    pop_value, simd,
};

impl Evaluation<'_, '_> {
    pub(in crate::names::types::constants) fn const_simd_mask(
        &mut self,
        item: TypeId,
        source: Site,
        operation: SourceIntrinsic,
    ) -> Result<Value> {
        use SourceIntrinsic::{SimdBitmask, SimdSelect};
        let typed = &self.checker.typed;
        let Shape::Item(_, signature, ..) = typed.types.get(item) else {
            unreachable!()
        };
        let Shape::Function {
            parameters, result, ..
        } = typed.types.get(signature)
        else {
            unreachable!()
        };
        let mask_ty = typed.types.lists.get(parameters)[0];
        let (vector, mask) =
            simd::mask_intrinsic(&typed.types, &typed.aggregates, signature, operation)
                .map_err(|message| self.checker.error(source, message))?;
        if operation != SimdSelect && vector.count > 64 {
            return Err(self.checker.error(
                source,
                "constant SIMD packed masks support at most 64 lanes",
            ));
        }
        if operation == SimdBitmask {
            let Primitive::Integer(kind) = self.primitive(vector.lane) else {
                unreachable!()
            };
            let array_result = matches!(typed.types.get(result), Shape::Array(..));
            let array = self.const_simd_array(mask_ty, source)?;
            if array_result {
                let mut bytes = vec![0u8; vector.count.div_ceil(8) as usize];
                for index in 0..u64::from(vector.count) {
                    if self.simd_mask_enabled(source, (array, kind), index)? {
                        bytes[(index / 8) as usize] |= 1 << (index % 8);
                    }
                }
                return Ok(self
                    .products
                    .storage(self.active.is_empty() && !self.retaining_promotion)
                    .pack(
                        None,
                        bytes.into_iter().map(|byte| Value::scalar(byte.into())),
                    ));
            }
            let mut bits = 0u128;
            for i in 0..u64::from(vector.count) {
                bits |= u128::from(self.simd_mask_enabled(source, (array, kind), i)?) << i;
            }
            return Ok(Value::scalar(bits));
        }

        let no = pop_value(&mut self.values)?;
        let yes = pop_value(&mut self.values)?;
        if let Some(mask) = mask {
            let Primitive::Integer(kind) = self.primitive(mask.lane) else {
                unreachable!()
            };
            let array = self.const_simd_array(mask_ty, source)?;
            if let Value::Product(id) = array
                && matches!(self.products.product(id).1, Sequence::Repeat(..))
            {
                let active = self.simd_mask_enabled(source, (array, kind), 0)?;
                return Ok(if active { yes } else { no });
            }
            let a = self.simd_array(yes, result, source)?;
            let b = self.simd_array(no, result, source)?;
            return self.map_simd_values(source, vector, |this, index| {
                let active = this.simd_mask_enabled(source, (array, kind), index)?;
                this.simd_value(source, if active { a } else { b }, index)
            });
        }

        let input = pop_value(&mut self.values)?;
        let input = if let Value::Image(id) = input {
            self.demand_image_value(id, mask_ty, source)?
        } else {
            input
        };
        let a = self.simd_array(yes, result, source)?;
        let b = self.simd_array(no, result, source)?;
        let mut byte = 0u8;
        self.map_simd_values(source, vector, |this, index| {
            let active = if let Value::Scalar(bytes) = input {
                u128::from_ne_bytes(bytes) & (1 << index) != 0
            } else {
                if index.is_multiple_of(8) {
                    byte = u8::try_from(this.numeric_simd_lane(source, input, index / 8)?)?;
                }
                byte & (1 << (index % 8)) != 0
            };
            this.simd_value(source, if active { a } else { b }, index)
        })
    }
}
