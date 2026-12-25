use crate::backend as abi;
mod assembly;
mod body;
mod data;
mod partition;
mod runtime;
mod scalar_assembly;
mod sink;
mod vector_assembly;
mod wire;

use crate::fasthash::{HashMap, HashSet};
use std::collections::BTreeMap;
use std::io;

use super::model::{
    GeneratedSymbol, ObjectClasses, Program, ResultStorage, SignatureId, Symbol, Ty,
};
use super::output::{GlobalName, SymbolName, symbols::VtableName};
use crate::names::LibraryIdentity;
use sink::{BoundarySpec, Context, ParamKind, ParamSpec, replay_module};

/// Shared backend ABI constants used by the native object emitter and CGU
/// partitioner so opcodes, flags, bindings, data kinds, and fact keys stay
/// defined in one place.
pub(super) mod codes {
    pub(super) const OP_CALL: u8 = super::body::Opcode::Call as u8;
    pub(super) const OP_ASM: u8 = super::body::Opcode::Asm as u8;
    pub(super) const CALL_SIGNATURE: u8 = super::body::CALL_SIGNATURE;
    pub(super) const VALUE_SYMBOL: u8 = 3;
    pub(super) const DATA_ADDRESS: u32 = 1;
    pub(super) const DATA_UNALIGNED_ADDRESS: u32 = 3;
    pub(super) const BINDING_DEFAULT: u32 = 0;
    pub(super) const BINDING_INTERNAL: u32 = 1;
    pub(super) const BINDING_WEAK: u32 = 3;
    pub(super) const FACT_ROLE: u32 = 10;
    pub(super) const FACT_LINKAGE: u32 = 11;
    pub(super) const FACT_FORCE_INLINE: u32 = 18;
    pub(super) const FACT_INLINE_HINT: u32 = 19;
    pub(super) const FACT_NO_INLINE: u32 = 20;
    pub(super) const FACT_WEAK: u32 = 21;
    pub(super) const FACT_COLD: u32 = 22;
    pub(super) const FACT_VISIBILITY: u32 = 33;
    pub(super) const VISIBILITY_HIDDEN: u32 = 2;
}

pub(crate) struct ObjectWriter {
    context: Context,
    declarations: BTreeMap<u32, Declaration>,
    definitions: HashSet<u32>,
    object_names: BTreeMap<u32, Box<str>>,
    runtime: runtime::Runtime,
    next_unit: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Declaration {
    Procedure {
        signature: u32,
        binding: u32,
        never: bool,
        c_linkage: bool,
    },
    Global {
        ty: u64,
        binding: u32,
        storage: u32,
    },
}

/// Local ELF symbols need a unique name inside the joined object. Keep the
/// crate name and the generated suffix for tools that inspect these symbols.
/// The full crate identity is still required for every cross-object reference.
struct LocalNames {
    procedures: HashSet<Symbol>,
    prefix: String,
}

impl LocalNames {
    fn new(program: &Program, unit: usize, identity: &LibraryIdentity) -> Self {
        let mut procedures = HashSet::default();
        for procedure in &program.procedures {
            let symbol = procedure.symbol;
            if let Symbol::Rust(def) = symbol
                && (program.is_weak_definition(def) || program.native_procedure_name(def).is_some())
            {
                continue;
            }
            if program.procedure_body(procedure).is_some()
                && program.internal_procedure(symbol, true)
            {
                procedures.insert(symbol);
            }
        }
        // Portable exact names starting with rg.elf. are encoded with a
        // hexadecimal suffix. L cannot start one of those suffixes.
        let prefix = format!("rg.elf.L{unit}.{}.", identity.crate_identity().name());
        Self { procedures, prefix }
    }

