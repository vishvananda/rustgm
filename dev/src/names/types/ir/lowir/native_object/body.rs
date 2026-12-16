use super::vector_assembly::VectorTemplate;
use crate::fasthash::HashMap;
use std::io;

use super::{
    Unit, abi, classes, object_type, result_type, scalar, scalar_assembly::ScalarTemplate,
};
use crate::names::types::ir::BlockId;

use super::super::model::{
    self, Atomic, AtomicKind, Callee, End, Function, GeneratedSymbol, Inst, Memory, ObjectClasses,
    Operand, OperandKind, SignatureId, Symbol, Ty, VectorOp,
};

const VOLATILE: u8 = 1;
const CALL_SIGNATURE: u8 = 2;
const SELECTOR: u8 = 8;
const EXACT: u8 = 16;

enum Opcode {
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
    packed: abi::Body,
    blocks: HashMap<BlockId, u32>,
    temps: HashMap<Operand, u32>,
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
                3,
                self.symbol(GeneratedSymbol::Procedure(Symbol::Rust(def)))?,
            ),
            Argument::Static(index) => abi::value(3, self.symbol(GeneratedSymbol::Data(index))?),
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
        let mut body = Body::new(function, abi::count(params.len())?);
        let result = result_type(self.program, signature);
        let mut start = 0;
        for (index, block) in function.blocks.iter().enumerate() {
            let index = crate::source::output_index(index)?;
            let end = block.end as usize;
            for inst in &function.insts[start..end] {
                let mut lowered = body.instruction(self, inst)?;
                lowered.location = index;
                body.packed.instructions.push(lowered);
            }
            let mut end_inst = body.terminator(&block.terminator, result);
            end_inst.location = index;
            body.packed.instructions.push(end_inst);
            start = end;
        }
        debug_assert!(body.variadic.is_empty());
        self.context.body(symbol, body.packed)
    }
}

