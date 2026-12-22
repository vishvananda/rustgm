use super::model::{Binary, Cmp, Convert, Inst};
use super::{
    Address, BinaryOp, Builder, Callee, Cast, End, Layout, Lower, Memory, Operand, Shape,
    SignatureId, Symbol, Ty, TypeId, ValueId, bits, simd,
};
use super::{Missing, Result};
use crate::names::source_bindings::{IntArithmetic, SourceIntrinsic};
use crate::names::types::ir::lowir::LowerResult;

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
    ) -> Result<()> {
        let slot = *self.objects.get(&boxed).ok_or(Missing("box storage"))?;
        let boxed_align = self
            .layouts
            .get(boxed_ty)
            .ok_or(Missing("intrinsic operand layout"))?
            .align();
        let target = self.box_payload(
            Address::slot(slot, boxed_align),
            boxed_ty,
            field,
            payload_ty,
            build,
        );
        self.store_value(build, payload_ty, payload, target);
        self.objects.insert(output, slot);

        Ok(())
    }

    pub(super) fn inline_pointer(
        &self,
        operation: SourceIntrinsic,
        pointee: TypeId,
        inputs: &[ValueId],
        build: &mut Builder,
    ) -> Result<Operand> {
        let base = if operation == SourceIntrinsic::SliceGetUnchecked {
            build.load(Ty::Ptr, self.objects[&inputs[0]])
        } else {
            self.operand(inputs[0])?
        };
        let amount = self.operand(inputs[1])?;
        self.pointer_operation(operation, pointee, base, amount, build)
    }

    pub(super) fn pointer_add_procedure(
        &mut self,
        symbol: Symbol,
        signature: TypeId,
        pointee: TypeId,
    ) -> Result<super::Procedure> {
        let mut build = Builder::new(1);
        let result = self.pointer_operation(
            SourceIntrinsic::Offset,
            pointee,
            Operand::parameter(0),
            Operand::parameter(1),
            &mut build,
        )?;
        build.end(End::Return(Some(result)));
        Ok(super::Procedure {
            symbol,
            signature: self.signature(signature)?,
            body: Some(build.body),
        })
    }

    fn pointer_operation(
        &self,
        operation: SourceIntrinsic,
        pointee: TypeId,
        base: Operand,
        amount: Operand,
        build: &mut Builder,
    ) -> Result<Operand> {
        if operation == SourceIntrinsic::PtrMask {
            let address = build.copy(Ty::I64, base);
            let masked = build.binary(Binary::And, Ty::I64, address, amount);
            return Ok(build.copy(Ty::Ptr, masked));
        }
        if operation == SourceIntrinsic::PtrGuaranteedCmp {
            let flag = build.cmp(Cmp::Eq, Ty::Ptr, base, amount);
            return Ok(build.convert(Convert::Trunc, Ty::U8, Ty::I64, flag));
        }
        let stride = self
            .layouts
            .get(pointee)
            .ok_or(Missing("intrinsic operand layout"))?
            .size;
        if operation.pointer_difference() {
            if stride == 0 {
                let invalid = build.int(1);
                build.guard(invalid);
                return Ok(build.int(0));
            }
            let a = build.copy(Ty::I64, base);
            let b = build.copy(Ty::I64, amount);
            let bytes = build.binary(Binary::Sub, Ty::I64, a, b);
            if stride == 1 {
                return Ok(bytes);
            }
            let divisor = build.int(stride.into());
            let divide = if operation == SourceIntrinsic::PtrOffsetFromUnsigned {
                Binary::UDiv
            } else {
                Binary::Div
            };
            return Ok(build.binary(divide, Ty::I64, bytes, divisor));
        }
        Ok(match stride {
            0 => base,
            1 => build.byte_index(base, amount),
            _ => {
                let stride = build.int(stride.into());
                let displacement = build.binary(Binary::Mul, Ty::I64, amount, stride);
                build.byte_index(base, displacement)
            }
        })
    }

    pub(super) fn type_assertion_panic(
        &mut self,
        text: u32,
        build: &mut Builder,
    ) -> LowerResult<()> {
        if let Some((panic, signature)) = self.source.validity_panic {
            let message = self.source.text.get(text);
            let index = self.text_storage(message)?;
            let address = build.global_address(index);
            let length = build.int(message.len() as u128);
            let slot = build.object(16, 8);
            super::references::store_wide(slot, address, length, build);
            let signature = self.signature(signature)?;
            let argument = if self
                .program
                .params(&self.program.signatures[signature.index()])[0]
                == Ty::I128
            {
                build.load(Ty::I128, slot)
            } else {
                build.memory_address(Memory::Slot(slot))
            };
            let panic = self.demand_rust(panic)?;
            build.call(
                Callee::Direct(Symbol::Rust(panic)),
                signature,
                Ty::Void,
                [argument],
            );
        } else {
            let signature = self.demand_abort()?;
            build.call(Callee::Direct(Symbol::Abort), signature, Ty::Void, []);
        }
        Ok(())
    }

    pub(super) fn inline_source_intrinsic(
        &mut self,
        operation: SourceIntrinsic,
        (output, result): (ValueId, TypeId),
        (inputs, parameters): (&[ValueId], &[TypeId]),
        build: &mut Builder,
    ) -> Result<Option<Operand>> {
        use SourceIntrinsic::{
            Abort, AggregateRawPtr, BlackBox, Breakpoint, CatchUnwind, CompareBytes, ConstAllocate,
            ConstDeallocate, ConstMakeGlobal, DiscriminantValue, FloatAbs, FloatToIntUnchecked,
            Forget, OverflowChecks, PtrMetadata, RawEq, RotateLeft, RotateRight, ThreeWayCompare,
            TransmuteUnchecked, Unreachable, VaArg, VtableAlign, VtableSize,
        };
        Ok(match operation {
            OverflowChecks => Some(build.int(u128::from(self.source.overflow_checks))),
            ConstAllocate => Some(build.int(0)),
            ConstDeallocate => None,
            ConstMakeGlobal => self.values[inputs[0].index()],
            VaArg => Some(build.va_arg(self.ty(result).0, self.operand(inputs[0])?)),
            VtableSize | VtableAlign => Some(Self::vtable_layout_word(
                self.operand(inputs[0])?,
                operation == VtableSize,
                build,
            )),
            FloatAbs => {
                let ty = self.ty(result).0;
                let value = self.operand(inputs[0])?;
                Some(
                    build.float_bits(
                        crate::names::source_bindings::FloatBits::Absolute,
                        ty.float_kind()
                            .ok_or(Missing("floating-point intrinsic type"))?,
                        &[value],
                    )?,
                )
            }
            operation if let Some((math, kind)) = operation.float_math() => {
                let mut args = [self.operand(inputs[0])?; 3];
                for (target, input) in args.iter_mut().zip(inputs) {
                    *target = self.operand(*input)?;
                }
                Some(self.float_math(math, kind, &args[..inputs.len()], build)?)
            }
            operation if let Some(operator) = operation.float_binary() => {
                let a = self.operand(inputs[0])?;
                let b = self.operand(inputs[1])?;
                Some(self.float_binary(operator, self.ty(result).0, a, b, build)?)
            }
            FloatToIntUnchecked => {
                let value = self.operand(inputs[0])?;
                Some(self.float_to_integer(
                    self.ty(parameters[0]).0,
                    self.ty(result),
                    value,
                    true,
                    build,
                )?)
            }
            Abort => {
                let signature = self.demand_abort()?;
                build.call(Callee::Direct(Symbol::Abort), signature, Ty::Void, []);
                None
            }
            CatchUnwind => {
                let signature = self.signature(parameters[0])?;
                let callback = Callee::Indirect(self.operand(inputs[0])?);
                let data = self.operand(inputs[1])?;
                if self.unwind {
                    let catch_signature = self.signature(parameters[2])?;
                    let catch = Callee::Indirect(self.operand(inputs[2])?);
                    return Ok(Some(Self::catch_unwind(
                        (callback, signature),
                        (catch, catch_signature),
                        data,
                        build,
                    )));
                }
                build.call(callback, signature, Ty::Void, [data]);
                Some(build.int(0))
            }
            Forget | Unreachable => None,
            DiscriminantValue => {
                let Shape::Reference(_, _, ty) = self.source.types.get(parameters[0]) else {
                    return Err(Missing("discriminant referent").into());
                };
                let address = self.operand(inputs[0])?;
                Some(self.discriminant_at(build, self.ty(result), ty, || Memory::Pointer(address))?)
            }
            RawEq | CompareBytes => {
                Some(self.inline_memory_comparison(operation, parameters, inputs, build)?)
            }
            Breakpoint => {
                self.breakpoint(build);
                None
            }
            PtrMetadata => self.raw_pointer_metadata(output, result, inputs[0], build),
            AggregateRawPtr => {
                self.raw_pointer_from_parts(output, result, (inputs[0], inputs[1]), build)?
            }
            RotateLeft | RotateRight => {
                let ty = self.ty(result).0;
                let value = self.operand(inputs[0])?;
                let shift = self.operand(inputs[1])?;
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
                let value = self.operand(inputs[0])?;
                let ty = self.ty(parameters[0]).0;
                Some(bits::lower(
                    build,
                    bits,
                    ty,
                    self.ty(result).0,
                    value,
                    operation.bit_count_requires_nonzero(),
                ))
            }
            ThreeWayCompare => {
                let lhs = self.operand(inputs[0])?;
                let rhs = self.operand(inputs[1])?;
                let (ty, signed) = self.ty(parameters[0]);
                let (lt, gt) = if signed {
                    (Cmp::Lt, Cmp::Gt)
                } else {
                    (Cmp::ULt, Cmp::UGt)
                };
                // Keep the operands in the same order so a test of the
                // resulting Ordering can reuse the original comparison.
                let less = build.cmp(lt, ty, lhs, rhs);
                let greater = build.cmp(gt, ty, lhs, rhs);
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
                )?,
            TransmuteUnchecked | BlackBox => self.move_through_intrinsic_storage(
                operation == BlackBox,
                (output, result),
                (inputs[0], parameters[0]),
                build,
            )?,
            // Other intrinsic families are handled before scalar dispatch.
            _ => return Err(Missing("scalar source intrinsic lowering").into()),
        })
    }

    fn inline_integer_arithmetic(
        &mut self,
        (mode, operator): (IntArithmetic, BinaryOp),
        (output, result): (ValueId, TypeId),
        (inputs, parameters): (&[ValueId], &[TypeId]),
        build: &mut Builder,
    ) -> Result<Option<Operand>> {
        let lhs = self.operand(inputs[0])?;
        let rhs = self.operand(inputs[1])?;
        let (ty, signed) = self.ty(parameters[0]);
        Ok(match mode {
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
                    _ => return Err(Missing("integer arithmetic operation").into()),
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
                let layout = self
                    .object_layout(result)
                    .ok_or(Missing("result object layout"))?;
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
            IntArithmetic::Exact => return Err(Missing("exact division operation").into()),
        })
    }

    pub(super) fn move_through_intrinsic_storage(
        &mut self,
        black_box: bool,
        (output, result): (ValueId, TypeId),
        (input, source): (ValueId, TypeId),
        build: &mut Builder,
    ) -> Result<Option<Operand>> {
        let input_ty = self.ty(source).0;
        let result_ty = self.ty(result).0;
        let input_layout = self.object_layout(source);
        let result_layout = self.object_layout(result);
        // A scalar with the same representation can keep its SSA value. An
        // aggregate needs independent storage even when the layouts agree.
        if !black_box && input_layout.is_none() && result_layout.is_none() && input_ty == result_ty
        {
            return (input_ty != Ty::Void)
                .then(|| self.operand(input))
                .transpose();
        }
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
                return Ok(None);
            }
            build.object(size, align.max(result_align))
        };
        if let Some(layout) = input_layout {
            let from = *self
                .objects
                .get(&input)
                .ok_or(Missing("intrinsic object input"))?;
            build.copy_object(
                layout.size,
                layout.align(),
                Memory::Slot(from),
                Memory::Slot(slot),
            );
        } else if input_ty != Ty::Void {
            build.store(input_ty, self.operand(input)?, slot);
        }
        if black_box {
            self.program.black_box_assembly = true;
            let address = build.memory_address(Memory::Slot(slot));
            build.black_box(address);
        }
        Ok(if result_layout.is_some() {
            self.objects.insert(output, slot);
            None
        } else {
            (result_ty != Ty::Void).then(|| build.load(result_ty, slot))
        })
    }
}