    fn shorten(&self, program: &Program, symbol: GeneratedSymbol, name: &mut String) {
        let private = match symbol {
            GeneratedSymbol::Procedure(proc) => self.procedures.contains(&proc),
            GeneratedSymbol::Data(index) => {
                let object = &program.constants[index as usize];
                !object.mutable
                    && !object.needs_fixup
                    && !program.named_globals.contains_key(&index)
            }
            GeneratedSymbol::Vtable(_) => false,
        };
        if private
            && let Some(full) = program.library_prefix.as_deref()
            && name.strip_prefix('@').is_some_and(|s| s.starts_with(full))
        {
            name.replace_range(1..=full.len(), &self.prefix);
        }
    }
}

struct Unit<'a> {
    context: &'a mut Context,
    program: &'a Program,
    object_names: &'a mut BTreeMap<u32, Box<str>>,
    symbols: HashMap<GeneratedSymbol, u32>,
    locals: Option<LocalNames>,
    signatures: HashMap<SignatureId, u32>,
    assemblies: HashMap<u32, u32>,
    black_box: Option<u32>,
    frame_fence: Option<u32>,
    memory_assemblies: HashMap<u8, u32>,
    scalar_assemblies: HashMap<u8, u32>,
    vector_assemblies: HashMap<u8, u32>,
}

impl ObjectWriter {
    pub(crate) fn new(context: io::Result<Box<dyn abi::Backend>>) -> io::Result<Self> {
        Ok(Self {
            context: Context::Live(context?),
            declarations: BTreeMap::new(),
            definitions: HashSet::default(),
            object_names: BTreeMap::new(),
            runtime: runtime::Runtime::default(),
            next_unit: 0,
        })
    }

    pub(crate) fn recording() -> Self {
        Self {
            context: Context::Record(Box::default()),
            declarations: BTreeMap::new(),
            definitions: HashSet::default(),
            object_names: BTreeMap::new(),
            runtime: runtime::Runtime::default(),
            next_unit: 0,
        }
    }

    pub(crate) fn is_recording(&self) -> bool {
        self.context.is_recording()
    }

    /// Deterministically choose the CGU partition count from explicit
    /// `-C codegen-units=N`, optimization level, and cheap program body/inst
    /// counts, completely independent of host CPU count.
    pub(crate) fn choose_cgu_count(
        requested_cgus: usize,
        level: u32,
        defined_funcs: usize,
        total_insts: usize,
    ) -> usize {
        partition::choose_cgu_count(requested_cgus, level, defined_funcs, total_insts)
    }

    pub(crate) fn write_unit(
        &mut self,
        mut program: Program,
        identity: &LibraryIdentity,
    ) -> io::Result<()> {
        let portable = program.linkage.has_dependency_metadata || program.library_prefix.is_some();
        program.linkage.joined = true;
        if program.library_prefix.is_none() {
            program.library_prefix = Some(identity.prefix().into());
        }
        // Keep full crate-unique names while recording so cross-CGU promotions
        // never collide with another crate's symbols; CGU-local symbols are
        // shortened when each CGU is built.
        let locals = (!self.context.is_recording() && portable && program.hosted())
            .then(|| LocalNames::new(&program, self.next_unit, identity));
        self.next_unit += 1;
        self.write_program(&program, locals)
    }

    pub(crate) fn write(&mut self, program: &Program) -> io::Result<()> {
        self.write_program(program, None)
    }

