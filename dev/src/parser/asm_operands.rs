use super::{NodeId, Offset, Parser, Result, Span, Syntax, literal};
use crate::assembly::template::{ClobberAbis, OperandClass};
use crate::assembly::{
    ASM_ATT, ASM_MAY_UNWIND, ASM_NOMEM, ASM_NORETURN, ASM_NOSTACK, ASM_PRESERVES_FLAGS, ASM_PURE,
    ASM_RAW, ASM_READONLY, AssemblyRegister, ExplicitRegister,
};

impl<const CRATE_MODE: bool, const CLASSIFIED: bool> Parser<'_, CRATE_MODE, CLASSIFIED> {
    pub(super) fn assembly_arguments(&mut self, start: Offset) -> Result<NodeId> {
        let mark = self.scratch.len();
        loop {
            let template = self.expression()?;
            self.scratch.push(template);
            if self.peek()?.is_none() {
                break;
            }
            self.expect(",")?;
            if self.peek()?.is_none()
                || matches!(
                    self.text()?,
                    "in" | "out"
                        | "lateout"
                        | "inout"
                        | "inlateout"
                        | "options"
                        | "clobber_abi"
                        | "const"
                        | "sym"
                        | "label"
                )
                || self.next_text()? == "="
            {
                break;
            }
        }
        let templates = self.list(mark);
        let mut abis = ClobberAbis::default();
        let mut options = 0;
        while self.peek()?.is_some() {
            match self.text()? {
                "clobber_abi" => {
                    self.take()?;
                    self.assembly_clobber_abis(&mut abis)?;
                }
                "options" => {
                    self.take()?;
                    self.assembly_options(&mut options)?;
                }
                _ => {
                    let operand = self.assembly_operand()?;
                    self.scratch.push(operand);
                    continue;
                }
            }
            if self.peek()?.is_some() {
                self.expect(",")?;
            }
        }
        let operands = self.list(mark);
        Ok(self.push(
            start,
            Syntax::AssemblyArguments(templates, operands, options, abis),
        ))
    }

    fn assembly_clobber_abis(&mut self, abis: &mut ClobberAbis) -> Result<()> {
        self.expect("(")?;
        loop {
            let Some(token) = self.peek()? else {
                return Err(self.error("expected an assembly clobber ABI string")?);
            };
            let Some(literal::Literal::String(literal::StringKind::Utf8, abi)) =
                literal::decode(self.source, token)?
            else {
                return Err(self.error("expected an assembly clobber ABI string")?);
            };
            let Ok(abi) = std::str::from_utf8(&abi) else {
                return Err(self.error("expected a UTF-8 assembly clobber ABI")?);
            };
            if let Err(message) = abis.include(abi) {
                return Err(self.error(message)?);
            }
            self.take()?;
            if self.eat(")")? {
                return Ok(());
            }
            self.expect(",")?;
            if self.eat(")")? {
                return Ok(());
            }
        }
    }

    fn assembly_options(&mut self, options: &mut u16) -> Result<()> {
        self.expect("(")?;
        while !self.eat(")")? {
            let name = self.identifier()?;
            let flag =
                match self.spelling(name) {
                    "nostack" => ASM_NOSTACK,
                    "preserves_flags" => ASM_PRESERVES_FLAGS,
                    "pure" => ASM_PURE,
                    "readonly" => ASM_READONLY,
                    "att_syntax" => ASM_ATT,
                    "nomem" => ASM_NOMEM,
                    "noreturn" => ASM_NORETURN,
                    "raw" => ASM_RAW,
                    "may_unwind" => ASM_MAY_UNWIND,
                    _ => return Err(self.error(
                        "streaming assembly requires options for its memory and register effects",
                    )?),
                };
            if *options & flag != 0 {
                return Err(self.error("duplicate assembly option")?);
            }
            *options |= flag;
            if self.eat(")")? {
                break;
            }
            self.expect(",")?;
        }
        Ok(())
    }

    fn assembly_operand(&mut self) -> Result<NodeId> {
        let start = self.offset()?;
        let name = if self.next_text()? == "=" {
            let name = self.identifier()?;
            self.expect("=")?;
            name
        } else {
            Span { start, end: start }
        };
        let class = match self.text()? {
            "const" => Some(OperandClass::Constant),
            "sym" => Some(OperandClass::Symbol),
            "label" => Some(OperandClass::Label),
            _ => None,
        };
        if let Some(class) = class {
            self.take()?;
            let mut value = if class == OperandClass::Label {
                self.block(start, crate::syntax::BlockFlavor::AssemblyLabel)?
            } else {
                self.expression()?
            };
            if class == OperandClass::Constant {
                value = self.push(
                    start,
                    Syntax::Block(
                        crate::syntax::BlockFlavor::Const,
                        crate::syntax::Children::default(),
                        Some(value),
                    ),
                );
            }
            let operand = self.push(start, Syntax::AssemblyValueOperand(value, name, class));
            if self.peek()?.is_some() {
                self.expect(",")?;
            }
            return Ok(operand);
        }
        let (input, output, late) = match self.text()? {
            "in" => (true, false, false),
            "out" => (false, true, false),
            "lateout" => (false, true, true),
            "inout" => (true, true, false),
            "inlateout" => (true, true, true),
            _ => return Err(self.error("expected an assembly input or output operand")?),
        };
        self.take()?;
        self.expect("(")?;
        let class = match self.text()? {
            "reg" => AssemblyRegister::General,
            "reg_byte" => AssemblyRegister::Byte,
            "reg_abcd" => AssemblyRegister::Abcd,
            "xmm_reg" => AssemblyRegister::Xmm,
            "ymm_reg" => AssemblyRegister::Ymm,
            "zmm_reg" => AssemblyRegister::Zmm,
            "kreg" => AssemblyRegister::Mask,
            "x87_reg" | "mmx_reg" | "tmm_reg" => {
                return Err(self.error("assembly register class is clobber-only and requires an explicit discarded output")?);
            }
            "\"eax\"" => AssemblyRegister::Eax,
            "\"ecx\"" => AssemblyRegister::Ecx,
            "\"edx\"" => AssemblyRegister::Edx,
            "\"rax\"" => AssemblyRegister::Rax,
            "\"rdx\"" => AssemblyRegister::Rdx,
            "\"rcx\"" => AssemblyRegister::Rcx,
            "\"rdi\"" => AssemblyRegister::Rdi,
            "\"rsi\"" => AssemblyRegister::Rsi,
            "\"al\"" => AssemblyRegister::Al,
            name => {
                let register = name
                    .strip_prefix('"')
                    .and_then(|name| name.strip_suffix('"'))
                    .and_then(ExplicitRegister::parse);
                let Some(register) = register else {
                    return Err(self.error("unsupported assembly register class")?);
                };
                AssemblyRegister::Explicit(register)
            }
        };
        self.take()?;
        self.expect(")")?;
        let value = self.expression()?;
        let destination = if input && output && self.eat("=>")? {
            Some(self.expression()?)
        } else if input
            && output
            && matches!(self.arena.node(value).kind, Syntax::Name | Syntax::Path(..))
        {
            let place = self.arena.node(value);
            Some(self.arena.push(place.span, place.kind))
        } else {
            output.then_some(value)
        };
        let operand = self.push(
            start,
            Syntax::AssemblyOperand(input.then_some(value), destination, name, class, late),
        );
        if self.peek()?.is_some() {
            self.expect(",")?;
        }
        Ok(operand)
    }
}
