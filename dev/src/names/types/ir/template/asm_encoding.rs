use super::{
    Decode, Encode, Model, Primitive, Rvalue, Shape, TypeId, Value, ValueId, WireResult, Writer,
};
use crate::assembly::template::{
    ClobberAbis, Constraint, MAX_OPERANDS, MAX_TEMPLATE, Modifier, OperandClass, Piece, Template,
};
use crate::assembly::{ASM_MAY_UNWIND, AssemblyRegister, ExplicitRegister};
use crate::names::metadata::Reader;
use crate::names::metadata::wire_index;
use crate::names::types::store::{NEVER, UNIT};
use std::sync::Arc;

impl Encode<'_> {
    pub(super) fn write_inline_assembly(&mut self, template: u32) {
        let asm = &self.typed.inline_assembly.as_ref().unwrap()[template as usize];
        self.row.byte(asm.options as u8);
        // The high bit of the ABI byte carries the first extended option.
        self.row
            .byte(asm.clobber_abis.wire() | (u8::from(asm.may_unwind()) << 7));
        self.row.count(asm.operands.len());
        for operand in &asm.operands {
            match operand.class {
                OperandClass::Register(register) => write_register(self.row, register),
                OperandClass::Constant => self.row.byte(8),
                OperandClass::Symbol => self.row.byte(9),
                OperandClass::Label => self.row.byte(10),
            }
            self.row.byte(
                u8::from(operand.input)
                    | (u8::from(operand.output) << 1)
                    | (u8::from(operand.late) << 2)
                    | (u8::from(operand.discard) << 3),
            );
        }
        self.row.string(&asm.text);
        self.row.count(asm.pieces.len());
        for &piece in &asm.pieces {
            match piece {
                Piece::Text(start, end) => {
                    self.row.byte(0);
                    self.row.word(start);
                    self.row.word(end);
                }
                Piece::Operand(index, modifier) => {
                    self.row.byte(1);
                    self.row.byte(index);
                    self.row.byte(modifier as u8);
                }
            }
        }
    }
}

