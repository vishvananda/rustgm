//! Emit fixed-width lanes with the established scalar `LowIR` operations.
use super::{
    Address, BitmaskCarrier, LaneIndex, Lower, Plan, Primitive, Refusal, Selected, SimdOperation,
    Type, TypeId, Value, ir,
};
use crate::{
    lowir::{
        program::{Operand, Terminator},
        vocabulary::{Binary, Convert, Predicate, Unary},
    },
    sema::compiler_items::{FloatLaneMath, LaneReduction},
};

pub(super) const UNROLL_LIMIT: u64 = 128;

pub(super) struct ScalarLanes {
    count: u64,
    ty: Type,
    result: Type,
}
#[derive(Clone, Copy)]
pub(super) enum Pair {
    Binary(Binary),
    FloatingRemainder,
    CarrylessProduct,
    Compare(Predicate),
    Saturate { subtract: bool, signed: bool },
}

impl ScalarLanes {
    pub(super) fn selection_plan(
        count: u64,
        mask_bits: u16,
        result_bits: u16,
    ) -> Result<Plan, Refusal> {
        Ok(Plan::Select(Self {
            count,
            ty: integer_lane(mask_bits)?,
            result: integer_lane(result_bits)?,
        }))
    }

    pub(super) fn packed_selection_plan(
        count: u64,
        result_bits: u16,
        carrier: BitmaskCarrier,
    ) -> Result<Plan, Refusal> {
        Ok(Plan::PackedSelect(
            Self {
                count,
                ty: Type::U8,
                result: integer_lane(result_bits)?,
            },
            carrier,
        ))
    }

    pub(super) fn arithmetic_plan(count: u64, primitive: Primitive) -> Result<Plan, Refusal> {
        let ty = numeric_lane(primitive)?;
        Ok(Plan::Scalar(Self {
            count,
            ty,
            result: ty,
        }))
    }

    pub(super) fn splat_plan(count: u64, primitive: Primitive) -> Result<Plan, Refusal> {
        if count == 16 && matches!(primitive, Primitive::I8 | Primitive::U8) {
            return Ok(Plan::Vector);
        }
        Self::arithmetic_plan(count, primitive)
    }

    pub(super) fn bitwise_plan(
        count: u64,
        bits: u16,
        operation: SimdOperation,
    ) -> Result<Plan, Refusal> {
        let ty = integer_lane(bits)?;
        let operator = match operation {
            SimdOperation::And => Binary::And,
            SimdOperation::Or => Binary::Or,
            SimdOperation::Xor => Binary::Xor,
            _ => return Err("SIMD bitwise plan received a different operation".into()),
        };
        Ok(Plan::Pairs(
            Self {
                count,
                ty,
                result: ty,
            },
            Pair::Binary(operator),
        ))
    }

    pub(super) fn reduction_plan(count: u64, ty: Type) -> Plan {
        Plan::Scalar(Self {
            count,
            ty,
            result: ty,
        })
    }

    pub(super) fn arithmetic_pair_plan(
        count: u64,
        primitive: Primitive,
        operation: SimdOperation,
    ) -> Result<Plan, Refusal> {
        let ty = numeric_lane(primitive)?;
        let signed = primitive.integer().is_some_and(|(signed, _)| signed);
        let pair = match operation {
            SimdOperation::Add => Pair::Binary(Binary::Add),
            SimdOperation::Sub => Pair::Binary(Binary::Sub),
            SimdOperation::Mul => Pair::Binary(Binary::Mul),
            SimdOperation::Shift { right: false } => Pair::Binary(Binary::Shl),
            SimdOperation::Shift { right: true } if signed => Pair::Binary(Binary::Shr),
            SimdOperation::Shift { right: true } => Pair::Binary(Binary::Ushr),
            SimdOperation::Saturate { subtract } => Pair::Saturate { subtract, signed },
            SimdOperation::CarrylessProduct => Pair::CarrylessProduct,
            SimdOperation::Divide { remainder: true } if ty.is_float() => Pair::FloatingRemainder,
            SimdOperation::Divide { remainder: true } if signed => Pair::Binary(Binary::Mod),
            SimdOperation::Divide { remainder: true } => Pair::Binary(Binary::Umod),
            SimdOperation::Divide { remainder: false } if signed || ty.is_float() => {
                Pair::Binary(Binary::Div)
            }
            SimdOperation::Divide { remainder: false } => Pair::Binary(Binary::Udiv),
            _ => return Err("SIMD arithmetic pair plan received a different operation".into()),
        };
        Ok(Plan::Pairs(
            Self {
                count,
                ty,
                result: ty,
            },
            pair,
        ))
    }

