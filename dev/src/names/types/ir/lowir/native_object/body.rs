use super::vector_assembly::VectorTemplate;
use crate::fasthash::HashMap;
use std::io;

use super::{
    Unit, abi, classes, object_type, result_type, scalar, scalar_assembly::ScalarTemplate,
    sink::BodySpec,
};
use crate::names::types::ir::BlockId;

use super::super::model::{
    self, Atomic, AtomicKind, Callee, End, Function, GeneratedSymbol, Inst, Memory, ObjectClasses,
    Operand, OperandKind, SignatureId, Symbol, Ty, VectorOp,
};

// Native operand kinds. A slot that stays in memory carries its compact
// number. A forwarded slot holds the actual input, temporary or literal.
const EMPTY: u8 = 0;
const SLOT: u8 = 2;

const VOLATILE: u8 = 1;
const NONNULL: u8 = 128;
pub(super) const CALL_SIGNATURE: u8 = 2;
const SELECTOR: u8 = 8;
const EXACT: u8 = 16;

pub(super) enum Opcode {
    Copy = 1,
    Addr = 3,
    Load = 4,
    AtomicLoad = 5,
    Index = 6,
    Unary = 7,
    Binary = 8,
    Compare = 9,
    Convert = 11,
    Vector = 12,
    AtomicAddFetch = 13,
    AtomicExchange = 14,
    AtomicCompareExchange = 15,
    VaArg = 16,
    Call = 21,
    Exception = 22,
    Asm = 24,
    Store = 25,
    AtomicStore = 26,
    AtomicThreadFence = 27,
    AtomicSignalFence = 28,
    CopyObject = 32,
    EhTry = 34,
    EhCleanup = 35,
    EhCatchAll = 38,
    EhEnd = 39,
    Jump = 42,
    Branch = 43,
    Return = 46,
    Unreachable = 47,
}

impl Opcode {
    fn instruction(self, ty: Ty) -> abi::Instruction {
        abi::instruction(self as u8, scalar(ty))
    }
}

struct Body<'a> {
    function: &'a Function,
    packed: BodySpec,
    blocks: Vec<u32>,
    temps: Vec<abi::Value>,
    objects: Vec<abi::Value>,
    locals: Vec<abi::Value>,
    small_literals: HashMap<u32, u32>,
    variadic: &'a [(u32, ObjectClasses)],
}

impl Unit<'_> {
    pub(super) fn assembly_input(
        &mut self,
        argument: &super::super::inline_assembly::Argument,
        literals: &mut Vec<abi::Bits>,
    ) -> io::Result<abi::Value> {
        use super::super::inline_assembly::Argument;
        Ok(match *argument {
            Argument::Value(_) => {
                return Err(io::Error::other("runtime operand in module assembly"));
            }
            Argument::Constant(index) => {
                let literal = abi::count(literals.len())?;
                literals.push(abi::literal(
                    self.program.assembly_constants[index as usize],
                ));
                abi::value(5, literal)
            }
            Argument::Function(def) => abi::value(
                super::codes::VALUE_SYMBOL,
                self.symbol(GeneratedSymbol::Procedure(Symbol::Rust(def)))?,
            ),
            Argument::Static(index) => abi::value(
                super::codes::VALUE_SYMBOL,
                self.symbol(GeneratedSymbol::Data(index))?,
            ),
        })
    }

    pub(super) fn write_body(
        &mut self,
        symbol: u32,
        signature: SignatureId,
        function: &Function,
    ) -> io::Result<()> {
        let params = self
            .program
            .params(&self.program.signatures[signature.index()]);
        let mut body = Body::new(function, abi::count(params.len())?, self.program.hosted())?;
        let result = result_type(self.program, signature);
        let keep_frame = function.needs_frame_fence();
        let mut start = 0;
        for (index, block) in function.blocks.iter().enumerate() {
            let index = crate::source::output_index(index)?;
            let end = block.end as usize;
            for inst in &function.insts[start..end] {
                if !body.locals.is_empty() && body.forward(inst, index)? {
                    continue;
                }
                let mut lowered = body.instruction(self, inst)?;
                lowered.location = index;
                body.packed.instructions.push(lowered);
            }
            if keep_frame && matches!(block.terminator, End::Return(_)) {
                let mut fence = body.assembly(self.frame_fence()?, [])?;
                fence.location = index;
                body.packed.instructions.push(fence);
            }
            let mut end_inst = body.terminator(&block.terminator, result)?;
            end_inst.location = index;
            body.packed.instructions.push(end_inst);
            start = end;
        }
        debug_assert!(body.variadic.is_empty());
        self.context.body(symbol, body.packed)
    }
}

