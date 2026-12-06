//! Typed SIMD intrinsics use SSE2 operations or checked scalar lanes.
//! Shuffle uses its constant indices. Scalar bitmasks preserve source lane
//! order and zero the padding bits in their result.
use super::{Address, Lower, Selected, ir};
use crate::{
    lowir::{
        program::{Operand, Value},
        vocabulary::{Binary, Convert, Predicate, Type, Vector},
    },
    sema::{
        compiler_items::{
            AddressLanes, AddressOperation, BitmaskCarrier, LaneConversion, LaneMemory,
            SHUFFLE_BOUND, SHUFFLE_CONSTANT, SIMD_VECTOR_REQUIRED as NOT_VECTOR, SimdOperation,
            SimdSelection, bitmask_carrier,
        },
        model::{Cast, Scalar},
        values::View,
    },
    types::{Kind, Primitive, TypeId, aggregate::SimdShape, instance::Instance},
};
mod lane_access;
mod mask_lanes;
mod masked_memory;
mod vector_addresses;
mod x86;
use mask_lanes::{Pair, ScalarLanes};

/// The lanes of a closed `repr(simd)` type.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Lanes {
    element: TypeId,
    count: u64,
}
/// The lowering selected for a validated instance.
enum Plan {
    Mask(Mask),
    Scalar(ScalarLanes),
    Pairs(ScalarLanes, Pair),
    Conversion(LaneConversion),
    Memory(LaneMemory),
    Addresses(AddressLanes),
    Select(ScalarLanes),
    PackedSelect(ScalarLanes, BitmaskCarrier),
    /// One SSE2 sequence over the whole `v128`.
    Vector,
    Indexed {
        lane: TypeId,
        count: u64,
    },
    /// Lanes of `bytes` each, copied by constant index.
    Copy {
        bytes: u64,
        inputs: u64,
        outputs: u64,
    },
}
#[derive(Clone, Copy)]
struct Mask {
    lanes: u64,
    stride: u64,
    array: bool,
}

#[derive(Clone, Copy)]
enum LaneIndex {
    Constant(u64),
    Runtime(Value),
}

impl LaneIndex {
    fn address(
        self,
        lower: &mut Lower<'_, '_, '_>,
        base: Address,
        ty: Type,
    ) -> Result<Operand, &'static str> {
        match self {
            Self::Constant(index) => Ok(lower
                .offset(base, index * u64::from(ty.bits() / 8))?
                .operand),
            Self::Runtime(index) => {
                let pointer = base.pointer(&mut lower.builder)?;
                Ok(lower.builder.index(ty, pointer, index)?.operand)
            }
        }
    }
}

const BITMASK: &str = "invalid monomorphization of simd_bitmask: cannot return this type, expected the unsigned integer with one bit per lane or its byte array";
const PACKED_SELECT: &str = "invalid monomorphization of simd_select_bitmask: expected a fixed-width integer mask or its byte array";
const SPLAT: &str =
    "invalid monomorphization of simd_splat: the value's type is not the vector's element type";
