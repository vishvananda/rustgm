//! Instruction-width slices preserve SSE4.1 lane, immediate and flag semantics.
use super::{
    Address, FloatingLanes, Lower, Primitive, Selected, SimdShape, Type, TypeId, Value, ir,
};
use crate::{
    lowir::vocabulary::{Binary, Vector},
    support::llvm_symbols::FloatingImmediate,
};

impl Lower<'_, '_, '_> {
    pub(super) fn floating_immediate_call(
        &mut self,
        lanes: FloatingLanes,
        kind: FloatingImmediate,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        use FloatingImmediate::{Dot, Insert, Round};
        let (instruction, imm_primitive) = match (kind, lanes.doubles, lanes.scalar) {
            (Dot, false, false) => (
                Vector::Dpps,
                if lanes.wide {
                    Primitive::I8
                } else {
                    Primitive::U8
                },
            ),
            (Dot, true, false) => (Vector::Dppd, Primitive::U8),
            (Insert, false, false) => (Vector::Insertps, Primitive::U8),
            (Round, false, false) => (Vector::Roundps, Primitive::I32),
            (Round, true, false) => (Vector::Roundpd, Primitive::I32),
            (Round, false, true) => (Vector::Roundss, Primitive::I32),
            (Round, true, true) => (Vector::Roundsd, Primitive::I32),
            _ => return Err("LLVM SSE4.1 operation has an invalid declared shape"),
        };
        let (Some((&imm_ty, operands)), Some((&imm, values))) =
            (parameters.split_last(), inputs.split_last())
        else {
            return Err("LLVM SSE4.1 operation lost its checked immediate");
        };
        let (left, right) = match (instruction.shape().takes_right(), values) {
            (false, &[left]) => (left, None),
            (true, &[left, right]) => (left, Some(right)),
            _ => return Err("LLVM SSE4.1 operation changed its vector arity"),
        };
        if operands.len() != values.len()
            || operands.iter().any(|&ty| ty != result)
            || imm_ty != TypeId::primitive(imm_primitive)
            || !self.matches_floating_lanes(lanes, result)?
        {
            return Err("LLVM SSE4.1 operation differs from its actual signature");
        }
        let immediate = self
            .x86_immediate_byte(imm)?
            .filter(|&value| kind != Round || value < 16)
            .ok_or("LLVM SSE4.1 operation requires an immediate in its declared range")?;
        let left = self.vector_address(left)?;
        let right = right.map(|value| self.vector_address(value)).transpose()?;
        let destination = self
            .allocate(result)?
            .ok_or("SSE4.1 operation lost its result")?;
        // The 256-bit rounding and dot-product operations give each half its own
        // 128-bit computation and the same immediate. The pinned backend's
        // checked SSE4.1 operations preserve that contract on both halves.
        let bytes = if lanes.wide { 32 } else { 16 };
        for part in (0..bytes).step_by(16) {
            let lhs = self.packed_part(left, part)?;
            let rhs = right
                .map(|address| self.packed_part(address, part))
                .transpose()?;
            let result = self.builder.vector(instruction, lhs, rhs, immediate)?;
            let address = destination.offset(&mut self.builder, part)?;
            self.builder.store(result, address.operand)?;
        }
        Ok(Selected::Object(destination))
    }

    pub(super) fn minimum_word_position(
        &mut self,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (&[parameter], &[input]) = (parameters, inputs) else {
            return Err("LLVM minimum word position requires one checked vector");
        };
        let expected = SimdShape::Ready {
            lane: TypeId::primitive(Primitive::U16),
            count: 8,
        };
        if parameter != result
            || self
                .context
                .aggregates
                .simd_shape(self.context.types, result)?
                != expected
        {
            return Err("LLVM minimum word position requires its unsigned word lanes");
        }
        let value = self.vector_input(input, Vector::Phminposuw, None)?;
        self.vector_result(value, result)
    }

    pub(super) fn packed_test_call(
        &mut self,
        wide: bool,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (&[left_ty, right_ty], &[left, right]) = (parameters, inputs) else {
            return Err("LLVM packed test needs its two checked vectors");
        };
        let expected = SimdShape::Ready {
            lane: TypeId::primitive(Primitive::I64),
            count: if wide { 4 } else { 2 },
        };
        if left_ty != right_ty
            || result != TypeId::primitive(Primitive::I32)
            || self
                .context
                .aggregates
                .simd_shape(self.context.types, left_ty)?
                != expected
        {
            return Err("LLVM packed test differs from its actual signature");
        }
        let left = self.vector_address(left)?;
        let right = self.vector_address(right)?;
        let low = [self.packed_part(left, 0)?, self.packed_part(right, 0)?];
        if !wide {
            let value = self
                .builder
                .vector(Vector::Ptestnzc, low[0], Some(low[1]), 0)?;
            return Ok(Selected::Runtime(value));
        }
        let high = [self.packed_part(left, 16)?, self.packed_part(right, 16)?];
        // Each flag is true across 256 bits exactly when both halves set it.
        // Combine ZF and CF before testing that neither flag is set.
        let zero = self.test_both_parts(Vector::Ptestz, low, high)?;
        let carry = self.test_both_parts(Vector::Ptestc, low, high)?;
        let either = self.builder.binary(Binary::Or, zero, carry)?;
        let one = self.builder.integer(Type::I32, 1)?;
        self.builder
            .binary(Binary::Xor, either, one)
            .map(Selected::Runtime)
    }

    fn packed_part(&mut self, address: Address, offset: u64) -> Result<Value, &'static str> {
        let address = address.offset(&mut self.builder, offset)?;
        self.builder.load(Type::V128, address.operand)
    }

    fn test_both_parts(
        &mut self,
        instruction: Vector,
        [low, low_mask]: [Value; 2],
        [high, high_mask]: [Value; 2],
    ) -> Result<Value, &'static str> {
        let low = self.builder.vector(instruction, low, Some(low_mask), 0)?;
        let high = self.builder.vector(instruction, high, Some(high_mask), 0)?;
        self.builder.binary(Binary::And, low, high)
    }
}
