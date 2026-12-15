//! Inline assembly templates: typed operand kinds, literal text and operand uses.
use std::fmt;

use super::{
    program::{Range, index},
    vocabulary::Type,
};

/// A program-wide template identity, in definition order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AssemblyId(pub u32);

/// A module assembler argument has no runtime register or stack location.
#[derive(Clone, Copy)]
pub(crate) enum ModuleArgument {
    Integer(u128),
    Function(super::program::SymbolId),
    Static(super::data::GlobalId),
}

pub(super) struct ModuleInvocation {
    pub(super) template: AssemblyId,
    pub(super) arguments: Vec<ModuleArgument>,
}

/// Property bit: the invocation has an observable side effect.
pub const SIDE_EFFECT: u8 = 1;
/// Property bit: the invocation may be duplicated; memory dependencies remain explicit.
pub const DUPLICABLE: u8 = 2;
/// Property bit: the assembly may use the stack.
pub const STACK: u8 = 4;
/// Property bit: the assembly may write the red zone.
pub const RED_ZONE: u8 = 8;
/// Property bit: a call within the template can unwind to an enclosing cleanup.
pub const UNWIND: u8 = 16;
/// Property bit: control never resumes after the invocation.
pub const NORETURN: u8 = 32;
/// State bit: the x86 status flags in `EFLAGS` (CF, PF, AF, ZF, SF, OF).
pub const FLAGS: u8 = 1;
/// State bit: the x87 status word.
pub const X87_STATUS: u8 = 2;
/// State bit: the `MXCSR` exception flags.
pub const MXCSR_STATUS: u8 = 4;
/// State bit: the x87 control word.
pub const X87_CONTROL: u8 = 8;
/// State bit: the `MXCSR` control fields.
pub const MXCSR_CONTROL: u8 = 16;
/// The backend vocabulary's widest property and state masks.
const PROPERTIES: u8 = 127;
const STATE: u8 = 63;
const VECTOR_REGISTERS: [&str; 32] = [
    "xmm0", "xmm1", "xmm2", "xmm3", "xmm4", "xmm5", "xmm6", "xmm7", "xmm8", "xmm9", "xmm10",
    "xmm11", "xmm12", "xmm13", "xmm14", "xmm15", "xmm16", "xmm17", "xmm18", "xmm19", "xmm20",
    "xmm21", "xmm22", "xmm23", "xmm24", "xmm25", "xmm26", "xmm27", "xmm28", "xmm29", "xmm30",
    "xmm31",
];
const MASK_REGISTERS: [&str; 8] = ["k0", "k1", "k2", "k3", "k4", "k5", "k6", "k7"];