/// Only forward a private scalar when every read follows a write in that
/// same block, or the only write is a parameter store in the entry prologue.
/// An object slot may hold one scalar too. All its reads and writes must
/// agree on the type. Any use of its address, including a by-value ABI
/// operand or a byte copy, rules out forwarding for the whole function.
fn local_slots(function: &Function) -> Vec<abi::Value> {
    #[derive(Clone, Copy)]
    enum Access {
        Unused,
        Stored(Ty, BlockId),
        Parameter(Ty),
        Memory,
    }
    if function.slots.is_empty() {
        return Vec::new();
    }
    let mut states = vec![Access::Unused; function.slots.len()];
    let keep = |value: Operand, states: &mut [Access]| {
        if let OperandKind::Slot(index) = value.kind() {
            states[index as usize] = Access::Memory;
        }
    };
    for &arg in &function.args {
        keep(arg, &mut states);
    }
    let mut start = 0;
    for (index, block) in function.blocks.iter().enumerate() {
        let mut prologue = index == 0;
        let end = block.end as usize;
        for inst in &function.insts[start..end] {
            let (slot, ty, store) = match *inst {
                Inst::SlotAddr(_, slot) | Inst::IndirectAddr(_, slot) => {
                    states[slot.index() as usize] = Access::Memory;
                    prologue = false;
                    continue;
                }
                Inst::CopyObj(index) => {
                    let copy = &function.copies[index as usize];
                    keep(copy.source, &mut states);
                    keep(copy.target, &mut states);
                    prologue = false;
                    continue;
                }
                Inst::Load(_, ty, Memory::Slot(slot)) => (slot, ty, None),
                Inst::Store(ty, src, Memory::Slot(slot)) => (slot, ty, Some(src)),
                _ => {
                    prologue = false;
                    continue;
                }
            };
            let id = slot.index() as usize;
            prologue &= store.is_some_and(|src| matches!(src.kind(), OperandKind::Parameter(_)));
            let state = &mut states[id];
            let expected = match *state {
                Access::Parameter(old) | Access::Stored(old, _) => old,
                _ if function.slots[id] == Ty::Object => ty,
                _ => function.slots[id],
            };
            if ty != expected || matches!(ty, Ty::Object | Ty::Void) {
                *state = Access::Memory;
                continue;
            }
            *state = match (*state, store) {
                (Access::Memory, _) | (Access::Parameter(_), Some(_)) => Access::Memory,
                (Access::Unused, Some(_)) if prologue => Access::Parameter(ty),
                (_, Some(_)) => Access::Stored(ty, block.id),
                (Access::Parameter(_), None) => Access::Parameter(ty),
                (Access::Stored(_, at), None) if at == block.id => Access::Stored(ty, at),
                _ => Access::Memory,
            };
        }
        if let End::Return(Some(value)) = block.terminator {
            keep(value, &mut states);
        }
        start = end;
    }
    states
        .into_iter()
        .map(|state| match state {
            Access::Memory | Access::Unused => abi::value(SLOT, 0),
            Access::Parameter(_) | Access::Stored(..) => abi::empty_value(),
        })
        .collect()
}