/// The named fence of each operation outside the 16-byte lowering.
const fn fence(operation: SimdOperation) -> &'static str {
    match operation {
        SimdOperation::Add
        | SimdOperation::Sub
        | SimdOperation::Mul
        | SimdOperation::Divide { .. } => {
            "SIMD arithmetic requires native integer, f32 or f64 lanes"
        }
        SimdOperation::Neg => "SIMD negation requires native integer, f32 or f64 lanes",
        SimdOperation::Bits(_) => "SIMD bit lowering requires native integer lanes",
        SimdOperation::Abs => "simd_fabs requires f32 or f64 lanes",
        SimdOperation::FloatMath(_) => "SIMD float lowering requires f32 or f64 lanes",
        SimdOperation::Shift { .. } => "SIMD shift lowering requires native integer lanes",
        SimdOperation::Funnel { .. } => "SIMD funnel shifts require native integer lanes",
        SimdOperation::CarrylessProduct => {
            "SIMD carryless multiplication requires native integer lanes"
        }
        SimdOperation::Saturate { .. } => {
            "saturating SIMD arithmetic requires native integer lanes"
        }
        SimdOperation::Cast { .. } => {
            "SIMD cast lowering requires native integer, f32 or f64 lanes"
        }
        SimdOperation::Eq
        | SimdOperation::Ne
        | SimdOperation::Lt
        | SimdOperation::Le
        | SimdOperation::Gt
        | SimdOperation::Ge => "SIMD comparison requires native integer, f32 or f64 lanes",
        SimdOperation::And | SimdOperation::Or | SimdOperation::Xor => {
            "SIMD bitwise operations require native integer lanes"
        }
        SimdOperation::Bitmask => "simd_bitmask requires native integer lanes",
        SimdOperation::Reduce { .. } => "SIMD mask reduction requires native integer lanes",
        SimdOperation::ReduceLanes(_) => "SIMD lane reduction requires integer, f32 or f64 lanes",
        SimdOperation::Select => "simd_select requires native fixed-width lanes",
        SimdOperation::SelectBitmask => "simd_select_bitmask requires native fixed-width lanes",
        SimdOperation::MaskedMemory(_) => "masked SIMD memory requires native scalar lanes",
        SimdOperation::Addresses(_) => "SIMD address lowering requires thin pointer lanes",
        SimdOperation::Shuffle => "simd_shuffle lowering covers integer and floating-point lanes",
        SimdOperation::Splat => "simd_splat requires native integer, f32 or f64 lanes",
        SimdOperation::Extract { .. } | SimdOperation::Insert { .. } => {
            "SIMD lane access requires a native scalar element"
        }
    }
}
/// The rejected and fenced outcomes of one instance.
enum Refusal {
    Rejected(&'static str),
    Fenced,
}
impl From<&'static str> for Refusal {
    fn from(message: &'static str) -> Self {
        Self::Rejected(message)
    }
}