    fn write_program(&mut self, program: &Program, locals: Option<LocalNames>) -> io::Result<()> {
        self.runtime.select(program);
        let mut unit = Unit {
            context: &mut self.context,
            program,
            object_names: &mut self.object_names,
            symbols: HashMap::default(),
            locals,
            signatures: HashMap::default(),
            assemblies: HashMap::default(),
            black_box: None,
            frame_fence: None,
            memory_assemblies: HashMap::default(),
            scalar_assemblies: HashMap::default(),
            vector_assemblies: HashMap::default(),
        };
        unit.write_data(&mut self.declarations, &mut self.definitions)?;
        for procedure in &program.procedures {
            let symbol = unit.symbol(GeneratedSymbol::Procedure(procedure.symbol))?;
            let memory = matches!(procedure.symbol, Symbol::Memory(_));
            let signature = unit.signature(procedure.signature, memory)?;
            let body = program.procedure_body(procedure);
            let naked = match procedure.symbol {
                Symbol::Rust(def) => program
                    .naked_assembly
                    .as_ref()
                    .and_then(|map| map.get(&def))
                    .copied(),
                _ => None,
            };
            self.runtime.record(
                program,
                procedure,
                symbol,
                signature,
                body.is_some() || naked.is_some(),
            );
            let binding = match procedure.symbol {
                Symbol::Rust(def) if program.is_weak_definition(def) => codes::BINDING_WEAK,
                name if program.internal_procedure(name, body.is_some()) => codes::BINDING_INTERNAL,
                _ => codes::BINDING_DEFAULT,
            };
            if body.is_some() || naked.is_some() {
                self.definitions.insert(symbol);
                unit.context.function(symbol, signature, binding, true)?;
                if matches!(procedure.symbol, Symbol::Entry) {
                    unit.context.fact(symbol, codes::FACT_ROLE, 1)?;
                }
                if binding == codes::BINDING_WEAK {
                    unit.context.fact(symbol, codes::FACT_WEAK, 1)?;
                }
                if let Some(index) = naked {
                    let params = program.params(&program.signatures[procedure.signature.index()]);
                    Unit::module_assembly(index, Some((symbol, abi::count(params.len())?)))?;
                } else if let Some(body) = body {
                    for (key, _) in body.hints() {
                        unit.context.fact(symbol, key, 1)?;
                    }
                    unit.write_body(symbol, procedure.signature, body)
                        .map_err(|error| {
                            io::Error::other(format!(
                                "{}: {error}",
                                SymbolName(program, procedure.symbol)
                            ))
                        })?;
                }
            } else {
                let never = program.signatures[procedure.signature.index()].never;
                let entry = Declaration::Procedure {
                    signature,
                    binding,
                    never,
                    c_linkage: memory,
                };
                self.declarations
                    .entry(symbol)
                    .and_modify(|prior| {
                        // Keep the runtime boundary when another unit
                        // already imported the same external symbol.
                        if never || memory {
                            *prior = entry;
                        }
                    })
                    .or_insert(entry);
            }
        }
        for index in 0..program.global_assembly_count {
            Unit::module_assembly(crate::source::output_index(index)?, None)?;
        }
        Ok(())
    }

    pub(crate) fn finish(&mut self, level: u32, layout: abi::SectionLayout) -> io::Result<&[u8]> {
        self.finalize()?;
        match &mut self.context {
            Context::Live(backend) => backend.compile(level, layout),
            Context::Record(_) => Err(io::Error::other(
                "recorded object writer requires finish_split",
            )),
        }
    }

    /// Finalize a recorded module, build its CGU partition plan, and stream
    /// individual CGUs to the caller's scheduler without materializing all
    /// remote wire packets up front. CGU 0 compiles in-process via `backend`.
    pub(crate) fn finish_split(
        mut self,
        mut backend: Box<dyn abi::Backend>,
        target_cgus: usize,
        level: u32,
        layout: abi::SectionLayout,
        compile_cgus: impl FnOnce(
            usize,
            &(dyn Fn(usize) -> io::Result<Vec<u8>> + Sync),
            &(dyn Fn(usize, Box<dyn abi::Backend>) -> io::Result<Vec<u8>> + Sync),
            &mut dyn FnMut() -> io::Result<Vec<u8>>,
        ) -> io::Result<Vec<Vec<u8>>>,
    ) -> io::Result<Vec<Vec<u8>>> {
        self.finalize()?;
        let Context::Record(module) = self.context else {
            return Err(io::Error::other(
                "finish_split requires a recording object writer",
            ));
        };
        let Some(plan) = partition::Plan::build(&module, target_cgus, level)? else {
            let bytes = replay_module(*module, &mut *backend, level, layout)?;
            return Ok(vec![bytes.to_vec()]);
        };
        let cgu_count = plan.cgu_count();
        let encode_cgu = |index: usize| -> io::Result<Vec<u8>> {
            let cgu = plan.build_cgu(index)?;
            wire::encode(&cgu)
        };
        let compile_local =
            |index: usize, mut local_backend: Box<dyn abi::Backend>| -> io::Result<Vec<u8>> {
                let cgu = plan.build_cgu(index)?;
                let bytes = replay_module(cgu, &mut *local_backend, level, layout)?;
                Ok(bytes.to_vec())
            };
        let mut compile_first = || -> io::Result<Vec<u8>> {
            let first = plan.build_cgu(0)?;
            let bytes = replay_module(first, &mut *backend, level, layout)?;
            Ok(bytes.to_vec())
        };
        compile_cgus(cgu_count, &encode_cgu, &compile_local, &mut compile_first)
    }

