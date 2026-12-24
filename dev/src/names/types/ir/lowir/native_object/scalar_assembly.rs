use std::io;

use super::super::model::Ty;
use super::sink::AssemblySpec;
use super::{Unit, abi, scalar};
use crate::assembly::{BitAction, FloatAssembly, ScalarAssembly};

#[derive(Clone, Copy)]
pub(super) enum ScalarTemplate {
    Pause,
    Breakpoint,
    CpuId,
    Xgetbv,
    DivideWide,
    Flags(bool),
    Bit(BitAction, bool),
    Float(FloatAssembly),
}

impl Unit<'_> {
    pub(super) fn scalar_assembly(&mut self, template: ScalarTemplate) -> io::Result<u32> {
        let key = template.key();
        if let Some(&id) = self.scalar_assemblies.get(&key) {
            return Ok(id);
        }
        let packet = template.packet()?;
        let id = self.context.assembly(&packet)?;
        self.scalar_assemblies.insert(key, id);
        Ok(id)
    }
}

impl ScalarTemplate {
    fn key(self) -> u8 {
        match self {
            Self::Pause => 16,
            Self::Breakpoint => 17,
            Self::CpuId => 18,
            Self::Xgetbv => 19,
            Self::DivideWide => 20,
            Self::Flags(read) => if read {
                ScalarAssembly::ReadFlags
            } else {
                ScalarAssembly::WriteFlags
            }
            .tag(),
            Self::Bit(action, wide) => ScalarAssembly::Bit(action, wide).tag(),
            Self::Float(op) => 32 + op.tag(),
        }
    }

    fn packet(self) -> io::Result<AssemblySpec> {
        let mut packet = AssemblySpec {
            dialect: 1,
            properties: 1,
            ..AssemblySpec::default()
        };
        match self {
            Self::Pause => piece(&mut packet, "pause")?,
            Self::Breakpoint => piece(&mut packet, "int3")?,
            Self::CpuId => {
                packet.memory = 3;
                packet.arguments = 6;
                operand(&mut packet, Ty::I32, (abi::NO_ID, 3), 2, true, 0, &[10]);
                operand(&mut packet, Ty::I32, (0, 2), 3, false, 0, &[0]);
                operand(&mut packet, Ty::I32, (1, 4), 3, false, 0, &[1]);
                operand(&mut packet, Ty::I32, (abi::NO_ID, 5), 2, true, 0, &[2]);
                piece(&mut packet, "mov ")?;
                packet.piece_operand(0, 0, 64, 0);
                piece(&mut packet, ", rbx\ncpuid\nxchg ")?;
                packet.piece_operand(0, 0, 64, 0);
                piece(&mut packet, ", rbx")?;
            }
            Self::Xgetbv => {
                packet.arguments = 3;
                operand(&mut packet, Ty::I32, (0, abi::NO_ID), 1, false, 0, &[1]);
                operand(&mut packet, Ty::I32, (abi::NO_ID, 1), 2, false, 0, &[0]);
                operand(&mut packet, Ty::I32, (abi::NO_ID, 2), 2, false, 0, &[2]);
                piece(&mut packet, "xgetbv")?;
            }
            Self::DivideWide => {
                packet.properties = 0;
                packet.state_write = 1;
                packet.arguments = 5;
                operand(
                    &mut packet,
                    Ty::I64,
                    (0, abi::NO_ID),
                    1,
                    false,
                    0,
                    &[10, 11],
                );
                operand(&mut packet, Ty::I64, (1, 3), 3, false, 0, &[0]);
                operand(&mut packet, Ty::I64, (2, 4), 3, false, 0, &[2]);
                piece(&mut packet, "div ")?;
                packet.piece_operand(0, 0, 0, 0);
            }
            Self::Flags(read) => flags(&mut packet, read)?,
            Self::Bit(action, wide) => bit(&mut packet, action, wide)?,
            Self::Float(op) => float(&mut packet, op)?,
        }
        Ok(packet)
    }
}

fn operand(
    packet: &mut AssemblySpec,
    ty: Ty,
    (input, output): (u32, u32),
    access: u8,
    early: bool,
    bank: u8,
    numbers: &[u8],
) {
    let registers = numbers
        .iter()
        .map(|&number| abi::register(bank, number, 0, 0))
        .collect();
    packet.operand(
        scalar(ty),
        input,
        output,
        access,
        false,
        Some((1, early, registers)),
    );
}

pub(super) fn piece(packet: &mut AssemblySpec, value: &str) -> io::Result<()> {
    let start = abi::count(packet.text.len())?;
    packet.text.push_str(value);
    packet.piece_text(start, abi::count(packet.text.len())?);
    Ok(())
}

fn flags(packet: &mut AssemblySpec, read: bool) -> io::Result<()> {
    packet.arguments = 1;
    packet.dialect = 0;
    packet.properties = 13;
    if read {
        packet.state_read = 33;
        operand(packet, Ty::I64, (abi::NO_ID, 0), 2, false, 0, &[10]);
        piece(packet, "pushfq\npopq ")?;
        packet.piece_operand(0, 0, 0, 0);
    } else {
        packet.state_write = 33;
        operand(packet, Ty::I64, (0, abi::NO_ID), 1, false, 0, &[10]);
        piece(packet, "pushq ")?;
        packet.piece_operand(0, 0, 0, 0);
        piece(packet, "\npopfq")?;
    }
    Ok(())
}

fn bit(packet: &mut AssemblySpec, action: BitAction, wide: bool) -> io::Result<()> {
    packet.arguments = 3;
    packet.dialect = 0;
    (packet.memory, packet.properties) = if action == BitAction::Test {
        (1, 2)
    } else {
        (3, 1)
    };
    packet.state_write = 1;
    operand(packet, Ty::Ptr, (0, abi::NO_ID), 1, false, 0, &[10]);
    operand(
        packet,
        if wide { Ty::I64 } else { Ty::I32 },
        (1, abi::NO_ID),
        1,
        false,
        0,
        &[11],
    );
    operand(packet, Ty::U8, (abi::NO_ID, 2), 2, true, 0, &[8]);
    piece(
        packet,
        &format!("{} ", ScalarAssembly::Bit(action, wide).mnemonic()),
    )?;
    packet.piece_operand(1, 0, 0, 0);
    piece(packet, ", (")?;
    packet.piece_operand(0, 0, 0, 0);
    piece(packet, ")\nsetc ")?;
    packet.piece_operand(2, 0, 0, 0);
    Ok(())
}

fn float(packet: &mut AssemblySpec, op: FloatAssembly) -> io::Result<()> {
    let ty = super::super::float_assembly::scalar(op);
    let inputs = abi::count(op.inputs())?;
    packet.arguments = inputs + 1;
    packet.properties = 2;
    packet.state_read = 16;
    packet.state_write = 4;
    operand(packet, ty, (0, inputs), 3, false, 1, &[14]);
    let registers = if inputs == 1 {
        "xmm14, xmm14"
    } else {
        operand(packet, ty, (1, abi::NO_ID), 1, false, 1, &[15]);
        operand(packet, ty, (2, abi::NO_ID), 1, false, 1, &[13]);
        if op.fma4() {
            "xmm14, xmm14, xmm15, xmm13"
        } else {
            "xmm14, xmm15, xmm13"
        }
    };
    piece(packet, &format!("{} {registers}", op.name()))?;
    Ok(())
}
