use super::{
    ASM_MAY_UNWIND, ASM_NOMEM, ASM_NORETURN, ASM_PURE, ASM_RAW, ASM_READONLY, AssemblyRegister,
};

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
pub(crate) struct ClobberAbis(u8);

impl ClobberAbis {
    const SYSV: u8 = 1;
    const WIN64: u8 = 2;

    pub(crate) fn include(&mut self, name: &str) -> Result<(), &'static str> {
        let abi = match name {
            "C" | "system" | "sysv64" => Self::SYSV,
            "win64" | "efiapi" => Self::WIN64,
            _ => return Err("unsupported x86-64 assembly clobber ABI"),
        };
        if self.0 & abi != 0 {
            return Err("duplicate assembly clobber ABI");
        }
        self.0 |= abi;
        Ok(())
    }

    pub(crate) fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub(crate) fn includes_sysv(self) -> bool {
        self.0 & Self::SYSV != 0
    }

    pub(crate) fn wire(self) -> u8 {
        self.0
    }

    pub(crate) fn from_wire(value: u8) -> Option<Self> {
        (value & !(Self::SYSV | Self::WIN64) == 0).then_some(Self(value))
    }
}

pub(crate) const MAX_OPERANDS: usize = u8::MAX as usize;
pub(crate) const MAX_TEMPLATE: usize = 64 * 1024;

#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct Template {
    pub(crate) options: u16,
    pub(crate) clobber_abis: ClobberAbis,
    pub(crate) operands: Box<[Constraint]>,
    pub(crate) pieces: Box<[Piece]>,
    pub(crate) text: Box<str>,
    pub(crate) inputs: u8,
    pub(crate) outputs: u8,
    pub(crate) labels: u8,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the four independent assembly wire flags must survive decoding until invalid combinations are diagnosed"
)]
pub(crate) struct Constraint {
    pub(crate) class: OperandClass,
    pub(crate) input: bool,
    pub(crate) output: bool,
    pub(crate) late: bool,
    pub(crate) discard: bool,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) enum OperandClass {
    Register(AssemblyRegister),
    Constant,
    Symbol,
    Label,
}

impl OperandClass {
    pub(crate) fn explicit(self) -> Option<super::ExplicitRegister> {
        match self {
            Self::Register(register) => register.explicit(),
            Self::Constant | Self::Symbol | Self::Label => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) enum Piece {
    Text(u32, u32),
    Operand(u8, Modifier),
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) enum Modifier {
    Default,
    Byte,
    HighByte,
    Word,
    Dword,
    Qword,
    Xmm,
    Ymm,
    Zmm,
}

impl Modifier {
    pub(crate) fn parse(value: &str, class: OperandClass) -> Option<Self> {
        use AssemblyRegister::{Abcd, General, Xmm, Ymm, Zmm};
        use Modifier as M;
        if value.is_empty() {
            return Some(M::Default);
        }
        let OperandClass::Register(register) = class else {
            return None;
        };
        Some(match (register, value) {
            (General | Abcd, "l") => M::Byte,
            (Abcd, "h") => M::HighByte,
            (General | Abcd, "x") => M::Word,
            (General | Abcd, "e") => M::Dword,
            (General | Abcd, "r") => M::Qword,
            (Xmm | Ymm | Zmm, "x") => M::Xmm,
            (Ymm | Zmm, "y") => M::Ymm,
            (Zmm, "z") => M::Zmm,
            _ => return None,
        })
    }

    pub(crate) fn from_wire(tag: u8) -> Option<Self> {
        use Modifier::{Byte, Default, Dword, HighByte, Qword, Word, Xmm, Ymm, Zmm};
        [Default, Byte, HighByte, Word, Dword, Qword, Xmm, Ymm, Zmm]
            .get(usize::from(tag))
            .copied()
    }

    pub(crate) fn spelling(self) -> &'static str {
        match self {
            Self::Default => "",
            Self::Byte => "l",
            Self::HighByte => "h",
            Self::Word | Self::Xmm => "x",
            Self::Dword => "e",
            Self::Qword => "r",
            Self::Ymm => "y",
            Self::Zmm => "z",
        }
    }
}

impl Template {
    pub(crate) fn parse(
        input: &str,
        named: &[&str],
        operands: Box<[Constraint]>,
        (options, clobber_abis): (u16, ClobberAbis),
    ) -> Result<Self, &'static str> {
        if input.len() > MAX_TEMPLATE || input.contains('\0') || operands.len() > MAX_OPERANDS {
            return Err("assembly template or operand list exceeds its limits");
        }
        let (inputs, outputs, labels) = Self::counts(options, clobber_abis, &operands)?;
        let (text, pieces) = if options & ASM_RAW != 0 {
            (
                input.into(),
                Box::from([Piece::Text(0, template_offset(input.len())?)]),
            )
        } else {
            parse_pieces(input, named, &operands)?
        };
        let template = Self {
            options,
            clobber_abis,
            operands,
            pieces,
            text,
            inputs,
            outputs,
            labels,
        };
        template.validate()?;
        Ok(template)
    }