    /// Decode one serialized CGU packet inside a worker process and compile it
    /// to relocatable ELF object bytes using `backend`.
    pub(crate) fn compile_cgu_packet(
        packet: &[u8],
        mut backend: Box<dyn abi::Backend>,
        level: u32,
        layout: abi::SectionLayout,
    ) -> io::Result<Vec<u8>> {
        let module = wire::decode(packet)?;
        let bytes = replay_module(module, &mut *backend, level, layout)?;
        Ok(bytes.to_vec())
    }

    fn finalize(&mut self) -> io::Result<()> {
        self.write_runtime()?;
        for (&symbol, &declaration) in &self.declarations {
            if self.definitions.contains(&symbol) {
                continue;
            }
            match declaration {
                Declaration::Procedure {
                    signature,
                    binding,
                    c_linkage,
                    ..
                } => {
                    self.context.function(symbol, signature, binding, false)?;
                    if c_linkage {
                        self.context.fact(symbol, codes::FACT_LINKAGE, 1)?;
                    }
                }
                Declaration::Global {
                    ty,
                    binding,
                    storage,
                } => self
                    .context
                    .global(symbol, ty, binding, storage, &[], true)?,
            }
        }
        for (&symbol, name) in &self.object_names {
            self.context.object_name(symbol, name)?;
        }
        Ok(())
    }
}

impl Unit<'_> {
    fn symbol(&mut self, symbol: GeneratedSymbol) -> io::Result<u32> {
        if let Some(&id) = self.symbols.get(&symbol) {
            return Ok(id);
        }
        let (mut name, def) = match symbol {
            GeneratedSymbol::Procedure(proc) => {
                let def = if let Symbol::Rust(def) = proc {
                    Some(def)
                } else {
                    None
                };
                (SymbolName(self.program, proc).to_string(), def)
            }
            GeneratedSymbol::Data(index) => (
                GlobalName(self.program, index).to_string(),
                self.program.named_globals.get(&index).map(|&(def, _)| def),
            ),
            GeneratedSymbol::Vtable(index) => (VtableName(self.program, index).to_string(), None),
        };
        if let Some(locals) = &self.locals {
            locals.shorten(self.program, symbol, &mut name);
        }
        let id = self.context.symbol(
            name.strip_prefix('@')
                .ok_or(crate::source::Missing("generated symbol prefix"))?,
        )?;
        if let Some(name) = def.and_then(|def| self.program.object_symbols.as_ref()?.get(&def)) {
            self.object_names.entry(id).or_insert_with(|| name.clone());
        }
        self.symbols.insert(symbol, id);
        Ok(id)
    }

    // Each compiler-supplied memory routine owns its signature ID.
    // No ordinary import or indirect call shares that ID.
    fn signature(&mut self, id: SignatureId, memory: bool) -> io::Result<u32> {
        if let Some(&signature) = self.signatures.get(&id) {
            return Ok(signature);
        }
        let program = self.program;
        let signature = &program.signatures[id.index()];
        let parameters: Vec<_> = program
            .params(signature)
            .iter()
            .zip(signature.params.clone())
            .map(|(&ty, index)| {
                if ty == Ty::Object {
                    let object = program.object_params[&index];
                    ParamSpec {
                        ty: object_type(object.bytes, object.align),
                        classes: classes(object.classes),
                        kind: ParamKind::Ordinary,
                    }
                } else {
                    let kind = if index == signature.params.start
                        && let ResultStorage::Indirect(bytes) = signature.result_storage
                    {
                        ParamKind::IndirectResult(bytes)
                    } else if let Some(&bytes) = program.param_object_bytes.get(&index) {
                        ParamKind::PointerExtent {
                            bytes,
                            noalias: program.param_noalias.contains(&index),
                        }
                    } else {
                        ParamKind::Ordinary
                    };
                    ParamSpec {
                        ty: scalar(ty),
                        classes: 0,
                        kind,
                    }
                }
            })
            .collect();
        let boundary = BoundarySpec {
            arity: signature.variadic.into(),
            unwind: u8::from(memory), // CPPGM_UNWIND_NO
            returns: if signature.result_storage == ResultStorage::NonNull {
                2
            } else {
                u8::from(signature.never)
            },
            result_classes: classes(
                program
                    .object_results
                    .get(&id)
                    .and_then(|object| object.classes),
            ),
        };
        let backend = self
            .context
            .boundary(result_type(program, id), &parameters, boundary)?;
        self.signatures.insert(id, backend);
        Ok(backend)
    }
}