    pub(super) fn comparison_plan(
        count: u64,
        primitive: Primitive,
        result_bits: u16,
        predicate: Predicate,
    ) -> Result<Plan, Refusal> {
        let ty = numeric_lane(primitive)?;
        let result = integer_lane(result_bits)?;
        Ok(Plan::Pairs(
            Self { count, ty, result },
            Pair::Compare(predicate),
        ))
    }

    pub(super) fn mask_reduction_plan(count: u64, bits: u16) -> Result<Plan, Refusal> {
        if count == 16 && bits == 8 {
            return Ok(Plan::Vector);
        }
        Ok(Self::reduction_plan(count, integer_lane(bits)?))
    }

    fn stride(&self) -> u64 {
        u64::from(self.ty.bits() / 8)
    }

    fn result_stride(&self) -> u64 {
        u64::from(self.result.bits() / 8)
    }
}

fn numeric_lane(primitive: Primitive) -> Result<Type, Refusal> {
    match primitive {
        Primitive::F32 => Ok(Type::F32),
        Primitive::F64 => Ok(Type::F64),
        _ => integer_lane(primitive.integer().ok_or(Refusal::Fenced)?.1),
    }
}

fn integer_lane(bits: u16) -> Result<Type, Refusal> {
    Ok(match bits {
        8 => Type::I8,
        16 => Type::I16,
        32 => Type::I32,
        64 => Type::I64,
        128 => Type::I128,
        _ => return Err(Refusal::Fenced),
    })
}

