use std::io;

use super::super::model::Ty;
use super::scalar_assembly::piece;
use super::{Unit, abi, object_type, scalar};
use crate::assembly::{AssemblyRegister, MaskedMode, MaskedMove, StreamingMove};

#[derive(Clone, Copy)]
pub(super) enum VectorTemplate {
    Streaming(StreamingMove),
    Masked(MaskedMove),
}

impl Unit<'_> {
    pub(super) fn vector_assembly(&mut self, template: VectorTemplate) -> io::Result<u32> {
        let key = match template {
            VectorTemplate::Streaming(op) => op.tag(),
            VectorTemplate::Masked(op) => 32 + op.tag(),
        };
        if let Some(&id) = self.vector_assemblies.get(&key) {
            return Ok(id);
        }
        let mut text = String::new();
        let mut packet = abi::Assembly {
            dialect: 1,
            ..abi::Assembly::default()
        };
        packet.operand(
            scalar(Ty::Ptr),
            0,
            abi::NO_ID,
            1,
            false,
            Some((1, false, registers(0, [10, 11], 0))),
        )?;
        match template {
            VectorTemplate::Streaming(op) => streaming(&mut packet, &mut text, op)?,
            VectorTemplate::Masked(op) => masked(&mut packet, &mut text, op)?,
        }
        packet.text = &text;
        let id = self.context.assembly(&packet)?;
        self.vector_assemblies.insert(key, id);
        Ok(id)
    }
}

fn registers(bank: u8, numbers: [u8; 2], bits: u16) -> Vec<abi::Register> {
    Vec::from(numbers.map(|number| abi::register(bank, number, bits, 0)))
}

fn operand(packet: &mut abi::Assembly<'_>, index: u32) {
    packet.pieces.push(abi::piece_operand(index, 0, 0, 0));
}

fn streaming(
    packet: &mut abi::Assembly<'_>,
    text: &mut String,
    movement: StreamingMove,
) -> io::Result<()> {
    let op = movement.describe();
    let value = super::super::assembly::operand_type(op.operand);
    let ty = if value == Ty::Object {
        object_type(u64::from(op.operand.bytes()), 1)
    } else {
        scalar(value)
    };
    packet.arguments = 2;
    let (input, output, access) = if op.load {
        packet.memory = 1;
        packet.properties = if op.pure { 2 } else { 1 };
        (abi::NO_ID, 1, 2)
    } else {
        packet.memory = 2;
        packet.properties = 1;
        (1, abi::NO_ID, 1)
    };
    let registers = if op.operand.register() == AssemblyRegister::General {
        registers(0, [8, 9], 0)
    } else {
        registers(1, [14, 15], 0)
    };
    packet.operand(
        ty,
        input,
        output,
        access,
        !op.load && value == Ty::Object,
        Some((1, op.load, registers)),
    )?;
    if op.load {
        piece(packet, text, &format!("{} ", op.mnemonic))?;
        operand(packet, 1);
        piece(packet, text, ", [")?;
        operand(packet, 0);
        piece(packet, text, "]")?;
    } else {
        piece(packet, text, &format!("{} [", op.mnemonic))?;
        operand(packet, 0);
        piece(packet, text, "], ")?;
        operand(packet, 1);
    }
    Ok(())
}

fn masked(packet: &mut abi::Assembly<'_>, text: &mut String, op: MaskedMove) -> io::Result<()> {
    use MaskedMode::{Merge, Store, Zero};
    let (mnemonic, mode, _) = op.describe();
    packet.arguments = abi::count(super::super::masked_assembly::argument_count(op))?;
    (packet.memory, packet.properties) = if mode == Store { (2, 1) } else { (1, 2) };
    packet.operand(
        scalar(Ty::U8),
        1,
        abi::NO_ID,
        1,
        false,
        Some((1, false, registers(2, [1, 2], 8))),
    )?;
    let (input, output, access) = match mode {
        Merge => (2, 3, 3),
        Zero => (abi::NO_ID, 2, 2),
        Store => (2, abi::NO_ID, 1),
    };
    packet.operand(
        scalar(Ty::V128),
        input,
        output,
        access,
        false,
        Some((1, false, registers(1, [14, 15], 0))),
    )?;
    if mode == Store {
        piece(packet, text, &format!("{mnemonic} ["))?;
        operand(packet, 0);
        piece(packet, text, "]{")?;
        operand(packet, 1);
        piece(packet, text, "}, ")?;
        operand(packet, 2);
    } else {
        piece(packet, text, &format!("{mnemonic} "))?;
        operand(packet, 2);
        piece(packet, text, "{")?;
        operand(packet, 1);
        piece(packet, text, if mode == Zero { "}{z}, [" } else { "}, [" })?;
        operand(packet, 0);
        piece(packet, text, "]")?;
    }
    Ok(())
}
