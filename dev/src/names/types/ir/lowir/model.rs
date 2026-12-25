mod relays;
mod slots;

use crate::fasthash::HashMap;
use crate::on_demand::OnDemand;
use crate::source::{Missing, output_index};
use std::num::NonZeroU32;
use std::ops::Range;

use super::super::{BlockId, DefId};
use crate::assembly::{BitAction, MaskedMove, StreamingMove};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Ty {
    Void,
    I1,
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    I64,
    I128,
    F16,
    F32,
    F64,
    F128,
    V128,
    Ptr,
    Object,
}

impl Ty {
    pub(super) fn width(self) -> u32 {
        match self {
            Self::I1 => 1,
            Self::I8 | Self::U8 => 8,
            Self::I16 | Self::U16 | Self::F16 => 16,
            Self::I32 | Self::U32 | Self::F32 => 32,
            Self::I64 | Self::F64 | Self::Ptr => 64,
            Self::I128 | Self::F128 | Self::V128 => 128,
            Self::Void | Self::Object => 0,
        }
    }

    pub(super) fn is_float(self) -> bool {
        self.float_kind().is_some()
    }
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(super) enum Symbol {
    Rust(DefId),
    Drop(super::super::destruction::RecipeId),
    ReadSliceCursor,
    RemF32,
    RemF64,
    FloatRuntime(super::float::Runtime),
    X86Immediate(u32),
    Abort,
    UnwindResume,
    Memory(super::memory::Runtime),
    Entry,
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(super) enum GeneratedSymbol {
    Procedure(Symbol),
    Data(u32),
    Vtable(u32),
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(super) struct SignatureId(NonZeroU32);

impl SignatureId {
    pub(super) fn index(self) -> usize {
        (self.0.get() - 1) as usize
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ResultStorage {
    Ordinary,
    NonNull,
    Indirect(u64),
}

pub(super) struct Signature {
    pub(super) result_storage: ResultStorage,
    pub(super) params: Range<u32>,
    pub(super) result: Ty,
    pub(super) never: bool,
    pub(super) variadic: bool,
    pub(super) foreign_wide_float: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ObjectAbi {
    pub(super) bytes: u64,
    pub(super) align: u32,
    pub(super) classes: Option<ObjectClasses>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum ObjectClasses {
    Integer,
    Sse,
    None,
    IntegerInteger,
    IntegerSse,
    IntegerNone,
    SseInteger,
    SseSse,
    SseSseUp,
    SseNone,
    NoneInteger,
    NoneSse,
    NoneNone,
    Memory,
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<ObjectAbi>() == 16);
#[cfg(test)]
const _: () = assert!(std::mem::size_of::<(u32, ObjectClasses)>() == 8);

/// Hosted clients and providers share a compact layout. Standalone
/// source libraries retain their declared ABI and course lowering.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum CodegenMode {
    #[default]
    Bootstrap,
    Standalone,
    Hosted,
}

#[derive(Default, PartialEq, Eq)]
enum RustSymbols {
    #[default]
    Shared,
    Local,
}

#[derive(Default)]
pub(in crate::names::types) struct Linkage {
    pub(super) joined: bool,
    pub(super) mode: CodegenMode,
    rust_symbols: RustSymbols,
    pub(in crate::names::types) external_functions: Vec<DefId>,
    pub(in crate::names::types) native_exports: Vec<DefId>,
    pub(in crate::names::types) alloc_runtime: bool,
    pub(in crate::names::types) has_dependency_metadata: bool,
}

#[derive(Default)]
pub(crate) struct Program {
    pub(super) closure_count: u32,
    pub(super) caller_shim_count: usize,
    pub(super) black_box_assembly: bool,
    pub(super) frame_fence: bool,
    pub(super) streaming_assembly: u32,
    pub(super) inline_assembly: Vec<super::inline_assembly::Assembly>,
    pub(super) inline_arguments: Vec<super::inline_assembly::Argument>,
    pub(super) assembly_constants: Vec<[u8; 16]>,
    pub(super) global_assembly_count: usize,
    pub(super) scalar_assembly: u16,
    pub(super) memory_assembly: u32,
    pub(super) float_assembly: u8,
    pub(super) naked_assembly: Option<Box<HashMap<DefId, u32>>>,
    pub(super) masked_assembly: u16,
    pub(super) library_prefix: Option<Box<str>>,
    pub(in crate::names::types) linkage: Linkage,
    pub(super) omitted_declarations: Vec<DefId>,
    pub(super) library_declarations: Vec<(DefId, usize)>,
    pub(super) source_ordinals: Option<(usize, usize)>,
    pub(super) source_specializations: Vec<(DefId, usize)>,
    pub(super) intrinsics: Vec<super::Intrinsic>,
    pub(super) intrinsic_ordinals: HashMap<DefId, usize>,
    pub(super) slice_read_ordinal: Option<usize>,
    pub(super) instance_names: HashMap<DefId, (DefId, usize)>,
    pub(super) imported_closures: Box<[DefId]>,
    pub(super) virtual_names: HashMap<DefId, (u32, u32)>,
    pub(super) callable_virtual_names: HashMap<DefId, u32>,
    pub(super) callable_target_names: HashMap<DefId, u32>,
    pub(super) callable_closure_names: HashMap<DefId, (&'static str, usize)>,
    pub(super) owned_closure_names: HashMap<DefId, (DefId, bool)>,
    pub(super) recipe_numbers: Vec<u32>,
    pub(super) linkage_symbols: HashMap<DefId, Box<str>>,
    pub(super) renamed_symbols: Option<Box<HashMap<GeneratedSymbol, Box<str>>>>,
    pub(super) object_symbols: Option<Box<HashMap<DefId, Box<str>>>>,
    pub(super) constants: Vec<ConstantObject>,
    pub(super) named_globals: HashMap<u32, (DefId, bool)>,
    pub(super) weak_globals: Option<Box<crate::fasthash::HashSet<u32>>>,
    pub(in crate::names::types) weak_definitions: Option<Box<crate::fasthash::HashSet<DefId>>>,
    pub(super) vtables: Vec<super::object::Vtable>,
    pub(super) vtable_numbers: Vec<u32>,
    pub(super) vtable_roots: Vec<(u32, u32)>,
    pub(super) data_numbers: Vec<u32>,
    pub(in crate::names::types) missing_object_metadata: bool,
    pub(super) data_parts: Vec<DataPart>,
    pub(super) procedures: Vec<Procedure>,
    pub(super) shared_bodies: Option<Box<HashMap<DefId, usize>>>,
    pub(super) signatures: Vec<Signature>,
    pub(super) parameters: Vec<Ty>,
    pub(super) object_params: HashMap<u32, ObjectAbi>,
    pub(super) object_results: HashMap<SignatureId, ObjectAbi>,
    pub(super) param_object_bytes: HashMap<u32, u64>,
    pub(super) param_noalias: crate::fasthash::HashSet<u32>,
}

impl Program {
    pub(in crate::names::types) fn set_declaration_numbering(
        &mut self,
        omitted_declarations: Vec<DefId>,
        library_declarations: Vec<(DefId, usize)>,
        source_ordinals: Option<(usize, usize)>,
        source_specializations: Vec<(DefId, usize)>,
    ) {
        self.omitted_declarations = omitted_declarations;
        self.library_declarations = library_declarations;
        self.source_ordinals = source_ordinals;
        self.source_specializations = source_specializations;
    }

    pub(super) fn source_specialization_number(&self, def: DefId) -> Option<usize> {
        let index = self
            .source_specializations
            .binary_search_by_key(&def, |&(def, _)| def)
            .ok()?;
        Some(self.source_specializations[index].1)
    }

    pub(super) fn declaration_number(&self, def: DefId) -> usize {
        if let Ok(index) = self
            .library_declarations
            .binary_search_by_key(&def, |&(def, _)| def)
        {
            let (_, ordinal) = self.library_declarations[index];
            return ordinal;
        }
        let ordinal =
            crate::names::types::store::declaration_number(def, &self.omitted_declarations);
        if let Some((first_local, base)) = self.source_ordinals
            && def.index() >= first_local
        {
            return base + (ordinal - first_local);
        }
        ordinal
    }

    /// All Rust calls to these definitions originate in this object.
    /// Exact symbol names, including runtime entry points, can have C callers.
    pub(crate) fn localize_rust_functions(&mut self) {
        self.linkage.rust_symbols = RustSymbols::Local;
    }

    pub(super) fn hosted(&self) -> bool {
        self.linkage.mode == CodegenMode::Hosted
    }

    pub(super) fn local_rust_symbols(&self) -> bool {
        self.linkage.rust_symbols == RustSymbols::Local
    }

    /// Exact exported definitions in object spelling, including names for
    /// which the `LowIR` text format needs a private alias.
    pub(crate) fn native_exports(&self) -> impl Iterator<Item = &str> {
        self.linkage.native_exports.iter().filter_map(|def| {
            self.object_symbols
                .as_ref()
                .and_then(|names| names.get(def))
                .or_else(|| self.linkage_symbols.get(def))
                .map(Box::as_ref)
        })
    }

    pub(in crate::names::types) fn needs_entry_fixups(&self) -> bool {
        self.constants.iter().any(|object| object.needs_fixup)
    }

    pub(in crate::names::types) fn set_linkage_symbols(
        &mut self,
        prefix: Option<Box<str>>,
        names: HashMap<DefId, Box<str>>,
    ) {
        self.library_prefix = prefix;
        self.linkage_symbols = names;
    }

    pub(super) fn push_procedure(&mut self, procedure: Procedure) {
        if procedure
            .body
            .as_ref()
            .is_some_and(Function::needs_frame_fence)
        {
            self.frame_fence = true;
        }
        self.procedures.push(procedure);
    }

    /// Cheap count of defined bodies and their `LowIR` instructions + blocks so
    /// the driver can choose direct single-object submission without recording
    /// or building partition analysis for small crates.
    pub(crate) fn defined_procedure_counts(&self) -> (usize, usize) {
        let mut funcs = 0usize;
        let mut insts = 0usize;
        for procedure in &self.procedures {
            if let Some(body) = self.procedure_body(procedure) {
                funcs += 1;
                insts += body.insts.len() + body.blocks.len();
            }
        }
        (funcs, insts)
    }

    /// Verify that two lowered `SignatureId`s carry identical native ABI
    /// boundaries, including indirect result storage, object layouts/classes,
    /// pointer extents, noalias, variadic and never flags.
    pub(super) fn same_signature_abi(&self, a: SignatureId, b: SignatureId) -> bool {
        if a == b {
            return true;
        }
        let left = &self.signatures[a.index()];
        let right = &self.signatures[b.index()];
        if left.result != right.result
            || left.never != right.never
            || left.variadic != right.variadic
            || left.result_storage != right.result_storage
            || left.foreign_wide_float != right.foreign_wide_float
            || self.params(left) != self.params(right)
            || self.object_results.get(&a) != self.object_results.get(&b)
        {
            return false;
        }
        left.params
            .clone()
            .zip(right.params.clone())
            .all(|(lp, rp)| {
                self.object_params.get(&lp) == self.object_params.get(&rp)
                    && self.param_object_bytes.get(&lp) == self.param_object_bytes.get(&rp)
                    && self.param_noalias.contains(&lp) == self.param_noalias.contains(&rp)
            })
    }
}

pub(super) struct ConstantObject {
    pub(super) size: u64,
    pub(super) align: u32,
    pub(super) data: ConstantData,
    pub(super) needs_fixup: bool,
    pub(super) mutable: bool,
}

pub(super) enum ConstantData {
    Bytes(Box<[u8]>),
    RepeatedByte(u8),
    Parts(Range<u32>),
}

#[derive(Clone, Copy)]
pub(super) enum Relocation {
    Global(u32, u64),
    Rust(DefId),
    Vtable(u32),
}

pub(super) struct DataPart {
    pub(super) offset: u64,
    pub(super) kind: DataKind,
}

pub(super) enum DataKind {
    Scalar(Ty, [u8; 16]),
    Bytes(Box<[u8]>, u32),
    Address(Relocation, bool),
    Repeat {
        stride: u64,
        length: u64,
        parts: Range<u32>,
    },
}

#[derive(Default)]
pub(super) struct DataWalk {
    stack: Vec<DataRun>,
}

struct DataRun {
    base: u64,
    stride: u64,
    remaining: u64,
    first: u32,
    cursor: Range<u32>,
}

impl DataWalk {
    pub(super) fn start(&mut self, parts: Range<u32>) {
        debug_assert!(self.stack.is_empty());
        self.push(0, 0, 1, parts);
    }

    fn push(&mut self, base: u64, stride: u64, remaining: u64, parts: Range<u32>) {
        self.stack.push(DataRun {
            base,
            stride,
            remaining,
            first: parts.start,
            cursor: parts,
        });
    }

    pub(super) fn next<'a>(&mut self, parts: &'a [DataPart]) -> Option<(u64, &'a DataKind)> {
        loop {
            let current = self.stack.last_mut()?;
            if let Some(index) = current.cursor.next() {
                let part = &parts[index as usize];
                let offset = current.base + part.offset;
                match &part.kind {
                    DataKind::Repeat {
                        stride,
                        length,
                        parts,
                    } => {
                        self.push(offset, *stride, *length, parts.clone());
                    }
                    kind => return Some((offset, kind)),
                }
            } else {
                current.remaining -= 1;
                if current.remaining == 0 {
                    self.stack.pop();
                } else {
                    current.base += current.stride;
                    current.cursor.start = current.first;
                }
            }
        }
    }
}

impl Program {
    pub(super) fn signature(
        &mut self,
        params: impl IntoIterator<Item = Ty>,
        result: Ty,
        never: bool,
    ) -> Result<SignatureId, Missing> {
        let start = output_index(self.parameters.len())?;
        self.parameters.extend(params);
        self.finish_signature(start, result, never)
    }

    pub(super) fn try_signature(
        &mut self,
        params: impl IntoIterator<Item = Result<Ty, Missing>>,
        result: Ty,
        never: bool,
    ) -> Result<SignatureId, Missing> {
        let start = output_index(self.parameters.len())?;
        for param in params {
            self.parameters.push(param?);
        }
        self.finish_signature(start, result, never)
    }

    fn finish_signature(
        &mut self,
        start: u32,
        result: Ty,
        never: bool,
    ) -> Result<SignatureId, Missing> {
        let end = output_index(self.parameters.len())?;
        let id = SignatureId(
            NonZeroU32::new(output_index(self.signatures.len() + 1)?)
                .ok_or(Missing("signature ID"))?,
        );
        self.signatures.push(Signature {
            result_storage: ResultStorage::Ordinary,
            params: start..end,
            result,
            never,
            variadic: false,
            foreign_wide_float: false,
        });
        Ok(id)
    }

    pub(super) fn copy_signature_facts(
        &mut self,
        from: SignatureId,
        to: SignatureId,
        skip_to: Option<u32>,
        insert_at: Option<u32>,
    ) {
        let (result_storage, from_params, to_start, to_len) = {
            let src = &self.signatures[from.index()];
            let dst = &self.signatures[to.index()];
            (
                src.result_storage,
                src.params.clone(),
                dst.params.start,
                dst.params.end - dst.params.start,
            )
        };
        let dst = &mut self.signatures[to.index()];
        dst.result_storage = result_storage;
        for src_idx in from_params.clone() {
            let i = src_idx - from_params.start;
            let dst_offset = match insert_at {
                Some(pos) if i >= pos => i + 1,
                _ => i,
            };
            if skip_to == Some(dst_offset) || dst_offset >= to_len {
                continue;
            }
            if let Some(&bytes) = self.param_object_bytes.get(&src_idx) {
                self.param_object_bytes.insert(to_start + dst_offset, bytes);
            }
            if self.param_noalias.contains(&src_idx) {
                self.param_noalias.insert(to_start + dst_offset);
            }
        }
    }

    pub(super) fn params(&self, signature: &Signature) -> &[Ty] {
        &self.parameters[signature.params.start as usize..signature.params.end as usize]
    }
}

pub(super) struct Procedure {
    pub(super) symbol: Symbol,
    pub(super) signature: SignatureId,
    pub(super) body: Option<Function>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Slot(Operand);

impl Slot {
    // A private Rust object can be backed by a pointer supplied by
    // the caller. Keep the same compact operand representation for the
    // two kinds of storage. Only stack slots enter the function's table.
    fn stack(index: usize) -> Self {
        Self(Operand::tagged(crate::arena_index::offset(index), 5))
    }

    pub(super) fn at(pointer: Operand) -> Self {
        debug_assert!(matches!(
            pointer.kind(),
            OperandKind::Parameter(_) | OperandKind::Temporary(_)
        ));
        Self(pointer)
    }

    fn pointer(self) -> Option<Operand> {
        (!matches!(self.0.kind(), OperandKind::Slot(_))).then_some(self.0)
    }

    pub(super) fn index(self) -> u32 {
        let OperandKind::Slot(index) = self.0.kind() else {
            unreachable!("only physical slots have a stack index")
        };
        index
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(super) struct Operand(NonZeroU32);

pub(super) enum OperandKind {
    Small(u32),
    Null,
    Parameter(u32),
    Temporary(u32),
    Literal(u32),
    Object(u32),
    Slot(u32),
}

impl Operand {
    pub(super) const NULL: Self = Self(NonZeroU32::new(6).unwrap());

    fn tagged(index: u32, tag: u32) -> Self {
        assert!(index <= u32::MAX / 8, "LowIR operand index exhausted");
        let Some(bits) = NonZeroU32::new(index * 8 + tag) else {
            unreachable!("tag zero is reserved for small integers biased by one")
        };
        Self(bits)
    }

    pub(super) fn parameter(index: u32) -> Self {
        Self::tagged(index, 1)
    }

    fn temporary(index: u32) -> Self {
        Self::tagged(index, 2)
    }

    fn object(index: u32) -> Self {
        Self::tagged(index, 4)
    }

    pub(super) fn slot(slot: Slot) -> Self {
        slot.0
    }

    pub(super) fn kind(self) -> OperandKind {
        let bits = self.0.get();
        let index = bits / 8;
        match bits % 8 {
            0 => OperandKind::Small(index - 1),
            1 => OperandKind::Parameter(index),
            2 => OperandKind::Temporary(index),
            3 => OperandKind::Literal(index),
            4 => OperandKind::Object(index),
            5 => OperandKind::Slot(index),
            6 => OperandKind::Null,
            _ => unreachable!(),
        }
    }
}

pub(super) struct Literal {
    pub(super) bits: [u8; 16],
    pub(super) ty: Ty,
}

#[derive(Clone, Copy)]
pub(super) enum Unary {
    Neg,
    Not,
    BitNot,
    Clz,
    Ctz,
    Bswap,
}

#[derive(Clone, Copy)]
pub(super) enum VectorOp {
    FromI32,
    FromI64,
    UnpackLowI64,
    Xor,
    AddBytes,
    AddWords,
    AddDwords,
    AddQwords,
    SubBytes,
    SubWords,
    SubDwords,
    SubQwords,
    CompareEqualWords,
    CompareEqualDwords,
    CompareGreaterWords,
    CompareGreaterDwords,
    CompareGreaterBytes,
    CompareEqualBytes,
    And,
    Or,
    ByteSignMask,
}

#[derive(Clone, Copy)]
pub(super) enum Binary {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    UDiv,
    UMod,
    And,
    Or,
    Xor,
    Shl,
    Shr,
    UShr,
}

#[derive(Clone, Copy)]
pub(super) enum Cmp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    ULt,
    ULe,
    UGt,
    UGe,
}

#[derive(Clone, Copy)]
pub(super) enum Convert {
    SExt,
    ZExt,
    Trunc,
    TruncExact,
    SIToFP,
    UIToFP,
    FPToSI,
    FPToUI,
    FPExt,
    FPTrunc,
}

#[derive(Clone, Copy)]
pub(super) enum Callee {
    Direct(Symbol),
    Indirect(Operand),
}

pub(super) struct Call {
    pub(super) callee: Callee,
    pub(super) signature: SignatureId,
    pub(super) args: u32,
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<Call>() == 16);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Memory {
    Slot(Slot),
    Pointer(Operand),
    Global(u32),
}

impl Memory {
    // Normalize as each instruction is emitted. An indirect place is
    // never a stack slot to the liveness pass or to either writer.
    fn resolved(self) -> Self {
        match self {
            Self::Slot(slot) => slot.pointer().map_or(self, Self::Pointer),
            other => other,
        }
    }
}

pub(super) struct ObjectCopy {
    pub(super) size: u64,
    pub(super) align: u32,
    pub(super) source: Operand,
    pub(super) target: Operand,
}

#[derive(Clone, Copy)]
pub(super) enum AtomicKind {
    Load,
    Store(Operand),
    Exchange(Operand),
    AddFetch(Operand),
    CompareExchange {
        expected: Operand,
        desired: Operand,
        failure: u8,
    },
}

pub(super) struct Atomic {
    pub(super) result: Option<Operand>,
    pub(super) pointer: Operand,
    pub(super) ty: Ty,
    pub(super) order: u8,
    pub(super) kind: AtomicKind,
}

#[derive(Clone, Copy)]
pub(super) enum IndexType {
    Scalar(Ty),
    Object { size: u16, align: u8 },
}

#[derive(Clone, Copy)]
pub(super) struct ElementIndex {
    coordinate: Operand,
    pub(super) stride: u64,
    size: Option<u16>,
}

pub(super) enum Inst {
    Load(Operand, Ty, Memory),
    VaArg(Operand, Ty, Operand),
    VolatileLoad(Operand, Ty, Operand),
    VolatileStore(Ty, Operand, Operand),
    Store(Ty, Operand, Memory),
    SlotAddr(Operand, Slot),
    // A fresh address used only for the duration of a Rust call. Both an
    // indirect result and a by-value argument are owned memory transfers.
    IndirectAddr(Operand, Slot),
    GlobalAddr(Operand, u32),
    VtableAddr(Operand, u32),
    Index(Operand, IndexType, Operand, Operand),
    CopyObj(u32),
    Atomic(u32),
    AtomicFence { order: u8, signal: bool },
    BlackBox(Operand),
    StreamingMove(StreamingMove, Operand, Operand),
    AssemblyFlags(bool, Operand),
    AssemblyBit(BitAction, bool, [Operand; 3]),
    AssemblyCpuId(u32),
    AssemblyDivideWide(u32),
    AssemblyMemory(crate::assembly::MemoryAssembly, u32),
    InlineAssembly(u32),
    AssemblyFloat(crate::assembly::FloatAssembly, u32),
    AssemblyBreakpoint,
    AssemblyPause,
    AssemblyXgetbv(u32),
    AssemblyMasked(MaskedMove, u32),
    Addr(Operand, DefId),
    Copy(Operand, Ty, Operand),
    NonNull(Operand, Operand),
    Unary(Operand, Unary, Ty, Operand),
    Vector(Operand, VectorOp, Operand, Option<Operand>),
    Binary(Operand, Binary, Ty, Operand, Operand),
    Cmp(Operand, Cmp, Ty, Operand, Operand),
    Convert(Operand, Convert, Ty, Ty, Operand),
    Call(Option<Operand>, u32),
    EhTry(BlockId),
    EhCleanup(BlockId),
    EhEnd,
    EhCatchAll(u32),
    Exception(Operand),
}

pub(super) enum End {
    Jump(BlockId),
    Branch(Operand, BlockId, BlockId),
    Return(Option<Operand>),
    Unreachable,
}

pub(super) struct Block {
    pub(super) id: BlockId,
    pub(super) end: u32,
    pub(super) terminator: End,
}

#[derive(Default)]
pub(super) struct TargetInstructions {
    pub(super) atomics: Vec<Atomic>,
    pub(super) arguments: Vec<Operand>,
}

#[derive(Default)]
pub(super) struct Function {
    pub(super) hints: crate::names::types::store::CodegenHints,
    has_overaligned_object: bool,
    has_call: bool,
    pub(super) slots: Vec<Ty>,
    pub(super) objects: Vec<(u64, u32)>,
    pub(super) copies: Vec<ObjectCopy>,
    pub(super) target: Option<Box<TargetInstructions>>,
    pub(super) insts: Vec<Inst>,
    pub(super) calls: Vec<Call>,
    pub(super) args: Vec<Operand>,
    pub(super) variadic_classes: OnDemand<Vec<(u32, ObjectClasses)>>,
    pub(super) blocks: Vec<Block>,
    pub(super) literals: Vec<Literal>,
}

impl Function {
    /// CPPGM's -O3 sibling tail-call pass does not track addresses derived
    /// from dynamically realigned (>16-byte) stack slots. Keep the caller's
    /// frame live across any call in functions that allocate such a slot.
    pub(super) fn needs_frame_fence(&self) -> bool {
        self.has_overaligned_object && self.has_call
    }

    // CPPGM metadata keys and their text spellings. Both writers publish
    // the same hints for a locally lowered or imported function body.
    pub(super) fn hints(&self) -> impl Iterator<Item = (u32, &'static str)> {
        use crate::names::types::store::CodegenHints;
        let inline = match self.hints.0 & CodegenHints::INLINE_MASK {
            CodegenHints::ALWAYS => Some((18, "force_inline=yes")),
            CodegenHints::INLINE => Some((19, "inline_hint=yes")),
            CodegenHints::NEVER => Some((20, "no_inline=yes")),
            _ => None,
        };
        let cold = (self.hints.0 & CodegenHints::COLD != 0).then_some((22, "cold=yes"));
        inline.into_iter().chain(cold)
    }
}

pub(super) struct Builder {
    pub(super) body: Function,
    pub(super) mode: CodegenMode,
    pub(super) current: BlockId,
    pub(super) panic: Option<BlockId>,
    pub(super) float_bridge: Option<Slot>,
    pub(super) pending_unwind: Option<Slot>,
    pub(super) drop_unwind: Option<bool>,
    pub(super) drop_entry: Option<BlockId>,
    pub(super) drop_handlers: Vec<super::unwind::DropHandler>,
    pub(super) scalar_panics: [Option<super::unwind::RuntimeCall>; 2],
    pub(super) unwind_protected: bool,
    // Integer `+`, `-`, `*`, shifts and negation wrap instead of panicking.
    pub(super) wrapping: bool,
    next_block: usize,
    next_temp: u32,
    next_object: u32,
    // Original size and object table index of odd-sized private slots.
    compact_slots: OnDemand<HashMap<u32, (u64, usize)>>,
    catch_count: u32,
    unwind_selector: Option<u32>,
}

impl Builder {
    pub(super) fn new(reserved_blocks: usize) -> Self {
        Self {
            body: Function::default(),
            mode: CodegenMode::Bootstrap,
            current: BlockId::new(0),
            panic: None,
            float_bridge: None,
            pending_unwind: None,
            drop_unwind: None,
            drop_entry: None,
            drop_handlers: Vec::new(),
            scalar_panics: [None; 2],
            unwind_protected: false,
            wrapping: false,
            next_block: reserved_blocks,
            next_temp: 0,
            next_object: 0,
            compact_slots: OnDemand::default(),
            catch_count: 0,
            unwind_selector: None,
        }
    }

    pub(super) fn allocate_block(&mut self) -> BlockId {
        let id = BlockId::new(self.next_block);
        self.next_block += 1;
        id
    }

    pub(super) fn end(&mut self, terminator: End) {
        self.body.blocks.push(Block {
            id: self.current,
            end: crate::arena_index::offset(self.body.insts.len()),
            terminator,
        });
    }

    pub(super) fn number_source_blocks(&mut self, numbers: &[BlockId]) {
        let number = |id: BlockId| numbers.get(id.index()).copied().unwrap_or(id);
        for block in &mut self.body.blocks {
            block.id = number(block.id);
            match &mut block.terminator {
                End::Jump(target) => *target = number(*target),
                End::Branch(_, yes, no) => {
                    *yes = number(*yes);
                    *no = number(*no);
                }
                End::Return(_) | End::Unreachable => {}
            }
        }
        for instruction in &mut self.body.insts {
            if let Inst::EhTry(target) | Inst::EhCleanup(target) = instruction {
                *target = number(*target);
            }
        }
    }

    pub(super) fn slot(&mut self, ty: Ty) -> Slot {
        let slot = Slot::stack(self.body.slots.len());
        self.body.slots.push(ty);
        slot
    }

    pub(super) fn exception_for_catch(&mut self) -> Operand {
        self.catch_count += 1;
        self.body.insts.push(Inst::EhCatchAll(self.catch_count));
        self.exception()
    }

    pub(super) fn exception(&mut self) -> Operand {
        self.define(Inst::Exception)
    }

    pub(super) fn exception_for_termination(&mut self) -> Operand {
        let selector = *self.unwind_selector.get_or_insert_with(|| {
            self.catch_count += 1;
            self.catch_count
        });
        self.body.insts.push(Inst::EhCatchAll(selector));
        self.exception()
    }

    pub(super) fn object(&mut self, size: u64, align: u32) -> Slot {
        let slot = self.slot(Ty::Object);
        if self.mode == CodegenMode::Hosted && (3..16).contains(&size) && !size.is_power_of_two() {
            self.compact_slots
                .ensure()
                .insert(slot.index(), (size, self.body.objects.len()));
        }
        self.body.objects.push((size, align));
        self.body.has_overaligned_object |= align > 16;
        slot
    }

    // A C object operand names a slot whose declared extent is part of
    // the call signature. Freeze a still exact slot, or copy just the
    // payload out of a slot already widened for a Rust register transfer.
    pub(super) fn exact_object(&mut self, slot: Slot, size: u64, align: u32) -> Operand {
        if slot.pointer().is_none() {
            let Some(slots) = self.compact_slots.get_mut() else {
                return Operand::slot(slot);
            };
            let Some(&(_, index)) = slots.get(&slot.index()) else {
                return Operand::slot(slot);
            };
            if self.body.objects[index] == (size, align) {
                slots.remove(&slot.index());
                return Operand::slot(slot);
            }
        }
        let target = self.slot(Ty::Object);
        self.body.objects.push((size, align));
        self.body.has_overaligned_object |= align > 16;
        self.copy_object(size, align, Memory::Slot(slot), Memory::Slot(target));
        Operand::slot(target)
    }

    // Relay a complete small Rust return value to another Rust call. Only
    // compiler-owned slots of the original size can represent this word.
    // Its spare high bytes never belong to the Rust object. Keep the
    // original carrier intact instead of loading beyond a short object.
    pub(super) fn returned_argument(&self, slot: Slot, tag: Ty) -> Option<(u64, Operand)> {
        let slots = self.compact_slots.get()?;
        let OperandKind::Slot(dest) = slot.0.kind() else {
            return None;
        };
        let &(size, _) = slots.get(&dest)?;
        let width = u64::from(tag.width() / 8);
        if size.next_power_of_two() != width {
            return None;
        }
        let start = self
            .body
            .blocks
            .last()
            .map_or(0, |block| block.end as usize);
        let mut instructions = self.body.insts[start..].iter().rev().take(8);
        let mut expected = slot.0;
        while let Some(inst) = instructions.next() {
            match *inst {
                Inst::GlobalAddr(..) | Inst::Addr(..) => {}
                Inst::CopyObj(index) => {
                    let copy = &self.body.copies[index as usize];
                    if copy.target != expected || copy.size != size {
                        return None;
                    }
                    expected = copy.source;
                }
                Inst::Store(ty, value, Memory::Slot(source))
                    if ty == tag && source.0 == expected =>
                {
                    let &(original, index) = slots.get(&source.index())?;
                    if original == size
                        && self.body.objects[index].0 == width
                        && matches!(instructions.next(), Some(Inst::Call(Some(out), _)) if *out == value)
                    {
                        return Some((size, value));
                    }
                    return None;
                }
                _ => return None,
            }
        }
        None
    }

    // Widen only a complete, compiler-owned slot. A pointee, a field
    // at offset zero, and an array element keep their exact byte count.
    pub(super) fn widen_slot(&mut self, memory: Memory, size: u64, width: u64) -> bool {
        if width > size
            && let Memory::Slot(slot) = memory.resolved()
            && let Some(&(original, index)) = self
                .compact_slots
                .get()
                .and_then(|slots| slots.get(&slot.index()))
            && original == size
            && width == size.next_power_of_two()
        {
            self.body.objects[index].0 = width;
            true
        } else {
            false
        }
    }

    pub(super) fn argument_address(&mut self, slot: Slot, indirect: bool) -> Operand {
        if let Some(pointer) = slot.pointer() {
            pointer
        } else if indirect {
            self.define(|out| Inst::IndirectAddr(out, slot))
        } else {
            self.memory_address(Memory::Slot(slot))
        }
    }

    pub(super) fn memory_address(&mut self, memory: Memory) -> Operand {
        match memory.resolved() {
            Memory::Slot(slot) => self.define(|out| Inst::SlotAddr(out, slot)),
            Memory::Pointer(address) => address,
            Memory::Global(index) => self.global_address(index),
        }
    }

    pub(super) fn global_address(&mut self, index: u32) -> Operand {
        self.define(|out| Inst::GlobalAddr(out, index))
    }

    pub(super) fn vtable_address(&mut self, index: u32) -> Operand {
        self.define(|out| Inst::VtableAddr(out, index))
    }

    pub(super) fn byte_index(&mut self, base: Operand, offset: Operand) -> Operand {
        self.index(Ty::U8, base, offset)
    }

    pub(super) fn index(&mut self, ty: Ty, base: Operand, offset: Operand) -> Operand {
        // A place probe and the following field read can ask for the
        // same address. Reuse only the preceding instruction in this block.
        if let Some(&Inst::Index(out, IndexType::Scalar(previous), ptr, amount)) =
            self.body.insts.last()
            && (ty, base, offset) == (previous, ptr, amount)
            && self
                .body
                .blocks
                .last()
                .is_none_or(|block| (block.end as usize) < self.body.insts.len())
        {
            return out;
        }
        self.define(|out| Inst::Index(out, IndexType::Scalar(ty), base, offset))
    }

    // Form the coordinate before projecting the base. Standalone text
    // keeps the byte multiplication here even for a one-byte element.
    // A rare large stride need not widen every instruction.
    pub(super) fn element_index(&mut self, index: Operand, stride: u64) -> ElementIndex {
        let size = u16::try_from(stride)
            .ok()
            .filter(|_| self.mode == CodegenMode::Hosted);
        let coordinate = match size {
            Some(0) => self.int(0),
            Some(_) => index,
            None => {
                let scale = self.int(u128::from(stride));
                self.binary(Binary::Mul, Ty::I64, index, scale)
            }
        };
        ElementIndex {
            coordinate,
            stride,
            size,
        }
    }

    pub(super) fn element_pointer(
        &mut self,
        base: Operand,
        index: ElementIndex,
        align: u32,
    ) -> Operand {
        let Some(size @ 2..) = index.size else {
            return self.byte_index(base, index.coordinate);
        };
        let align = u8::try_from(align).unwrap_or(128);
        let ty = IndexType::Object { size, align };
        self.define(|out| Inst::Index(out, ty, base, index.coordinate))
    }

    pub(super) fn copy_object(&mut self, size: u64, align: u32, source: Memory, target: Memory) {
        let source = source.resolved();
        let target = target.resolved();
        if source == target {
            return;
        }
        // Vector temporaries must stay full-width through intermediate
        // assignments. Splitting the stores stalls a following vector load.
        if self.mode != CodegenMode::Bootstrap && size == 16 && align == 16 {
            let value = self.load_memory(Ty::V128, source);
            self.store_memory(Ty::V128, value, target);
            return;
        }
        // A hosted copy accepts stack objects as addresses. Materialize
        // a temporary only for the other operand kinds that require one.
        let mut address = |memory| match memory {
            Memory::Slot(slot) if self.mode == CodegenMode::Hosted => Operand::slot(slot),
            _ => self.memory_address(memory),
        };
        let source = address(source);
        let target = address(target);
        self.body
            .insts
            .push(Inst::CopyObj(crate::arena_index::offset(
                self.body.copies.len(),
            )));
        self.body.copies.push(ObjectCopy {
            size,
            align,
            source,
            target,
        });
    }

    pub(super) fn int(&mut self, bits: u128) -> Operand {
        if let Ok(small) = u32::try_from(bits)
            && small < u32::MAX / 8
        {
            return Operand::tagged(small + 1, 0);
        }
        self.literal(Ty::I128, bits)
    }

    pub(super) fn niche_value(&mut self, ty: Ty, bits: u128) -> Operand {
        if bits == 0 {
            self.zero(ty)
        } else {
            self.int(bits)
        }
    }

    pub(super) fn zero(&mut self, ty: Ty) -> Operand {
        if ty == Ty::Ptr {
            Operand::NULL
        } else {
            self.int(0)
        }
    }

    pub(super) fn literal(&mut self, ty: Ty, bits: u128) -> Operand {
        let operand = Operand::tagged(crate::arena_index::offset(self.body.literals.len()), 3);
        self.body.literals.push(Literal {
            bits: bits.to_le_bytes(),
            ty,
        });
        operand
    }

    fn temp(&mut self) -> Operand {
        let operand = Operand::temporary(self.next_temp);
        self.next_temp += 1;
        operand
    }

    fn define(&mut self, inst: impl FnOnce(Operand) -> Inst) -> Operand {
        let out = self.temp();
        self.body.insts.push(inst(out));
        out
    }

    pub(super) fn load(&mut self, ty: Ty, slot: Slot) -> Operand {
        self.load_memory(ty, Memory::Slot(slot))
    }

    pub(super) fn load_memory(&mut self, ty: Ty, memory: Memory) -> Operand {
        let memory = memory.resolved();
        if self.byte_boolean(ty, memory) {
            let byte = self.define(|out| Inst::Load(out, Ty::U8, memory));
            return self.convert(Convert::Trunc, Ty::I1, Ty::U8, byte);
        }
        self.define(|out| Inst::Load(out, ty, memory))
    }

    // Compact layouts can put a boolean and another variant's payload at
    // the same offset. Keep the full byte when splitting an aggregate and
    // narrow only the value read by the boolean arm. Scalar slots stay i1.
    fn byte_boolean(&self, ty: Ty, memory: Memory) -> bool {
        ty == Ty::I1
            && self.mode == CodegenMode::Hosted
            && match memory {
                Memory::Pointer(_) => true,
                Memory::Slot(slot) => self.body.slots[slot.index() as usize] == Ty::Object,
                Memory::Global(_) => false,
            }
    }

    pub(super) fn va_arg(&mut self, ty: Ty, cursor: Operand) -> Operand {
        self.define(|out| Inst::VaArg(out, ty, cursor))
    }

    pub(super) fn black_box(&mut self, address: Operand) {
        self.body.insts.push(Inst::BlackBox(address));
    }

    pub(super) fn load_volatile(&mut self, ty: Ty, ptr: Operand) -> Operand {
        self.define(|out| Inst::VolatileLoad(out, ty, ptr))
    }

    pub(super) fn store_volatile(&mut self, ty: Ty, value: Operand, ptr: Operand) {
        self.body.insts.push(Inst::VolatileStore(ty, value, ptr));
    }

    pub(super) fn store(&mut self, ty: Ty, value: Operand, slot: Slot) {
        self.store_memory(ty, value, Memory::Slot(slot));
    }

    pub(super) fn store_memory(&mut self, ty: Ty, value: Operand, memory: Memory) {
        let memory = memory.resolved();
        let (ty, value) = if self.byte_boolean(ty, memory) {
            (Ty::U8, self.convert(Convert::ZExt, Ty::U8, Ty::I1, value))
        } else {
            (ty, value)
        };
        self.body.insts.push(Inst::Store(ty, value, memory));
    }

    pub(super) fn addr(&mut self, target: DefId) -> Operand {
        self.define(|out| Inst::Addr(out, target))
    }

    pub(super) fn nonnull(&mut self, value: Operand) -> Operand {
        self.define(|out| Inst::NonNull(out, value))
    }

    pub(super) fn copy(&mut self, ty: Ty, value: Operand) -> Operand {
        self.define(|out| Inst::Copy(out, ty, value))
    }

    pub(super) fn unary(&mut self, kind: Unary, ty: Ty, value: Operand) -> Operand {
        self.define(|out| Inst::Unary(out, kind, ty, value))
    }

    pub(super) fn vector(&mut self, op: VectorOp, a: Operand, b: Option<Operand>) -> Operand {
        self.define(|out| Inst::Vector(out, op, a, b))
    }

    pub(super) fn binary(&mut self, kind: Binary, ty: Ty, a: Operand, b: Operand) -> Operand {
        self.define(|out| Inst::Binary(out, kind, ty, a, b))
    }

    pub(super) fn cmp(&mut self, kind: Cmp, ty: Ty, a: Operand, b: Operand) -> Operand {
        self.define(|out| Inst::Cmp(out, kind, ty, a, b))
    }

    pub(super) fn convert(&mut self, kind: Convert, to: Ty, from: Ty, value: Operand) -> Operand {
        self.define(|out| Inst::Convert(out, kind, to, from, value))
    }

    pub(super) fn atomic(
        &mut self,
        ty: Ty,
        pointer: Operand,
        order: u8,
        kind: AtomicKind,
    ) -> Option<Operand> {
        let result = (!matches!(kind, AtomicKind::Store(_))).then(|| self.temp());
        let atomics = &mut self.body.target.get_or_insert_with(Box::default).atomics;
        self.body
            .insts
            .push(Inst::Atomic(crate::arena_index::offset(atomics.len())));
        atomics.push(Atomic {
            result,
            pointer,
            ty,
            order,
            kind,
        });
        result
    }

    pub(super) fn assembly_arguments(
        &mut self,
        arguments: impl IntoIterator<Item = Operand>,
    ) -> Result<u32, Missing> {
        let target = self.body.target.get_or_insert_with(Box::default);
        let first = output_index(target.arguments.len())?;
        target.arguments.extend(arguments);
        Ok(first)
    }

    pub(super) fn call(
        &mut self,
        callee: Callee,
        signature: SignatureId,
        result: Ty,
        args: impl IntoIterator<Item = Operand>,
    ) -> Option<Operand> {
        let dest = match result {
            Ty::Void => None,
            Ty::Object => {
                let object = Operand::object(self.next_object);
                self.next_object += 1;
                Some(object)
            }
            _ => Some(self.temp()),
        };
        let index = crate::arena_index::offset(self.body.calls.len());
        let first = crate::arena_index::offset(self.body.args.len());
        self.body.args.extend(args);
        self.body.calls.push(Call {
            callee,
            signature,
            args: first,
        });
        self.body.insts.push(Inst::Call(dest, index));
        self.body.has_call = true;
        dest
    }

    pub(super) fn variadic_operand(&mut self, ty: Ty, value: Operand) -> Operand {
        match value.kind() {
            OperandKind::Small(_) | OperandKind::Literal(_) | OperandKind::Null => {
                self.define(|out| Inst::Copy(out, ty, value))
            }
            _ => value,
        }
    }

    pub(super) fn classify_variadic_operand(
        &mut self,
        position: usize,
        classes: ObjectClasses,
    ) -> Result<(), Missing> {
        let index = output_index(self.body.args.len() + position)?;
        let rows = self.body.variadic_classes.ensure();
        debug_assert!(rows.last().is_none_or(|&(last, _)| last < index));
        rows.push((index, classes));
        Ok(())
    }
}
