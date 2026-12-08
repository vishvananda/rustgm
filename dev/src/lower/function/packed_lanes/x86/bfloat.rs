//! BF16 operations separate physical vector widths from the packed result lanes.
use super::{Convert, Lower, Primitive, Selected, Type, TypeId, ir, vector_register};
use crate::{
    lowir::asm::{self, FixedRegister, Memory, Output, Registers},
    sema::target_features,
    support::llvm_symbols::{Bfloat, BfloatKind, VectorWidth},
};

use super::rounded_conversions::shape;

struct Encoding {
    to: VectorWidth,
    kind: BfloatKind,
    masked: bool,
}

impl Encoding {
    const fn new(op: Bfloat) -> Self {
        let (to, masked) = match (op.kind, op.width) {
            (BfloatKind::ConvertSingle, VectorWidth::Xmm) => (VectorWidth::Xmm, true),
            (BfloatKind::ConvertSingle, VectorWidth::Ymm) => (VectorWidth::Xmm, false),
            (BfloatKind::ConvertSingle, VectorWidth::Zmm) => (VectorWidth::Ymm, false),
            _ => (op.width, false),
        };
        Self {
            to,
            kind: op.kind,
            masked,
        }
    }

    fn check_shapes(
        &self,
        lower: &Lower<'_, '_, '_>,
        from: VectorWidth,
        params: &[TypeId],
        result: TypeId,
    ) -> Result<(), &'static str> {
        let source_bits = vector_register(from).1;
        let target_bits = vector_register(self.to).1;
        let single = shape(Primitive::F32, source_bits / 32);
        let packed = shape(Primitive::I16, source_bits / 16);
        let converted = shape(Primitive::I16, target_bits / 16);
        let result_shape = match self.kind {
            BfloatKind::ConvertPair => {
                compare_shapes(lower, params, &[single, single])?;
                converted
            }
            BfloatKind::Dot => {
                compare_shapes(lower, params, &[single, packed, packed])?;
                single
            }
            BfloatKind::ConvertSingle if self.masked => {
                let &[source, merge, mask] = params else {
                    return Err("LLVM masked BF16 conversion needs its passthrough and mask");
                };
                if mask != TypeId::primitive(Primitive::U8) || merge != result {
                    return Err("LLVM masked BF16 conversion changed its mask or passthrough type");
                }
                compare_shapes(lower, &[source], &[single])?;
                converted
            }
            BfloatKind::ConvertSingle => {
                compare_shapes(lower, params, &[single])?;
                converted
            }
        };
        compare_shapes(lower, &[result], &[result_shape])
    }
}

fn compare_shapes(
    lower: &Lower<'_, '_, '_>,
    actual: &[TypeId],
    expected: &[crate::types::aggregate::SimdShape],
) -> Result<(), &'static str> {
    if actual.len() != expected.len() {
        return Err("LLVM BF16 call changed its operand inventory");
    }
    for (&ty, &shape) in actual.iter().zip(expected) {
        if lower
            .context
            .aggregates
            .simd_shape(lower.context.types, ty)?
            != shape
        {
            return Err("LLVM BF16 call changed its actual vector signature");
        }
    }
    Ok(())
}

impl Lower<'_, '_, '_> {
    pub(super) fn bfloat(
        &mut self,
        op: Bfloat,
        params: &[TypeId],
        values: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let ir::Owner::Function { definition, .. } = self.body.owner else {
            return Err("LLVM BF16 call needs its actual feature-bearing function");
        };
        let enabled =
            |feature| target_features::enabled_in_body(self.context.ledger, definition, feature);
        if !enabled("avx512bf16")? || (op.width != VectorWidth::Zmm && !enabled("avx512vl")?) {
            return Err("LLVM BF16 call needs its configured AVX-512 BF16 feature and width");
        }
        let encoding = Encoding::new(op);
        encoding.check_shapes(self, op.width, params, result)?;
        let assembly = emit(self.context.output.assembly()?, op.width, &encoding)?;
        let output = self
            .allocate(result)?
            .ok_or("LLVM BF16 call has no result storage")?;
        let target = self.pointer(output)?;
        let vector = |this: &mut Self, value| {
            let address = this.vector_address(value)?;
            this.pointer(address)
        };
        match (op.kind, encoding.masked, values) {
            (BfloatKind::ConvertPair, _, &[left, right]) => {
                let left = vector(self, left)?;
                let right = vector(self, right)?;
                self.builder.asm(assembly, &[target, left, right])?;
            }
            (BfloatKind::Dot, _, &[sum, left, right]) => {
                let sum = vector(self, sum)?;
                let left = vector(self, left)?;
                let right = vector(self, right)?;
                self.builder.asm(assembly, &[sum, target, left, right])?;
            }
            (BfloatKind::ConvertSingle, false, &[source]) => {
                let source = vector(self, source)?;
                self.builder.asm(assembly, &[target, source])?;
            }
            (BfloatKind::ConvertSingle, true, &[source, merge, mask]) => {
                let mask = self.value(mask)?.runtime()?;
                let mask = self.builder.convert(Convert::Zext, Type::U16, mask)?;
                let merge = vector(self, merge)?;
                let source = vector(self, source)?;
                self.builder.asm(assembly, &[mask, merge, target, source])?;
            }
            _ => return Err("LLVM BF16 call lost an evaluated operand"),
        }
        Ok(Selected::Object(output))
    }
}

fn emit(
    mut draft: asm::Draft<'_>,
    from: VectorWidth,
    encoding: &Encoding,
) -> Result<asm::AssemblyId, &'static str> {
    if encoding.masked {
        draft.bind(
            asm::Kind::Mask(Type::U16),
            Registers::Fixed(FixedRegister::Mask(1)),
            true,
            Output::None,
            false,
        )?;
    }
    let register = vector_register(from).0;
    draft.bind(
        vector_register(encoding.to).0,
        Registers::Fixed(FixedRegister::Vector(0)),
        encoding.masked || encoding.kind == BfloatKind::Dot,
        Output::Snapshot,
        false,
    )?;
    draft.bind(
        register,
        Registers::Fixed(FixedRegister::Vector(1)),
        true,
        Output::None,
        false,
    )?;
    let (mode, op, rm) = match encoding.kind {
        BfloatKind::ConvertSingle => (0x7e, 0x72, 0xc1),
        BfloatKind::ConvertPair => (0x77, 0x72, 0xc2),
        BfloatKind::Dot => (0x76, 0x52, 0xc2),
    };
    if encoding.kind != BfloatKind::ConvertSingle {
        draft.bind(
            register,
            Registers::Fixed(FixedRegister::Vector(2)),
            true,
            Output::None,
            false,
        )?;
    }
    let length = match from {
        VectorWidth::Xmm => 0x08,
        VectorWidth::Ymm => 0x28,
        VectorWidth::Zmm => 0x48,
    } | u8::from(encoding.masked);
    // The frontend selected the exact BF16 operation. CPPGM's assembler does
    // not recognize these mnemonics, so use their fixed-register EVEX encoding.
    draft.text(&format!(
        ".byte 0x62, 0xf2, {mode:#04x}, {length:#04x}, {op:#04x}, {rm:#04x}"
    ))?;
    draft.finish_memory(asm::DUPLICABLE, 0, 0, false, Memory::None)
}