impl Lower<'_, '_, '_> {
    /// Lowers an authenticated direct call of a SIMD declaration, or `None`
    /// for any other call and, in the bring-up profile, for a fenced shape.
    pub(super) fn source_lanes(
        &mut self,
        id: ir::ValueId,
    ) -> Result<Option<Selected>, &'static str> {
        let value = *self
            .body
            .values
            .get(id.0 as usize)
            .ok_or("source SIMD call disappeared")?;
        let ir::Rvalue::Call {
            signature,
            callee,
            arguments,
        } = value.kind
        else {
            return Ok(None);
        };
        let ty = self
            .body
            .values
            .get(callee.0 as usize)
            .ok_or("source SIMD callee disappeared")?
            .ty;
        if !matches!(self.context.types.kind(ty), Some(Kind::FunctionItem { .. })) {
            return Ok(None);
        }
        let instance = Instance::new(self.context.types, ty)?;
        let Some(selected) = self
            .context
            .constants
            .source_simd(instance, self.body.source)?
        else {
            return Ok(None);
        };
        self.context
            .require_reached_body(self.body_index, self.body)?;
        let inputs = self
            .body
            .arguments
            .get(arguments.start as usize..arguments.end as usize)
            .ok_or("source SIMD arguments disappeared")?;
        if inputs.len() != selected.inputs().len()
            || !selected.opened_signature_matches(self.context.types, signature)
            || value.ty != selected.output
            || inputs.iter().zip(selected.inputs()).any(|(id, &ty)| {
                self.body
                    .values
                    .get(id.0 as usize)
                    .is_none_or(|v| v.ty != ty)
            })
            || !matches!(self.value(callee)?, Selected::Item(actual) if actual==self.body.callable_target(instance))
        {
            return Err("source SIMD intrinsic differs from its actual checked direct call");
        }
        let mut operands = [ir::ValueId(0); 3];
        operands[..inputs.len()].copy_from_slice(inputs);
        let plan = match self.lane_plan(&selected) {
            Ok(plan) => plan,
            Err(Refusal::Rejected(message)) => return Err(message),
            Err(Refusal::Fenced) if crate::support::bringup::selected().is_some() => {
                return Ok(None);
            }
            Err(Refusal::Fenced) => return Err(fence(selected.operation)),
        };
        self.lanes_operation(&selected, plan, operands).map(Some)
    }
    /// The closed lanes of a `repr(simd)` type, or `None` for another type.
    fn simd_lanes(&self, ty: TypeId) -> Result<Option<Lanes>, &'static str> {
        match self.context.aggregates.simd_shape(self.context.types, ty)? {
            SimdShape::NotSimd => Ok(None),
            SimdShape::Pending => Err("source SIMD intrinsic requires a closed vector type"),
            SimdShape::Ready { lane, count } => Ok(Some(Lanes {
                element: lane,
                count,
            })),
        }
    }
    /// rustc's monomorphization checks, then the shape this lowering covers.
    fn lane_plan(&self, selected: &SimdSelection) -> Result<Plan, Refusal> {
        let [input, ..] = *selected.inputs() else {
            return Err("source SIMD intrinsic has no input".into());
        };
        let output = selected.output;
        match selected.operation {
            SimdOperation::Neg
            | SimdOperation::Bits(_)
            | SimdOperation::Abs
            | SimdOperation::Funnel { .. }
            | SimdOperation::FloatMath(_) => {
                let (_, primitive, count) = selected.arithmetic_lanes(self.context.ledger)?;
                ScalarLanes::arithmetic_plan(count, primitive)
            }
            SimdOperation::Add
            | SimdOperation::Sub
            | SimdOperation::Mul
            | SimdOperation::Shift { .. }
            | SimdOperation::CarrylessProduct
            | SimdOperation::Saturate { .. }
            | SimdOperation::Divide { .. } => {
                let (_, primitive, count) = selected.arithmetic_lanes(self.context.ledger)?;
                ScalarLanes::arithmetic_pair_plan(count, primitive, selected.operation)
            }
            SimdOperation::Eq
            | SimdOperation::Ne
            | SimdOperation::Lt
            | SimdOperation::Le
            | SimdOperation::Gt
            | SimdOperation::Ge => self.comparison_plan(selected),
            SimdOperation::And | SimdOperation::Or | SimdOperation::Xor => {
                let (_, bits, count) = selected.integer_lanes(self.context.ledger)?;
                if selected.operation != SimdOperation::Xor && count * u64::from(bits) == 128 {
                    return Ok(Plan::Vector);
                }
                ScalarLanes::bitwise_plan(count, bits, selected.operation)
            }
            SimdOperation::Cast { .. } => {
                let conversion = selected.conversion_lanes(self.context.ledger)?;
                if [conversion.source, conversion.target]
                    .iter()
                    .any(|p| matches!(p, Primitive::F16 | Primitive::F128))
                {
                    return Err(Refusal::Fenced);
                }
                Ok(Plan::Conversion(conversion))
            }
            SimdOperation::Bitmask => self.bitmask_plan(selected),
            SimdOperation::Reduce { .. } => {
                let (_, bits, count) = selected.integer_lanes(self.context.ledger)?;
                ScalarLanes::mask_reduction_plan(count, bits)
            }
            SimdOperation::ReduceLanes(operation) => {
                let (lane, count) = selected.reduction_lanes(self.context.ledger, operation)?;
                let ty = crate::lower::context::representation(self.context.types, lane)
                    .map_err(|_| Refusal::Fenced)?;
                Ok(ScalarLanes::reduction_plan(count, ty))
            }
            SimdOperation::Select => {
                let (lane, mask, count) = selected.selection_lanes(self.context.ledger)?;
                let result = self.lane_bits(lane)?;
                if result == mask && count.saturating_mul(u64::from(mask)) == 128 {
                    return Ok(Plan::Vector);
                }
                ScalarLanes::selection_plan(count, mask, result)
            }
            SimdOperation::SelectBitmask => {
                let (mask, lane, count) = selected.selection_data(self.context.ledger)?;
                let carrier =
                    bitmask_carrier(self.context.types, mask, count, true)?.ok_or(PACKED_SELECT)?;
                ScalarLanes::packed_selection_plan(count, self.lane_bits(lane)?, carrier)
            }
            SimdOperation::MaskedMemory(_) | SimdOperation::Addresses(_) => {
                self.address_plan(selected)
            }
            SimdOperation::Shuffle => self.shuffle_plan(selected),
            SimdOperation::Extract { .. } | SimdOperation::Insert { .. } => {
                let (lane, count) = selected.accessed_lanes(self.context.ledger)?;
                Ok(Plan::Indexed { lane, count })
            }
            SimdOperation::Splat => {
                let lanes = self.simd_lanes(output)?.ok_or(NOT_VECTOR)?;
                if lanes.element != input {
                    return Err(SPLAT.into());
                }
                let Some(Kind::Primitive(primitive)) = self.context.types.kind(input) else {
                    return Err(Refusal::Fenced);
                };
                ScalarLanes::splat_plan(lanes.count, primitive)
            }
        }
    }
    fn comparison_plan(&self, selected: &SimdSelection) -> Result<Plan, Refusal> {
        let (_, input, result_bits, count) = selected.comparison_lanes(self.context.ledger)?;
        let operator = selected.operation;
        if count == 16
            && result_bits == 8
            && (operator == SimdOperation::Eq && matches!(input, Primitive::I8 | Primitive::U8)
                || matches!(operator, SimdOperation::Gt | SimdOperation::Lt)
                    && input == Primitive::I8)
        {
            return Ok(Plan::Vector);
        }
        let ordered = input.is_float() || input.integer().is_some_and(|(signed, _)| signed);
        let predicate = operator
            .comparison()
            .and_then(|operator| crate::lower::arithmetic::comparison(operator, ordered))
            .ok_or("source SIMD comparison lost its predicate")?;
        ScalarLanes::comparison_plan(count, input, result_bits, predicate)
    }
    fn bitmask_plan(&self, selected: &SimdSelection) -> Result<Plan, Refusal> {
        let output = selected.output;
        let (_, bits, count) = selected.integer_lanes(self.context.ledger)?;
        let carrier = bitmask_carrier(self.context.types, output, count, false)?.ok_or(BITMASK)?;
        if count == 16 && bits == 8 && output == TypeId::primitive(Primitive::U16) {
            return Ok(Plan::Vector);
        }
        Ok(Plan::Mask(Mask {
            lanes: count,
            stride: u64::from(bits / 8),
            array: matches!(carrier, BitmaskCarrier::Bytes),
        }))
    }
    fn shuffle_plan(&self, selected: &SimdSelection) -> Result<Plan, Refusal> {
        let (element, inputs, outputs) = selected.shuffle_lanes(self.context.ledger)?;
        let bits = self.lane_bits(element)?;
        Ok(Plan::Copy {
            bytes: u64::from(bits / 8),
            inputs,
            outputs,
        })
    }

    fn lane_bits(&self, element: TypeId) -> Result<u16, Refusal> {
        Ok(match self.context.types.kind(element) {
            Some(Kind::Primitive(Primitive::F16)) => 16,
            Some(Kind::Primitive(Primitive::F32)) => 32,
            Some(Kind::Primitive(Primitive::F64)) => 64,
            Some(Kind::Primitive(Primitive::F128)) => 128,
            Some(Kind::Primitive(primitive)) => primitive.integer().ok_or(Refusal::Fenced)?.1,
            _ => return Err(Refusal::Fenced),
        })
    }
    fn address_plan(&self, selected: &SimdSelection) -> Result<Plan, Refusal> {
        Ok(match selected.operation {
            SimdOperation::MaskedMemory(operation) => {
                Plan::Memory(selected.masked_memory_lanes(self.context.ledger, operation)?)
            }
            SimdOperation::Addresses(operation) => {
                Plan::Addresses(selected.address_lanes(self.context.ledger, operation)?)
            }
            _ => return Err("SIMD address plan received a different operation".into()),
        })
    }

    fn lanes_operation(
        &mut self,
        selected: &SimdSelection,
        plan: Plan,
        [first, second, third]: [ir::ValueId; 3],
    ) -> Result<Selected, &'static str> {
        let output = selected.output;
        match (selected.operation, plan) {
            (_, Plan::Indexed { lane, count }) => {
                self.indexed_lane(selected, [first, second, third], lane, count)
            }
            (operation, Plan::Scalar(lanes)) => {
                self.scalar_lanes(operation, output, &lanes, [first, second, third])
            }
            (SimdOperation::Cast { saturating }, Plan::Conversion(conversion)) => {
                self.convert_lanes(output, conversion, first, saturating)
            }
            (SimdOperation::MaskedMemory(operation), Plan::Memory(memory)) => self
                .masked_lane_memory(
                    memory,
                    operation.operands([first, second, third]),
                    operation.stores(),
                ),
            (SimdOperation::Addresses(operation), Plan::Addresses(lanes)) => {
                self.vector_addresses(lanes, output, [first, second], operation)
            }
            (_, Plan::Pairs(lanes, operation)) => {
                self.scalar_lane_pairs(operation, output, &lanes, [first, second])
            }
            (_, Plan::Select(lanes)) => {
                self.scalar_lane_select(output, &lanes, [first, second, third])
            }
            (_, Plan::PackedSelect(lanes, carrier)) => {
                self.scalar_bit_select(output, &lanes, carrier, [first, second, third])
            }
            (SimdOperation::Select, Plan::Vector) => {
                self.vector_select(output, [first, second, third])
            }
            (SimdOperation::Splat, _) => {
                let lane = self.value(first)?.runtime()?;
                let wide = self.builder.convert(Convert::Zext, Type::I32, lane)?;
                let copies = self.builder.integer(Type::I32, 0x0101_0101)?;
                let word = self.builder.binary(Binary::Mul, wide, copies)?;
                let low = self.builder.vector(Vector::FromI32, word, None, 0)?;
                let all = self.builder.vector(Vector::Pshufd, low, None, 0)?;
                self.vector_result(all, output)
            }
            (
                SimdOperation::Shuffle,
                Plan::Copy {
                    bytes,
                    inputs,
                    outputs,
                },
            ) => self.shuffle(first, second, third, (bytes, inputs, outputs), output),
            (SimdOperation::Bitmask, Plan::Mask(mask)) => self.bitmask_scalar(first, output, mask),
            (SimdOperation::Bitmask, Plan::Vector) => {
                let mask = self.vector_input(first, Vector::Pmovmskb, None)?;
                let ty = self.context.representation(output)?.result();
                self.builder
                    .convert(Convert::Trunc, ty, mask)
                    .map(Selected::Runtime)
            }
            (SimdOperation::Reduce { all }, Plan::Vector) => {
                // rustc 1.98.0 reads each lane's sign bit.
                let mask = self.vector_input(first, Vector::Pmovmskb, None)?;
                let (predicate, bits) = if all {
                    (Predicate::Eq, 0xffff)
                } else {
                    (Predicate::Ne, 0)
                };
                let limit = self.builder.integer(Type::I32, bits)?;
                let result = self.builder.compare(predicate, mask, limit)?;
                let ty = self.context.representation(output)?.result();
                self.builder
                    .convert(Convert::Trunc, ty, result)
                    .map(Selected::Runtime)
            }
            (operation, _) => {
                let (op, swapped) = match operation {
                    SimdOperation::Eq => (Vector::Pcmpeqb, false),
                    SimdOperation::Gt => (Vector::Pcmpgtb, false),
                    SimdOperation::Lt => (Vector::Pcmpgtb, true),
                    SimdOperation::And => (Vector::Pand, false),
                    SimdOperation::Or => (Vector::Por, false),
                    _ => return Err("source SIMD intrinsic lost its planned operation"),
                };
                let (left, right) = if swapped {
                    (second, first)
                } else {
                    (first, second)
                };
                let right = self.vector_operand(right)?;
                let result = self.vector_input(left, op, Some(right))?;
                self.vector_result(result, output)
            }
        }
    }
    fn bitmask_scalar(
        &mut self,
        id: ir::ValueId,
        output: TypeId,
        mask: Mask,
    ) -> Result<Selected, &'static str> {
        let input = self.input_type(id)?;
        if self.context.layout(input)?.size < mask.lanes * mask.stride {
            return Err("source SIMD mask lanes exceed their native storage");
        }
        let source = self.vector_address(id)?;
        if !mask.array {
            let carrier = self.context.representation(output)?.result();
            return self
                .mask_bits(source, mask.stride, 0..mask.lanes, carrier)
                .map(Selected::Runtime);
        }
        let destination = self
            .allocate(output)?
            .ok_or("source SIMD bitmask has no byte array result storage")?;
        if mask.lanes > mask_lanes::UNROLL_LIMIT {
            self.pack_mask_loop(source, destination, mask)?;
            return Ok(Selected::Object(destination));
        }
        for byte in 0..mask.lanes.div_ceil(8) {
            let first = byte * 8;
            let end = (first + 8).min(mask.lanes);
            let bits = self.mask_bits(source, mask.stride, first..end, Type::U8)?;
            let target = self.offset(destination, byte)?;
            self.builder.store(bits, target.operand)?;
        }
        Ok(Selected::Object(destination))
    }

    fn pack_mask_loop(
        &mut self,
        source: Address,
        destination: Address,
        mask: Mask,
    ) -> Result<(), &'static str> {
        let complete_bytes = mask.lanes / 8;
        let base = source.pointer(&mut self.builder)?;
        let target = destination.pointer(&mut self.builder)?;
        let chunk = self
            .builder
            .integer(Type::I64, u128::from(mask.stride * 8))?;
        self.loop_lanes(complete_bytes, |lower, byte| {
            let offset = lower.builder.binary(Binary::Mul, byte, chunk)?;
            let start = lower.builder.index(Type::U8, base, offset)?;
            let chunk = Address {
                operand: start.operand,
                align: 1,
            };
            let bits = lower.mask_bits(chunk, mask.stride, 0..8, Type::U8)?;
            let address = lower.builder.index(Type::U8, target, byte)?;
            lower.builder.store(bits, address.operand)
        })?;
        let first = complete_bytes * 8;
        if first < mask.lanes {
            let bits = self.mask_bits(source, mask.stride, first..mask.lanes, Type::U8)?;
            let address = self.offset(destination, complete_bytes)?;
            self.builder.store(bits, address.operand)?;
        }
        Ok(())
    }

    fn mask_bits(
        &mut self,
        source: Address,
        stride: u64,
        lanes: std::ops::Range<u64>,
        carrier: Type,
    ) -> Result<Value, &'static str> {
        let mut result = self.builder.integer(carrier, 0)?;
        let one = self.builder.integer(Type::U8, 1)?;
        for (index, lane) in (0_u64..).zip(lanes) {
            // Valid mask lanes are either all zeroes or all ones. On this
            // little-endian target their first byte supplies the low bit.
            let address = self.offset(source, lane * stride)?;
            let loaded = self.builder.load(Type::U8, address.operand)?;
            let bit = self.builder.binary(Binary::And, loaded, one)?;
            let bit = if carrier == Type::U8 {
                bit
            } else {
                self.builder.convert(Convert::Zext, carrier, bit)?
            };
            let distance = self.builder.integer(carrier, u128::from(index))?;
            let positioned = self.builder.binary(Binary::Shl, bit, distance)?;
            result = self.builder.binary(Binary::Or, result, positioned)?;
        }
        Ok(result)
    }

    fn vector_address(&mut self, id: ir::ValueId) -> Result<Address, &'static str> {
        match self.value(id)? {
            Selected::Object(address) => Ok(address),
            _ => Err("source SIMD operand has no vector object"),
        }
    }
    fn vector_operand(&mut self, id: ir::ValueId) -> Result<Value, &'static str> {
        let address = self.vector_address(id)?;
        self.builder.load(Type::V128, address.operand)
    }
    fn vector_input(
        &mut self,
        id: ir::ValueId,
        op: Vector,
        right: Option<Value>,
    ) -> Result<Value, &'static str> {
        let left = self.vector_operand(id)?;
        self.builder.vector(op, left, right, 0)
    }
    fn vector_result(&mut self, value: Value, ty: TypeId) -> Result<Selected, &'static str> {
        let destination = self
            .allocate(ty)?
            .ok_or("source SIMD result has no vector object")?;
        self.builder.store(value, destination.operand)?;
        Ok(Selected::Object(destination))
    }

    fn vector_select(
        &mut self,
        output: TypeId,
        [mask, yes, no]: [ir::ValueId; 3],
    ) -> Result<Selected, &'static str> {
        let mask = self.vector_operand(mask)?;
        let yes = self.vector_operand(yes)?;
        let no = self.vector_operand(no)?;
        let zero = self.builder.integer(Type::I32, 0)?;
        let zero = self.builder.vector(Vector::FromI32, zero, None, 0)?;
        let inverse = self.builder.vector(Vector::Pcmpeqb, mask, Some(zero), 0)?;
        let yes = self.builder.vector(Vector::Pand, yes, Some(mask), 0)?;
        let no = self.builder.vector(Vector::Pand, no, Some(inverse), 0)?;
        let value = self.builder.vector(Vector::Por, yes, Some(no), 0)?;
        self.vector_result(value, output)
    }
    /// Output lane `i` is lane `index[i]` of the two inputs placed end to
    /// end; the indices are the constant rustc requires.
    fn shuffle(
        &mut self,
        first: ir::ValueId,
        second: ir::ValueId,
        index: ir::ValueId,
        (bytes, inputs, outputs): (u64, u64, u64),
        ty: TypeId,
    ) -> Result<Selected, &'static str> {
        let indices = self.shuffle_indices(index, outputs)?;
        if indices.iter().any(|&lane| u64::from(lane) >= 2 * inputs) {
            return Err(SHUFFLE_BOUND);
        }
        let sources = [self.vector_address(first)?, self.vector_address(second)?];
        let destination = self
            .allocate(ty)?
            .ok_or("source simd_shuffle result has no vector object")?;
        let lane_type = match bytes {
            1 => Type::U8,
            2 => Type::U16,
            4 => Type::U32,
            8 => Type::I64,
            16 => Type::I128,
            _ => return Err("source simd_shuffle lane width has no bitwise copy carrier"),
        };
        for (position, lane) in (0_u64..).zip(indices) {
            let lane = u64::from(lane);
            let (source, lane) = if lane < inputs {
                (sources[0], lane)
            } else {
                (sources[1], lane - inputs)
            };
            let from = self.offset(source, lane * bytes)?;
            let value = self.builder.load(lane_type, from.operand)?;
            let to = self.offset(destination, position * bytes)?;
            self.builder.store(value, to.operand)?;
        }
        Ok(Selected::Object(destination))
    }
    /// The evaluated constant index vector of a shuffle.
    fn shuffle_indices(&self, index: ir::ValueId, count: u64) -> Result<Vec<u32>, &'static str> {
        let constants = self.context.constants;
        let constant = self.index_constant(index, SHUFFLE_CONSTANT)?;
        let array = constants.field(constant, 0)?;
        let mut indices = Vec::new();
        indices
            .try_reserve_exact(usize::try_from(count).map_err(|_| "shuffle index count overflow")?)
            .map_err(|_| "shuffle index allocation failed")?;
        for lane in 0..count {
            let View::Scalar(Scalar::Integer(bits)) =
                constants.view(constants.field(array, lane)?)?
            else {
                return Err("source simd_shuffle index lane is not an integer");
            };
            indices.push(u32::try_from(bits).map_err(|_| SHUFFLE_BOUND)?);
        }
        Ok(indices)
    }
}

