use super::model::{Binary, Cmp, Convert, Inst};
use super::{
    Address, BinaryOp, Builder, Callee, Cast, End, Layout, Lower, Memory, Operand, Shape,
    SignatureId, Symbol, Ty, TypeId, ValueId, bits, simd,
};
use crate::names::source_bindings::{IntArithmetic, SourceIntrinsic};

impl Lower<'_> {
    fn catch_unwind(
        (callback, signature): (Callee, SignatureId),
        (catch, catch_signature): (Callee, SignatureId),
        data: Operand,
        build: &mut Builder,
    ) -> Operand {
        let handler = build.allocate_block();
        let done = build.allocate_block();
        let status = build.slot(Ty::I1);

        build.body.insts.push(Inst::EhTry(handler));
        build.call(callback, signature, Ty::Void, [data]);
        build.body.insts.push(Inst::EhEnd);
        let normal = build.int(0);
        build.store(Ty::I1, normal, status);
        build.end(End::Jump(done));

        build.current = handler;
        let exception = build.exception_for_catch();
        build.call(catch, catch_signature, Ty::Void, [data, exception]);
        let caught = build.int(1);
        build.store(Ty::I1, caught, status);
        build.end(End::Jump(done));

        build.current = done;
        build.load(Ty::I1, status)
    }

    pub(super) fn write_box(
        &mut self,
        (output, boxed_ty, field): (ValueId, TypeId, u32),
        (boxed, payload, payload_ty): (ValueId, ValueId, TypeId),
        build: &mut Builder,
    ) {
        let slot = self.objects[&boxed];
        let boxed_align = self.layouts.get(boxed_ty).unwrap().align();
        let target = self.box_payload(
            Address::slot(slot, boxed_align),
            boxed_ty,
            field,
            payload_ty,
            build,
        );
        self.store_value(build, payload_ty, payload, target);
        self.objects.insert(output, slot);
    }

    pub(super) fn inline_pointer(
        &self,
        operation: SourceIntrinsic,
        pointee: TypeId,
        inputs: &[ValueId],
        build: &mut Builder,
    ) -> Operand {
        let base = if operation == SourceIntrinsic::SliceGetUnchecked {
            build.load(Ty::Ptr, self.objects[&inputs[0]])
        } else {
            self.values[inputs[0].index()].unwrap()
        };
        let amount = self.values[inputs[1].index()].unwrap();
        self.pointer_operation(operation, pointee, base, amount, build)
    }

    pub(super) fn pointer_add_procedure(
        &mut self,
        symbol: Symbol,
        signature: TypeId,
        pointee: TypeId,
    ) -> super::Procedure {
        let mut build = Builder::new(1);
        let result = self.pointer_operation(
            SourceIntrinsic::Offset,
            pointee,
            Operand::parameter(0),
            Operand::parameter(1),
            &mut build,
        );
        build.end(End::Return(Some(result)));
        super::Procedure {
            symbol,
            signature: self.signature(signature),
            body: Some(build.body),
        }
    }

    fn pointer_operation(
        &self,
        operation: SourceIntrinsic,
        pointee: TypeId,
        base: Operand,
        amount: Operand,
        build: &mut Builder,
    ) -> Operand {
        if operation == SourceIntrinsic::PtrMask {
            let address = build.copy(Ty::I64, base);
            let masked = build.binary(Binary::And, Ty::I64, address, amount);
            return build.copy(Ty::Ptr, masked);
        }
        if operation == SourceIntrinsic::PtrGuaranteedCmp {
            let flag = build.cmp(Cmp::Eq, Ty::Ptr, base, amount);
            return build.convert(Convert::Trunc, Ty::U8, Ty::I64, flag);
        }
        let stride = self.layouts.get(pointee).unwrap().size;
        if operation.pointer_difference() {
            if stride == 0 {
                let invalid = build.int(1);
                build.guard(invalid);
                return build.int(0);
            }
            let a = build.copy(Ty::I64, base);
            let b = build.copy(Ty::I64, amount);
            let bytes = build.binary(Binary::Sub, Ty::I64, a, b);
            if stride == 1 {
                return bytes;
            }
            let divisor = build.int(stride.into());
            let divide = if operation == SourceIntrinsic::PtrOffsetFromUnsigned {
                Binary::UDiv
            } else {
                Binary::Div
            };
            return build.binary(divide, Ty::I64, bytes, divisor);
        }
        match stride {
            0 => base,
            1 => build.byte_index(base, amount),
            _ => {
                let stride = build.int(stride.into());
                let displacement = build.binary(Binary::Mul, Ty::I64, amount, stride);
                build.byte_index(base, displacement)
            }
        }
    }

    pub(super) fn type_assertion_panic(&mut self, text: u32, build: &mut Builder) {
        if let Some((panic, signature)) = self.source.validity_panic {
            let message = self.source.text.get(text);
            let index = self.text_storage(message);
            let address = build.global_address(index);
            let length = build.int(message.len() as u128);
            let slot = build.object(16, 8);
            super::references::store_wide(slot, address, length, build);
            let argument = build.memory_address(Memory::Slot(slot));
            let signature = self.signature(signature);
            let panic = self.demand_rust(panic);
            build.call(
                Callee::Direct(Symbol::Rust(panic)),
                signature,
                Ty::Void,
                [argument],
            );
        } else {
            let signature = self.demand_abort();
            build.call(Callee::Direct(Symbol::Abort), signature, Ty::Void, []);
        }
    }

    pub(super) fn inline_source_intrinsic(
        &mut self,
        operation: SourceIntrinsic,
        (output, result): (ValueId, TypeId),
        (inputs, parameters): (&[ValueId], &[TypeId]),
        build: &mut Builder,
    ) -> Option<Operand> {
        use SourceIntrinsic::{
            Abort, AggregateRawPtr, ArithOffset, AssertInhabited, AssertUninitializedValid,
            AssertZeroValid, Assume, AtomicAdd, AtomicAnd, AtomicCompareExchange,
            AtomicCompareExchangeWeak, AtomicFence, AtomicLoad, AtomicMax, AtomicMin, AtomicNand,
            AtomicOr, AtomicSignalFence, AtomicStore, AtomicSub, AtomicSwap, AtomicUnsignedMax,
            AtomicUnsignedMin, AtomicXor, BlackBox, Breakpoint, CallerLocation, CatchUnwind,
            ColdPath, CompareBytes, ConstAllocate, ConstDeallocate, ConstMakeGlobal,
            DiscriminantValue, FloatAbs, FloatToIntUnchecked, Forget, NeedsDrop, Offset, OffsetOf,
            OverflowChecks, PrefetchReadData, PrefetchReadInstruction, PrefetchWriteData,
            PrefetchWriteInstruction, PtrMask, PtrMetadata, RawEq, RotateLeft, RotateRight,
            RustcPeek, SelectUnpredictable, SimdAdd, SimdAnd, SimdArithOffset, SimdAs, SimdBitmask,
            SimdBitreverse, SimdBswap, SimdCarrylessMul, SimdCast, SimdCastPtr, SimdCeil, SimdCtlz,
            SimdCtpop, SimdCttz, SimdDiv, SimdEq, SimdExposeProvenance, SimdExtract,
            SimdExtractDyn, SimdFabs, SimdFcos, SimdFexp, SimdFexp2, SimdFlog, SimdFlog2,
            SimdFlog10, SimdFloor, SimdFma, SimdFsin, SimdFsqrt, SimdFunnelShl, SimdFunnelShr,
            SimdGather, SimdGe, SimdGt, SimdInsert, SimdInsertDyn, SimdLe, SimdLt, SimdMaskedLoad,
            SimdMaskedStore, SimdMaximumNumberNsz, SimdMinimumNumberNsz, SimdMul, SimdNe, SimdNeg,
            SimdOr, SimdReduceAddOrdered, SimdReduceAddUnordered, SimdReduceAll, SimdReduceAnd,
            SimdReduceAny, SimdReduceMax, SimdReduceMin, SimdReduceMulOrdered,
            SimdReduceMulUnordered, SimdReduceOr, SimdReduceXor, SimdRelaxedFma, SimdRem,
            SimdRound, SimdRoundTiesEven, SimdSaturatingAdd, SimdSaturatingSub, SimdScatter,
            SimdSelect, SimdSelectBitmask, SimdShl, SimdShr, SimdShuffle, SimdSplat, SimdSub,
            SimdTrunc, SimdWithExposedProvenance, SimdXor, SliceGetUnchecked, SveTupleCreate2,
            SveTupleCreate3, SveTupleCreate4, SveTupleGet, SveTupleSet, ThreeWayCompare, Transmute,
            TransmuteUnchecked, UbChecks, UnalignedVolatileLoad, UnalignedVolatileStore,
            Unreachable, VaArg, VolatileCopy, VolatileCopyNonoverlapping, VolatileFill,
            VolatileLoad, VolatileStore, VtableAlign, VtableSize,
        };
        match operation {
            OverflowChecks => Some(build.int(u128::from(self.source.overflow_checks))),
            ConstAllocate => Some(build.int(0)),
            ConstDeallocate => None,
            ConstMakeGlobal => self.values[inputs[0].index()],
            VaArg => Some(build.va_arg(self.ty(result).0, self.values[inputs[0].index()].unwrap())),
            VtableSize | VtableAlign => Some(self.vtable_layout_word(
                self.values[inputs[0].index()].unwrap(),
                operation == VtableSize,
                build,
            )),
            FloatAbs => {
                let ty = self.ty(result).0;
                let value = self.values[inputs[0].index()].unwrap();
                Some(build.float_bits(
                    crate::names::source_bindings::FloatBits::Absolute,
                    ty.float_kind().unwrap(),
                    &[value],
                ))
            }
            operation if let Some((math, kind)) = operation.float_math() => {
                let mut args = [self.values[inputs[0].index()].unwrap(); 3];
                for (target, input) in args.iter_mut().zip(inputs) {
                    *target = self.values[input.index()].unwrap();
                }
                Some(self.float_math(math, kind, &args[..inputs.len()], build))
            }
            operation if let Some(operator) = operation.float_binary() => {
                let a = self.values[inputs[0].index()].unwrap();
                let b = self.values[inputs[1].index()].unwrap();
                Some(self.float_binary(operator, self.ty(result).0, a, b, build))
            }
            FloatToIntUnchecked => {
                let value = self.values[inputs[0].index()].unwrap();
                Some(self.float_to_integer(
                    self.ty(parameters[0]).0,
                    self.ty(result),
                    value,
                    true,
                    build,
                ))
            }
            Abort => {
                let signature = self.demand_abort();
                build.call(Callee::Direct(Symbol::Abort), signature, Ty::Void, []);
                None
            }
            CatchUnwind => {
                let signature = self.signature(parameters[0]);
                let callback = Callee::Indirect(self.values[inputs[0].index()].unwrap());
                let data = self.values[inputs[1].index()].unwrap();
                if self.unwind {
                    let catch_signature = self.signature(parameters[2]);
                    let catch = Callee::Indirect(self.values[inputs[2].index()].unwrap());
                    return Some(Self::catch_unwind(
                        (callback, signature),
                        (catch, catch_signature),
                        data,
                        build,
                    ));
                }
                build.call(callback, signature, Ty::Void, [data]);
                Some(build.int(0))
            }
            Forget | Unreachable => None,
            DiscriminantValue => {
                let Shape::Reference(_, _, ty) = self.source.types.get(parameters[0]) else {
                    unreachable!()
                };
                Some(self.discriminant_at(build, self.ty(result), ty, || {
                    Memory::Pointer(self.values[inputs[0].index()].unwrap())
                }))
            }
            RawEq | CompareBytes => {
                Some(self.inline_memory_comparison(operation, parameters, inputs, build))
            }
            Breakpoint => {
                self.breakpoint(build);
                None
            }
            PtrMetadata => self.raw_pointer_metadata(output, result, inputs[0], build),
            AggregateRawPtr => {
                self.raw_pointer_from_parts(output, result, (inputs[0], inputs[1]), build)
            }
            RotateLeft | RotateRight => {
                let ty = self.ty(result).0;
                let value = self.values[inputs[0].index()]?;
                let shift = self.values[inputs[1].index()]?;
                let shift =
                    build.scalar_cast(Cast::IntegerToInteger, (ty, false), (Ty::U32, false), shift);
                let mask = build.int((ty.width() - 1).into());
                let shift = build.binary(Binary::And, ty, shift, mask);
                Some(simd::funnel_shift(
                    build,
                    ty,
                    operation == RotateLeft,
                    value,
                    value,
                    shift,
                ))
            }
            operation if let Some(bits) = operation.int_bits() => {
                let value = self.values[inputs[0].index()].unwrap();
                let ty = self.ty(parameters[0]).0;
                Some(bits::lower(build, bits, ty, self.ty(result).0, value))
            }
            ThreeWayCompare => {
                let lhs = self.values[inputs[0].index()].unwrap();
                let rhs = self.values[inputs[1].index()].unwrap();
                let (ty, signed) = self.ty(parameters[0]);
                let compare = if signed { Cmp::Lt } else { Cmp::ULt };
                let less = build.cmp(compare, ty, lhs, rhs);
                let greater = build.cmp(compare, ty, rhs, lhs);
                let tag = build.binary(Binary::Sub, Ty::I64, greater, less);
                let tag = build.convert(Convert::Trunc, Ty::I8, Ty::I64, tag);
                let slot = build.slot(Ty::I8);
                build.store(Ty::I8, tag, slot);
                self.objects.insert(output, slot);
                None
            }
            operation if let Some(arithmetic) = operation.int_arithmetic() => self
                .inline_integer_arithmetic(
                    arithmetic,
                    (output, result),
                    (inputs, parameters),
                    build,
                ),
            TransmuteUnchecked | BlackBox => self.move_through_intrinsic_storage(
                operation,
                (output, result),
                (inputs[0], parameters[0]),
                build,
            ),
            Transmute
            | OffsetOf
            | ColdPath
            | SelectUnpredictable
            | UbChecks
            | CallerLocation
            | RustcPeek
            | Assume
            | PrefetchReadData
            | PrefetchWriteData
            | PrefetchReadInstruction
            | PrefetchWriteInstruction => unreachable!(),
            AssertInhabited
            | AssertZeroValid
            | AssertUninitializedValid
            | NeedsDrop
            | Offset
            | ArithOffset
            | SliceGetUnchecked
            | PtrMask => unreachable!(),
            VolatileCopyNonoverlapping
            | VolatileCopy
            | VolatileFill
            | VolatileLoad
            | VolatileStore
            | UnalignedVolatileLoad
            | UnalignedVolatileStore => unreachable!(),
            SveTupleCreate2 | SveTupleCreate3 | SveTupleCreate4 | SveTupleGet | SveTupleSet => {
                unreachable!()
            }
            SimdInsert | SimdInsertDyn | SimdExtract | SimdExtractDyn | SimdSplat => unreachable!(),
            SimdAdd
            | SimdSub
            | SimdMul
            | SimdDiv
            | SimdRem
            | SimdShl
            | SimdShr
            | SimdFunnelShl
            | SimdFunnelShr
            | SimdCarrylessMul
            | SimdAnd
            | SimdOr
            | SimdXor
            | SimdCast
            | SimdAs
            | SimdNeg
            | SimdFabs
            | SimdMinimumNumberNsz
            | SimdMaximumNumberNsz
            | SimdEq
            | SimdNe
            | SimdLt
            | SimdLe
            | SimdGt
            | SimdGe
            | SimdShuffle
            | SimdGather
            | SimdScatter
            | SimdMaskedLoad
            | SimdMaskedStore
            | SimdSaturatingAdd
            | SimdSaturatingSub
            | SimdReduceAddOrdered
            | SimdReduceAddUnordered
            | SimdReduceMulOrdered
            | SimdReduceMulUnordered
            | SimdReduceAll
            | SimdReduceAny
            | SimdReduceMin
            | SimdReduceMax
            | SimdReduceAnd
            | SimdReduceOr
            | SimdReduceXor
            | SimdBitmask
            | SimdSelect
            | SimdSelectBitmask => unreachable!(),
            SimdArithOffset | SimdCastPtr | SimdExposeProvenance | SimdWithExposedProvenance => {
                unreachable!()
            }
            SimdBswap | SimdBitreverse | SimdCtlz | SimdCtpop | SimdCttz => unreachable!(),
            SimdCeil | SimdFloor | SimdRound | SimdRoundTiesEven | SimdTrunc | SimdFsqrt
            | SimdFma | SimdRelaxedFma | SimdFsin | SimdFcos | SimdFexp | SimdFexp2
            | SimdFlog10 | SimdFlog2 | SimdFlog => unreachable!(),
            AtomicCompareExchange
            | AtomicCompareExchangeWeak
            | AtomicLoad
            | AtomicStore
            | AtomicSwap
            | AtomicAdd
            | AtomicSub
            | AtomicAnd
            | AtomicNand
            | AtomicOr
            | AtomicXor
            | AtomicMax
            | AtomicMin
            | AtomicUnsignedMin
            | AtomicUnsignedMax
            | AtomicFence
            | AtomicSignalFence => unreachable!(),
            _ => unreachable!("unknown native source intrinsic"),
        }
    }

    fn inline_integer_arithmetic(
        &mut self,
        (mode, operator): (IntArithmetic, BinaryOp),
        (output, result): (ValueId, TypeId),
        (inputs, parameters): (&[ValueId], &[TypeId]),
        build: &mut Builder,
    ) -> Option<Operand> {
        let lhs = self.values[inputs[0].index()].unwrap();
        let rhs = self.values[inputs[1].index()].unwrap();
        let (ty, signed) = self.ty(parameters[0]);
        match mode {
            IntArithmetic::Exact | IntArithmetic::Unchecked
                if matches!(operator, BinaryOp::Div | BinaryOp::Rem) =>
            {
                Some(build.integer_division((operator == BinaryOp::Div, ty, signed), lhs, rhs))
            }
            IntArithmetic::Unchecked if matches!(operator, BinaryOp::Shl | BinaryOp::Shr) => {
                let right = self.ty(parameters[1]).0;
                Some(build.integer_shift((operator == BinaryOp::Shl, ty, signed, right), lhs, rhs))
            }
            IntArithmetic::Unchecked | IntArithmetic::Wrapping => {
                let operation = match operator {
                    BinaryOp::Add => Binary::Add,
                    BinaryOp::Sub => Binary::Sub,
                    BinaryOp::Mul => Binary::Mul,
                    _ => unreachable!(),
                };
                Some(build.binary(operation, ty, lhs, rhs))
            }
            IntArithmetic::Saturating => Some(simd::saturating_add_sub(
                build,
                (operator == BinaryOp::Add, ty, signed),
                lhs,
                rhs,
            )),
            IntArithmetic::Overflowing => {
                let (value, overflow) = if operator == BinaryOp::Mul {
                    build.overflowing_mul(ty, signed, lhs, rhs)
                } else {
                    build.overflowing_add_sub((operator == BinaryOp::Add, ty, signed), lhs, rhs)
                };
                let layout = self.object_layout(result).unwrap();
                let slot = build.object(layout.size, layout.align());
                self.objects.insert(output, slot);
                build.store(ty, value, slot);
                let address = build.memory_address(Memory::Slot(slot));
                let offset = build.int(self.layouts.tuple_offset(result, 1).into());
                let flag = build.byte_index(address, offset);
                let overflow = build.convert(Convert::Trunc, Ty::I1, Ty::I64, overflow);
                build.store_memory(Ty::I1, overflow, Memory::Pointer(flag));
                None
            }
            IntArithmetic::Exact => unreachable!(),
        }
    }

    fn move_through_intrinsic_storage(
        &mut self,
        operation: SourceIntrinsic,
        (output, result): (ValueId, TypeId),
        (input, source): (ValueId, TypeId),
        build: &mut Builder,
    ) -> Option<Operand> {
        let input_ty = self.ty(source).0;
        let result_ty = self.ty(result).0;
        let input_layout = self.object_layout(source);
        let result_layout = self.object_layout(result);
        let black_box = operation == SourceIntrinsic::BlackBox;
        let slot = if black_box && input_layout.is_none() {
            // Keep even a zero-sized value's opaque barrier.
            build.slot(if input_ty == Ty::Void {
                Ty::I8
            } else {
                input_ty
            })
        } else {
            let shape = |object: Option<Layout>, scalar: Ty| {
                object.map_or_else(
                    || {
                        let bytes = scalar.width().div_ceil(8);
                        (u64::from(bytes), bytes.max(1))
                    },
                    |layout| (layout.size, layout.align()),
                )
            };
            let (size, align) = shape(input_layout, input_ty);
            let (result_size, result_align) = shape(result_layout, result_ty);
            let size = size.max(result_size);
            if size == 0 {
                return None;
            }
            build.object(size, align.max(result_align))
        };
        if let Some(layout) = input_layout {
            let from = Memory::Slot(self.objects[&input]);
            build.copy_object(layout.size, layout.align(), from, Memory::Slot(slot));
        } else if let Some(value) = self.values[input.index()] {
            build.store(input_ty, value, slot);
        }
        if black_box {
            self.program.black_box_assembly = true;
            let address = build.memory_address(Memory::Slot(slot));
            build.black_box(address);
        }
        if result_layout.is_some() {
            self.objects.insert(output, slot);
            None
        } else {
            (result_ty != Ty::Void).then(|| build.load(result_ty, slot))
        }
    }
}