impl Body<'_> {
    fn new(function: &Function, params: u32) -> Body<'_> {
        let mut objects = function.objects.iter();
        let slots = function
            .slots
            .iter()
            .map(|&ty| {
                let ty = if ty == Ty::Object {
                    let &(bytes, align) = objects.next().unwrap();
                    object_type(bytes, align)
                } else {
                    scalar(ty)
                };
                abi::local(ty)
            })
            .collect();
        let literals = function
            .literals
            .iter()
            .map(|literal| abi::literal(literal.bits))
            .collect();
        Body {
            function,
            packed: abi::Body {
                temps: params,
                slots,
                literals,
                layout: (0..function.blocks.len() as u32).collect(),
                instructions: Vec::with_capacity(function.insts.len() + function.blocks.len()),
                ..abi::Body::default()
            },
            blocks: function
                .blocks
                .iter()
                .enumerate()
                .map(|(i, block)| (block.id, i as u32))
                .collect(),
            temps: HashMap::default(),
            small_literals: HashMap::default(),
            variadic: function
                .variadic_classes
                .as_deref()
                .map_or(&[], Vec::as_slice),
        }
    }

    fn value(&mut self, operand: Operand) -> abi::Value {
        match operand.kind() {
            OperandKind::Parameter(index) => abi::value(1, index),
            OperandKind::Temporary(_) | OperandKind::Object(_) => {
                let index = *self.temps.entry(operand).or_insert_with(|| {
                    let index = self.packed.temps;
                    self.packed.temps += 1;
                    index
                });
                abi::value(1, index)
            }
            OperandKind::Slot(index) => abi::value(2, index),
            OperandKind::Null => self.small_literal(0),
            OperandKind::Small(value) => self.small_literal(value),
            OperandKind::Literal(index) => {
                let ty = self.function.literals[index as usize].ty;
                if matches!(ty, Ty::F32 | Ty::F64) {
                    let mut value = abi::value(6, index);
                    abi::set_float_kind(&mut value, scalar(ty) as u8);
                    value
                } else {
                    abi::value(5, index)
                }
            }
        }
    }

    fn small_literal(&mut self, value: u32) -> abi::Value {
        let index = *self.small_literals.entry(value).or_insert_with(|| {
            let index = self.packed.literals.len() as u32;
            self.packed.literals.push(abi::Bits {
                low: value.into(),
                high: 0,
            });
            index
        });
        abi::value(5, index)
    }

    fn memory(&mut self, unit: &mut Unit<'_>, memory: Memory) -> io::Result<abi::Value> {
        Ok(match memory {
            Memory::Slot(slot) => abi::value(2, slot.index()),
            Memory::Pointer(pointer) => self.value(pointer),
            Memory::Global(index) => abi::value(3, unit.symbol(GeneratedSymbol::Data(index))?),
        })
    }

    fn block(&self, block: BlockId) -> abi::Value {
        abi::value(4, self.blocks[&block])
    }

    fn instruction(&mut self, unit: &mut Unit<'_>, inst: &Inst) -> io::Result<abi::Instruction> {
        use Opcode::{
            Addr, AtomicSignalFence, AtomicThreadFence, Binary, Compare, Copy, CopyObject,
            EhCatchAll, EhCleanup, EhEnd, EhTry, Exception, Index, Load, Store, Unary, VaArg,
        };
        let instruction = match *inst {
            Inst::Load(result, ty, memory) => {
                let address = self.memory(unit, memory)?;
                self.define(Load, ty, result, [address])
            }
            Inst::Store(ty, value, memory) => {
                let mut inst = Store.instruction(ty);
                inst.ops[0] = self.value(value);
                inst.ops[1] = self.memory(unit, memory)?;
                inst
            }
            Inst::VolatileLoad(result, ty, address) => {
                let address = self.value(address);
                let mut inst = self.define(Load, ty, result, [address]);
                inst.flags = VOLATILE;
                inst
            }
            Inst::VolatileStore(ty, value, address) => {
                let mut inst = Store.instruction(ty);
                inst.flags = VOLATILE;
                inst.ops[0] = self.value(value);
                inst.ops[1] = self.value(address);
                inst
            }
            Inst::SlotAddr(result, slot) => {
                self.define(Addr, Ty::Ptr, result, [abi::value(2, slot.index())])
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
                self.operation(Index, 0, ty, result, [base, offset])
            }
            Inst::VaArg(result, ty, cursor) => self.operation(VaArg, 0, ty, result, [cursor]),
            Inst::Copy(result, ty, value) => self.operation(Copy, 0, ty, result, [value]),
            Inst::Unary(result, op, ty, value) => {
                let sub = match op {
                    model::Unary::Neg => 0,
                    model::Unary::Not => 1,
                    model::Unary::BitNot => 2,
                    model::Unary::Bswap => 3,
                    model::Unary::Ctz => 4,
                    model::Unary::Clz => 5,
                };
                self.operation(Unary, sub, ty, result, [value])
            }
            Inst::Binary(result, op, ty, left, right) => {
                self.operation(Binary, op as u8, ty, result, [left, right])
            }
            Inst::Cmp(result, op, ty, left, right) => {
                self.operation(Compare, op as u8, ty, result, [left, right])
            }
            Inst::Convert(result, op, ty, from, value) => self.convert(result, op, ty, from, value),
            Inst::Vector(result, op, left, right) => self.vector(result, op, left, right),
            Inst::CopyObj(index) => {
                let copy = &self.function.copies[index as usize];
                let mut inst = CopyObject.instruction(Ty::Void);
                inst.sub = u8::try_from(copy.align.trailing_zeros())
                    .map_err(|_| crate::source::Missing("representable bit position"))?;
                inst.immediate = copy.size as i64;
                inst.ops[0] = self.value(copy.source);
                inst.ops[1] = self.value(copy.target);
                inst
            }
            Inst::Atomic(index) => self.atomic(
                &self
                    .function
                    .target
                    .as_ref()
                    .ok_or(crate::source::Missing("native function target"))?
                    .atomics[index as usize],
            ),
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
            Inst::Exception(result) => self.define(Exception, Ty::Ptr, result, []),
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
                let operand = self.value(pointer);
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
                let value = self.value(pointer);
                self.assembly(unit.scalar_assembly(ScalarTemplate::Flags(read))?, [value])?
            }
            Inst::AssemblyBit(action, wide, args) => {
                let values = args.map(|arg| self.value(arg));
                self.assembly(
                    unit.scalar_assembly(ScalarTemplate::Bit(action, wide))?,
                    values,
                )?
            }
            Inst::StreamingMove(op, address, value) => {
                let values = [self.value(address), self.value(value)];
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
        let values: Vec<_> = args.iter().map(|&operand| self.value(operand)).collect();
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
                    Argument::Value(value) => self.value(value),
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
        let symbol = abi::value(3, unit.symbol(symbol)?);
        Ok(self.define(Opcode::Addr, Ty::Ptr, result, [symbol]))
    }

    fn define<const N: usize>(
        &mut self,
        op: Opcode,
        ty: Ty,
        result: Operand,
        operands: [abi::Value; N],
    ) -> abi::Instruction {
        let mut inst = op.instruction(ty);
        inst.result = self.value(result).index;
        inst.ops[..N].copy_from_slice(&operands);
        inst
    }

    fn operation<const N: usize>(
        &mut self,
        op: Opcode,
        sub: u8,
        ty: Ty,
        result: Operand,
        operands: [Operand; N],
    ) -> abi::Instruction {
        let operands = operands.map(|operand| self.value(operand));
        let mut inst = self.define(op, ty, result, operands);
        inst.sub = sub;
        inst
    }

    fn convert(
        &mut self,
        result: Operand,
        op: model::Convert,
        ty: Ty,
        from: Ty,
        value: Operand,
    ) -> abi::Instruction {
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
        let mut inst = self.operation(Opcode::Convert, sub, ty, result, [value]);
        inst.immediate = scalar(from) as i64;
        if matches!(op, TruncExact) {
            inst.flags = EXACT;
        }
        inst
    }

    fn vector(
        &mut self,
        result: Operand,
        op: VectorOp,
        left: Operand,
        right: Option<Operand>,
    ) -> abi::Instruction {
        let (sub, ty) = match op {
            VectorOp::FromI32 => (208, Ty::V128),
            VectorOp::FromI64 => (209, Ty::V128),
            VectorOp::UnpackLowI64 => (119, Ty::V128),
            VectorOp::CompareGreaterBytes => (100, Ty::V128),
            VectorOp::CompareEqualBytes => (96, Ty::V128),
            VectorOp::And => (92, Ty::V128),
            VectorOp::Or => (94, Ty::V128),
            VectorOp::ByteSignMask => (201, Ty::I32),
        };
        let mut inst = self.operation(Opcode::Vector, sub, ty, result, [left]);
        if let Some(right) = right {
            inst.ops[1] = self.value(right);
        }
        inst
    }

    fn atomic(&mut self, atomic: &Atomic) -> abi::Instruction {
        use Opcode::{
            AtomicAddFetch, AtomicCompareExchange, AtomicExchange, AtomicLoad, AtomicStore,
        };
        let pointer = self.value(atomic.pointer);
        let (op, sub, ops) = match atomic.kind {
            AtomicKind::Load => (
                AtomicLoad,
                0,
                [pointer, abi::empty_value(), abi::empty_value()],
            ),
            AtomicKind::Store(value) => (
                AtomicStore,
                0,
                [self.value(value), pointer, abi::empty_value()],
            ),
            AtomicKind::Exchange(value) => (
                AtomicExchange,
                0,
                [pointer, self.value(value), abi::empty_value()],
            ),
            AtomicKind::AddFetch(value) => (
                AtomicAddFetch,
                0,
                [pointer, self.value(value), abi::empty_value()],
            ),
            AtomicKind::CompareExchange {
                expected,
                desired,
                failure,
            } => (
                AtomicCompareExchange,
                failure,
                [pointer, self.value(expected), self.value(desired)],
            ),
        };
        let mut inst = op.instruction(atomic.ty);
        inst.sub = sub;
        abi::set_order(&mut inst, atomic.order);
        inst.ops = ops;
        if let Some(result) = atomic.result {
            inst.result = self.value(result).index;
        }
        inst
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
                inst.ops[0] = abi::value(3, unit.symbol(GeneratedSymbol::Procedure(symbol))?);
            }
            Callee::Indirect(pointer) => {
                inst.ops[0] = self.value(pointer);
                inst.flags = CALL_SIGNATURE;
                inst.immediate = unit.signature(call.signature)?.into();
            }
        }
        if let Some(result) = result {
            inst.result = self.value(result).index;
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
            let value = self.value(operand);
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

    fn terminator(&mut self, end: &End, result_type: u64) -> abi::Instruction {
        match *end {
            End::Jump(target) => self.handler(Opcode::Jump, target),
            End::Branch(condition, yes, no) => {
                let mut inst = Opcode::Branch.instruction(Ty::I64);
                inst.ops = [self.value(condition), self.block(yes), self.block(no)];
                inst
            }
            End::Return(result) => {
                let mut inst = abi::instruction(Opcode::Return as u8, result_type);
                if let Some(value) = result {
                    inst.ops[0] = self.value(value);
                }
                inst
            }
            End::Unreachable => Opcode::Unreachable.instruction(Ty::Void),
        }
    }
}