fn result_type(program: &Program, id: SignatureId) -> u64 {
    let ty = program.signatures[id.index()].result;
    if ty == Ty::Object {
        let abi = program.object_results[&id];
        object_type(abi.bytes, abi.align)
    } else {
        scalar(ty)
    }
}

fn scalar(ty: Ty) -> u64 {
    u64::from(scalar_tag(ty))
}

fn scalar_tag(ty: Ty) -> u8 {
    match ty {
        Ty::Void => 0,
        Ty::I1 => 1,
        Ty::I8 => 2,
        Ty::U8 => 3,
        Ty::I16 => 4,
        Ty::U16 | Ty::F16 => 5,
        Ty::I32 => 6,
        Ty::U32 => 7,
        Ty::I64 => 8,
        Ty::I128 | Ty::F128 => 9,
        Ty::F32 => 10,
        Ty::F64 => 11,
        Ty::Ptr => 13,
        Ty::V128 => 14,
        Ty::Object => unreachable!("object type requires its size and alignment"),
    }
}

fn object_type(size: u64, align: u32) -> u64 {
    size << 16 | u64::from(align.trailing_zeros()) << 8 | 15
}

fn classes(classes: Option<ObjectClasses>) -> u8 {
    use ObjectClasses::{
        Integer, IntegerInteger, IntegerNone, IntegerSse, Memory, None, NoneInteger, NoneNone,
        NoneSse, Sse, SseInteger, SseNone, SseSse, SseSseUp,
    };
    const STATED: u8 = 128;
    STATED
        | match classes {
            Option::None => return 0,
            Some(Integer | IntegerNone) => 1,
            Some(Sse | SseNone) => 2,
            Some(None | NoneNone) => 0,
            Some(IntegerInteger) => 5,
            Some(IntegerSse) => 9,
            Some(SseInteger) => 6,
            Some(SseSse) => 10,
            Some(SseSseUp) => 14,
            Some(NoneInteger) => 4,
            Some(NoneSse) => 8,
            Some(Memory) => 16,
        }
}

// The pinned ABI has no module or naked assembly entry points.
impl Unit<'_> {
    pub(super) fn module_assembly(_: u32, _: Option<(u32, u32)>) -> io::Result<()> {
        Err(io::Error::other(
            "direct object emission requires support for global and naked assembly",
        ))
    }
}