/// The backend value bound to an assembly operand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A captured `ptr` bound to a general register other than rbx, rbp and rsp.
    Pointer,
    /// An integer in a general register.
    Integer(Type),
    /// A scalar in a general register that has a high-byte view.
    Abcd(Type),
    /// A scalar passed in the AVX-512 mask bank. Narrow values use a
    /// 16-bit transfer, as supported by the AVX-512F baseline.
    Mask(Type),
    /// A `v128` whose `ptr` arguments address its input/output snapshots,
    /// bound to one of xmm0 to xmm15.
    Vector,
    /// A scalar value in the XMM bank.
    VectorScalar(Type),
    /// A wider vector whose `ptr` arguments address its actual payload bytes.
    WideVector(Wide),
    /// The exact sign-extended or zero-extended bits of an integer constant.
    Immediate,
    /// A native symbol carried by a pointer argument.
    Symbol,
    /// A constant tag for a branch to one of the invocation's Rust blocks.
    Label,
    /// A stored tag that selects the successor after assembly.
    ExitTag,
}
/// The backend stores wider vectors as aligned objects, not scalar types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wide {
    /// A 256-bit payload, `obj<32x32>`.
    Ymm,
    /// A 512-bit payload, `obj<64x64>`.
    Zmm,
}
impl Kind {
    /// Whether the value occupies the shared physical vector-register bank.
    #[must_use]
    pub const fn is_vector(self) -> bool {
        matches!(
            self,
            Self::Vector | Self::WideVector(_) | Self::VectorScalar(_)
        )
    }
    pub(super) const fn type_name(self) -> &'static str {
        match self {
            Self::Pointer | Self::Symbol => "ptr",
            Self::Integer(ty) | Self::Abcd(ty) | Self::Mask(ty) | Self::VectorScalar(ty) => {
                ty.name()
            }
            Self::Vector => "v128",
            Self::WideVector(Wide::Ymm) => "obj<32x32>",
            Self::WideVector(Wide::Zmm) => "obj<64x64>",
            Self::Immediate => "i128",
            Self::Label | Self::ExitTag => "i32",
        }
    }
    /// The input-storage flag: whether the argument is a pointer to the value.
    #[must_use]
    pub const fn stored(self) -> u8 {
        match self {
            Self::Pointer
            | Self::Integer(_)
            | Self::Abcd(_)
            | Self::Mask(_)
            | Self::VectorScalar(_)
            | Self::Immediate
            | Self::Symbol
            | Self::Label
            | Self::ExitTag => 0,
            Self::Vector | Self::WideVector(_) => 1,
        }
    }
    /// The registers the backend may bind, each a single-register group.
    #[must_use]
    pub const fn registers(self) -> &'static [&'static str] {
        match self {
            Self::Pointer | Self::Integer(_) => &[
                "rax", "rcx", "rdx", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14",
                "r15",
            ],
            Self::Abcd(_) => &["rax", "rcx", "rdx"],
            // Every group has width zero: these names identify whole physical
            // vector registers. Payload types and template uses supply views.
            Self::Vector | Self::WideVector(_) | Self::VectorScalar(_) => {
                VECTOR_REGISTERS.split_at(16).0
            }
            Self::Mask(_) => MASK_REGISTERS.split_at(1).1,
            Self::Immediate | Self::Symbol | Self::Label | Self::ExitTag => &[],
        }
    }
    /// The alternative's permitted operand location in the backend vocabulary.
    #[must_use]
    pub const fn locations(self) -> u8 {
        match self {
            Self::Immediate => 4,
            Self::Symbol => 8,
            Self::Label => 16,
            Self::ExitTag => 0,
            _ => 1,
        }
    }
}
/// An invocation's effect on memory outside its output snapshots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Memory {
    /// No memory access apart from the invocation's output storage.
    None,
    /// May read memory, with no writes apart from output storage.
    ReadOnly,
    /// May read and write memory.
    ReadWrite,
}
impl Memory {
    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::ReadOnly => "read",
            Self::ReadWrite => "readwrite",
        }
    }
}
/// A fixed general register admitted by Rust's x86-64 operand rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gpr {
    Ax,
    Cx,
    Dx,
    Si,
    Di,
    R8,
    R9,
    R10,
    R11,
    R12,
    R13,
    R14,
    R15,
}
impl Gpr {
    /// # Errors
    /// Refuses reserved or unknown physical register numbers.
    pub fn from_base(base: u8) -> Result<Self, &'static str> {
        match base {
            0 => Ok(Self::Ax),
            1 => Ok(Self::Cx),
            2 => Ok(Self::Dx),
            6 => Ok(Self::Si),
            7 => Ok(Self::Di),
            8 => Ok(Self::R8),
            9 => Ok(Self::R9),
            10 => Ok(Self::R10),
            11 => Ok(Self::R11),
            12 => Ok(Self::R12),
            13 => Ok(Self::R13),
            14 => Ok(Self::R14),
            15 => Ok(Self::R15),
            _ => Err("unsupported LowIR fixed general register"),
        }
    }
    const fn registers(self) -> &'static [&'static str] {
        match self {
            Self::Ax => &["rax"],
            Self::Cx => &["rcx"],
            Self::Dx => &["rdx"],
            Self::Si => &["rsi"],
            Self::Di => &["rdi"],
            Self::R8 => &["r8"],
            Self::R9 => &["r9"],
            Self::R10 => &["r10"],
            Self::R11 => &["r11"],
            Self::R12 => &["r12"],
            Self::R13 => &["r13"],
            Self::R14 => &["r14"],
            Self::R15 => &["r15"],
        }
    }
}
/// A fixed physical register. Every width in the vector bank aliases its XMM key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FixedRegister {
    General(Gpr),
    Vector(u8),
    Mask(u8),
}
impl FixedRegister {
    fn registers(self) -> &'static [&'static str] {
        let (bank, number): (&[&str], u8) = match self {
            Self::General(register) => return register.registers(),
            Self::Vector(number) => (&VECTOR_REGISTERS, number),
            Self::Mask(number) => (&MASK_REGISTERS, number),
        };
        let index = usize::from(number);
        bank.get(index..=index).unwrap_or_default()
    }
    fn accepts(self, kind: Kind) -> bool {
        match self {
            Self::General(_) => matches!(kind, Kind::Pointer | Kind::Integer(_)),
            Self::Vector(number) => {
                kind.is_vector() && usize::from(number) < VECTOR_REGISTERS.len()
            }
            Self::Mask(number) => {
                matches!(kind, Kind::Mask(_)) && usize::from(number) < MASK_REGISTERS.len()
            }
        }
    }
}
/// The physical register groups available to a checked operand.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Registers {
    Default,
    Fixed(FixedRegister),
    Zmm,
}
impl Registers {
    fn accepts(self, kind: Kind) -> bool {
        match self {
            Self::Default => true,
            Self::Fixed(register) => register.accepts(kind),
            Self::Zmm => kind.is_vector(),
        }
    }
}
/// One register operand and its positions in the invocation argument list.
#[derive(Clone, Copy, Debug)]
pub struct Binding {
    pub kind: Kind,
    registers: Registers,
    pub input: Option<u32>,
    pub output: Option<u32>,
    pub late: bool,
    writes: bool,
}
/// Whether the register is written and where its result goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Output {
    None,
    Snapshot,
    Discard,
}
impl Binding {
    /// Whether the input argument addresses storage. Output-only operands
    /// have no input argument and must keep this flag clear.
    #[must_use]
    pub const fn input_storage(self) -> u8 {
        if self.input.is_some() {
            self.kind.stored()
        } else {
            0
        }
    }
    /// The singleton fixed register or the kind's selectable register groups.
    #[must_use]
    pub fn registers(self) -> &'static [&'static str] {
        match self.registers {
            Registers::Default => self.kind.registers(),
            Registers::Fixed(register) => register.registers(),
            Registers::Zmm => &VECTOR_REGISTERS,
        }
    }
    /// Backend operand read/write bits.
    #[must_use]
    pub const fn flags(self) -> u8 {
        (self.input.is_some() as u8)
            | ((self.writes as u8) << 1)
            | ((matches!(self.kind, Kind::ExitTag) as u8) << 6)
    }
    /// An early write reserves the register against live input operands.
    #[must_use]
    pub const fn early_write(self) -> bool {
        self.writes && !self.late
    }
}
#[derive(Clone, Copy, Debug)]
pub(super) enum Piece {
    /// Literal assembly bytes in the shared text.
    Text(Range),
    /// The register bound to one operand, in its type's view.
    Use {
        operand: u32,
        bits: u16,
        offset: u8,
        format: u8,
    },
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Template {
    pub(super) att: bool,
    pub(super) memory: Memory,
    pub(super) arguments: u32,
    pub(super) properties: u8,
    pub(super) reads: u8,
    pub(super) writes: u8,
    clobbers: u32,
    pub(super) operands: Range,
    pub(super) pieces: Range,
}

/// An explicit physical register whose value is discarded.
#[derive(Clone, Copy, Debug)]
pub enum Clobber {
    /// An x87 stack position.
    X87(u8),
    /// An MMX register.
    Mmx(u8),
    /// An AMX tile register.
    Tile(u8),
}

impl fmt::Display for Clobber {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::X87(number) => write!(out, "st({number})"),
            Self::Mmx(number) => write!(out, "mm{number}"),
            Self::Tile(number) => write!(out, "tmm{number}"),
        }
    }
}