impl Lower<'_, '_, '_> {
    pub(super) fn scalar_lanes(
        &mut self,
        operation: SimdOperation,
        output: TypeId,
        lanes: &ScalarLanes,
        inputs @ [first, second, _]: [ir::ValueId; 3],
    ) -> Result<Selected, &'static str> {
        match operation {
            SimdOperation::FloatMath(operation) => {
                self.floating_lanes(output, lanes, inputs, operation)
            }
            SimdOperation::Funnel { right } => self.funnel_lanes(output, lanes, inputs, right),
            SimdOperation::Neg | SimdOperation::Abs | SimdOperation::Bits(_) => {
                self.unary_lanes(operation, output, lanes, first)
            }
            SimdOperation::Splat => self.scalar_splat(output, lanes, first),
            SimdOperation::Reduce { all } => self.scalar_reduce(output, lanes, first, all),
            SimdOperation::ReduceLanes(operation) => {
                self.fold_lanes(operation, lanes, output, first, second)
            }
            _ => Err("source SIMD operation has no scalar lane lowering"),
        }
    }

    fn floating_lanes(
        &mut self,
        output: TypeId,
        lanes: &ScalarLanes,
        inputs: [ir::ValueId; 3],
        operation: FloatLaneMath,
    ) -> Result<Selected, &'static str> {
        let first = self.scalar_vector(inputs[0], lanes)?;
        let mut sources = [first; 3];
        let arity = operation.arity();
        for (source, input) in sources[1..arity].iter_mut().zip(&inputs[1..arity]) {
            *source = self.scalar_vector(*input, lanes)?;
        }
        let destination = self.scalar_result(output, lanes)?;
        let call = self.simd_float_math(operation, lanes.ty)?;
        if lanes.count > UNROLL_LIMIT {
            self.loop_arithmetic_lanes(lanes, sources, destination, arity, |lower, arguments| {
                call.emit(lower, &arguments[..arity])
            })?;
            return Ok(Selected::Object(destination));
        }
        for lane in 0..lanes.count {
            let offset = lane * lanes.stride();
            let first = self.offset(first, offset)?;
            let mut arguments = [self.builder.load(lanes.ty, first.operand)?; 3];
            for (argument, source) in arguments[1..arity].iter_mut().zip(&sources[1..arity]) {
                let location = self.offset(*source, offset)?;
                *argument = self.builder.load(lanes.ty, location.operand)?;
            }
            let result = call.emit(self, &arguments[..arity])?;
            let target = self.offset(destination, offset)?;
            self.builder.store(result, target.operand)?;
        }
        Ok(Selected::Object(destination))
    }

    fn funnel_lanes(
        &mut self,
        output: TypeId,
        lanes: &ScalarLanes,
        [high, low, counts]: [ir::ValueId; 3],
        right: bool,
    ) -> Result<Selected, &'static str> {
        let high = self.scalar_vector(high, lanes)?;
        let low = self.scalar_vector(low, lanes)?;
        let counts = self.scalar_vector(counts, lanes)?;
        let destination = self.scalar_result(output, lanes)?;
        let mask = self
            .builder
            .integer(lanes.ty, u128::from(lanes.ty.bits() - 1))?;
        let zero = self.builder.integer(lanes.ty, 0)?;
        if lanes.count > UNROLL_LIMIT {
            self.loop_arithmetic_lanes(
                lanes,
                [high, low, counts],
                destination,
                3,
                |lower, arguments| lower.funnel_word(arguments, mask, zero, right),
            )?;
            return Ok(Selected::Object(destination));
        }
        for lane in 0..lanes.count {
            let offset = lane * lanes.stride();
            let mut value = |address| {
                let address = self.offset(address, offset)?;
                self.builder.load(lanes.ty, address.operand)
            };
            let high = value(high)?;
            let low = value(low)?;
            let count = value(counts)?;
            let result = self.funnel_word([high, low, count], mask, zero, right)?;
            let target = self.offset(destination, offset)?;
            self.builder.store(result, target.operand)?;
        }
        Ok(Selected::Object(destination))
    }

    fn loop_arithmetic_lanes(
        &mut self,
        lanes: &ScalarLanes,
        sources: [Address; 3],
        destination: Address,
        arity: usize,
        operation: impl FnOnce(&mut Self, [Value; 3]) -> Result<Value, &'static str>,
    ) -> Result<(), &'static str> {
        let first = sources[0].pointer(&mut self.builder)?;
        let mut pointers = [first; 3];
        for (pointer, source) in pointers[1..arity].iter_mut().zip(&sources[1..arity]) {
            *pointer = source.pointer(&mut self.builder)?;
        }
        let destination = destination.pointer(&mut self.builder)?;
        self.loop_lanes(lanes.count, |lower, index| {
            let first = lower.builder.index(lanes.ty, first, index)?;
            let first = lower.builder.load(lanes.ty, first.operand)?;
            let mut inputs = [first; 3];
            for (value, &pointer) in inputs[1..arity].iter_mut().zip(&pointers[1..arity]) {
                let address = lower.builder.index(lanes.ty, pointer, index)?;
                *value = lower.builder.load(lanes.ty, address.operand)?;
            }
            let result = operation(lower, inputs)?;
            let target = lower.builder.index(lanes.result, destination, index)?;
            lower.builder.store(result, target.operand)
        })
    }

    fn funnel_word(
        &mut self,
        [high, low, count]: [Value; 3],
        mask: Value,
        zero: Value,
        right: bool,
    ) -> Result<Value, &'static str> {
        let inverse = self.builder.unary(Unary::Neg, count)?;
        let inverse = self.builder.binary(Binary::And, inverse, mask)?;
        let (primary_op, primary, spill_op, spill) = if right {
            (Binary::Ushr, low, Binary::Shl, high)
        } else {
            (Binary::Shl, high, Binary::Ushr, low)
        };
        let primary = self.builder.binary(primary_op, primary, count)?;
        let spill = self.builder.binary(spill_op, spill, inverse)?;
        // At shift zero the modular inverse is also zero. Keep only the primary half.
        let active = self.builder.compare(Predicate::Ne, count, zero)?;
        let active = crate::lower::casts::integer(&mut self.builder, active, count.ty, false)?;
        let keep = self.builder.unary(Unary::Neg, active)?;
        let spill = self.builder.binary(Binary::And, spill, keep)?;
        self.builder.binary(Binary::Or, primary, spill)
    }

    fn unary_lanes(
        &mut self,
        operation: SimdOperation,
        output: TypeId,
        lanes: &ScalarLanes,
        input: ir::ValueId,
    ) -> Result<Selected, &'static str> {
        let source = self.scalar_vector(input, lanes)?;
        let destination = self.scalar_result(output, lanes)?;
        let (ty, keep_magnitude) = if operation == SimdOperation::Abs {
            let (carrier, sign) = super::super::sign_bits::float_sign_carrier(lanes.ty)?;
            (carrier, Some(self.builder.integer(carrier, sign - 1)?))
        } else {
            (lanes.ty, None)
        };
        if lanes.count > UNROLL_LIMIT {
            let base = source.pointer(&mut self.builder)?;
            let target = destination.pointer(&mut self.builder)?;
            self.loop_lanes(lanes.count, |lower, index| {
                let source_lane = lower.builder.index(ty, base, index)?;
                let target_lane = lower.builder.index(lanes.result, target, index)?;
                let input = lower.builder.load(ty, source_lane.operand)?;
                let value = lower.unary_value(operation, input, keep_magnitude, lanes.result)?;
                lower.builder.store(value, target_lane.operand)
            })?;
            return Ok(Selected::Object(destination));
        }
        for index in 0..lanes.count {
            let offset = index * lanes.stride();
            let source_lane = self.offset(source, offset)?;
            let target_lane = self.offset(destination, offset)?;
            let input = self.builder.load(ty, source_lane.operand)?;
            let value = self.unary_value(operation, input, keep_magnitude, lanes.result)?;
            self.builder.store(value, target_lane.operand)?;
        }
        Ok(Selected::Object(destination))
    }

    fn unary_value(
        &mut self,
        operation: SimdOperation,
        input: Value,
        keep_magnitude: Option<Value>,
        result: Type,
    ) -> Result<Value, &'static str> {
        match (operation, keep_magnitude) {
            (_, Some(mask)) => self.builder.binary(Binary::And, input, mask),
            (SimdOperation::Bits(effect), None) => {
                let value = super::super::bit_intrinsics::word_operation(
                    &mut self.builder,
                    effect,
                    input,
                    None,
                )?;
                crate::lower::casts::integer(&mut self.builder, value, result, false)
            }
            (_, None) => self.builder.unary(Unary::Neg, input),
        }
    }

    fn scalar_vector(
        &mut self,
        input: ir::ValueId,
        lanes: &ScalarLanes,
    ) -> Result<Address, &'static str> {
        let ty = self.input_type(input)?;
        self.require_lane_storage(ty, lanes.count * lanes.stride())?;
        self.vector_address(input)
    }

    fn scalar_result(&mut self, ty: TypeId, lanes: &ScalarLanes) -> Result<Address, &'static str> {
        self.require_lane_storage(ty, lanes.count * lanes.result_stride())?;
        self.allocate(ty)?
            .ok_or("source SIMD result has no scalar lane storage")
    }

    pub(super) fn require_lane_storage(
        &mut self,
        ty: TypeId,
        payload: u64,
    ) -> Result<(), &'static str> {
        if self.context.layout(ty)?.size < payload {
            return Err("source SIMD lanes exceed their native storage");
        }
        Ok(())
    }

    fn scalar_splat(
        &mut self,
        output: TypeId,
        lanes: &ScalarLanes,
        input: ir::ValueId,
    ) -> Result<Selected, &'static str> {
        let value = self.value(input)?.runtime()?;
        let same_integer_width =
            value.ty.is_integer() && lanes.ty.is_integer() && value.ty.bits() == lanes.ty.bits();
        if value.ty != lanes.ty && !same_integer_width {
            return Err("source SIMD splat input differs from its native lane");
        }
        let destination = self.scalar_result(output, lanes)?;
        if lanes.count > UNROLL_LIMIT {
            let base = destination.pointer(&mut self.builder)?;
            self.loop_lanes(lanes.count, |lower, index| {
                let target = lower.builder.index(lanes.result, base, index)?;
                lower.builder.store(value, target.operand)
            })?;
            return Ok(Selected::Object(destination));
        }
        for lane in 0..lanes.count {
            let address = self.offset(destination, lane * lanes.result_stride())?;
            self.builder.store(value, address.operand)?;
        }
        Ok(Selected::Object(destination))
    }

    fn scalar_reduce(
        &mut self,
        output: TypeId,
        lanes: &ScalarLanes,
        input: ir::ValueId,
        all: bool,
    ) -> Result<Selected, &'static str> {
        let source = self.scalar_vector(input, lanes)?;
        let zero = self.builder.integer(lanes.ty, 0)?;
        let mut result = self.builder.integer(Type::I64, u128::from(all))?;
        let combine = if all { Binary::And } else { Binary::Or };
        let fold = |lower: &mut Self, prior, value| {
            // As with pmovmskb, the sign bit expresses the mask truth value.
            let sign = lower.builder.compare(Predicate::Lt, value, zero)?;
            lower.builder.binary(combine, prior, sign)
        };
        if lanes.count > UNROLL_LIMIT {
            result = self.loop_fold_lanes(lanes, source, 0, result, fold)?;
        } else {
            for lane in 0..lanes.count {
                let from = self.offset(source, lane * lanes.stride())?;
                let value = self.builder.load(lanes.ty, from.operand)?;
                result = fold(self, result, value)?;
            }
        }
        let ty = self.context.representation(output)?.result();
        self.builder
            .convert(Convert::Trunc, ty, result)
            .map(Selected::Runtime)
    }

    fn fold_lanes(
        &mut self,
        operation: LaneReduction,
        lanes: &ScalarLanes,
        output: TypeId,
        input: ir::ValueId,
        seed: ir::ValueId,
    ) -> Result<Selected, &'static str> {
        let source = self.scalar_vector(input, lanes)?;
        let mut result = if operation.seeded() {
            self.value(seed)?.runtime()?
        } else {
            self.builder.load(lanes.ty, source.operand)?
        };
        let combine = self.reduction_operator(operation, output)?;
        let start = u64::from(!operation.seeded());
        if lanes.count > UNROLL_LIMIT {
            let result =
                self.loop_fold_lanes(lanes, source, start, result, |lower, prior, value| {
                    lower.fold_lane(combine, lanes.ty, prior, value)
                })?;
            return Ok(Selected::Runtime(result));
        }
        for lane in start..lanes.count {
            let address = self.offset(source, lane * lanes.stride())?;
            let value = self.builder.load(lanes.ty, address.operand)?;
            result = self.fold_lane(combine, lanes.ty, result, value)?;
        }
        Ok(Selected::Runtime(result))
    }

    fn loop_fold_lanes(
        &mut self,
        lanes: &ScalarLanes,
        source: Address,
        start: u64,
        initial: Value,
        fold: impl FnOnce(&mut Self, Value, Value) -> Result<Value, &'static str>,
    ) -> Result<Value, &'static str> {
        let base = self.offset(source, start * lanes.stride())?;
        let base = base.pointer(&mut self.builder)?;
        let accumulator = Operand::Slot(self.builder.slot(initial.ty)?);
        self.builder.store(initial, accumulator)?;
        self.loop_lanes(lanes.count - start, |lower, index| {
            let address = lower.builder.index(lanes.ty, base, index)?;
            let value = lower.builder.load(lanes.ty, address.operand)?;
            let prior = lower.builder.load(initial.ty, accumulator)?;
            let updated = fold(lower, prior, value)?;
            lower.builder.store(updated, accumulator)
        })?;
        self.builder.load(initial.ty, accumulator)
    }

    fn fold_lane(
        &mut self,
        combine: Pair,
        ty: Type,
        prior: Value,
        value: Value,
    ) -> Result<Value, &'static str> {
        match combine {
            Pair::Binary(binary) => self.builder.binary(binary, prior, value),
            Pair::Compare(predicate) => {
                let choose = self.builder.compare(predicate, value, prior)?;
                let choose = crate::lower::casts::integer(&mut self.builder, choose, ty, false)?;
                let mask = self.builder.unary(Unary::Neg, choose)?;
                self.select_masked_value(value, prior, mask)
            }
            Pair::Saturate { .. } | Pair::FloatingRemainder | Pair::CarrylessProduct => {
                Err("SIMD reduction selected an unsupported lane operation")
            }
        }
    }

    fn reduction_operator(
        &self,
        operation: LaneReduction,
        output: TypeId,
    ) -> Result<Pair, &'static str> {
        Ok(match operation {
            LaneReduction::Add { .. } => Pair::Binary(Binary::Add),
            LaneReduction::Mul { .. } => Pair::Binary(Binary::Mul),
            LaneReduction::And => Pair::Binary(Binary::And),
            LaneReduction::Or => Pair::Binary(Binary::Or),
            LaneReduction::Xor => Pair::Binary(Binary::Xor),
            LaneReduction::Min | LaneReduction::Max => {
                let Some(crate::types::Kind::Primitive(primitive)) =
                    self.context.types.kind(output)
                else {
                    return Err("SIMD extrema require an actual scalar integer result");
                };
                let (signed, _) = primitive
                    .integer()
                    .ok_or("SIMD extrema require an integer result")?;
                let predicate = crate::lower::arithmetic::comparison(operation.operator(), signed)
                    .ok_or("SIMD extrema lost their comparison")?;
                Pair::Compare(predicate)
            }
        })
    }

    pub(super) fn scalar_lane_select(
        &mut self,
        output: TypeId,
        lanes: &ScalarLanes,
        [mask, yes, no]: [ir::ValueId; 3],
    ) -> Result<Selected, &'static str> {
        let mask = self.scalar_vector(mask, lanes)?;
        let inputs = [self.vector_address(yes)?, self.vector_address(no)?];
        let destination = self.scalar_result(output, lanes)?;
        if lanes.count > UNROLL_LIMIT {
            self.loop_lane_select(lanes, mask, inputs, destination, false)?;
            return Ok(Selected::Object(destination));
        }
        for lane in 0..lanes.count {
            let source = self.offset(mask, lane * lanes.stride())?;
            let mask = self.builder.load(lanes.ty, source.operand)?;
            // The unsafe caller supplies zero or all ones in each mask lane.
            let mask = crate::lower::casts::integer(&mut self.builder, mask, lanes.result, true)?;
            self.select_lane(inputs, destination, lane, mask)?;
        }
        Ok(Selected::Object(destination))
    }

    pub(super) fn scalar_bit_select(
        &mut self,
        output: TypeId,
        lanes: &ScalarLanes,
        carrier: BitmaskCarrier,
        [mask, yes, no]: [ir::ValueId; 3],
    ) -> Result<Selected, &'static str> {
        let inputs = [self.vector_address(yes)?, self.vector_address(no)?];
        let destination = self.scalar_result(output, lanes)?;
        match carrier {
            BitmaskCarrier::Integer => {
                let bits = self.value(mask)?.runtime()?;
                for lane in 0..lanes.count {
                    let mask = self.expand_mask_bit(bits, lane, lanes.result)?;
                    self.select_lane(inputs, destination, lane, mask)?;
                }
            }
            BitmaskCarrier::Bytes => {
                let bytes = self.vector_address(mask)?;
                if lanes.count > UNROLL_LIMIT {
                    self.loop_lane_select(lanes, bytes, inputs, destination, true)?;
                    return Ok(Selected::Object(destination));
                }
                // On x86-64 the first byte supplies lanes 0 through 7.
                for byte in 0..lanes.count.div_ceil(8) {
                    let address = self.offset(bytes, byte)?;
                    let bits = self.builder.load(Type::U8, address.operand)?;
                    let first = byte * 8;
                    for lane in first..lanes.count.min(first + 8) {
                        let mask = self.expand_mask_bit(bits, lane - first, lanes.result)?;
                        self.select_lane(inputs, destination, lane, mask)?;
                    }
                }
            }
        }
        Ok(Selected::Object(destination))
    }

    fn loop_lane_select(
        &mut self,
        lanes: &ScalarLanes,
        mask: Address,
        [yes, no]: [Address; 2],
        destination: Address,
        packed: bool,
    ) -> Result<(), &'static str> {
        let mask = mask.pointer(&mut self.builder)?;
        let yes = yes.pointer(&mut self.builder)?;
        let no = no.pointer(&mut self.builder)?;
        let destination = destination.pointer(&mut self.builder)?;
        self.loop_lanes(lanes.count, |lower, index| {
            let mask = if packed {
                lower.packed_lane_mask(mask, index, lanes.result)?
            } else {
                let source = lower.builder.index(lanes.ty, mask, index)?;
                let value = lower.builder.load(lanes.ty, source.operand)?;
                crate::lower::casts::integer(&mut lower.builder, value, lanes.result, true)?
            };
            let yes = lower.builder.index(lanes.result, yes, index)?;
            let no = lower.builder.index(lanes.result, no, index)?;
            let yes = lower.builder.load(lanes.result, yes.operand)?;
            let no = lower.builder.load(lanes.result, no.operand)?;
            let value = lower.select_masked_value(yes, no, mask)?;
            let target = lower.builder.index(lanes.result, destination, index)?;
            lower.builder.store(value, target.operand)
        })
    }

    fn packed_lane_mask(
        &mut self,
        mask: Value,
        lane: Value,
        result: Type,
    ) -> Result<Value, &'static str> {
        let shift = self.builder.integer(Type::I64, 3)?;
        let within_byte = self.builder.integer(Type::I64, 7)?;
        let one = self.builder.integer(Type::U8, 1)?;
        let byte = self.builder.binary(Binary::Ushr, lane, shift)?;
        let address = self.builder.index(Type::U8, mask, byte)?;
        let bits = self.builder.load(Type::U8, address.operand)?;
        let bit = self.builder.binary(Binary::And, lane, within_byte)?;
        let bit = self.builder.convert(Convert::Trunc, Type::U8, bit)?;
        let bits = self.builder.binary(Binary::Ushr, bits, bit)?;
        let set = self.builder.binary(Binary::And, bits, one)?;
        let set = crate::lower::casts::integer(&mut self.builder, set, result, false)?;
        self.builder.unary(Unary::Neg, set)
    }

    fn expand_mask_bit(
        &mut self,
        bits: Value,
        index: u64,
        lane: Type,
    ) -> Result<Value, &'static str> {
        let bit = self.builder.integer(bits.ty, 1u128 << index)?;
        let masked = self.builder.binary(Binary::And, bits, bit)?;
        let zero = self.builder.integer(bits.ty, 0)?;
        let set = self.builder.compare(Predicate::Ne, masked, zero)?;
        let set = crate::lower::casts::integer(&mut self.builder, set, lane, false)?;
        self.builder.unary(Unary::Neg, set)
    }

    fn select_lane(
        &mut self,
        [yes, no]: [Address; 2],
        destination: Address,
        lane: u64,
        mask: Value,
    ) -> Result<(), &'static str> {
        let offset = lane * u64::from(mask.ty.bits() / 8);
        let yes = self.offset(yes, offset)?;
        let no = self.offset(no, offset)?;
        let yes = self.builder.load(mask.ty, yes.operand)?;
        let no = self.builder.load(mask.ty, no.operand)?;
        let result = self.select_masked_value(yes, no, mask)?;
        let target = self.offset(destination, offset)?;
        self.builder.store(result, target.operand)
    }

    fn select_masked_value(
        &mut self,
        yes: Value,
        no: Value,
        mask: Value,
    ) -> Result<Value, &'static str> {
        let difference = self.builder.binary(Binary::Xor, yes, no)?;
        let selected = self.builder.binary(Binary::And, difference, mask)?;
        self.builder.binary(Binary::Xor, no, selected)
    }

    pub(super) fn scalar_lane_pairs(
        &mut self,
        operation: Pair,
        output: TypeId,
        lanes: &ScalarLanes,
        [first, second]: [ir::ValueId; 2],
    ) -> Result<Selected, &'static str> {
        let first = self.scalar_vector(first, lanes)?;
        let second = self.scalar_vector(second, lanes)?;
        let destination = self.scalar_result(output, lanes)?;
        if lanes.count > UNROLL_LIMIT {
            self.loop_lane_pairs(operation, lanes, [first, second, destination])?;
            return Ok(Selected::Object(destination));
        }
        for lane in 0..lanes.count {
            let offset = lane * lanes.stride();
            let left = self.offset(first, offset)?;
            let right = self.offset(second, offset)?;
            let left = self.builder.load(lanes.ty, left.operand)?;
            let right = self.builder.load(lanes.ty, right.operand)?;
            let value = self.pair_value(operation, lanes.result, left, right)?;
            let location = self.offset(destination, lane * lanes.result_stride())?;
            self.builder.store(value, location.operand)?;
        }
        Ok(Selected::Object(destination))
    }

    fn loop_lane_pairs(
        &mut self,
        operation: Pair,
        lanes: &ScalarLanes,
        [first, second, destination]: [Address; 3],
    ) -> Result<(), &'static str> {
        let first = first.pointer(&mut self.builder)?;
        let second = second.pointer(&mut self.builder)?;
        let destination = destination.pointer(&mut self.builder)?;
        self.loop_lanes(lanes.count, |lower, index| {
            let left = lower.builder.index(lanes.ty, first, index)?;
            let right = lower.builder.index(lanes.ty, second, index)?;
            let left = lower.builder.load(lanes.ty, left.operand)?;
            let right = lower.builder.load(lanes.ty, right.operand)?;
            let value = lower.pair_value(operation, lanes.result, left, right)?;
            let target = lower.builder.index(lanes.result, destination, index)?;
            lower.builder.store(value, target.operand)
        })
    }

    pub(super) fn for_each_lane(
        &mut self,
        count: u64,
        mut emit: impl FnMut(&mut Self, LaneIndex) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        if count > UNROLL_LIMIT {
            return self.loop_lanes(count, |lower, index| emit(lower, LaneIndex::Runtime(index)));
        }
        for index in 0..count {
            emit(self, LaneIndex::Constant(index))?;
        }
        Ok(())
    }

    pub(super) fn loop_lanes(
        &mut self,
        count: u64,
        emit: impl FnOnce(&mut Self, Value) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        let cursor = Operand::Slot(self.builder.slot(Type::I64)?);
        let zero = self.builder.integer(Type::I64, 0)?;
        let count = self.builder.integer(Type::I64, u128::from(count))?;
        let one = self.builder.integer(Type::I64, 1)?;
        self.builder.store(zero, cursor)?;
        let header = self.builder.block()?;
        let body = self.builder.block()?;
        let done = self.builder.block()?;
        self.builder.terminate(Terminator::Jump(header))?;
        self.builder.enter(header)?;
        let index = self.builder.load(Type::I64, cursor)?;
        let active = self.builder.compare(Predicate::Ult, index, count)?;
        self.builder.terminate(Terminator::Branch {
            condition: active.operand,
            yes: body,
            no: done,
        })?;
        self.builder.enter(body)?;
        emit(self, index)?;
        let next = self.builder.binary(Binary::Add, index, one)?;
        self.builder.store(next, cursor)?;
        self.builder.terminate(Terminator::Jump(header))?;
        self.builder.enter(done)
    }

    fn pair_value(
        &mut self,
        operation: Pair,
        result: Type,
        left: Value,
        right: Value,
    ) -> Result<Value, &'static str> {
        match operation {
            Pair::Compare(predicate) => {
                let compared = self.builder.compare(predicate, left, right)?;
                let bit = crate::lower::casts::integer(&mut self.builder, compared, result, false)?;
                self.builder.unary(Unary::Neg, bit)
            }
            Pair::Binary(op) => self.builder.binary(op, left, right),
            Pair::FloatingRemainder => self.floating_remainder(left, right),
            Pair::CarrylessProduct => {
                super::super::super::bit_kernels::carryless(&mut self.builder, left, right)
            }
            Pair::Saturate { subtract, signed } => self.arithmetic(|arithmetic| {
                let (wrapped, overflow) = if subtract {
                    arithmetic.subtract_overflow(signed, left, right)?
                } else {
                    arithmetic.add_overflow(signed, left, right)?
                };
                arithmetic.saturate(subtract, signed, left, wrapped, overflow)
            }),
        }
    }
}