impl Lower<'_, '_, '_> {
    fn convert_lanes(
        &mut self,
        output: TypeId,
        conversion: LaneConversion,
        input: ir::ValueId,
        saturating: bool,
    ) -> Result<Selected, &'static str> {
        let input_type = self.input_type(input)?;
        let source_type = TypeId::primitive(conversion.source);
        let target_type = TypeId::primitive(conversion.target);
        let source_native = self.context.representation(source_type)?.result();
        let target_native = self.context.representation(target_type)?.result();
        let source_bytes = u64::from(source_native.bits() / 8);
        let target_bytes = u64::from(target_native.bits() / 8);
        let lane_extent = |bytes| {
            conversion
                .count
                .checked_mul(bytes)
                .ok_or("SIMD cast lane extent overflows")
        };
        self.require_lane_storage(input_type, lane_extent(source_bytes)?)?;
        self.require_lane_storage(output, lane_extent(target_bytes)?)?;
        let source = self.vector_address(input)?;
        let destination = self
            .allocate(output)?
            .ok_or("SIMD cast has no result storage")?;
        if conversion.count > mask_lanes::UNROLL_LIMIT {
            let base = source.pointer(&mut self.builder)?;
            let target = destination.pointer(&mut self.builder)?;
            self.loop_lanes(conversion.count, |lower, index| {
                let from = lower.builder.index(source_native, base, index)?;
                let to = lower.builder.index(target_native, target, index)?;
                let value = lower.builder.load(source_native, from.operand)?;
                let value = lower.convert_lane(conversion, value, target_native, saturating)?;
                lower.builder.store(value, to.operand)
            })?;
            return Ok(Selected::Object(destination));
        }
        for lane in 0..conversion.count {
            let from = self.offset(source, lane * source_bytes)?;
            let to = self.offset(destination, lane * target_bytes)?;
            let value = self.builder.load(source_native, from.operand)?;
            let value = self.convert_lane(conversion, value, target_native, saturating)?;
            self.builder.store(value, to.operand)?;
        }
        Ok(Selected::Object(destination))
    }

    fn convert_lane(
        &mut self,
        conversion: LaneConversion,
        value: Value,
        target_native: Type,
        saturating: bool,
    ) -> Result<Value, &'static str> {
        if !saturating && conversion.kind == Cast::FloatToInteger {
            let signed = conversion
                .target
                .integer()
                .is_some_and(|(signed, _)| signed);
            let operation = if signed {
                Convert::Fptosi
            } else {
                Convert::Fptoui
            };
            return self.builder.convert(operation, target_native, value);
        }
        crate::lower::casts::cast(
            &mut self.builder,
            conversion.kind,
            conversion.source,
            conversion.target,
            value,
            target_native,
        )
    }
}
