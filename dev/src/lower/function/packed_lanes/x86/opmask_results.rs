//! Bind the exact mask outputs of a packed integer instruction.
use super::{Convert, Lower, Primitive, Selected, Type, TypeId, Value, ir, vector_register};
use crate::{
    lowir::asm::{self, FixedRegister, Memory, Output, Registers},
    sema::target_features,
    support::llvm_symbols::{IntegerMask, IntegerMaskKind, VectorWidth},
    types::Kind,
};

struct Encoding {
    lane: Primitive,
    result: Primitive,
    storage: Type,
    opcode: u8,
    mode: u8,
    feature: &'static str,
}

impl Encoding {
    const fn new(operation: IntegerMask) -> Self {
        match operation.kind {
            IntegerMaskKind::ShuffleBit => {
                let (result, storage) = match operation.width {
                    VectorWidth::Xmm => (Primitive::U16, Type::U16),
                    VectorWidth::Ymm => (Primitive::U32, Type::U32),
                    VectorWidth::Zmm => (Primitive::U64, Type::I64),
                };
                Self {
                    lane: Primitive::I8,
                    result,
                    storage,
                    opcode: 0x8f,
                    mode: 0x75,
                    feature: "avx512bitalg",
                }
            }
            IntegerMaskKind::Intersect { quadword } => {
                let lane = if quadword {
                    Primitive::I64
                } else {
                    Primitive::I32
                };
                let result = if matches!(operation.width, VectorWidth::Zmm) && !quadword {
                    Primitive::U16
                } else {
                    Primitive::U8
                };
                Self {
                    lane,
                    result,
                    storage: Type::U16,
                    opcode: 0x68,
                    mode: if quadword { 0xf7 } else { 0x77 },
                    feature: "avx512vp2intersect",
                }
            }
        }
    }
}

impl Lower<'_, '_, '_> {
    pub(super) fn integer_mask(
        &mut self,
        operation: IntegerMask,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let (&[first, second], &[left, right]) = (parameters, inputs) else {
            return Err("LLVM integer mask requires two checked vectors");
        };
        let ir::Owner::Function { definition, .. } = self.body.owner else {
            return Err("LLVM integer mask requires its actual feature-bearing function");
        };
        let encoding = Encoding::new(operation);
        let enabled =
            |feature| target_features::enabled_in_body(self.context.ledger, definition, feature);
        if !enabled(encoding.feature)?
            || (operation.width != VectorWidth::Zmm && !enabled("avx512vl")?)
        {
            return Err("LLVM integer mask requires its configured feature and width");
        }
        let (_, bits) = encoding
            .lane
            .integer()
            .ok_or("invalid LLVM integer mask lane")?;
        let width = vector_register(operation.width).1;
        let expected = super::rounded_conversions::shape(encoding.lane, width / u64::from(bits));
        if first != second
            || self
                .context
                .aggregates
                .simd_shape(self.context.types, first)?
                != expected
        {
            return Err("LLVM integer mask differs from its actual vector signature");
        }
        let left = self.vector_address(left)?;
        let right = self.vector_address(right)?;
        let inputs = [self.pointer(left)?, self.pointer(right)?];
        let pair = matches!(operation.kind, IntegerMaskKind::Intersect { .. });
        let assembly = emit(
            self.context.output.assembly()?,
            operation.width,
            &encoding,
            pair,
        )?;
        if pair {
            self.intersection_masks(assembly, inputs, result, encoding.result)
        } else {
            if result != TypeId::primitive(encoding.result) {
                return Err("LLVM bit shuffle differs from its actual mask type");
            }
            let output = self
                .allocate(result)?
                .ok_or("LLVM bit shuffle lost its mask slot")?;
            let mask = self.pointer(output)?;
            self.builder.asm(assembly, &[inputs[0], inputs[1], mask])?;
            self.builder
                .load(encoding.storage, output.operand)
                .map(Selected::Runtime)
        }
    }

    fn intersection_masks(
        &mut self,
        assembly: asm::AssemblyId,
        [left, right]: [Value; 2],
        result: TypeId,
        primitive: Primitive,
    ) -> Result<Selected, &'static str> {
        let ty = TypeId::primitive(primitive);
        let types = self.context.types;
        if !matches!(types.kind(result), Some(Kind::Tuple(fields)) if types.list(fields) == Some(&[ty; 2]))
        {
            return Err("LLVM VP2INTERSECT requires the exact two-mask result");
        }
        let layout = self.context.layout(result)?;
        let [variant] = self.context.layouts.variants(&layout) else {
            return Err("LLVM VP2INTERSECT lost its tuple layout");
        };
        let &[first, second] = self.context.layouts.offsets(variant) else {
            return Err("LLVM VP2INTERSECT lost its two tuple fields");
        };
        let output = self
            .allocate(result)?
            .ok_or("LLVM VP2INTERSECT lost its tuple slot")?;
        let mask_word = TypeId::primitive(Primitive::U16);
        let destinations = [self.offset(output, first)?, self.offset(output, second)?];
        let mut words = destinations;
        if primitive == Primitive::U8 {
            for word in &mut words {
                *word = self
                    .allocate(mask_word)?
                    .ok_or("LLVM VP2INTERSECT lost its mask word")?;
            }
        }
        let [first, second] = [self.pointer(words[0])?, self.pointer(words[1])?];
        self.builder.asm(assembly, &[left, right, first, second])?;
        if primitive == Primitive::U8 {
            for (word, field) in words.into_iter().zip(destinations) {
                let word = self.builder.load(Type::U16, word.operand)?;
                let byte = self.builder.convert(Convert::Trunc, Type::U8, word)?;
                self.builder.store(byte, field.operand)?;
            }
        }
        Ok(Selected::Object(output))
    }
}

fn emit(
    mut draft: asm::Draft<'_>,
    width: VectorWidth,
    encoding: &Encoding,
    pair: bool,
) -> Result<asm::AssemblyId, &'static str> {
    for number in 1..=2 {
        draft.bind(
            vector_register(width).0,
            Registers::Fixed(FixedRegister::Vector(number)),
            true,
            Output::None,
            false,
        )?;
    }
    // VP2INTERSECT always writes the consecutive pair starting at an even k register.
    for number in 2..=2 + u8::from(pair) {
        draft.bind(
            asm::Kind::Mask(encoding.storage),
            Registers::Fixed(FixedRegister::Mask(number)),
            false,
            Output::Snapshot,
            false,
        )?;
    }
    let length = match width {
        VectorWidth::Xmm => 0x08,
        VectorWidth::Ymm => 0x28,
        VectorWidth::Zmm => 0x48,
    };
    let Encoding { mode, opcode, .. } = encoding;
    draft.text(&format!(
        ".byte 0x62, 0xf2, {mode:#04x}, {length:#04x}, {opcode:#04x}, 0xd2"
    ))?;
    draft.finish_memory(asm::DUPLICABLE, 0, 0, false, Memory::None)
}