impl Decode<'_, '_, '_> {
    pub(super) fn read_inline_assembly(&mut self) -> WireResult<u32> {
        let options = u16::from(self.input.row.byte()?);
        let abi_flags = self.input.row.byte()?;
        let options = options | (u16::from(abi_flags >> 7) * ASM_MAY_UNWIND);
        let clobber_abis = ClobberAbis::from_wire(abi_flags & 0x7f)
            .ok_or("invalid metadata assembly clobber ABI")?;
        let count = self.input.row.count(2)?;
        if count > MAX_OPERANDS {
            return Err("metadata assembly operand limit exceeded");
        }
        let mut operands = Vec::with_capacity(count);
        for _ in 0..count {
            let class = match self.input.row.byte()? {
                8 => OperandClass::Constant,
                9 => OperandClass::Symbol,
                10 => OperandClass::Label,
                tag => OperandClass::Register(read_register(tag, &mut self.input.row)?),
            };
            let access = self.input.row.byte()?;
            if access & !15 != 0 {
                return Err("invalid metadata assembly operand access");
            }
            operands.push(Constraint {
                class,
                input: access & 1 != 0,
                output: access & 2 != 0,
                late: access & 4 != 0,
                discard: access & 8 != 0,
            });
        }
        let text = self.input.row.string()?;
        let count = self.input.row.count(3)?;
        if count > MAX_TEMPLATE || text.len() > MAX_TEMPLATE {
            return Err("metadata assembly template exceeds its size limit");
        }
        let mut pieces = Vec::with_capacity(count);
        for _ in 0..count {
            pieces.push(match self.input.row.byte()? {
                0 => Piece::Text(self.input.row.word()?, self.input.row.word()?),
                1 => Piece::Operand(
                    self.input.row.byte()?,
                    Modifier::from_wire(self.input.row.byte()?)
                        .ok_or("invalid metadata assembly operand modifier")?,
                ),
                _ => return Err("invalid metadata assembly template piece"),
            });
        }
        let (inputs, outputs, labels) = Template::counts(options, clobber_abis, &operands)?;
        let asm = Template {
            options,
            clobber_abis,
            operands: operands.into_boxed_slice(),
            pieces: pieces.into_boxed_slice(),
            text: text.into(),
            inputs,
            outputs,
            labels,
        };
        asm.validate()?;
        let table = self.typed.inline_assembly.get_or_insert_with(Box::default);
        let id = wire_index(table.len())?;
        table.push(Arc::new(asm));
        Ok(id)
    }

    pub(super) fn check_inline_assembly(
        &self,
        id: u32,
        ty: TypeId,
        first: usize,
        (index, model): (usize, &Model),
    ) -> WireResult<()> {
        let asm = &self
            .typed
            .inline_assembly
            .as_ref()
            .ok_or("missing inline assembly templates")?[id as usize];
        let inputs = model
            .arguments
            .get(first..first + usize::from(asm.inputs))
            .ok_or("invalid metadata assembly operand range")?;
        let count = usize::from(asm.outputs) + usize::from(asm.labels != 0);
        let outputs = if count == 0 {
            let expected = if asm.diverges() { NEVER } else { UNIT };
            if ty != expected {
                return Err("invalid metadata assembly result type");
            }
            &[]
        } else if let Shape::Tuple(list) = self.typed.types.get(ty) {
            let outputs = self.typed.types.lists.get(list);
            if outputs.len() != count
                || asm.labels != 0
                    && outputs.last().copied()
                        != Some(Primitive::Integer(crate::numeric::IntType::U32).ty())
            {
                return Err("invalid metadata assembly outputs");
            }
            outputs
        } else {
            return Err("invalid metadata assembly outputs");
        };
        let mut inputs = inputs.iter();
        let mut outputs = outputs.iter().copied();
        for operand in &asm.operands {
            let input = if operand.input {
                let input = inputs
                    .next()
                    .ok_or("missing inline assembly operand")?
                    .index();
                let value = model
                    .values
                    .get(..index)
                    .and_then(|values| values.get(input))
                    .ok_or("invalid metadata assembly operand")?;
                match (operand.class, value.kind) {
                    (OperandClass::Symbol, Rvalue::AssemblySymbol(_))
                    | (OperandClass::Constant, Rvalue::ImportedInline(_)) => {}
                    (OperandClass::Register(_), kind)
                        if !matches!(kind, Rvalue::AssemblySymbol(_)) => {}
                    _ => return Err("invalid metadata assembly operand kind"),
                }
                Some(value.ty)
            } else {
                None
            };
            let output = if operand.output && !operand.discard {
                outputs.next()
            } else {
                None
            };
            if let Some(value) = input.or(output) {
                super::super::super::assembly::check_operand(
                    self.typed,
                    operand.class,
                    value,
                    output,
                )?;
            }
        }
        Ok(())
    }

    pub(super) fn check_inline_output(
        &self,
        ty: TypeId,
        packet: ValueId,
        output: u8,
        values: &[Value],
    ) -> WireResult<()> {
        let Some(Value {
            ty: tuple,
            kind: Rvalue::InlineAssembly(..),
        }) = values.get(packet.index())
        else {
            return Err("invalid metadata assembly output source");
        };
        let Shape::Tuple(elements) = self.typed.types.get(*tuple) else {
            return Err("invalid metadata assembly output packet");
        };
        if self
            .typed
            .types
            .lists
            .get(elements)
            .get(usize::from(output))
            != Some(&ty)
        {
            return Err("invalid metadata assembly output type");
        }
        Ok(())
    }
}

fn write_register(out: &mut Writer, register: AssemblyRegister) {
    use AssemblyRegister::{Abcd, Byte, General, Mask, Xmm, Ymm, Zmm};
    out.byte(match register {
        General => 0,
        Byte => 1,
        Abcd => 2,
        Xmm => 3,
        Ymm => 4,
        Zmm => 5,
        Mask => 6,
        _ => 7,
    });
    if let Some(register) = register.explicit() {
        let (slot, view) = register.wire();
        out.byte(slot);
        out.byte(view);
    }
}

fn read_register(tag: u8, input: &mut Reader<'_>) -> WireResult<AssemblyRegister> {
    use AssemblyRegister::{Abcd, Byte, Explicit, General, Mask, Xmm, Ymm, Zmm};
    Ok(match tag {
        0 => General,
        1 => Byte,
        2 => Abcd,
        3 => Xmm,
        4 => Ymm,
        5 => Zmm,
        6 => Mask,
        7 => Explicit(
            ExplicitRegister::from_wire(input.byte()?, input.byte()?)
                .ok_or("invalid metadata explicit assembly register")?,
        ),
        _ => return Err("invalid metadata assembly register class"),
    })
}
