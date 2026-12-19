use super::super::layout::simd;
use super::{
    BinaryOp, ConstantPointer, Evaluation, ExpansionError, IntType, PointerAddress, Primitive,
    Result, Sequence, Shape, Site, TypeId, Value, cast, float_binary, float_width, int_max,
    integer_binary, mask, pop_value,
};
use crate::names::source_bindings::{SimdArithmetic, SimdReduction, SourceIntrinsic};

mod mask;

impl Evaluation<'_, '_> {
    pub(super) fn const_simd_pointer(
        &mut self,
        item: TypeId,
        source: Site,
        operation: SourceIntrinsic,
    ) -> Result<Value> {
        use SourceIntrinsic::{SimdArithOffset, SimdCastPtr, SimdWithExposedProvenance};
        let crate_data = &self.checker.typed;
        let Shape::Item(_, signature, ..) = crate_data.types.get(item) else {
            unreachable!()
        };
        let Shape::Function { parameters, .. } = crate_data.types.get(signature) else {
            unreachable!()
        };
        let (input, output, target_type) = simd::pointer_intrinsic(
            &crate_data.types,
            &crate_data.aggregates,
            signature,
            operation,
        )
        .map_err(|message| self.checker.error(source, message))?;
        let types = crate_data.types.lists.get(parameters);
        let input_ty = types[0];
        if operation == SimdArithOffset {
            let offsets = self.const_simd_array(types[1], source)?;
            let pointers = self.const_simd_array(input_ty, source)?;
            let stride = self.const_offset_stride(target_type)?;
            return self.map_simd_values(source, input, |this, index| {
                let pointer = this.simd_value(source, pointers, index)?;
                let count = u64::try_from(this.numeric_simd_lane(source, offsets, index)?)?;
                let displacement = stride.wrapping_mul(count);
                if displacement == 0 {
                    Ok(pointer)
                } else {
                    this.const_offset_pointer(source, pointer, target_type, displacement)
                }
            });
        }
        let same_pointee =
            matches!(crate_data.types.get(input.lane), Shape::Pointer(_, ty) if ty == target_type);
        let array = self.const_simd_array(input_ty, source)?;
        if operation == SimdCastPtr && same_pointee {
            return Ok(self
                .products
                .storage(self.active.is_empty() && !self.retaining_promotion)
                .pack(Some(output.variant), std::iter::once(array)));
        }
        self.map_simd_values(source, output, |this, index| {
            if operation == SimdWithExposedProvenance {
                let address = u64::try_from(this.numeric_simd_lane(source, array, index)?)?;
                Ok(this.constant_pointer(ConstantPointer {
                    address: PointerAddress::Absolute(address),
                    metadata: 0,
                }))
            } else {
                let pointer = this.simd_value(source, array, index)?;
                this.const_offset_pointer(source, pointer, target_type, 0)
            }
        })
    }

    pub(super) fn const_simd_reduce(
        &mut self,
        item: TypeId,
        source: Site,
        reduction: SimdReduction,
    ) -> Result<Value> {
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
        let input = typed.types.lists.get(parameters)[0];
        let vector =
            simd::reduction_intrinsic(&typed.types, &typed.aggregates, input, result, reduction)
                .map_err(|message| self.checker.error(source, message))?;
        let primitive = self.primitive(vector.lane);
        let seeded = matches!(reduction, SimdReduction::Binary { seeded: true, .. });
        let initial = seeded
            .then(|| pop_value(&mut self.values))
            .transpose()?
            .map(Value::bits);
        let array = self.const_simd_array(input, source)?;
        if let SimdReduction::Mask { all } = reduction {
            let Primitive::Integer(kind) = primitive else {
                unreachable!()
            };
            let mut result = all;
            for i in 0..u64::from(vector.count) {
                let on = self.simd_mask_enabled(source, (array, kind), i)?;
                result = if all { result & on } else { result | on };
            }
            return Ok(Value::scalar(u128::from(result)));
        }
        let (mut acc, start) = if let Some(initial) = initial {
            (initial, 0)
        } else {
            (self.numeric_simd_lane(source, array, 0)?, 1)
        };
        for index in start..u64::from(vector.count) {
            let lane = self.numeric_simd_lane(source, array, index)?;
            match reduction {
                SimdReduction::Binary { operator, .. } => {
                    acc =
                        scalar_result(SimdArithmetic::Binary(operator), primitive, acc, lane, None)
                            .map_err(|message| self.invalid_simd_lane(source, message))?;
                }
                SimdReduction::Extremum { maximum } => {
                    let Primitive::Integer(kind) = primitive else {
                        unreachable!()
                    };
                    let cmp = if maximum { BinaryOp::Gt } else { BinaryOp::Lt };
                    if integer_binary(cmp, kind, kind, lane, acc, false)
                        .map_err(|message| self.invalid_simd_lane(source, message))?
                        != 0
                    {
                        acc = lane;
                    }
                }
                SimdReduction::Mask { .. } => unreachable!(),
            }
        }
        Ok(Value::scalar(acc))
    }

