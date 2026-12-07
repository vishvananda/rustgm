//! VNNI dot products preserve both operand signs and the accumulator width.
use super::{Lower, Primitive, Selected, SimdShape, TypeId, ir};
use crate::{
    lowir::asm::{self, FixedRegister, Memory, Output, Registers},
    resolve::model::DefId,
    sema::target_features,
    support::llvm_symbols::{DotProduct, DotProductLanes, VectorWidth},
};

impl Lower<'_, '_, '_> {
    pub(super) fn x86_dot_product(
        &mut self,
        operation: DotProduct,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (&[sum, left, right], &[sum_value, left_value, right_value]) = (parameters, inputs)
        else {
            return Err("LLVM x86 dot product needs its accumulator and two checked vectors");
        };
        let (register, width) = super::vector_register(operation.width);
        let encoding = shape(operation.lanes);
        let [lhs, rhs] = encoding.lanes;
        if sum != result {
            return Err("LLVM x86 dot product changed its actual accumulator type");
        }
        for (ty, primitive) in [(sum, Primitive::I32), (left, lhs), (right, rhs)] {
            let (_, bits) = primitive.integer().ok_or("invalid x86 dot product lane")?;
            let expected = SimdShape::Ready {
                lane: TypeId::primitive(primitive),
                count: width / u64::from(bits),
            };
            if self.context.aggregates.simd_shape(self.context.types, ty)? != expected {
                return Err("LLVM x86 dot product differs from its actual vector signature");
            }
        }
        let ir::Owner::Function { definition, .. } = self.body.owner else {
            return Err("LLVM x86 dot product requires its actual feature-bearing function");
        };
        let evex = evex(
            self.context.ledger,
            definition,
            encoding.feature,
            operation.width,
        )?;
        let assembly = emit(
            self.context.output.assembly()?,
            operation,
            &encoding,
            register,
            evex,
        )?;
        let sum = self.vector_address(sum_value)?;
        let left = self.vector_address(left_value)?;
        let right = self.vector_address(right_value)?;
        let storage = self
            .allocate(result)?
            .ok_or("LLVM x86 dot product lost its result storage")?;
        let operands = [
            self.pointer(sum)?,
            self.pointer(storage)?,
            self.pointer(left)?,
            self.pointer(right)?,
        ];
        self.builder.asm(assembly, &operands)?;
        Ok(Selected::Object(storage))
    }
}

struct Encoding {
    lanes: [Primitive; 2],
    opcode: u8,
    prefix: u8,
    feature: &'static str,
}

const fn shape(lanes: DotProductLanes) -> Encoding {
    use DotProductLanes::{
        SignedBytes, SignedUnsignedBytes, SignedUnsignedWords, SignedWords, UnsignedBytes,
        UnsignedSignedBytes, UnsignedSignedWords, UnsignedWords,
    };
    use Primitive::{I8, I16, U8, U16};
    let (lanes, opcode, prefix, feature) = match lanes {
        UnsignedSignedBytes => ([U8, I8], 0x50, 1, "avxvnni"),
        SignedWords => ([I16, I16], 0x52, 1, "avxvnni"),
        SignedBytes => ([I8, I8], 0x50, 3, "avxvnniint8"),
        SignedUnsignedBytes => ([I8, U8], 0x50, 2, "avxvnniint8"),
        UnsignedBytes => ([U8, U8], 0x50, 0, "avxvnniint8"),
        SignedUnsignedWords => ([I16, U16], 0xd2, 2, "avxvnniint16"),
        UnsignedSignedWords => ([U16, I16], 0xd2, 1, "avxvnniint16"),
        UnsignedWords => ([U16, U16], 0xd2, 0, "avxvnniint16"),
    };
    Encoding {
        lanes,
        opcode,
        prefix,
        feature,
    }
}

fn evex(
    facts: &crate::sema::model::Declarations,
    definition: DefId,
    feature: &str,
    width: VectorWidth,
) -> Result<bool, &'static str> {
    let enabled = |feature| target_features::enabled_in_body(facts, definition, feature);
    if feature == "avxvnni"
        && enabled("avx512vnni")?
        && (width == VectorWidth::Zmm || enabled("avx512vl")?)
    {
        return Ok(true);
    }
    if width == VectorWidth::Zmm || !enabled(feature)? {
        return Err("LLVM x86 dot product requires its configured VNNI feature and width");
    }
    Ok(false)
}

fn emit(
    mut draft: asm::Draft<'_>,
    operation: DotProduct,
    encoding: &Encoding,
    register: asm::Kind,
    evex: bool,
) -> Result<asm::AssemblyId, &'static str> {
    for (index, output) in [Output::Snapshot, Output::None, Output::None]
        .into_iter()
        .enumerate()
    {
        let index = u8::try_from(index).map_err(|_| "invalid dot product register index")?;
        draft.bind(
            register,
            Registers::Fixed(FixedRegister::Vector(index)),
            true,
            output,
            false,
        )?;
    }
    let opcode = encoding.opcode + u8::from(operation.saturating);
    // CPPGM lacks these mnemonics. Use vector 0 as the accumulator and vectors 1 and 2 as inputs.
    if evex {
        let length = match operation.width {
            VectorWidth::Xmm => 0x08,
            VectorWidth::Ymm => 0x28,
            VectorWidth::Zmm => 0x48,
        };
        draft.text(&format!(
            ".byte 0x62, 0xf2, 0x75, {length:#04x}, {opcode:#04x}, 0xc2"
        ))?;
    } else {
        let length = u8::from(operation.width == VectorWidth::Ymm) << 2;
        let flags = 0x70 | encoding.prefix | length;
        draft.text(&format!(
            ".byte 0xc4, 0xe2, {flags:#04x}, {opcode:#04x}, 0xc2"
        ))?;
    }
    draft.finish_memory(asm::DUPLICABLE, 0, 0, false, Memory::None)
}
