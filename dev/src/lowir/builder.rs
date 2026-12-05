//! Function construction emits contiguous block ranges and diagnoses invalid state.
use super::{
    asm::AssemblyId,
    program::{
        self, Access, Block, BlockId, Exception, Function, Instruction, Literal, LiteralId,
        MemorySpan, Operand, Operation, Range, ResultId, SignatureId, SlotId, SpanId, Storage,
        TempId, Terminator, Value,
    },
    vocabulary::{Binary, Convert, Predicate, Type, Unary},
};
use crate::support::hash::HashMap;
mod objects;
mod vararg;
mod vector;

/// A block whose instruction range is still unset; real ranges never start
/// after they end.
const UNOPENED: Range = Range { start: 1, end: 0 };
/// Up to this many distinct spans are deduplicated by scanning the function's
/// span list; larger functions index them.
const SCANNED_SPANS: usize = 8;

#[derive(Default)]
pub struct Builder {
    function: Function,
    current: Option<BlockId>,
    spans: HashMap<MemorySpan, SpanId>,
}
const fn unopened(range: Range) -> bool {
    range.start > range.end
}
/// The integer word widths supported by the pinned atomic backend.
fn atomic_word(ty: Type) -> bool {
    matches!(
        ty,
        Type::I8 | Type::U8 | Type::I16 | Type::U16 | Type::I32 | Type::U32 | Type::I64
    )
}
impl Builder {
    /// Start a body in a recycled, emptied function whose capacity is reused.
    pub(super) fn reuse(function: Function) -> Self {
        Self {
            function,
            current: None,
            spans: HashMap::default(),
        }
    }
    /// # Errors
    /// Rejects void storage and exhausted identities.
    pub fn slot(&mut self, ty: Type) -> Result<SlotId, &'static str> {
        if ty == Type::Void {
            return Err("void LowIR slot");
        }
        let id = SlotId(program::index(self.function.slots.len())?);
        self.function.slots.push(Storage::Scalar(ty));
        Ok(id)
    }
    fn span(&mut self, span: MemorySpan) -> Result<SpanId, &'static str> {
        if span.bytes == 0 || span.bytes > i64::MAX as u64 || !span.align.is_power_of_two() {
            return Err("invalid LowIR object span");
        }
        let known = if self.function.spans.len() <= SCANNED_SPANS {
            self.function
                .spans
                .iter()
                .position(|known| *known == span)
                .map(program::index)
                .transpose()?
                .map(SpanId)
        } else {
            self.spans.get(&span).copied()
        };
        if let Some(id) = known {
            return Ok(id);
        }
        let id = SpanId(program::index(self.function.spans.len())?);
        self.function.spans.push(span);
        if self.function.spans.len() > SCANNED_SPANS {
            if self.spans.is_empty() {
                for (index, known) in self.function.spans.iter().enumerate() {
                    self.spans.insert(*known, SpanId(program::index(index)?));
                }
            } else {
                self.spans.insert(span, id);
            }
        }
        Ok(id)
    }
    /// Reserve positive-sized addressable storage. Rust ZSTs need no object slot.
    ///
    /// # Errors
    /// Rejects invalid spans and exhausted identities.
    pub fn object_slot(&mut self, span: MemorySpan) -> Result<SlotId, &'static str> {
        let span = self.span(span)?;
        let id = SlotId(program::index(self.function.slots.len())?);
        self.function.slots.push(Storage::Object(span));
        Ok(id)
    }
    /// Emit a proved non-overlapping object transfer; span alignment is an address fact.
    ///
    /// # Errors
    /// Rejects invalid spans, non-pointer addresses and invalid construction state.
    pub fn copy_object(
        &mut self,
        span: MemorySpan,
        source: Value,
        destination: Value,
    ) -> Result<(), &'static str> {
        if source.ty != Type::Ptr || destination.ty != Type::Ptr {
            return Err("object copy requires pointer operands");
        }
        let span = self.span(span)?;
        self.emit(
            Operation::CopyObject {
                span,
                source: source.operand,
                destination: destination.operand,
            },
            None,
        )
    }
    /// Advance a pointer by an already checked count of scalar elements.
    ///
    /// # Errors
    /// Rejects non-pointer bases, noninteger offsets and void strides.
    pub fn index(
        &mut self,
        element: Type,
        base: Value,
        offset: Value,
    ) -> Result<Value, &'static str> {
        if element == Type::Void || base.ty != Type::Ptr || !offset.ty.is_integer() {
            return Err("invalid LowIR address projection");
        }
        self.value(
            Type::Ptr,
            Operation::Index {
                element,
                base: base.operand,
                offset: offset.operand,
            },
        )
    }
    /// # Errors
    /// Rejects exhausted block identities.
    pub fn block(&mut self) -> Result<BlockId, &'static str> {
        let id = BlockId(program::index(self.function.blocks.len())?);
        self.function.blocks.push(Block {
            instructions: UNOPENED,
            terminator: Terminator::Unreachable,
        });
        Ok(id)
    }
    /// # Errors
    /// Rejects unknown/revisited blocks and unterminated preceding blocks.
    pub fn enter(&mut self, block: BlockId) -> Result<(), &'static str> {
        if self.current.is_some()
            || !self
                .function
                .blocks
                .get(block.0 as usize)
                .is_some_and(|data| unopened(data.instructions))
        {
            return Err("invalid LowIR block transition");
        }
        let start = program::index(self.function.instructions.len())?;
        self.function.blocks[block.0 as usize].instructions = Range { start, end: start };
        self.function.order.push(block);
        self.current = Some(block);
        Ok(())
    }
    /// # Errors
    /// Rejects instructions outside an open block and exhausted instruction space.
    fn emit(&mut self, operation: Operation, result: Option<ResultId>) -> Result<(), &'static str> {
        let block = self.current.ok_or("LowIR instruction without open block")?;
        let end = program::index(self.function.instructions.len() + 1)?;
        let instruction = Instruction { result, operation };
        super::validation::scalar_operation(&self.function, &instruction)?;
        self.function.instructions.push(instruction);
        self.function.blocks[block.0 as usize].instructions.end = end;
        Ok(())
    }
    fn value(&mut self, ty: Type, operation: Operation) -> Result<Value, &'static str> {
        if ty == Type::Void {
            return Err("void LowIR temporary");
        }
        let result = TempId(program::index(self.function.temporaries.len())?);
        self.function.temporaries.push(ty);
        self.emit(operation, Some(ResultId::Scalar(result)))?;
        Ok(Value {
            ty,
            operand: Operand::Temporary(result),
        })
    }
    /// # Errors
    /// Rejects exhausted literal identities.
    pub fn literal(&mut self, ty: Type, literal: Literal) -> Result<Value, &'static str> {
        let id = LiteralId(program::index(self.function.literals.len())?);
        self.function.literals.push(literal);
        Ok(Value {
            ty,
            operand: Operand::Literal(id),
        })
    }
    pub(crate) fn integer_bits(&self, value: Value) -> Option<u128> {
        if let Operand::Literal(id) = value.operand
            && let Some(&Literal::Integer(bits)) = self.function.literals.get(id.0 as usize)
        {
            return Some(bits);
        }
        None
    }
    /// A float constant with its exact bits. The text spells one quiet NaN,
    /// the positive one without a payload; any other NaN is read back from its
    /// integer bits, so that its sign and payload reach run time unchanged.
    ///
    /// # Errors
    /// Rejects a literal that is not a float of this type, invalid
    /// construction state and exhausted identities.
    pub fn float(&mut self, ty: Type, literal: Literal) -> Result<Value, &'static str> {
        let (own, carrier, bits, spelled) = match literal {
            Literal::F32(bits) => (
                Type::F32,
                Type::U32,
                u128::from(bits),
                bits == 0x7fc0_0000 || !f32::from_bits(bits).is_nan(),
            ),
            Literal::F64(bits) => (
                Type::F64,
                Type::I64,
                u128::from(bits),
                bits == 0x7ff8_0000_0000_0000 || !f64::from_bits(bits).is_nan(),
            ),
            Literal::Integer(_) | Literal::Null => return Err("nonfloat LowIR float literal"),
        };
        if spelled {
            return self.literal(ty, literal);
        }
        if ty != own {
            return Err("LowIR float literal differs from its type");
        }
        let bytes = u64::from(carrier.bits() / 8);
        let slot = Operand::Slot(self.object_slot(MemorySpan {
            bytes,
            align: carrier.bits() / 8,
        })?);
        let raw = self.integer(carrier, bits)?;
        self.store(raw, slot)?;
        self.load(ty, slot)
    }
    /// # Errors
    /// Rejects noninteger types and exhausted literal identities.
    pub fn integer(&mut self, ty: Type, bits: u128) -> Result<Value, &'static str> {
        if !ty.is_integer() {
            return Err("noninteger LowIR literal");
        }
        let mask = if ty.bits() == 128 {
            u128::MAX
        } else {
            (1_u128 << ty.bits()) - 1
        };
        self.literal(ty, Literal::Integer(bits & mask))
    }
    /// # Errors
    /// Rejects width-changing copies and invalid construction state.
    pub fn copy(&mut self, ty: Type, value: Value) -> Result<Value, &'static str> {
        if ty.bits() != value.ty.bits() {
            return Err("LowIR copy changes storage width");
        }
        self.value(ty, Operation::Copy(value))
    }
    /// # Errors
    /// Rejects invalid construction state.
    pub fn address(&mut self, value: Operand) -> Result<Value, &'static str> {
        self.value(Type::Ptr, Operation::Address(value))
    }
    /// # Errors
    /// Rejects unsupported widths and invalid construction state.
    pub fn atomic_load(
        &mut self,
        ty: Type,
        address: Operand,
        ordering: super::atomic::LoadOrder,
    ) -> Result<Value, &'static str> {
        if !atomic_word(ty) {
            return Err("atomic load requires a supported integer word");
        }
        self.value(
            ty,
            Operation::AtomicLoad {
                ty,
                address,
                ordering,
            },
        )
    }
    /// # Errors
    /// Rejects unsupported widths and invalid construction state.
    pub fn atomic_store(
        &mut self,
        value: Value,
        address: Operand,
        ordering: super::atomic::StoreOrder,
    ) -> Result<(), &'static str> {
        if !atomic_word(value.ty) {
            return Err("atomic store requires a supported integer word");
        }
        self.emit(
            Operation::AtomicStore {
                value,
                address,
                ordering,
            },
            None,
        )
    }
    /// # Errors
    /// Rejects unsupported widths and invalid construction state.
    pub fn atomic_compare_exchange(
        &mut self,
        value: Value,
        address: Operand,
        expected: Operand,
        ordering: super::atomic::CompareOrder,
    ) -> Result<Value, &'static str> {
        if !atomic_word(value.ty) {
            return Err("atomic compare-exchange requires a supported integer word");
        }
        self.value(
            Type::I64,
            Operation::AtomicCompareExchange {
                value,
                address,
                expected,
                ordering,
            },
        )
    }
    /// # Errors
    /// Rejects unsupported widths and invalid construction state.
    pub fn atomic_exchange(
        &mut self,
        value: Value,
        address: Operand,
        ordering: super::atomic::RmwOrder,
    ) -> Result<Value, &'static str> {
        if !atomic_word(value.ty) {
            return Err("atomic exchange requires a supported integer word");
        }
        self.value(
            value.ty,
            Operation::AtomicExchange {
                value,
                address,
                ordering,
            },
        )
    }
    /// # Errors
    /// Rejects unsupported widths and invalid construction state.
    pub fn atomic_add_fetch(
        &mut self,
        value: Value,
        address: Operand,
        ordering: super::atomic::RmwOrder,
    ) -> Result<Value, &'static str> {
        if !atomic_word(value.ty) {
            return Err("atomic add-fetch requires a supported integer word");
        }
        self.value(
            value.ty,
            Operation::AtomicAddFetch {
                value,
                address,
                ordering,
            },
        )
    }
    /// # Errors
    /// Rejects invalid construction state or void loads.
    pub fn load(&mut self, ty: Type, address: Operand) -> Result<Value, &'static str> {
        self.memory_load(Access::Ordinary, ty, address)
    }
    /// # Errors
    /// Rejects invalid construction state or void loads.
    pub fn volatile_load(&mut self, ty: Type, address: Operand) -> Result<Value, &'static str> {
        self.memory_load(Access::Volatile, ty, address)
    }
    fn memory_load(
        &mut self,
        access: Access,
        ty: Type,
        address: Operand,
    ) -> Result<Value, &'static str> {
        self.value(
            ty,
            Operation::Load {
                access,
                ty,
                address,
            },
        )
    }
    /// # Errors
    /// Rejects invalid construction state or void stores.
    pub fn store(&mut self, value: Value, address: Operand) -> Result<(), &'static str> {
        self.memory_store(Access::Ordinary, value, address)
    }
    /// # Errors
    /// Rejects invalid construction state or void stores.
    pub fn volatile_store(&mut self, value: Value, address: Operand) -> Result<(), &'static str> {
        self.memory_store(Access::Volatile, value, address)
    }
    fn memory_store(
        &mut self,
        access: Access,
        value: Value,
        address: Operand,
    ) -> Result<(), &'static str> {
        if value.ty == Type::Void {
            return Err("void LowIR store");
        }
        self.emit(
            Operation::Store {
                access,
                value,
                address,
            },
            None,
        )
    }
    /// # Errors
    /// Rejects invalid construction state or void operations.
    pub fn unary(&mut self, op: Unary, value: Value) -> Result<Value, &'static str> {
        self.value(value.ty, Operation::Unary { op, value })
    }
    /// # Errors
    /// Rejects mismatched operands and invalid construction state.
    pub fn binary(&mut self, op: Binary, left: Value, right: Value) -> Result<Value, &'static str> {
        if left.ty != right.ty {
            return Err("LowIR binary operand type mismatch");
        }
        self.value(
            left.ty,
            Operation::Binary {
                op,
                left,
                right: right.operand,
            },
        )
    }
    /// # Errors
    /// Rejects mismatched operands and invalid construction state.
    pub fn compare(
        &mut self,
        predicate: Predicate,
        left: Value,
        right: Value,
    ) -> Result<Value, &'static str> {
        if left.ty != right.ty {
            return Err("LowIR comparison operand type mismatch");
        }
        self.value(
            Type::I64,
            Operation::Compare {
                predicate,
                left,
                right: right.operand,
            },
        )
    }
    /// # Errors
    /// Rejects invalid construction state and void results.
    pub fn convert(&mut self, op: Convert, ty: Type, value: Value) -> Result<Value, &'static str> {
        if matches!(op, Convert::TruncExact)
            && (!ty.is_integer() || !value.ty.is_integer() || ty.bits() >= value.ty.bits())
        {
            return Err("exact integer truncation requires a narrower integer destination");
        }
        self.value(ty, Operation::Convert { op, value })
    }
    /// A comparison produces zero or one, both representable in its U32 carrier.
    /// # Errors
    /// Rejects incompatible operands and invalid construction state.
    pub fn compare_u32(
        &mut self,
        predicate: Predicate,
        left: Value,
        right: Value,
    ) -> Result<Value, &'static str> {
        let value = self.compare(predicate, left, right)?;
        self.convert(Convert::TruncExact, Type::U32, value)
    }
    /// # Errors
    /// Rejects invalid construction state or exhausted argument identities.
    pub fn call(
        &mut self,
        signature: SignatureId,
        result: Type,
        callee: Operand,
        arguments: &[Value],
    ) -> Result<Option<Value>, &'static str> {
        let operation = Operation::Call {
            signature,
            callee,
            arguments: program::CallArguments::Scalar(self.arguments(arguments)?),
        };
        if result == Type::Void {
            self.emit(operation, None)?;
            Ok(None)
        } else {
            self.value(result, operation).map(Some)
        }
    }
    /// Invoke a defined template with inputs and output snapshot addresses in
    /// the binding's argument order. The effect has no SSA result.
    /// # Errors
    /// Rejects unsupported argument types, exhausted identities and invalid state.
    pub fn asm(&mut self, template: AssemblyId, arguments: &[Value]) -> Result<(), &'static str> {
        if arguments.iter().any(|argument| {
            !matches!(
                argument.ty,
                Type::Ptr
                    | Type::I8
                    | Type::U8
                    | Type::I16
                    | Type::U16
                    | Type::I32
                    | Type::U32
                    | Type::I64
                    | Type::I128
                    | Type::F32
                    | Type::F64
            )
        }) {
            return Err("LowIR assembly arguments require supported scalar types");
        }
        let arguments = self.arguments(arguments)?;
        self.emit(
            Operation::Asm {
                template,
                arguments,
            },
            None,
        )
    }
    /// Append one operation's arguments to the function's argument list.
    fn arguments(&mut self, arguments: &[Value]) -> Result<Range, &'static str> {
        let start = program::index(self.function.arguments.len())?;
        let end = program::index(
            self.function
                .arguments
                .len()
                .checked_add(arguments.len())
                .ok_or("LowIR argument space exhausted")?,
        )?;
        self.function.arguments.extend_from_slice(arguments);
        Ok(Range { start, end })
    }
    /// # Errors
    /// Rejects termination outside a block and unknown branch targets.
    pub fn terminate(&mut self, terminator: Terminator) -> Result<(), &'static str> {
        let target_valid = |id: BlockId| (id.0 as usize) < self.function.blocks.len();
        match terminator {
            Terminator::Jump(target) if !target_valid(target) => {
                return Err("invalid LowIR jump target");
            }
            Terminator::Branch { yes, no, .. } if !target_valid(yes) || !target_valid(no) => {
                return Err("invalid LowIR branch target");
            }
            _ => {}
        }
        let block = self
            .current
            .take()
            .ok_or("LowIR terminator without open block")?;
        self.function.blocks[block.0 as usize].terminator = terminator;
        Ok(())
    }
    /// Begin a host exception region. A cleanup resumes the exception, while
    /// a catch runs its handler after the unwinder selects it.
    ///
    /// # Errors
    /// Rejects unknown landing blocks and inactive construction state.
    pub fn begin_exception_region(
        &mut self,
        landing: BlockId,
        cleanup: bool,
    ) -> Result<(), &'static str> {
        if landing.0 as usize >= self.function.blocks.len() {
            return Err("invalid LowIR exception landing");
        }
        let operation = if cleanup {
            Exception::Cleanup(landing)
        } else {
            Exception::Try(landing)
        };
        self.emit(Operation::Exception(operation), None)
    }
    /// End the active region on the normal path.
    ///
    /// # Errors
    /// Rejects inactive construction state.
    pub fn end_exception_region(&mut self) -> Result<(), &'static str> {
        self.emit(Operation::Exception(Exception::End), None)
    }
    /// State a catch-all clause at the start of its landing.
    ///
    /// # Errors
    /// Rejects inactive construction state.
    pub fn catch_all(&mut self) -> Result<(), &'static str> {
        self.emit(Operation::Exception(Exception::CatchAll), None)
    }
    /// Read the actual platform exception pointer in a landing.
    ///
    /// # Errors
    /// Rejects inactive construction state and exhausted temporary identities.
    pub fn exception_pointer(&mut self) -> Result<Value, &'static str> {
        self.value(Type::Ptr, Operation::Exception(Exception::Pointer))
    }
    /// # Errors
    /// Rejects unfinished blocks, missing entry blocks and unplaced blocks.
    pub fn finish(self) -> Result<Function, &'static str> {
        if self.current.is_some()
            || self.function.blocks.is_empty()
            || self
                .function
                .blocks
                .iter()
                .any(|block| unopened(block.instructions))
        {
            return Err("unfinished LowIR function");
        }
        Ok(self.function)
    }
}