    pub(super) fn const_simd_memory(
        &mut self,
        item: TypeId,
        source: Site,
        operation: SourceIntrinsic,
    ) -> Result<Value> {
        let typed = &self.checker.typed;
        let Shape::Item(_, signature, ..) = typed.types.get(item) else {
            unreachable!()
        };
        let Shape::Function { parameters, .. } = typed.types.get(signature) else {
            unreachable!()
        };
        let params = simd::memory_operands(operation, typed.types.lists.get(parameters));
        let (value_ty, pointer_ty, mask_ty) = params;
        let (value, mask) =
            simd::memory_intrinsic(&typed.types, &typed.aggregates, params, operation)
                .map_err(|message| self.checker.error(source, message))?;
        let Primitive::Integer(mask_kind) = self.primitive(mask.lane) else {
            unreachable!()
        };
        let last = pop_value(&mut self.values)?;
        let pointer = pop_value(&mut self.values)?;
        let first = pop_value(&mut self.values)?;
        let (input, _, masks) = simd::memory_operands(operation, &[first, pointer, last]);
        let masks = (self.simd_array(masks, mask_ty, source)?, mask_kind);
        let values = self.simd_array(input, value_ty, source)?;
        let write = operation.simd_writes();
        if operation.simd_masked_memory() {
            let alignment = simd::masked_alignment(&self.checker.typed, item)
                .map_err(|message| self.checker.error(source, message))?;
            return self.const_simd_contiguous(
                source,
                (value_ty, value),
                (pointer, alignment),
                (input, values),
                masks,
                write,
            );
        }
        let pointers = self.simd_array(pointer, pointer_ty, source)?;
        let access = |this: &mut Self, index| {
            let lane = this.simd_value(source, values, index)?;
            if !this.simd_mask_enabled(source, masks, index)? {
                return Ok(lane);
            }
            let pointer = this.simd_value(source, pointers, index)?;
            this.simd_scalar_memory(source, value.lane, pointer, write.then_some(lane))
        };
        if write {
            for index in 0..u64::from(value.count) {
                access(self, index)?;
            }
            Ok(Value::scalar(0))
        } else {
            self.map_simd_values(source, value, access)
        }
    }

    pub(super) fn const_simd_shuffle(&mut self, item: TypeId, source: Site) -> Result<Value> {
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
        let [input, _, indices] = *typed.types.lists.get(parameters) else {
            unreachable!()
        };
        let (vector, result) =
            simd::shuffle_intrinsic(&typed.types, &typed.aggregates, input, indices, result)
                .map_err(|message| self.checker.error(source, message))?;
        let indices = self.const_simd_array(indices, source)?;
        let b = self.const_simd_array(input, source)?;
        let a = self.const_simd_array(input, source)?;
        let count = u64::from(vector.count);
        let select = |this: &mut Self, index| {
            let index = u64::try_from(this.numeric_simd_lane(source, indices, index)?)?;
            let (array, lane) = if index < count {
                (a, index)
            } else {
                (b, index - count)
            };
            if lane >= count {
                return Err(this.invalid_simd_lane(source, "SIMD shuffle index is out of bounds"));
            }
            this.simd_value(source, array, lane)
        };
        if let Value::Product(id) = indices
            && matches!(self.products.product(id).1, Sequence::Repeat(..))
        {
            let lane = select(self, 0)?;
            let storage = self
                .products
                .storage(self.active.is_empty() && !self.retaining_promotion);
            let array = storage.repeat(lane, result.count.into());
            return Ok(storage.pack(Some(result.variant), std::iter::once(array)));
        }
        self.map_simd_values(source, result, select)
    }

