//! Fully typed vector operands with the original LLVM order and exact EVEX forms.
use super::{
    Lower, Primitive, Selected, TypeId, ir, packed_lane, rounded_conversions::shape,
    vector_register,
};
use crate::{
    lowir::asm::{self, FixedRegister, Output, Registers},
    support::llvm_symbols::{EvexInteger, EvexIntegerOp, PackedLane, Shift, VectorWidth},
};
use core::fmt::Write as _;

#[derive(Clone, Copy)]
enum Operands {
    Unary,
    Binary,
    IndexFirst,
    XmmCount,
    Immediate,
    Accumulator,
}

impl Operands {
    const fn input_count(self) -> usize {
        match self {
            Self::Unary => 1,
            Self::Binary | Self::IndexFirst | Self::XmmCount => 2,
            Self::Immediate | Self::Accumulator => 3,
        }
    }
}

struct Plan {
    lanes: [Primitive; 4],
    encoding: [u8; 3],
    operands: Operands,
}
impl Plan {
    const fn new(
        lanes: [Primitive; 4],
        map: u8,
        word: bool,
        opcode: u8,
        operands: Operands,
    ) -> Self {
        Self {
            lanes,
            encoding: [map, if word { 0x80 } else { 0 }, opcode],
            operands,
        }
    }

    const fn packed(operation: EvexIntegerOp) -> Self {
        use EvexIntegerOp::{
            ByteShuffle, Conflict, MultiShift, MultiplyAdd52, MultiplyAddBytes, MultiplyAddWords,
            Permute, PermuteInHalves, RoundedMultiply, SlidingDifference, SumAbsoluteDifferences,
        };
        use Operands::{Accumulator, Binary, Immediate, Unary};
        use Primitive::{I8, I16, I32, I64, U8, U16, U64};
        match operation {
            Conflict(lane) => Self::new(
                [packed_lane(lane).0; 4],
                2,
                matches!(lane, PackedLane::Quadword),
                0xc4,
                Unary,
            ),
            EvexIntegerOp::Shift(operation, lane) => Self::shift(operation, lane),
            Permute(lane) => Self::permute(lane, false),
            PermuteInHalves(lane) => Self::permute(lane, true),
            MultiplyAddWords => Self::new([I32, I16, I16, I16], 1, false, 0xf5, Binary),
            MultiplyAddBytes => Self::new([I16, U8, I8, I8], 2, false, 0x04, Binary),
            RoundedMultiply => Self::new([I16; 4], 2, false, 0x0b, Binary),
            SumAbsoluteDifferences => Self::new([U64, U8, U8, U8], 1, false, 0xf6, Binary),
            ByteShuffle => Self::new([I8; 4], 2, false, 0x00, Binary),
            MultiShift => Self::new([I8; 4], 2, true, 0x83, Binary),
            SlidingDifference => Self::new([U16, U8, U8, I32], 3, false, 0x42, Immediate),
            MultiplyAdd52 { high } => Self::new(
                [I64; 4],
                2,
                true,
                if high { 0xb5 } else { 0xb4 },
                Accumulator,
            ),
        }
    }

    const fn shift(operation: Shift, lane: PackedLane) -> Self {
        let (primitive, bits) = packed_lane(lane);
        let opcode = match operation {
            Shift::Left => match bits {
                16 => 0xf1,
                32 => 0xf2,
                _ => 0xf3,
            },
            Shift::LogicalRight => match bits {
                16 => 0xd1,
                32 => 0xd2,
                _ => 0xd3,
            },
            Shift::ArithmeticRight => {
                if bits == 16 {
                    0xe1
                } else {
                    0xe2
                }
            }
        };
        Self::new([primitive; 4], 1, bits == 64, opcode, Operands::XmmCount)
    }

    const fn permute(lane: PackedLane, within: bool) -> Self {
        let primitive = packed_lane(lane).0;
        let (selector, word, opcode) = match lane {
            PackedLane::Byte => (primitive, false, 0x8d),
            PackedLane::Word => (primitive, true, 0x8d),
            PackedLane::Doubleword => (primitive, false, 0x36),
            PackedLane::Quadword => (primitive, true, 0x36),
            PackedLane::Single => (Primitive::I32, false, if within { 0x0c } else { 0x16 }),
            PackedLane::Double => (Primitive::I64, true, if within { 0x0d } else { 0x16 }),
        };
        let operands = if within {
            Operands::Binary
        } else {
            Operands::IndexFirst
        };
        Self::new(
            [primitive, primitive, selector, selector],
            2,
            word,
            opcode,
            operands,
        )
    }