    pub(crate) fn counts(
        options: u16,
        clobber_abis: ClobberAbis,
        operands: &[Constraint],
    ) -> Result<(u8, u8, u8), &'static str> {
        let mut inputs = 0;
        let mut outputs = 0;
        let mut labels = 0;
        let mut has_output = false;
        let (mut before, mut after) = (0, 0);
        for operand in operands {
            if operand.class == OperandClass::Label {
                if options & ASM_MAY_UNWIND != 0 {
                    return Err("assembly with label operands cannot use may_unwind");
                }
                if operand.input || operand.output || operand.late || operand.discard {
                    return Err("invalid assembly label operand access");
                }
                labels += 1;
                continue;
            }
            if !operand.output && (!operand.input || operand.late || operand.discard)
                || operand.class.explicit().is_some_and(|reg| {
                    reg.clobber_only().is_some() && (!operand.discard || operand.input)
                })
            {
                return Err("invalid assembly operand access");
            }
            if !matches!(operand.class, OperandClass::Register(_))
                && (!operand.input || operand.output)
            {
                return Err("invalid assembly const or sym operand access");
            }
            if !clobber_abis.is_empty() && operand.output && operand.class.explicit().is_none() {
                return Err("assembly outputs with clobber_abi require explicit registers");
            }
            if let Some(register) = operand.class.explicit() {
                if register.reserved() {
                    return Err("reserved x86-64 register cannot be used as an assembly operand");
                }
                let read = operand.input || operand.output && !operand.late;
                let bit = register.overlap_bit();
                if read && before & bit != 0 || operand.output && after & bit != 0 {
                    return Err("assembly operands overlap the same explicit register");
                }
                if read {
                    before |= bit;
                }
                if operand.output {
                    after |= bit;
                }
            }
            inputs += u8::from(operand.input);
            outputs += u8::from(operand.output && !operand.discard);
            has_output |= operand.output;
        }
        if options & ASM_NORETURN != 0 && labels == 0 && has_output {
            return Err("noreturn assembly cannot have outputs");
        }
        if options & ASM_NOMEM != 0 && options & ASM_READONLY != 0 {
            return Err("assembly options nomem and readonly are mutually exclusive");
        }
        if options & ASM_PURE != 0
            && (options & (ASM_NOMEM | ASM_READONLY) == 0
                || outputs == 0
                || options & ASM_NORETURN != 0)
        {
            return Err("pure assembly requires an output and either nomem or readonly");
        }
        Ok((inputs, outputs, labels))
    }

    pub(crate) fn diverges(&self) -> bool {
        self.options & ASM_NORETURN != 0 && self.labels == 0
    }

    pub(crate) fn may_unwind(&self) -> bool {
        self.options & ASM_MAY_UNWIND != 0
    }

    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        if self.text.len() > MAX_TEMPLATE || self.text.contains('\0') {
            return Err("invalid assembly template text");
        }
        let mut seen = [false; MAX_OPERANDS];
        for &piece in &self.pieces {
            match piece {
                Piece::Text(start, end) => {
                    if self.text.get(start as usize..end as usize).is_none() {
                        return Err("invalid assembly template text range");
                    }
                }
                Piece::Operand(index, modifier) => {
                    let index = usize::from(index);
                    let operand = self
                        .operands
                        .get(index)
                        .ok_or("assembly references an unknown operand")?;
                    if operand.class.explicit().is_some()
                        || Modifier::parse(modifier.spelling(), operand.class) != Some(modifier)
                        || self.options & ASM_RAW != 0
                    {
                        return Err("invalid assembly register modifier or template reference");
                    }
                    seen[index] = true;
                }
            }
        }
        if self
            .operands
            .iter()
            .zip(seen)
            .any(|(operand, used)| !used && operand.class.explicit().is_none())
        {
            return Err("assembly operand is never used");
        }
        Ok(())
    }
}

fn template_offset(offset: usize) -> Result<u32, &'static str> {
    u32::try_from(offset).map_err(|_| "assembly template or operand list exceeds its limits")
}

fn parse_pieces(
    mut input: &str,
    named: &[&str],
    operands: &[Constraint],
) -> Result<(Box<str>, Box<[Piece]>), &'static str> {
    let mut text = String::with_capacity(input.len());
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut next = 0;
    while let Some(index) = input.find(['{', '}']) {
        let marker = input.as_bytes()[index];
        text.push_str(&input[..index]);
        input = &input[index..];
        if input.as_bytes().get(1) == Some(&marker) {
            text.push(marker.into());
            input = &input[2..];
            continue;
        }
        if marker == b'}' {
            return Err("unmatched closing brace in assembly template");
        }
        let (reference, rest) = input[1..]
            .split_once('}')
            .ok_or("unclosed assembly template operand")?;
        let (label, modifier) = reference.split_once(':').unwrap_or((reference, ""));
        let index = if label.is_empty() {
            let index = next;
            next += 1;
            index
        } else if label.bytes().all(|c| c.is_ascii_digit()) {
            label
                .parse()
                .map_err(|_| "assembly operand index out of range")?
        } else {
            let label = label.strip_prefix("r#").unwrap_or(label);
            named
                .iter()
                .position(|&name| name == label)
                .ok_or("assembly references an unknown operand")?
        };
        let operand = operands
            .get(index)
            .ok_or("assembly operand index out of range")?;
        if (label.is_empty() || label.bytes().all(|c| c.is_ascii_digit()))
            && !named[index].is_empty()
        {
            return Err("named assembly operand cannot be referenced by position");
        }
        let modifier =
            Modifier::parse(modifier, operand.class).ok_or("invalid assembly register modifier")?;
        if start < text.len() {
            pieces.push(Piece::Text(
                template_offset(start)?,
                template_offset(text.len())?,
            ));
            start = text.len();
        }
        pieces.push(Piece::Operand(
            u8::try_from(index).map_err(|_| "assembly operand index out of range")?,
            modifier,
        ));
        input = rest;
    }
    text.push_str(input);
    if start < text.len() {
        pieces.push(Piece::Text(
            template_offset(start)?,
            template_offset(text.len())?,
        ));
    }
    Ok((text.into(), pieces.into_boxed_slice()))
}
