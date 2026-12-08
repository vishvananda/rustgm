//! Direct LLVM x86 calls retain their target-specific operand contracts.
mod bfloat;
mod bit_manipulation;
mod carry;
mod comi;
mod compaction;
mod crc32;
mod crypto;
mod dot_product;
mod evex_integer;
mod extrema;
mod floating_tests;
mod fp_arithmetic;
mod fp_cast;
mod fp_fixup;
mod fp_fused;
mod fp_transform;
mod galois;
mod gpr_conversion;
mod hash_rounds;
mod immediate_comparisons;
mod mxcsr_scalar;
mod narrowing;
mod opmask_results;
mod packed_conversions;
mod packed_integers;
mod packed_to_integer;
mod pcmpstr;
mod predicate_masks;
mod prefetch;
mod processor;
mod rounded_conversions;
mod shifts;
mod shuffles;
mod sliding_sad;
mod sse41_operations;
mod ternary_logic;
mod two_table_permute;
mod vector_memory;
mod vsib;
mod xcr;
use super::{Address, LaneIndex, Lower, Primitive, Selected, Type, TypeId, Value, ir};
use crate::{
    lex::token::Punctuation,
    lowir::{
        asm,
        program::Terminator,
        vocabulary::{Binary, Convert, Predicate},
    },
    resolve::model::DefId,
    sema::model::Cast,
    support::{
        linkage::{Linkage, Naming},
        llvm_symbols::{FloatingLanes, Gather, GatherLane, Operation, PackedLane, VectorWidth},
    },
    types::{Kind, aggregate::SimdShape, callable::Convention, instance::Instance},
};

const fn vector_register(width: VectorWidth) -> (asm::Kind, u64) {
    match width {
        VectorWidth::Xmm => (asm::Kind::Vector, 128),
        VectorWidth::Ymm => (asm::Kind::WideVector(asm::Wide::Ymm), 256),
        VectorWidth::Zmm => (asm::Kind::WideVector(asm::Wide::Zmm), 512),
    }
}

const fn packed_lane(lane: PackedLane) -> (Primitive, u64) {
    match lane {
        PackedLane::Byte => (Primitive::I8, 8),
        PackedLane::Word => (Primitive::I16, 16),
        PackedLane::Doubleword => (Primitive::I32, 32),
        PackedLane::Quadword => (Primitive::I64, 64),
        PackedLane::Single => (Primitive::F32, 32),
        PackedLane::Double => (Primitive::F64, 64),
    }
}