    fn assembly(
        &self,
        mut draft: asm::Draft<'_>,
        width: VectorWidth,
        immediate: Option<u8>,
    ) -> Result<asm::AssemblyId, &'static str> {
        let (kind, _) = vector_register(width);
        let mut bind = |kind, register, input, output| -> Result<(), &'static str> {
            draft.bind(
                kind,
                Registers::Fixed(FixedRegister::Vector(register)),
                input,
                output,
                false,
            )?;
            Ok(())
        };
        let accumulator = matches!(self.operands, Operands::Accumulator);
        bind(kind, 0, accumulator, Output::Snapshot)?;
        let second = if matches!(self.operands, Operands::XmmCount) {
            asm::Kind::Vector
        } else {
            kind
        };
        bind(second, 1, true, Output::None)?;
        let vvvv = if matches!(self.operands, Operands::Unary) {
            0x7d
        } else {
            bind(kind, 2, true, Output::None)?;
            0x6d
        };
        let [map, word, opcode] = self.encoding;
        let length = match width {
            VectorWidth::Xmm => 0x08,
            VectorWidth::Ymm => 0x28,
            VectorWidth::Zmm => 0x48,
        };
        let mut source = format!(
            ".byte 0x62, {:#04x}, {:#04x}, {length:#04x}, {opcode:#04x}, 0xc1",
            0xf0 | map,
            word | vvvv
        );
        if let Some(immediate) = immediate {
            write!(&mut source, ", {immediate:#04x}")
                .map_err(|_| "cannot encode EVEX integer constant")?;
        }
        draft.text(&source)?;
        draft.finish_memory(asm::DUPLICABLE, 0, 0, false, asm::Memory::None)
    }

    fn check(
        &self,
        lower: &Lower<'_, '_, '_>,
        parameters: &[TypeId],
        output: TypeId,
        bits: u64,
    ) -> Result<(), &'static str> {
        if parameters.len() != self.operands.input_count() {
            return Err("LLVM EVEX integer operation changed its operand count");
        }
        let inputs = std::iter::once(output).chain(parameters.iter().copied());
        for (index, (ty, lane)) in inputs.zip(self.lanes).enumerate() {
            if index == 3 && matches!(self.operands, Operands::Immediate) {
                if ty != TypeId::primitive(Primitive::I32) {
                    return Err("LLVM EVEX integer immediate must be i32");
                }
                continue;
            }
            let bits = if index == 2 && matches!(self.operands, Operands::XmmCount) {
                128
            } else {
                bits
            };
            let width = match lane {
                Primitive::F32 => 32,
                Primitive::F64 => 64,
                _ => lane.integer().ok_or("invalid EVEX integer lane")?.1,
            };
            if lower
                .context
                .aggregates
                .simd_shape(lower.context.types, ty)?
                != shape(lane, bits / u64::from(width))
            {
                return Err("LLVM EVEX integer operation changed its selected lane signature");
            }
        }
        Ok(())
    }
}

impl Lower<'_, '_, '_> {
    pub(super) fn evex_integer(
        &mut self,
        operation: EvexInteger,
        parameters: &[TypeId],
        inputs: &[ir::ValueId],
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        let plan = Plan::packed(operation.op);
        plan.check(self, parameters, result, vector_register(operation.width).1)?;
        let immediate = match (plan.operands, inputs) {
            (Operands::Immediate, [_, _, control]) => Some(
                self.x86_i32_control(*control)
                    .and_then(|value| u8::try_from(value).ok())
                    .ok_or("LLVM EVEX integer operation requires constant u8 control")?,
            ),
            (_, inputs) if inputs.len() == parameters.len() => None,
            _ => return Err("LLVM EVEX integer operation changed its actual operands"),
        };
        let output = self
            .allocate(result)?
            .ok_or("LLVM EVEX integer operation has no output storage")?;
        let target = self.pointer(output)?;
        let mut operands = [target; 4];
        let input_count = inputs.len() - usize::from(immediate.is_some());
        for (&input, address) in inputs.iter().zip(&mut operands[1..=input_count]) {
            let object = self.vector_address(input)?;
            *address = self.pointer(object)?;
        }
        // Register 1 is ModRM.r/m. Register 2 is EVEX.vvvv. A tied output
        // is read before its result address in the backend's operand list.
        match plan.operands {
            Operands::Unary | Operands::IndexFirst => {}
            Operands::Accumulator => {
                operands.swap(0, 1);
                operands.swap(2, 3);
            }
            _ => operands.swap(1, 2),
        }
        let assembly =
            plan.assembly(self.context.output.assembly()?, operation.width, immediate)?;
        self.builder.asm(assembly, &operands[..=input_count])?;
        Ok(Selected::Object(output))
    }
}