    pub(super) fn const_simd_arithmetic(
        &mut self,
        item: TypeId,
        source: Site,
        operation: SimdArithmetic,
    ) -> Result<Value> {
        let typed = &self.checker.typed;
        let Shape::Item(_, signature, ..) = typed.types.get(item) else {
            unreachable!()
        };
        let Shape::Function { result, .. } = typed.types.get(signature) else {
            unreachable!()
        };
        let vector = simd::arithmetic_intrinsic(&typed.types, &typed.aggregates, result, operation)
            .map_err(|message| self.checker.error(source, message))?;
        let Shape::Primitive(lane) = typed.types.get(vector.lane) else {
            unreachable!()
        };
        let third = if operation.arity() == 3 {
            Some(self.const_simd_array(result, source)?)
        } else {
            None
        };
        let b = (operation.arity() >= 2)
            .then(|| self.const_simd_array(result, source))
            .transpose()?;
        let a = self.const_simd_array(result, source)?;
        self.map_constant_lanes(source, vector, |this, index| {
            let bits = |array| this.numeric_simd_lane(source, array, index);
            scalar_result(
                operation,
                lane,
                bits(a)?,
                b.map(bits).transpose()?.unwrap_or(0),
                third.map(bits).transpose()?,
            )
            .map_err(|message| this.invalid_simd_lane(source, message))
        })
    }

    pub(super) fn const_simd_compare(
        &mut self,
        item: TypeId,
        source: Site,
        op: BinaryOp,
    ) -> Result<Value> {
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
        let input = typed.types.lists.get(parameters)[0];
        let (from, to) = simd::comparison_intrinsic(&typed.types, &typed.aggregates, input, result)
            .map_err(|message| self.checker.error(source, message))?;
        let from = self.primitive(from.lane);
        let Primitive::Integer(to_kind) = self.primitive(to.lane) else {
            unreachable!()
        };
        let b = self.const_simd_array(input, source)?;
        let a = self.const_simd_array(input, source)?;
        self.map_constant_lanes(source, to, |this, index| {
            let a = this.numeric_simd_lane(source, a, index)?;
            let b = this.numeric_simd_lane(source, b, index)?;
            let yes = match from {
                Primitive::Float(kind) => float_binary(op, kind, a, b),
                Primitive::Integer(kind) => integer_binary(op, kind, kind, a, b, false)
                    .map_err(|message| this.checker.error(source, message))?,
                _ => unreachable!(),
            };
            Ok(if yes == 0 { 0 } else { mask(to_kind) })
        })
    }

    pub(super) fn const_simd_cast(
        &mut self,
        item: TypeId,
        source: Site,
        unchecked: bool,
    ) -> Result<Value> {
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
        let input = typed.types.lists.get(parameters)[0];
        let (from, to) = simd::conversion_intrinsic(&typed.types, &typed.aggregates, input, result)
            .map_err(|message| self.checker.error(source, message))?;
        let (from_kind, to_kind) = (self.primitive(from.lane), self.primitive(to.lane));
        let array = self.const_simd_array(input, source)?;
        if unchecked
            && let (Primitive::Float(from_kind), Primitive::Integer(to_kind)) = (from_kind, to_kind)
        {
            return self.map_constant_lanes(source, to, |this, index| {
                let bits = this.numeric_simd_lane(source, array, index)?;
                let valid = crate::numeric::float::truncate_finite(from_kind, bits).and_then(
                    |(negative, magnitude)| {
                        if negative {
                            let limit = if to_kind.is_signed() {
                                int_max(to_kind) + 1
                            } else {
                                0
                            };
                            (magnitude <= limit).then(|| magnitude.wrapping_neg() & mask(to_kind))
                        } else {
                            (magnitude <= int_max(to_kind)).then_some(magnitude)
                        }
                    },
                );
                valid.ok_or_else(|| {
                    this.invalid_simd_lane(
                        source,
                        "unchecked float-to-integer cast is outside the target range",
                    )
                })
            });
        }
        self.map_constant_lanes(source, to, |this, index| {
            Ok(cast(
                from_kind,
                to_kind,
                this.numeric_simd_lane(source, array, index)?,
            ))
        })
    }

    fn const_simd_array(&mut self, vector: TypeId, source: Site) -> Result<Value> {
        let value = pop_value(&mut self.values)?;
        self.simd_array(value, vector, source)
    }

    fn simd_array(&mut self, mut value: Value, vector: TypeId, source: Site) -> Result<Value> {
        if let Value::Image(id) = value {
            value = self.demand_image_value(id, vector, source)?;
        }
        self.products.element(value, 0).ok_or_else(|| {
            self.checker
                .error(source, "constant SIMD vector has no lane storage")
        })
    }

    fn numeric_simd_lane(&self, source: Site, array: Value, index: u64) -> Result<u128> {
        match self.simd_value(source, array, index)? {
            Value::Scalar(bits) => Ok(u128::from_ne_bytes(bits)),
            _ => Err(self
                .checker
                .error(source, "constant SIMD lane is uninitialized")),
        }
    }

