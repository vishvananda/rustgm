use super::{NO_ID, count};
use std::io;
#[repr(C)]
#[derive(Default)]
pub struct Register {
    pub bank: u8,
    pub number: u8,
    pub bits: u16,
    pub offset: u8,
    reserved: [u8; 3],
}

impl Register {
    #[must_use]
    pub fn new(bank: u8, number: u8, bits: u16, offset: u8) -> Self {
        Self {
            bank,
            number,
            bits,
            offset,
            ..Self::default()
        }
    }
}

#[repr(C)]
pub struct Group {
    first_register: u32,
    register_count: u16,
    reserved: u16,
}

#[repr(C)]
#[derive(Default)]
pub struct Alternative {
    first_group: u32,
    first_immediate: u32,
    matching: u32,
    group_count: u16,
    immediate_count: u16,
    locations: u8,
    early_write: u8,
    reserved: u16,
}

#[repr(C)]
#[derive(Default)]
pub struct Operand {
    ty: u64,
    input: u32,
    output: u32,
    first_alternative: u32,
    alternative_count: u16,
    flags: u8,
    input_storage: u8,
    condition: u8,
    reserved: [u8; 7],
}

#[repr(C)]
#[derive(Default)]
pub struct Piece {
    kind: u8,
    format: u8,
    bits: u16,
    offset: u8,
    reserved: [u8; 3],
    operand: u32,
    first: u32,
    count: u32,
}

impl Piece {
    #[must_use]
    pub fn text(first: u32, end: u32) -> Self {
        Self {
            first,
            count: end - first,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn operand(operand: u32, format: u8, bits: u16, offset: u8) -> Self {
        Self {
            kind: 1,
            operand,
            format,
            bits,
            offset,
            ..Self::default()
        }
    }
}

#[derive(Default)]
pub struct Assembly<'a> {
    pub dialect: u8,
    pub memory: u8,
    pub properties: u16,
    pub state_read: u32,
    pub state_write: u32,
    pub arguments: u32,
    pub text: &'a str,
    pub pieces: Vec<Piece>,
    pub clobbers: Vec<Register>,
    pub operands: Vec<Operand>,
    pub alternatives: Vec<Alternative>,
    pub groups: Vec<Group>,
    pub registers: Vec<Register>,
}

impl Assembly<'_> {
    /// Append an operand and its optional register alternatives.
    ///
    /// # Errors
    /// Returns an error if the operand's tables exceed the backend wire widths.
    pub fn operand(
        &mut self,
        ty: u64,
        input: u32,
        output: u32,
        flags: u8,
        input_storage: bool,
        alternative: Option<(u8, bool, Vec<Register>)>,
    ) -> io::Result<()> {
        let first_alternative = count(self.alternatives.len())?;
        let alternative_count = u16::from(alternative.is_some());
        if let Some((locations, early_write, registers)) = alternative {
            let first_group = count(self.groups.len())?;
            let group_count = u16::try_from(registers.len()).map_err(io::Error::other)?;
            let first_register = count(self.registers.len())?;
            // Check every range before publishing any of the parallel entries.
            if first_alternative == u32::MAX
                || first_group.checked_add(group_count.into()).is_none()
                || first_register.checked_add(group_count.into()).is_none()
            {
                return Err(io::Error::other(
                    "assembly operand table exceeds backend range",
                ));
            }
            for (offset, register) in (0..u32::from(group_count)).zip(registers) {
                self.groups.push(Group {
                    first_register: first_register + offset,
                    register_count: 1,
                    reserved: 0,
                });
                self.registers.push(register);
            }
            self.alternatives.push(Alternative {
                first_group,
                group_count,
                matching: NO_ID,
                locations,
                early_write: early_write.into(),
                ..Alternative::default()
            });
        }
        self.operands.push(Operand {
            ty,
            input,
            output,
            flags,
            first_alternative,
            alternative_count,
            input_storage: input_storage.into(),
            ..Operand::default()
        });
        Ok(())
    }
}
