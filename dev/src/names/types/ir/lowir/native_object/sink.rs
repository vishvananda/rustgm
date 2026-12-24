//! Abstraction over a live `abi::Backend` or an in-memory recorded module
//! suitable for multi-CGU partitioning and binary wire transport.
use std::io;

use crate::backend as abi;
use crate::fasthash::HashMap;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ParamKind {
    Ordinary,
    IndirectResult(u64),
    PointerExtent { bytes: u64, noalias: bool },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ParamSpec {
    pub(super) ty: u64,
    pub(super) classes: u8,
    pub(super) kind: ParamKind,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct BoundarySpec {
    pub(super) arity: u8,
    pub(super) unwind: u8,
    pub(super) returns: u8,
    pub(super) result_classes: u8,
}

#[derive(Clone)]
pub(super) struct BoundaryRecord {
    pub(super) result: u64,
    pub(super) parameters: Vec<ParamSpec>,
    pub(super) boundary: BoundarySpec,
}

pub(super) fn clone_data(item: &abi::Data) -> abi::Data {
    abi::Data {
        ty: item.ty,
        bits: item.bits,
        amount: item.amount,
        symbol: item.symbol,
        kind: item.kind,
    }
}

pub(super) fn clone_fact(fact: &abi::ArgumentFact) -> abi::ArgumentFact {
    abi::argument_fact(fact.instruction, fact.argument, fact.classes)
}

pub(super) fn clone_register(reg: &abi::Register) -> abi::Register {
    abi::register(reg.bank, reg.number, reg.bits, reg.offset)
}

#[derive(Default)]
pub(super) struct BodySpec {
    pub(super) instructions: Vec<abi::Instruction>,
    pub(super) operands: Vec<abi::Value>,
    pub(super) literals: Vec<abi::Bits>,
    pub(super) slot_types: Vec<u64>,
    pub(super) layout: Vec<u32>,
    pub(super) facts: Vec<abi::ArgumentFact>,
    pub(super) temps: u32,
}

impl Clone for BodySpec {
    fn clone(&self) -> Self {
        Self {
            instructions: self.instructions.clone(),
            operands: self.operands.clone(),
            literals: self.literals.clone(),
            slot_types: self.slot_types.clone(),
            layout: self.layout.clone(),
            facts: self.facts.iter().map(clone_fact).collect(),
            temps: self.temps,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum PieceSpec {
    Text {
        first: u32,
        end: u32,
    },
    Operand {
        operand: u32,
        format: u8,
        bits: u16,
        offset: u8,
    },
}

pub(super) struct AlternativeSpec {
    pub(super) locations: u8,
    pub(super) early_write: bool,
    pub(super) registers: Vec<abi::Register>,
}

impl Clone for AlternativeSpec {
    fn clone(&self) -> Self {
        Self {
            locations: self.locations,
            early_write: self.early_write,
            registers: self.registers.iter().map(clone_register).collect(),
        }
    }
}

#[derive(Clone)]
pub(super) struct OperandSpec {
    pub(super) ty: u64,
    pub(super) input: u32,
    pub(super) output: u32,
    pub(super) flags: u8,
    pub(super) input_storage: bool,
    pub(super) alternative: Option<AlternativeSpec>,
}

#[derive(Default)]
pub(super) struct AssemblySpec {
    pub(super) dialect: u8,
    pub(super) memory: u8,
    pub(super) properties: u16,
    pub(super) state_read: u32,
    pub(super) state_write: u32,
    pub(super) arguments: u32,
    pub(super) text: String,
    pub(super) pieces: Vec<PieceSpec>,
    pub(super) clobbers: Vec<abi::Register>,
    pub(super) operands: Vec<OperandSpec>,
}

impl Clone for AssemblySpec {
    fn clone(&self) -> Self {
        Self {
            dialect: self.dialect,
            memory: self.memory,
            properties: self.properties,
            state_read: self.state_read,
            state_write: self.state_write,
            arguments: self.arguments,
            text: self.text.clone(),
            pieces: self.pieces.clone(),
            clobbers: self.clobbers.iter().map(clone_register).collect(),
            operands: self.operands.clone(),
        }
    }
}

impl AssemblySpec {
    pub(super) fn operand(
        &mut self,
        ty: u64,
        input: u32,
        output: u32,
        flags: u8,
        input_storage: bool,
        alternative: Option<(u8, bool, Vec<abi::Register>)>,
    ) {
        let alternative = alternative.map(|(locations, early_write, registers)| AlternativeSpec {
            locations,
            early_write,
            registers,
        });
        self.operands.push(OperandSpec {
            ty,
            input,
            output,
            flags,
            input_storage,
            alternative,
        });
    }

    pub(super) fn piece_text(&mut self, first: u32, end: u32) {
        self.pieces.push(PieceSpec::Text { first, end });
    }

    pub(super) fn piece_operand(&mut self, operand: u32, format: u8, bits: u16, offset: u8) {
        self.pieces.push(PieceSpec::Operand {
            operand,
            format,
            bits,
            offset,
        });
    }

    pub(super) fn to_abi(&self) -> io::Result<abi::Assembly<'_>> {
        let mut out = abi::Assembly {
            dialect: self.dialect,
            memory: self.memory,
            properties: self.properties,
            state_read: self.state_read,
            state_write: self.state_write,
            arguments: self.arguments,
            text: &self.text,
            pieces: Vec::with_capacity(self.pieces.len()),
            clobbers: self
                .clobbers
                .iter()
                .map(|reg| abi::register(reg.bank, reg.number, reg.bits, reg.offset))
                .collect(),
            ..abi::Assembly::default()
        };
        for &piece in &self.pieces {
            out.pieces.push(match piece {
                PieceSpec::Text { first, end } => abi::piece_text(first, end),
                PieceSpec::Operand {
                    operand,
                    format,
                    bits,
                    offset,
                } => abi::piece_operand(operand, format, bits, offset),
            });
        }
        for op in &self.operands {
            let alt = op.alternative.as_ref().map(|alt| {
                (
                    alt.locations,
                    alt.early_write,
                    alt.registers
                        .iter()
                        .map(|reg| abi::register(reg.bank, reg.number, reg.bits, reg.offset))
                        .collect(),
                )
            });
            out.operand(op.ty, op.input, op.output, op.flags, op.input_storage, alt)?;
        }
        Ok(out)
    }
}

pub(super) struct GlobalRecord {
    pub(super) symbol: u32,
    pub(super) ty: u64,
    pub(super) binding: u32,
    pub(super) storage: u32,
    pub(super) data: Vec<abi::Data>,
    pub(super) imported: bool,
}

impl Clone for GlobalRecord {
    fn clone(&self) -> Self {
        Self {
            symbol: self.symbol,
            ty: self.ty,
            binding: self.binding,
            storage: self.storage,
            data: self.data.iter().map(clone_data).collect(),
            imported: self.imported,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct FunctionRecord {
    pub(super) symbol: u32,
    pub(super) signature: u32,
    pub(super) binding: u32,
    pub(super) defined: bool,
}

#[derive(Default)]
pub(super) struct RecordedModule {
    pub(super) symbols: Vec<String>,
    symbol_map: HashMap<String, u32>,
    pub(super) object_names: Vec<(u32, String)>,
    pub(super) facts: Vec<(u32, u32, u32)>,
    pub(super) boundaries: Vec<BoundaryRecord>,
    pub(super) assemblies: Vec<AssemblySpec>,
    pub(super) globals: Vec<GlobalRecord>,
    pub(super) functions: Vec<FunctionRecord>,
    pub(super) bodies: Vec<(u32, BodySpec)>,
}

impl RecordedModule {
    pub(super) fn intern_symbol(&mut self, name: &str) -> io::Result<u32> {
        if let Some(&id) = self.symbol_map.get(name) {
            return Ok(id);
        }
        let id = abi::count(self.symbols.len())?;
        self.symbols.push(name.to_owned());
        self.symbol_map.insert(name.to_owned(), id);
        Ok(id)
    }

    pub(super) fn push_symbol_direct(&mut self, name: String) -> io::Result<u32> {
        let id = abi::count(self.symbols.len())?;
        self.symbols.push(name);
        Ok(id)
    }
}

pub(super) enum Context {
    Live(Box<dyn abi::Backend>),
    Record(Box<RecordedModule>),
}

impl Context {
    pub(super) fn is_recording(&self) -> bool {
        matches!(self, Self::Record(_))
    }

    pub(super) fn symbol(&mut self, name: &str) -> io::Result<u32> {
        match self {
            Self::Live(backend) => backend.symbol(name),
            Self::Record(module) => module.intern_symbol(name),
        }
    }

    pub(super) fn fact(&mut self, symbol: u32, key: u32, value: u32) -> io::Result<()> {
        match self {
            Self::Live(backend) => backend.fact(symbol, key, value),
            Self::Record(module) => {
                module.facts.push((symbol, key, value));
                Ok(())
            }
        }
    }

    pub(super) fn object_name(&mut self, symbol: u32, name: &str) -> io::Result<()> {
        match self {
            Self::Live(backend) => backend.object_name(symbol, name),
            Self::Record(module) => {
                module.object_names.push((symbol, name.to_owned()));
                Ok(())
            }
        }
    }

    pub(super) fn boundary(
        &mut self,
        result: u64,
        parameters: &[ParamSpec],
        boundary: BoundarySpec,
    ) -> io::Result<u32> {
        match self {
            Self::Live(backend) => submit_boundary(&**backend, result, parameters, boundary),
            Self::Record(module) => {
                let id = abi::count(module.boundaries.len())?;
                module.boundaries.push(BoundaryRecord {
                    result,
                    parameters: parameters.to_vec(),
                    boundary,
                });
                Ok(id)
            }
        }
    }

    pub(super) fn function(
        &mut self,
        symbol: u32,
        signature: u32,
        binding: u32,
        defined: bool,
    ) -> io::Result<()> {
        match self {
            Self::Live(backend) => backend.function(symbol, signature, binding, defined),
            Self::Record(module) => {
                module.functions.push(FunctionRecord {
                    symbol,
                    signature,
                    binding,
                    defined,
                });
                Ok(())
            }
        }
    }

    pub(super) fn global(
        &mut self,
        symbol: u32,
        ty: u64,
        binding: u32,
        storage: u32,
        data: &[abi::Data],
        imported: bool,
    ) -> io::Result<()> {
        match self {
            Self::Live(backend) => backend.global(symbol, ty, binding, storage, data, imported),
            Self::Record(module) => {
                module.globals.push(GlobalRecord {
                    symbol,
                    ty,
                    binding,
                    storage,
                    data: data.iter().map(clone_data).collect(),
                    imported,
                });
                Ok(())
            }
        }
    }

    pub(super) fn body(&mut self, symbol: u32, body: BodySpec) -> io::Result<()> {
        match self {
            Self::Live(backend) => submit_body(&**backend, symbol, body),
            Self::Record(module) => {
                module.bodies.push((symbol, body));
                Ok(())
            }
        }
    }

    pub(super) fn assembly(&mut self, assembly: &AssemblySpec) -> io::Result<u32> {
        match self {
            Self::Live(backend) => {
                let packet = assembly.to_abi()?;
                backend.assembly(&packet)
            }
            Self::Record(module) => {
                let id = abi::count(module.assemblies.len())?;
                module.assemblies.push(assembly.clone());
                Ok(id)
            }
        }
    }
}

fn submit_boundary(
    backend: &dyn abi::Backend,
    result: u64,
    parameters: &[ParamSpec],
    spec: BoundarySpec,
) -> io::Result<u32> {
    let params: Vec<_> = parameters
        .iter()
        .map(|param| {
            let mut out = abi::Parameter::default();
            out.ty = param.ty;
            out.classes = param.classes;
            match param.kind {
                ParamKind::Ordinary => {}
                ParamKind::IndirectResult(bytes) => out.indirect_result(bytes),
                ParamKind::PointerExtent { bytes, noalias } => out.pointer_extent(bytes, noalias),
            }
            out
        })
        .collect();
    let mut boundary = abi::Boundary::default();
    boundary.arity = spec.arity;
    boundary.unwind = spec.unwind;
    boundary.returns = spec.returns;
    boundary.result_classes = spec.result_classes;
    backend.boundary(result, &params, &boundary)
}

fn submit_body(backend: &dyn abi::Backend, symbol: u32, spec: BodySpec) -> io::Result<()> {
    let slots = spec.slot_types.into_iter().map(abi::local).collect();
    backend.body(
        symbol,
        abi::Body {
            instructions: spec.instructions,
            operands: spec.operands,
            literals: spec.literals,
            slots,
            layout: spec.layout,
            facts: spec.facts,
            temps: spec.temps,
        },
    )
}

/// Replay a recorded module (whole or partitioned CGU) into a fresh live backend
/// and return the compiled relocatable ELF object bytes.
pub(super) fn replay_module<'a>(
    module: &RecordedModule,
    backend: &'a mut dyn abi::Backend,
    level: u32,
    layout: abi::SectionLayout,
) -> io::Result<&'a [u8]> {
    for (expected, name) in module.symbols.iter().enumerate() {
        let got = backend.symbol(name)?;
        if got as usize != expected {
            return Err(io::Error::other(
                "CGU symbol identity mismatch during replay",
            ));
        }
    }
    for (expected, record) in module.boundaries.iter().enumerate() {
        let got = submit_boundary(backend, record.result, &record.parameters, record.boundary)?;
        if got as usize != expected {
            return Err(io::Error::other(
                "CGU boundary identity mismatch during replay",
            ));
        }
    }
    for (expected, assembly) in module.assemblies.iter().enumerate() {
        let packet = assembly.to_abi()?;
        let got = backend.assembly(&packet)?;
        if got as usize != expected {
            return Err(io::Error::other(
                "CGU assembly identity mismatch during replay",
            ));
        }
    }
    for global in &module.globals {
        backend.global(
            global.symbol,
            global.ty,
            global.binding,
            global.storage,
            &global.data,
            global.imported,
        )?;
    }
    for func in &module.functions {
        backend.function(func.symbol, func.signature, func.binding, func.defined)?;
    }
    for &(symbol, key, value) in &module.facts {
        backend.fact(symbol, key, value)?;
    }
    for (symbol, name) in &module.object_names {
        backend.object_name(*symbol, name)?;
    }
    for (symbol, body) in &module.bodies {
        submit_body(backend, *symbol, body.clone())?;
    }
    backend.compile(level, layout)
}