impl Template {
    pub(super) fn clobbers(&self) -> impl Iterator<Item = Clobber> {
        let mut mask = self.clobbers;
        std::iter::from_fn(move || {
            if mask == 0 {
                return None;
            }
            let bit = u8::try_from(mask.trailing_zeros()).ok()?;
            mask &= mask - 1;
            Some(match bit {
                0..=7 => Clobber::X87(bit),
                8..=15 => Clobber::Mmx(bit - 8),
                _ => Clobber::Tile(bit - 16),
            })
        })
    }
}
/// Every template of one program. A program without assembly allocates none.
#[derive(Default)]
pub struct Assemblies {
    pub(super) templates: Vec<Template>,
    pub(super) operands: Vec<Binding>,
    pub(super) pieces: Vec<Piece>,
    pub(super) text: String,
    pub(super) module_invocations: Vec<ModuleInvocation>,
}
/// One piece of a template as a serializer reads it.
#[derive(Clone, Copy, Debug)]
pub enum Part<'a> {
    /// Literal assembly text.
    Text(&'a str),
    /// A bound operand and its width, bit offset and formatting.
    Use {
        operand: u32,
        bits: u16,
        offset: u8,
        format: u8,
    },
}
/// One defined template, read in definition order by a serializer.
#[derive(Clone, Copy)]
pub struct Reading<'a> {
    assemblies: &'a Assemblies,
    template: &'a Template,
}
impl<'a> Reading<'a> {
    /// The property, state-read and state-write bits of the header.
    #[must_use]
    pub const fn header(&self) -> (u8, u8, u8) {
        (
            self.template.properties,
            self.template.reads,
            self.template.writes,
        )
    }
    /// Dialect and memory-free effect of the template.
    #[must_use]
    pub const fn flags(&self) -> (bool, bool) {
        (
            self.template.att,
            matches!(self.template.memory, Memory::None),
        )
    }
    /// The invocation's exact memory effect.
    #[must_use]
    pub const fn memory(&self) -> Memory {
        self.template.memory
    }
    /// Number of input values and output storage addresses.
    #[must_use]
    pub const fn arguments(&self) -> u32 {
        self.template.arguments
    }
    /// Physical registers declared as clobbers, without operand slots.
    pub fn clobbers(&self) -> impl Iterator<Item = Clobber> {
        self.template.clobbers()
    }
    /// # Errors
    /// Rejects a malformed operand range.
    pub fn operands(&self) -> Result<&'a [Binding], &'static str> {
        self.assemblies.operands(self.template)
    }
    /// # Errors
    /// Rejects malformed piece and text ranges.
    pub fn parts(&self) -> Result<Vec<Part<'a>>, &'static str> {
        self.assemblies
            .pieces(self.template)?
            .iter()
            .map(|piece| match *piece {
                Piece::Text(range) => self.assemblies.text(range).map(Part::Text),
                Piece::Use {
                    operand,
                    bits,
                    offset,
                    format,
                } => Ok(Part::Use {
                    operand,
                    bits,
                    offset,
                    format,
                }),
            })
            .collect()
    }
}
impl Assemblies {
    /// Whether the module contains invocations outside every function.
    #[must_use]
    pub fn has_module_invocations(&self) -> bool {
        !self.module_invocations.is_empty()
    }
    /// Every template in definition order.
    pub fn readings(&self) -> impl Iterator<Item = Reading<'_>> {
        self.templates.iter().map(|template| Reading {
            assemblies: self,
            template,
        })
    }
    pub(super) fn operands(&self, template: &Template) -> Result<&[Binding], &'static str> {
        self.operands
            .get(template.operands.start as usize..template.operands.end as usize)
            .ok_or("invalid LowIR assembly operand range")
    }
    pub(super) fn pieces(&self, template: &Template) -> Result<&[Piece], &'static str> {
        self.pieces
            .get(template.pieces.start as usize..template.pieces.end as usize)
            .ok_or("invalid LowIR assembly piece range")
    }
    pub(super) fn text(&self, range: Range) -> Result<&str, &'static str> {
        self.text
            .get(range.start as usize..range.end as usize)
            .ok_or("invalid LowIR assembly text range")
    }
    pub(super) fn template(&self, id: AssemblyId) -> Result<&Template, &'static str> {
        self.templates
            .get(id.0 as usize)
            .ok_or("invalid LowIR assembly template")
    }
}
/// A template under construction. Its operands precede its pieces; only a
/// finished draft defines a template.
pub struct Draft<'a> {
    assemblies: &'a mut Assemblies,
    operands: u32,
    pieces: u32,
    arguments: u32,
    clobbers: u32,
}
impl<'a> Draft<'a> {
    pub(super) fn new(assemblies: &'a mut Assemblies) -> Result<Self, &'static str> {
        Ok(Self {
            arguments: 0,
            clobbers: 0,
            operands: index(assemblies.operands.len())?,
            pieces: index(assemblies.pieces.len())?,
            assemblies,
        })
    }
    /// Record a register that has no operand or output place.
    pub(crate) fn clobber(&mut self, register: Clobber) -> Result<(), &'static str> {
        let (base, number) = match register {
            Clobber::X87(number) => (0, number),
            Clobber::Mmx(number) => (8, number),
            Clobber::Tile(number) => (16, number),
        };
        if number >= 8 {
            return Err("assembly register clobber index is invalid");
        }
        self.clobbers |= 1 << (base + number);
        Ok(())
    }
    /// # Errors
    /// Rejects an operand after the first piece and exhausted identities.
    pub fn operand(&mut self, kind: Kind) -> Result<(), &'static str> {
        self.binding(kind, None, true, false, false)
    }
    /// Append an input, an output snapshot, or a read/write register operand.
    /// # Errors
    /// Rejects empty operands, exhausted identities and operands after text.
    pub fn binding(
        &mut self,
        kind: Kind,
        fixed: Option<Gpr>,
        input: bool,
        output: bool,
        late: bool,
    ) -> Result<(), &'static str> {
        let output = if output {
            Output::Snapshot
        } else {
            Output::None
        };
        let registers = fixed.map_or(Registers::Default, |register| {
            Registers::Fixed(FixedRegister::General(register))
        });
        self.bind(kind, registers, input, output, late)
    }
    pub(crate) fn bind(
        &mut self,
        kind: Kind,
        registers: Registers,
        input: bool,
        output: Output,
        late: bool,
    ) -> Result<(), &'static str> {
        let writes = output != Output::None;
        if index(self.assemblies.pieces.len())? != self.pieces || (!input && !writes) {
            return Err("invalid LowIR assembly operand or order");
        }
        if matches!(kind, Kind::Immediate | Kind::Symbol | Kind::Label) && writes {
            return Err("LowIR assembly constants, symbols and labels require read-only inputs");
        }
        if kind == Kind::ExitTag && (input || output != Output::Snapshot) {
            return Err("LowIR assembly exit tags require output storage");
        }
        if matches!(kind, Kind::Integer(ty) if !matches!(ty, Type::I8 | Type::U8 | Type::I16 | Type::U16 | Type::I32 | Type::U32 | Type::I64))
            || matches!(kind, Kind::Abcd(ty) if !matches!(ty, Type::Ptr | Type::I16 | Type::U16 | Type::I32 | Type::U32 | Type::I64))
            || matches!(kind, Kind::VectorScalar(ty) if !matches!(ty, Type::I32 | Type::U32 | Type::I64 | Type::F32 | Type::F64))
            || matches!(kind, Kind::Mask(ty) if !matches!(ty, Type::I16 | Type::U16 | Type::I32 | Type::U32 | Type::I64))
            || !registers.accepts(kind)
        {
            return Err("unsupported LowIR assembly register type");
        }
        index(self.assemblies.operands.len() + 1)?;
        let mut next = || -> Result<u32, &'static str> {
            let id = self.arguments;
            self.arguments = id
                .checked_add(1)
                .ok_or("LowIR assembly arguments exhausted")?;
            Ok(id)
        };
        let input = input.then(&mut next).transpose()?;
        let output = (output == Output::Snapshot).then(&mut next).transpose()?;
        self.assemblies.operands.push(Binding {
            kind,
            registers,
            input,
            output,
            late,
            writes,
        });
        Ok(())
    }
    /// Append literal text, extending an adjacent text piece.
    /// # Errors
    /// Rejects exhausted text identities.
    pub fn text(&mut self, text: &str) -> Result<(), &'static str> {
        if text.is_empty() {
            return Ok(());
        }
        let start = index(self.assemblies.text.len())?;
        let end = index(
            self.assemblies
                .text
                .len()
                .checked_add(text.len())
                .ok_or("LowIR assembly text exhausted")?,
        )?;
        self.assemblies.text.push_str(text);
        if index(self.assemblies.pieces.len())? > self.pieces
            && let Some(Piece::Text(range)) = self.assemblies.pieces.last_mut()
            && range.end == start
        {
            range.end = end;
            return Ok(());
        }
        index(self.assemblies.pieces.len() + 1)?;
        self.assemblies
            .pieces
            .push(Piece::Text(Range { start, end }));
        Ok(())
    }
    /// # Errors
    /// Rejects a use of an operand this template does not declare.
    pub fn operand_use(&mut self, operand: u32) -> Result<(), &'static str> {
        self.operand_use_view(operand, 0)
    }
    /// Use the default view or select the width of a register view.
    /// # Errors
    /// Refuses stale operands and views from another register bank. A wider
    /// vector view never widens the operand's captured storage type.
    pub fn operand_use_view(&mut self, operand: u32, bits: u16) -> Result<(), &'static str> {
        self.operand_use_at(operand, bits, 0)
    }
    pub(crate) fn operand_use_at(
        &mut self,
        operand: u32,
        bits: u16,
        offset: u8,
    ) -> Result<(), &'static str> {
        let declared = index(self.assemblies.operands.len())? - self.operands;
        if operand >= declared {
            return Err("LowIR assembly use names an undeclared operand");
        }
        index(self.assemblies.pieces.len() + 1)?;
        let kind = self.assemblies.operands[(self.operands + operand) as usize].kind;
        let admitted = match (kind, offset) {
            (
                Kind::Mask(_)
                | Kind::Integer(Type::I8 | Type::U8)
                | Kind::Immediate
                | Kind::Symbol
                | Kind::Label,
                0,
            ) => bits == 0,
            (Kind::Vector | Kind::WideVector(_) | Kind::VectorScalar(_), 0) => {
                matches!(bits, 0 | 128 | 256 | 512)
            }
            (Kind::Pointer | Kind::Integer(_) | Kind::Abcd(_), 0) => {
                matches!(bits, 0 | 8 | 16 | 32 | 64)
            }
            (Kind::Abcd(_), 8) => bits == 8,
            _ => false,
        };
        if !admitted {
            return Err("unsupported LowIR assembly operand view");
        }
        // Rust templates supply any AT&T immediate prefix themselves.
        let format = match kind {
            Kind::Immediate | Kind::Symbol => 1,
            Kind::Label => 3,
            _ => 0,
        };
        self.assemblies.pieces.push(Piece::Use {
            operand,
            bits,
            offset,
            format,
        });
        Ok(())
    }
    /// # Errors
    /// Rejects bits outside the backend vocabulary and exhausted identities.
    pub fn finish(self, properties: u8, reads: u8, writes: u8) -> Result<AssemblyId, &'static str> {
        self.finish_flags(properties, reads, writes, false, false)
    }
    /// Finish a template with its dialect and exact memory effect.
    /// # Errors
    /// Rejects bits outside the backend vocabulary and exhausted identities.
    pub fn finish_flags(
        self,
        properties: u8,
        reads: u8,
        writes: u8,
        att: bool,
        nomem: bool,
    ) -> Result<AssemblyId, &'static str> {
        self.finish_memory(
            properties,
            reads,
            writes,
            att,
            if nomem {
                Memory::None
            } else {
                Memory::ReadWrite
            },
        )
    }
    /// Finish a template with its dialect and exact memory effect.
    /// # Errors
    /// Rejects bits outside the backend vocabulary and exhausted identities.
    pub fn finish_memory(
        self,
        properties: u8,
        reads: u8,
        writes: u8,
        att: bool,
        memory: Memory,
    ) -> Result<AssemblyId, &'static str> {
        if properties & !PROPERTIES != 0 || (reads | writes) & !STATE != 0 {
            return Err("LowIR assembly header bits are outside the backend vocabulary");
        }
        let id = AssemblyId(index(self.assemblies.templates.len())?);
        self.assemblies.templates.push(Template {
            att,
            memory,
            arguments: self.arguments,
            properties,
            reads,
            writes,
            clobbers: self.clobbers,
            operands: Range {
                start: self.operands,
                end: index(self.assemblies.operands.len())?,
            },
            pieces: Range {
                start: self.pieces,
                end: index(self.assemblies.pieces.len())?,
            },
        });
        Ok(id)
    }
}