    pub(super) fn simd_value(&self, source: Site, array: Value, index: u64) -> Result<Value> {
        self.products
            .element(array, index)
            .filter(|&value| value != Value::Unfilled)
            .ok_or_else(|| {
                self.checker
                    .error(source, "constant SIMD lane is uninitialized")
            })
    }

    pub(super) fn simd_mask_enabled(
        &mut self,
        source: Site,
        (array, kind): (Value, IntType),
        index: u64,
    ) -> Result<bool> {
        match self.numeric_simd_lane(source, array, index)? {
            0 => Ok(false),
            bits if bits == mask(kind) => Ok(true),
            _ => {
                Err(self
                    .invalid_simd_lane(source, "constant SIMD mask lane must be zero or all ones"))
            }
        }
    }

    fn invalid_simd_lane(&mut self, source: Site, message: &'static str) -> ExpansionError {
        self.outcome.runtime_fault = true;
        self.checker
            .error(self.memory_source.unwrap_or(source), message)
    }

    fn map_constant_lanes(
        &mut self,
        source: Site,
        vector: simd::FixedVector,
        mut lane: impl FnMut(&mut Self, u64) -> Result<u128>,
    ) -> Result<Value> {
        self.map_simd_values(source, vector, |this, i| lane(this, i).map(Value::scalar))
    }

    pub(super) fn map_simd_values(
        &mut self,
        source: Site,
        vector: simd::FixedVector,
        mut lane: impl FnMut(&mut Self, u64) -> Result<Value>,
    ) -> Result<Value> {
        if self.products.storage_bytes() + vector.count as usize * size_of::<Value>()
            > self.products.storage_limit()
        {
            return Err(self
                .checker
                .error(source, "constant execution storage limit exceeded"));
        }
        let start = self.values.len();
        for index in 0..u64::from(vector.count) {
            match lane(self, index) {
                Ok(value) => self.values.push(value),
                Err(error) => {
                    self.values.truncate(start);
                    return Err(error);
                }
            }
        }
        let storage = self
            .products
            .storage(self.active.is_empty() && !self.retaining_promotion);
        let array = storage.pack(None, self.values.drain(start..));
        Ok(storage.pack(Some(vector.variant), std::iter::once(array)))
    }
}

fn scalar_result(
    operation: SimdArithmetic,
    primitive: Primitive,
    a: u128,
    b: u128,
    third: Option<u128>,
) -> std::result::Result<u128, &'static str> {
    use BinaryOp::{Add, Gt, Lt, Mul, Ne, Sub};
    use SimdArithmetic::{Absolute, Binary, Bits, Extremum, Float, Funnel, Negate, Saturating};
    match (operation, primitive) {
        (Binary(op), Primitive::Float(kind)) => Ok(float_binary(op, kind, a, b)),
        (Binary(op), Primitive::Integer(kind)) => match op {
            Add | Sub | Mul => Ok(super::intrinsic::wrapping_integer(op, kind, a, b)),
            _ => integer_binary(op, kind, kind, a, b, false),
        },
        (Funnel { left }, Primitive::Integer(kind)) => {
            let shift = third.ok_or("missing SIMD shift amount")?;
            let width = u128::from(kind.width());
            if shift >= width {
                return Err("constant SIMD funnel shift amount is out of range");
            }
            if shift == 0 {
                return Ok(if left { a } else { b });
            }
            let bits = if left {
                (a << shift) | (b >> (width - shift))
            } else {
                (a << (width - shift)) | (b >> shift)
            };
            Ok(bits & mask(kind))
        }
        (Negate, Primitive::Integer(kind)) => Ok(a.wrapping_neg() & mask(kind)),
        (Bits(operation), Primitive::Integer(kind)) => Ok(operation.evaluate(a, kind.width())),
        (Saturating { add }, Primitive::Integer(kind)) => {
            Ok(super::intrinsic::saturating_integer(add, kind, a, b))
        }
        (Negate | Absolute, Primitive::Float(kind)) => {
            let sign = 1 << (float_width(kind) - 1);
            Ok(if matches!(operation, Negate) {
                a ^ sign
            } else {
                a & !sign
            })
        }
        (Extremum { maximum }, Primitive::Float(kind)) => {
            let compare = if maximum { Gt } else { Lt };
            Ok(
                if float_binary(compare, kind, a, b) != 0 || float_binary(Ne, kind, b, b) != 0 {
                    a
                } else {
                    b
                },
            )
        }
        (Float(operation), Primitive::Float(kind)) => {
            super::intrinsic::const_float_math(operation, kind, a, Some(b), third)
                .map_err(|missing| missing.0)
        }
        _ => unreachable!(),
    }
}