fn mxcsr_conversion(assembly: asm::Draft<'_>) -> Result<asm::AssemblyId, &'static str> {
    assembly.finish_memory(
        asm::SIDE_EFFECT,
        asm::MXCSR_CONTROL,
        asm::MXCSR_STATUS,
        false,
        asm::Memory::None,
    )
}

impl Lower<'_, '_, '_> {
    pub(in crate::lower::function) fn x86_intrinsic(
        &mut self,
        instance: Instance,
        signature: TypeId,
        arguments: ir::ValueList,
        result: TypeId,
    ) -> Result<Option<Selected>, &'static str> {
        let types = self.context.types;
        let Some(Kind::Function {
            bound_regions: 0,
            parameters,
            result: declared_result,
            unsafe_: true,
            convention: Convention::UNADJUSTED,
        }) = types.kind(signature)
        else {
            return Ok(None);
        };
        let Some(operation) = self.declared_x86_operation(instance, signature)? else {
            return Ok(None);
        };
        if declared_result != result {
            return Err("LLVM x86 call differs from its actual declaration signature");
        }
        let parameters = types
            .list(parameters)
            .ok_or("LLVM x86 call has invalid parameter types")?;
        let inputs = self
            .body
            .arguments
            .get(arguments.start as usize..arguments.end as usize)
            .ok_or("LLVM x86 call has invalid evaluated inputs")?;
        match operation {
            Operation::IntegerFloat(op) => {
                self.convert_integer_vector(op, parameters, inputs, result)
            }
            Operation::GprConversion(op) => self.gpr_conversion(op, parameters, inputs, result),
            Operation::FloatInteger(op) => {
                self.convert_float_vector(op, parameters, inputs, result)
            }
            Operation::FloatCast(op) => self.fp_cast(op, parameters, inputs, result),
            Operation::Bfloat(op) => self.bfloat(op, parameters, inputs, result),
            Operation::IntegerMask(op) => self.integer_mask(op, parameters, inputs, result),
            Operation::FloatTransform(op) => self.fp_transform(op, parameters, inputs, result),
            Operation::FloatFixup(op) => self.fp_fixup(op, parameters, inputs, result),
            Operation::RoundedMath(op) => self.fp_arithmetic(op, parameters, inputs, result),
            Operation::FusedMath(op) => self.fp_fused(op, parameters, inputs, result),
            Operation::ComplexHalf(op) => self.fp_complex(op, parameters, inputs, result),
            _ => return self.lower_x86_operation(operation, parameters, inputs, result),
        }
        .map(Some)
    }

    fn lower_x86_operation(
        &mut self,
        operation: Operation,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Option<Selected>, &'static str> {
        match operation {
            Operation::Avx2Gather(op) => self.avx2_gather_call(op, parameters, inputs, result),
            Operation::Avx512IndexedMemory(memory) => {
                self.indexed_memory(memory, parameters, inputs, result)
            }
            Operation::UnalignedIntegerLoad { wide } => {
                self.unaligned_integer_load(wide, parameters, inputs, result)
            }
            Operation::Crc32(width) => self.crc32(width, parameters, inputs, result),
            Operation::StringCompare(compare) => {
                self.packed_strings(compare, parameters, inputs, result)
            }
            Operation::Sse2MaskedStore => self.sse2_masked_store(parameters, inputs, result),
            Operation::CachePrefetch => self.prefetch(parameters, inputs, result),
            Operation::ReadXcr => self.read_xcr(parameters, inputs, result),
            Operation::ProcessorRead(operation) => {
                self.processor_read(operation, parameters, inputs, result)
            }
            Operation::BitManipulation { instruction, wide } => {
                self.bit_manipulation(instruction, wide, parameters, inputs, result)
            }
            Operation::Carry { subtract, wide } => {
                self.x86_carry(subtract, wide, parameters, inputs, result)
            }
            Operation::TwoTablePermute(operation) => {
                self.two_table_permute(operation, parameters, inputs, result)
            }
            Operation::MaskedCompaction(operation) => {
                self.masked_compaction(operation, parameters, inputs, result)
            }
            Operation::MaskedNarrowing(operation) => {
                self.masked_narrowing(operation, parameters, inputs, result)
            }
            Operation::DotProduct(operation) => {
                self.x86_dot_product(operation, parameters, inputs, result)
            }
            Operation::TernaryLogic { quadword, width } => {
                self.ternary_logic(quadword, width, parameters, inputs, result)
            }
            Operation::PackedCrypto(operation) => {
                self.packed_crypto(operation, parameters, inputs, result)
            }
            Operation::Galois(operation, width) => {
                self.galois((operation, width), parameters, inputs, result)
            }
            Operation::HashRounds(op) => self.hash_rounds(op, parameters, inputs, result),
            Operation::VectorMask(operation) => {
                self.vector_mask(operation, parameters, inputs, result)
            }
            Operation::ScalarMaskCompare(lanes) => {
                self.scalar_mask_compare(lanes, parameters, inputs, result)
            }
            Operation::FloatingCompare(compare) => {
                self.floating_compare_call(compare, parameters, inputs, result)
            }
            Operation::ScalarCompare(compare) => {
                self.scalar_status_compare(compare, parameters, inputs, result)
            }
            Operation::ScalarConversion(conversion) => {
                self.scalar_conversion(conversion, parameters, inputs, result)
            }
            Operation::PackedFloatToInteger { lanes, truncate } => {
                self.packed_float_to_integer(lanes, truncate, parameters, inputs, result)
            }
            Operation::FloatingApproximation { lanes, square_root } => {
                self.floating_approximation_call(lanes, square_root, parameters, inputs, result)
            }
            Operation::FloatingExtremum { lanes, maximum } => {
                self.floating_extremum_call(lanes, maximum, parameters, inputs, result)
            }
            Operation::FloatingImmediate { lanes, kind } => {
                self.floating_immediate_call(lanes, kind, parameters, inputs, result)
            }
            Operation::MinimumWordPosition => {
                self.minimum_word_position(parameters, inputs, result)
            }
            Operation::PackedTest { wide } => {
                self.packed_test_call(wide, parameters, inputs, result)
            }
            Operation::FloatingTest { lanes, condition } => {
                self.floating_test_call(lanes, condition, parameters, inputs, result)
            }
            Operation::EvexInteger(operation) => {
                self.evex_integer(operation, parameters, inputs, result)
            }
            Operation::PackedInteger(operation) => {
                self.packed_integer_call(operation, parameters, inputs, result)
            }
            Operation::PackedShuffle(shuffle) => {
                self.packed_shuffle_call(shuffle, parameters, inputs, result)
            }
            Operation::PackedShift(shift) => {
                self.packed_shift_call(shift, parameters, inputs, result)
            }
            Operation::SlidingSad { wide } => {
                self.sliding_sad_call(wide, parameters, inputs, result)
            }
            _ => return Ok(None),
        }
        .map(Some)
    }

    fn declared_x86_operation(
        &self,
        instance: Instance,
        signature: TypeId,
    ) -> Result<Option<Operation>, &'static str> {
        let Some(Kind::FunctionItem { item, .. }) = self.context.types.kind(instance.ty()) else {
            return Ok(None);
        };
        let Some(registry) = self.context.foreign else {
            return Ok(None);
        };
        let Some(function) = registry.function(DefId(item.0)) else {
            return Ok(None);
        };
        let (Linkage::Import, Naming::Exact(name)) = (function.linkage, function.naming) else {
            return Ok(None);
        };
        let Some(intrinsic) = registry.names().llvm(name) else {
            return Ok(None);
        };
        if !matches!(
            intrinsic.operation,
            Operation::Avx2Gather(_)
                | Operation::Avx512IndexedMemory(_)
                | Operation::UnalignedIntegerLoad { .. }
                | Operation::Crc32(_)
                | Operation::StringCompare(_)
                | Operation::Sse2MaskedStore
                | Operation::CachePrefetch
                | Operation::ReadXcr
                | Operation::ProcessorRead(_)
                | Operation::BitManipulation { .. }
                | Operation::Carry { .. }
                | Operation::PackedCrypto(_)
                | Operation::Galois(..)
                | Operation::HashRounds(_)
                | Operation::TwoTablePermute(_)
                | Operation::MaskedCompaction(_)
                | Operation::MaskedNarrowing(_)
                | Operation::DotProduct(_)
                | Operation::Bfloat(_)
                | Operation::TernaryLogic { .. }
                | Operation::FloatingCompare(_)
                | Operation::VectorMask(_)
                | Operation::ScalarMaskCompare(_)
                | Operation::IntegerMask(_)
                | Operation::IntegerFloat(_)
                | Operation::FloatInteger(_)
                | Operation::GprConversion(_)
                | Operation::FloatTransform(_)
                | Operation::FloatFixup(_)
                | Operation::FloatCast(_)
                | Operation::RoundedMath(_)
                | Operation::FusedMath(_)
                | Operation::ComplexHalf(_)
                | Operation::ScalarCompare(_)
                | Operation::ScalarConversion(_)
                | Operation::PackedFloatToInteger { .. }
                | Operation::FloatingApproximation { .. }
                | Operation::FloatingExtremum { .. }
                | Operation::FloatingImmediate { .. }
                | Operation::MinimumWordPosition
                | Operation::PackedTest { .. }
                | Operation::FloatingTest { .. }
                | Operation::EvexInteger(_)
                | Operation::PackedInteger(_)
                | Operation::PackedShuffle(_)
                | Operation::PackedShift(_)
                | Operation::SlidingSad { .. }
        ) {
            return Ok(None);
        }
        if function.signature != signature {
            return Err("LLVM x86 call differs from its actual declaration signature");
        }
        Ok(Some(intrinsic.operation))
    }

    fn matches_floating_lanes(
        &self,
        lanes: FloatingLanes,
        ty: TypeId,
    ) -> Result<bool, &'static str> {
        let (lane, count) = if lanes.doubles {
            (Primitive::F64, 2)
        } else {
            (Primitive::F32, 4)
        };
        let expected = SimdShape::Ready {
            lane: TypeId::primitive(lane),
            count: if lanes.wide { count * 2 } else { count },
        };
        Ok(self.context.aggregates.simd_shape(self.context.types, ty)? == expected)
    }

    fn packed_part(&mut self, address: Address, offset: u64) -> Result<Value, &'static str> {
        let address = address.offset(&mut self.builder, offset)?;
        self.builder.load(Type::V128, address.operand)
    }

    fn avx2_gather_call(
        &mut self,
        gather: Gather,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let types = self.context.types;
        let i8_type = TypeId::primitive(Primitive::I8);
        let &[source, base, offsets, mask, scale] = parameters else {
            return Err("LLVM AVX2 gather needs its five checked inputs");
        };
        if [source, mask] != [result; 2]
            || scale != i8_type
            || types.kind(base)
                != Some(Kind::Pointer {
                    mutable: false,
                    pointee: i8_type,
                })
            || self.context.aggregates.simd_shape(types, result)?
                != (SimdShape::Ready {
                    lane: TypeId::primitive(gather_primitive(gather.lane)),
                    count: u64::from(gather.lanes),
                })
            || self.context.aggregates.simd_shape(types, offsets)?
                != (SimdShape::Ready {
                    lane: TypeId::primitive(if gather.offset_bits == 32 {
                        Primitive::I32
                    } else {
                        Primitive::I64
                    }),
                    count: u64::from(gather.offsets),
                })
        {
            return Err("LLVM AVX2 gather differs from its actual vector signature");
        }
        let inputs = <[ir::ValueId; 5]>::try_from(inputs)
            .map_err(|_| "LLVM AVX2 gather omitted an evaluated input")?;
        self.avx2_gather(inputs, result, gather)
    }

    fn avx2_gather(
        &mut self,
        [source, base, offsets, mask, scale]: [ir::ValueId; 5],
        result: TypeId,
        gather: Gather,
    ) -> Result<Selected, &'static str> {
        let scale = self.avx2_gather_scale(scale)?;
        let scale = self.builder.integer(Type::I64, scale)?;
        let base = self.value(base)?.runtime()?;
        let source = self.vector_address(source)?;
        let offsets = self.vector_address(offsets)?;
        let masks = self.vector_address(mask)?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM AVX2 gather lost its result storage")?;
        self.write(Some(output), Selected::Object(source), result)?;
        // Use integer views to test sign bits and move floating payloads unchanged.
        let lane_type = match gather.lane {
            GatherLane::I32 | GatherLane::F32 => Type::I32,
            GatherLane::I64 | GatherLane::F64 => Type::I64,
        };
        let offset_type = if gather.offset_bits == 32 {
            Type::I32
        } else {
            Type::I64
        };
        let zero = self.builder.integer(lane_type, 0)?;
        let active_lanes = u64::from(gather.lanes.min(gather.offsets));
        // 128-bit gathers with two qword indices clear the upper dword lanes.
        for index in active_lanes..u64::from(gather.lanes) {
            let target = LaneIndex::Constant(index).address(self, output, lane_type)?;
            self.builder.store(zero, target)?;
        }
        self.for_each_lane(active_lanes, |lower, lane| {
            let mask = lane.address(lower, masks, lane_type)?;
            let mask = lower.builder.load(lane_type, mask)?;
            let enabled = lower.builder.compare(Predicate::Lt, mask, zero)?;
            let active = lower.builder.block()?;
            let next = lower.builder.block()?;
            lower.builder.terminate(Terminator::Branch {
                condition: enabled.operand,
                yes: active,
                no: next,
            })?;
            lower.builder.enter(active)?;
            let offset = lane.address(lower, offsets, offset_type)?;
            let offset = lower.builder.load(offset_type, offset)?;
            let gathered = lower.avx2_gather_lane(base, offset, scale, lane_type)?;
            let result = lane.address(lower, output, lane_type)?;
            lower.builder.store(gathered, result)?;
            lower.builder.terminate(Terminator::Jump(next))?;
            lower.builder.enter(next)
        })?;
        Ok(Selected::Object(output))
    }

    fn avx2_gather_lane(
        &mut self,
        base: Value,
        offset: Value,
        scale: Value,
        lane_type: Type,
    ) -> Result<Value, &'static str> {
        let offset = if offset.ty == Type::I32 {
            self.builder.convert(Convert::Sext, Type::I64, offset)?
        } else {
            offset
        };
        let offset = self.builder.binary(Binary::Mul, offset, scale)?;
        let address = self.builder.index(Type::U8, base, offset)?;
        self.builder.load(lane_type, address.operand)
    }

    fn avx2_gather_scale(&self, scale: ir::ValueId) -> Result<u128, &'static str> {
        match self.x86_immediate_byte(scale)? {
            Some(scale @ (1 | 2 | 4 | 8)) => Ok(u128::from(scale)),
            _ => Err("LLVM AVX2 gather requires an immediate scale of 1, 2, 4 or 8"),
        }
    }

    fn x86_immediate_byte(&self, mut input: ir::ValueId) -> Result<Option<u8>, &'static str> {
        let mut remaining = self.body.values.len();
        loop {
            if let Ok(Selected::Runtime(value)) = self.value(input)
                && let Some(bits) = self.builder.integer_bits(value)
            {
                return Ok(Some(bits.to_le_bytes()[0]));
            }
            let value = self
                .body
                .values
                .get(input.0 as usize)
                .ok_or("missing x86 immediate")?;
            input = match value.kind {
                // Every source integer cast retains its low byte.
                ir::Rvalue::Cast {
                    kind: Cast::IntegerToInteger,
                    operand,
                    ..
                } => operand,
                ir::Rvalue::Read(ir::Place::Local(id)) => {
                    let Some(initializer) = self.addresses.immediate_initializer(self.body, id)
                    else {
                        return Ok(None);
                    };
                    initializer
                }
                ir::Rvalue::Scalar(id) => {
                    return Ok(match self.body.scalars.get(id.0 as usize) {
                        Some(crate::sema::model::Scalar::Integer(bits)) => {
                            Some(bits.to_le_bytes()[0])
                        }
                        _ => None,
                    });
                }
                _ => return Ok(None),
            };
            remaining = remaining
                .checked_sub(1)
                .ok_or("x86 immediate provenance is cyclic")?;
        }
    }

    fn x86_i32_control(&self, input: ir::ValueId) -> Option<i32> {
        self.fold_i32_control(input, &mut 32)
    }

    fn fold_i32_control(&self, input: ir::ValueId, work: &mut u8) -> Option<i32> {
        *work = work.checked_sub(1)?;
        let value = self.value(input).ok()?.runtime().ok()?;
        if value.ty != Type::I32 {
            return None;
        }
        if let Some(bits) = self.builder.integer_bits(value) {
            let bits = u32::try_from(bits).ok()?;
            return Some(i32::from_ne_bytes(bits.to_ne_bytes()));
        }
        let ir::Rvalue::Binary {
            operator,
            left,
            right,
            ..
        } = self.body.values.get(input.0 as usize)?.kind
        else {
            return None;
        };
        let left = self.fold_i32_control(left, work)?;
        let right = self.fold_i32_control(right, work)?;
        match operator {
            Punctuation::And => Some(left & right),
            Punctuation::Or => Some(left | right),
            Punctuation::Caret => Some(left ^ right),
            Punctuation::ShiftLeft => left.checked_shl(u32::try_from(right).ok()?),
            Punctuation::ShiftRight => left.checked_shr(u32::try_from(right).ok()?),
            _ => None,
        }
    }
}

const fn gather_primitive(lane: GatherLane) -> Primitive {
    match lane {
        GatherLane::I32 => Primitive::I32,
        GatherLane::I64 => Primitive::I64,
        GatherLane::F32 => Primitive::F32,
        GatherLane::F64 => Primitive::F64,
    }
}