impl Body<'_> {
    fn slot(&self, index: u32) -> abi::Value {
        self.locals
            .get(index as usize)
            .copied()
            .unwrap_or_else(|| abi::value(SLOT, index))
    }

    fn forward(&mut self, inst: &Inst, block: u32) -> io::Result<bool> {
        match *inst {
            Inst::Store(_, source, Memory::Slot(slot)) => {
                let id = slot.index() as usize;
                if self.locals[id].kind == SLOT {
                    return Ok(false);
                }
                let value = self.value(source)?;
                debug_assert!(!matches!(value.kind, SLOT | EMPTY));
                self.locals[id] = value;
            }
            Inst::Load(out, ty, Memory::Slot(slot)) => {
                let value = self.locals[slot.index() as usize];
                if value.kind == SLOT {
                    return Ok(false);
                }
                let OperandKind::Temporary(index) = out.kind() else {
                    return Err(io::Error::other("missing scalar load temporary"));
                };
                let entry = Self::temp_slot(&mut self.temps, index);
                debug_assert_ne!(value.kind, EMPTY);
                if entry.kind == EMPTY {
                    *entry = value;
                } else {
                    // Layout need not follow dominance order. A use packed
                    // earlier already names a temporary for this definition.
                    let mut copy = Opcode::Copy.instruction(ty);
                    copy.location = block;
                    copy.result = entry.index;
                    copy.ops[0] = value;
                    self.packed.instructions.push(copy);
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn new(function: &Function, params: u32, hosted: bool) -> io::Result<Body<'_>> {
        let block_count = abi::count(function.blocks.len())?;
        let mut blocks = vec![0; function.blocks.len()];
        for (block, i) in function.blocks.iter().zip(0..block_count) {
            let index = block.id.index();
            if index >= blocks.len() {
                blocks.resize(index + 1, 0);
            }
            blocks[index] = i;
        }
        let mut objects = function.objects.iter();
        let mut locals = if hosted {
            local_slots(function)
        } else {
            Vec::new()
        };
        let mut slot_types = Vec::with_capacity(function.slots.len());
        for (index, &ty) in function.slots.iter().enumerate() {
            // Object layouts are dense in the original slot order, even
            // when the corresponding slot has been forwarded.
            let ty = if ty == Ty::Object {
                let &(bytes, align) = objects
                    .next()
                    .ok_or(crate::source::Missing("native object slot layout"))?;
                object_type(bytes, align)
            } else {
                scalar(ty)
            };
            if let Some(local) = locals.get_mut(index) {
                if local.kind == EMPTY {
                    continue;
                }
                *local = abi::value(SLOT, abi::count(slot_types.len())?);
            }
            slot_types.push(ty);
        }
        let literals = function
            .literals
            .iter()
            .map(|literal| abi::literal(literal.bits))
            .collect();
        Ok(Body {
            function,
            packed: BodySpec {
                temps: params,
                slot_types,
                literals,
                layout: (0..block_count).collect(),
                instructions: Vec::with_capacity(function.insts.len() + function.blocks.len()),
                ..BodySpec::default()
            },
            blocks,
            temps: Vec::with_capacity(function.insts.len()),
            locals,
            objects: Vec::new(),
            small_literals: HashMap::default(),
            variadic: function.variadic_classes.as_slice(),
        })
    }

    // The builder allocates ordinary and object temporaries in separate
    // dense sequences. Preserve the shared native numbering by first use.
    fn temp_slot(table: &mut Vec<abi::Value>, index: u32) -> &mut abi::Value {
        let i = index as usize;
        if i >= table.len() {
            table.resize(i + 1, abi::empty_value());
        }
        &mut table[i]
    }

    fn packed_temp(
        table: &mut Vec<abi::Value>,
        index: u32,
        count: &mut u32,
    ) -> io::Result<abi::Value> {
        let entry = Self::temp_slot(table, index);
        if entry.kind == EMPTY {
            let next = *count;
            *count = next
                .checked_add(1)
                .ok_or_else(|| io::Error::other("native temporary index overflow"))?;
            *entry = abi::value(1, next);
        }
        Ok(*entry)
    }

    fn value(&mut self, operand: Operand) -> io::Result<abi::Value> {
        Ok(match operand.kind() {
            OperandKind::Parameter(index) => abi::value(1, index),
            OperandKind::Temporary(index) => {
                Self::packed_temp(&mut self.temps, index, &mut self.packed.temps)?
            }
            OperandKind::Object(index) => {
                Self::packed_temp(&mut self.objects, index, &mut self.packed.temps)?
            }
            OperandKind::Slot(index) => self.slot(index),
            OperandKind::Null => self.small_literal(0)?,
            OperandKind::Small(value) => self.small_literal(value)?,
            OperandKind::Literal(index) => {
                let ty = self.function.literals[index as usize].ty;
                if matches!(ty, Ty::F32 | Ty::F64) {
                    let mut value = abi::value(6, index);
                    abi::set_float_kind(&mut value, super::scalar_tag(ty));
                    value
                } else {
                    abi::value(5, index)
                }
            }
        })
    }

    fn values<const N: usize>(&mut self, inputs: [Operand; N]) -> io::Result<[abi::Value; N]> {
        let mut values = [abi::empty_value(); N];
        for (out, input) in values.iter_mut().zip(inputs) {
            *out = self.value(input)?;
        }
        Ok(values)
    }

    fn small_literal(&mut self, value: u32) -> io::Result<abi::Value> {
        let next = abi::count(self.packed.literals.len())?;
        let index = *self.small_literals.entry(value).or_insert_with(|| {
            self.packed.literals.push(abi::Bits {
                low: value.into(),
                high: 0,
            });
            next
        });
        Ok(abi::value(5, index))
    }

    fn memory(&mut self, unit: &mut Unit<'_>, memory: Memory) -> io::Result<abi::Value> {
        Ok(match memory {
            Memory::Slot(slot) => self.slot(slot.index()),
            Memory::Pointer(pointer) => self.value(pointer)?,
            Memory::Global(index) => abi::value(
                super::codes::VALUE_SYMBOL,
                unit.symbol(GeneratedSymbol::Data(index))?,
            ),
        })
    }

    fn block(&self, block: BlockId) -> abi::Value {
        abi::value(4, self.blocks[block.index()])
    }

    fn instruction(&mut self, unit: &mut Unit<'_>, inst: &Inst) -> io::Result<abi::Instruction> {
        use Opcode::{
            Addr, AtomicSignalFence, AtomicThreadFence, Binary, Compare, Copy, CopyObject,
            EhCatchAll, EhCleanup, EhEnd, EhTry, Exception, Index, Load, Store, Unary, VaArg,
        };
        let instruction = match *inst {
            Inst::Load(result, ty, memory) => {
                let address = self.memory(unit, memory)?;
                self.define(Load.instruction(ty), result, [address])?
            }
            Inst::Store(ty, value, memory) => {
                let mut inst = Store.instruction(ty);
                inst.ops[0] = self.value(value)?;
                inst.ops[1] = self.memory(unit, memory)?;
                inst
            }
            Inst::VolatileLoad(result, ty, address) => {
                let address = self.value(address)?;
                let mut inst = self.define(Load.instruction(ty), result, [address])?;
                inst.flags = VOLATILE;
                inst
            }
            Inst::VolatileStore(ty, value, address) => {
                let mut inst = Store.instruction(ty);
                inst.flags = VOLATILE;
                inst.ops[0] = self.value(value)?;
                inst.ops[1] = self.value(address)?;
                inst
            }
            Inst::SlotAddr(result, slot) | Inst::IndirectAddr(result, slot) => {
                self.define(Addr.instruction(Ty::Ptr), result, [self.slot(slot.index())])?
            }
            Inst::GlobalAddr(result, index) => {
                self.address(unit, result, GeneratedSymbol::Data(index))?
            }
            Inst::VtableAddr(result, index) => {
                self.address(unit, result, GeneratedSymbol::Vtable(index))?
            }
            Inst::Addr(result, def) => {
                self.address(unit, result, GeneratedSymbol::Procedure(Symbol::Rust(def)))?
            }
            Inst::Index(result, ty, base, offset) => {
                let element = match ty {
                    model::IndexType::Scalar(ty) => scalar(ty),
                    model::IndexType::Object { size, align } => {
                        object_type(u64::from(size), u32::from(align))
                    }
                };
                let operands = self.values([base, offset])?;
                self.define(abi::instruction(Index as u8, element), result, operands)?
            }
            Inst::VaArg(result, ty, cursor) => self.operation(VaArg, 0, ty, result, [cursor])?,
            Inst::NonNull(result, value) => {
                let mut inst = self.operation(Copy, 0, Ty::Ptr, result, [value])?;
                inst.flags = NONNULL;
                inst
            }
            Inst::Copy(result, ty, value) => self.operation(Copy, 0, ty, result, [value])?,
            Inst::Unary(result, op, ty, value) => {
                let sub = match op {
                    model::Unary::Neg => 0,
                    model::Unary::Not => 1,
                    model::Unary::BitNot => 2,
                    model::Unary::Bswap => 3,
                    model::Unary::Ctz => 4,
                    model::Unary::Clz => 5,
                };
                self.operation(Unary, sub, ty, result, [value])?
            }
            Inst::Binary(result, op, ty, left, right) => {
                self.operation(Binary, op as u8, ty, result, [left, right])?
            }
            Inst::Cmp(result, op, ty, left, right) => {
                self.operation(Compare, op as u8, ty, result, [left, right])?
            }
            Inst::Convert(result, op, ty, from, value) => {
                self.convert(result, op, ty, from, value)?
            }
            Inst::Vector(result, op, left, right) => self.vector(result, op, left, right)?,
            Inst::CopyObj(index) => {
                let copy = &self.function.copies[index as usize];
                let mut inst = CopyObject.instruction(Ty::Void);
                inst.sub = u8::try_from(copy.align.trailing_zeros())
                    .map_err(|_| crate::source::Missing("representable bit position"))?;
                inst.immediate = i64::try_from(copy.size).map_err(io::Error::other)?;
                inst.ops[0] = self.value(copy.source)?;
                inst.ops[1] = self.value(copy.target)?;
                inst
            }
            Inst::Atomic(index) => self.atomic(
                &self
                    .function
                    .target
                    .as_ref()
                    .ok_or(crate::source::Missing("native function target"))?
                    .atomics[index as usize],
            )?,
            Inst::AtomicFence { order, signal } => {
                let mut inst = if signal {
                    AtomicSignalFence
                } else {
                    AtomicThreadFence
                }
                .instruction(Ty::Void);
                abi::set_order(&mut inst, order);
                inst
            }
            Inst::Call(result, index) => self.call(unit, result, index as usize)?,
            Inst::Exception(result) => self.define(Exception.instruction(Ty::Ptr), result, [])?,
            Inst::EhTry(block) => self.handler(EhTry, block),
            Inst::EhCleanup(block) => self.handler(EhCleanup, block),
            Inst::EhEnd => EhEnd.instruction(Ty::Void),
            Inst::EhCatchAll(selector) => {
                let mut inst = EhCatchAll.instruction(Ty::Void);
                inst.flags = SELECTOR;
                inst.immediate = selector.into();
                inst
            }
            Inst::BlackBox(pointer) => {
                let operand = self.value(pointer)?;
                self.assembly(unit.black_box()?, [operand])?
            }
            Inst::InlineAssembly(index) => self.inline_assembly(unit, index)?,
            Inst::AssemblyMemory(op, first) => {
                let id = unit.memory_assembly(op)?;
                self.assembly_arguments(
                    id,
                    first,
                    super::super::memory_assembly::argument_count(op),
                )?
            }
            Inst::AssemblyPause => {
                self.assembly(unit.scalar_assembly(ScalarTemplate::Pause)?, [])?
            }
            Inst::AssemblyBreakpoint => {
                self.assembly(unit.scalar_assembly(ScalarTemplate::Breakpoint)?, [])?
            }
            Inst::AssemblyCpuId(first) => {
                self.assembly_arguments(unit.scalar_assembly(ScalarTemplate::CpuId)?, first, 6)?
            }
            Inst::AssemblyXgetbv(first) => {
                self.assembly_arguments(unit.scalar_assembly(ScalarTemplate::Xgetbv)?, first, 3)?
            }
            Inst::AssemblyDivideWide(first) => self.assembly_arguments(
                unit.scalar_assembly(ScalarTemplate::DivideWide)?,
                first,
                5,
            )?,
            Inst::AssemblyFloat(op, first) => self.assembly_arguments(
                unit.scalar_assembly(ScalarTemplate::Float(op))?,
                first,
                op.inputs() + 1,
            )?,
            Inst::AssemblyFlags(read, pointer) => {
                let value = self.value(pointer)?;
                self.assembly(unit.scalar_assembly(ScalarTemplate::Flags(read))?, [value])?
            }
            Inst::AssemblyBit(action, wide, args) => {
                let values = self.values(args)?;
                self.assembly(
                    unit.scalar_assembly(ScalarTemplate::Bit(action, wide))?,
                    values,
                )?
            }
            Inst::StreamingMove(op, address, value) => {
                let values = [self.value(address)?, self.value(value)?];
                self.assembly(unit.vector_assembly(VectorTemplate::Streaming(op))?, values)?
            }
            Inst::AssemblyMasked(op, first) => {
                let id = unit.vector_assembly(VectorTemplate::Masked(op))?;
                self.assembly_arguments(
                    id,
                    first,
                    super::super::masked_assembly::argument_count(op),
                )?
            }
        };
        Ok(instruction)
    }

    fn assembly(
        &mut self,
        id: u32,
        args: impl IntoIterator<Item = abi::Value>,
    ) -> io::Result<abi::Instruction> {
        let mut inst = Opcode::Asm.instruction(Ty::Void);
        inst.immediate = id.into();
        inst.extra_first = abi::count(self.packed.operands.len())?;
        self.packed.operands.extend(args);
        inst.extra_count = abi::count(self.packed.operands.len())? - inst.extra_first;
        Ok(inst)
    }

    fn assembly_arguments(
        &mut self,
        id: u32,
        first: u32,
        count: usize,
    ) -> io::Result<abi::Instruction> {
        let args = &self
            .function
            .target
            .as_ref()
            .ok_or(crate::source::Missing("native function target"))?
            .arguments[first as usize..][..count];
        let values: Vec<_> = args
            .iter()
            .map(|&operand| self.value(operand))
            .collect::<io::Result<_>>()?;
        self.assembly(id, values)
    }

    fn inline_assembly(&mut self, unit: &mut Unit<'_>, index: u32) -> io::Result<abi::Instruction> {
        use super::super::inline_assembly::Argument;
        let id = unit.assembly(index)?;
        let program = unit.program;
        let arguments = program.inline_assembly[index as usize].arguments();
        let operands = program.inline_arguments[arguments]
            .iter()
            .map(|argument| {
                Ok(match *argument {
                    Argument::Value(value) => self.value(value)?,
                    _ => unit.assembly_input(argument, &mut self.packed.literals)?,
                })
            })
            .collect::<io::Result<Vec<_>>>()?;
        self.assembly(id, operands)
    }

    fn address(
        &mut self,
        unit: &mut Unit<'_>,
        result: Operand,
        symbol: GeneratedSymbol,
    ) -> io::Result<abi::Instruction> {
        let symbol = abi::value(super::codes::VALUE_SYMBOL, unit.symbol(symbol)?);
        self.define(Opcode::Addr.instruction(Ty::Ptr), result, [symbol])
    }

    fn define<const N: usize>(
        &mut self,
        mut inst: abi::Instruction,
        result: Operand,
        operands: [abi::Value; N],
    ) -> io::Result<abi::Instruction> {
        inst.result = self.value(result)?.index;
        inst.ops[..N].copy_from_slice(&operands);
        Ok(inst)
    }

    fn operation<const N: usize>(
        &mut self,
        op: Opcode,
        sub: u8,
        ty: Ty,
        result: Operand,
        operands: [Operand; N],
    ) -> io::Result<abi::Instruction> {
        let operands = self.values(operands)?;
        let mut inst = self.define(op.instruction(ty), result, operands)?;
        inst.sub = sub;
        Ok(inst)
    }

    fn convert(
        &mut self,
        result: Operand,
        op: model::Convert,
        ty: Ty,
        from: Ty,
        value: Operand,
    ) -> io::Result<abi::Instruction> {
        use model::Convert::{
            FPExt, FPToSI, FPToUI, FPTrunc, SExt, SIToFP, Trunc, TruncExact, UIToFP, ZExt,
        };
        let sub = match op {
            SExt => 0,
            ZExt => 1,
            Trunc | TruncExact => 2,
            SIToFP => 3,
            UIToFP => 4,
            FPToSI => 5,
            FPToUI => 6,
            FPExt => 7,
            FPTrunc => 8,
        };
        let mut inst = self.operation(Opcode::Convert, sub, ty, result, [value])?;
        inst.immediate = i64::from(super::scalar_tag(from));
        if matches!(op, TruncExact) {
            inst.flags = EXACT;
        }
        Ok(inst)
    }

    fn vector(
        &mut self,
        result: Operand,
        op: VectorOp,
        left: Operand,
        right: Option<Operand>,
    ) -> io::Result<abi::Instruction> {
        let (sub, ty) = match op {
            VectorOp::FromI32 => (208, Ty::V128),
            VectorOp::FromI64 => (209, Ty::V128),
            VectorOp::UnpackLowI64 => (119, Ty::V128),
            VectorOp::Xor => (95, Ty::V128),
            VectorOp::AddBytes => (52, Ty::V128),
            VectorOp::AddWords => (53, Ty::V128),
            VectorOp::AddDwords => (54, Ty::V128),
            VectorOp::AddQwords => (55, Ty::V128),
            VectorOp::SubBytes => (56, Ty::V128),
            VectorOp::SubWords => (57, Ty::V128),
            VectorOp::SubDwords => (58, Ty::V128),
            VectorOp::SubQwords => (59, Ty::V128),
            VectorOp::CompareEqualWords => (97, Ty::V128),
            VectorOp::CompareEqualDwords => (98, Ty::V128),
            VectorOp::CompareGreaterWords => (101, Ty::V128),
            VectorOp::CompareGreaterDwords => (102, Ty::V128),
            VectorOp::CompareGreaterBytes => (100, Ty::V128),
            VectorOp::CompareEqualBytes => (96, Ty::V128),
            VectorOp::And => (92, Ty::V128),
            VectorOp::Or => (94, Ty::V128),
            VectorOp::ByteSignMask => (201, Ty::I32),
        };
        let mut inst = self.operation(Opcode::Vector, sub, ty, result, [left])?;
        if let Some(right) = right {
            inst.ops[1] = self.value(right)?;
        }
        Ok(inst)
    }

    fn atomic(&mut self, atomic: &Atomic) -> io::Result<abi::Instruction> {
        use Opcode::{
            AtomicAddFetch, AtomicCompareExchange, AtomicExchange, AtomicLoad, AtomicStore,
        };
        let pointer = self.value(atomic.pointer)?;
        let (op, sub, ops) = match atomic.kind {
            AtomicKind::Load => (
                AtomicLoad,
                0,
                [pointer, abi::empty_value(), abi::empty_value()],
            ),
            AtomicKind::Store(value) => (
                AtomicStore,
                0,
                [self.value(value)?, pointer, abi::empty_value()],
            ),
            AtomicKind::Exchange(value) => (
                AtomicExchange,
                0,
                [pointer, self.value(value)?, abi::empty_value()],
            ),
            AtomicKind::AddFetch(value) => (
                AtomicAddFetch,
                0,
                [pointer, self.value(value)?, abi::empty_value()],
            ),
            AtomicKind::CompareExchange {
                expected,
                desired,
                failure,
            } => (
                AtomicCompareExchange,
                failure,
                [pointer, self.value(expected)?, self.value(desired)?],
            ),
        };
        let mut inst = op.instruction(atomic.ty);
        inst.sub = sub;
        abi::set_order(&mut inst, atomic.order);
        inst.ops = ops;
        if let Some(result) = atomic.result {
            inst.result = self.value(result)?.index;
        }
        Ok(inst)
    }

    fn call(
        &mut self,
        unit: &mut Unit<'_>,
        result: Option<Operand>,
        index: usize,
    ) -> io::Result<abi::Instruction> {
        let call = &self.function.calls[index];
        let mut inst = abi::instruction(
            Opcode::Call as u8,
            result_type(unit.program, call.signature),
        );
        match call.callee {
            Callee::Direct(symbol) => {
                inst.ops[0] = abi::value(
                    super::codes::VALUE_SYMBOL,
                    unit.symbol(GeneratedSymbol::Procedure(symbol))?,
                );
            }
            Callee::Indirect(pointer) => {
                inst.ops[0] = self.value(pointer)?;
                inst.flags = CALL_SIGNATURE;
                inst.immediate = unit.signature(call.signature, false)?.into();
            }
        }
        if let Some(result) = result {
            inst.result = self.value(result)?.index;
        }
        let first = call.args as usize;
        let end = self
            .function
            .calls
            .get(index + 1)
            .map_or(self.function.args.len(), |next| next.args as usize);
        inst.extra_first = abi::count(self.packed.operands.len())?;
        inst.extra_count = abi::count(end - first)?;
        for &operand in &self.function.args[first..end] {
            let value = self.value(operand)?;
            self.packed.operands.push(value);
        }
        while let Some((&(position, class), rest)) = self.variadic.split_first()
            && (position as usize) < end
        {
            self.packed.facts.push(abi::argument_fact(
                abi::count(self.packed.instructions.len())?,
                position - call.args,
                classes(Some(class)),
            ));
            self.variadic = rest;
        }
        Ok(inst)
    }

    fn handler(&self, op: Opcode, block: BlockId) -> abi::Instruction {
        let mut inst = op.instruction(Ty::Void);
        inst.ops[0] = self.block(block);
        inst
    }

    fn terminator(&mut self, end: &End, result_type: u64) -> io::Result<abi::Instruction> {
        Ok(match *end {
            End::Jump(target) => self.handler(Opcode::Jump, target),
            End::Branch(condition, yes, no) => {
                let mut inst = Opcode::Branch.instruction(Ty::I64);
                inst.ops = [self.value(condition)?, self.block(yes), self.block(no)];
                inst
            }
            End::Return(result) => {
                let mut inst = abi::instruction(Opcode::Return as u8, result_type);
                if let Some(value) = result {
                    inst.ops[0] = self.value(value)?;
                }
                inst
            }
            End::Unreachable => Opcode::Unreachable.instruction(Ty::Void),
        })
    }
}

#[cfg(test)]
#[test]
fn forwarded_load_preserves_preassigned_results() -> io::Result<()> {
    let mut builder = model::Builder::new(1);
    let slot = builder.slot(Ty::I64);
    let parameter = Operand::parameter(0);
    builder.store(Ty::I64, parameter, slot);
    let result = builder.load(Ty::I64, slot);
    builder.end(End::Return(Some(result)));
    let function = &builder.body;
    for early_use in [false, true] {
        let mut body = Body::new(function, 1, true)?;
        let prior = early_use.then(|| body.value(result)).transpose()?;
        for inst in &function.insts {
            assert!(body.forward(inst, 0)?);
        }
        let returned = body.value(result)?;
        let input = body.value(parameter)?;
        assert!(body.packed.slot_types.is_empty());
        if let Some(prior) = prior {
            let [copy] = body.packed.instructions.as_slice() else {
                return Err(io::Error::other("expected one defining copy"));
            };
            assert_eq!(copy.op, Opcode::Copy as u8);
            assert_eq!(copy.result, prior.index);
            assert_eq!(returned.index, prior.index);
            assert_eq!(copy.ops[0].index, input.index);
        } else {
            assert!(body.packed.instructions.is_empty());
            assert_eq!(returned.index, input.index);
        }
    }
    Ok(())
}
