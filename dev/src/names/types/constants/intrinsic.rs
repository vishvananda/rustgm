use super::super::caller::CallSite;
use super::super::layout::OffsetStep;
use super::control::Call;
use super::places::StorageProjection;
use super::*;
use crate::names::source_bindings::{FloatBits, IntArithmetic, SourceIntrinsic};
use crate::names::types::declarations::generics::Argument;

impl Evaluation<'_, '_> {
    pub(super) fn const_source_intrinsic(
        &mut self,
        item: TypeId,
        source: Site,
        operation: SourceIntrinsic,
        origin: CallSite,
    ) -> Result<()> {
        use SourceIntrinsic::*;
        if let Some(message) = operation.unavailable_backend() {
            return Err(self.checker.error(source, message));
        }
        let value = match operation {
            TypeIdentity | TypeIdentityEq | TypeIdentitySize | TypeIdentityVariants
            | TypeIdentityFields | FieldActualIdentity | TypeIdentityVtable | TypeIdentityField => {
                self.const_reflection(item, source, operation)?
            }
            TypeInfo => self.const_type_info(item, source)?,
            TypeName => self.const_type_name(item, source)?,
            VaArg => {
                return Err(self
                    .checker
                    .error(source, "va_arg requires a live variadic cursor"));
            }
            operation if let Some((math, kind)) = operation.float_math() => {
                if !math.const_callable() {
                    return Err(self.checker.error(
                        source,
                        "runtime-only intrinsic is not allowed during constant evaluation",
                    ));
                }
                let third = (math.arity() == 3).then(|| self.values.pop().unwrap().bits());
                let second = (math.arity() >= 2).then(|| self.values.pop().unwrap().bits());
                let first = pop_value(&mut self.values)?.bits();
                Value::scalar(const_float_math(math, kind, first, second, third))
            }
            operation
                if let Some(operator) = operation.float_binary()
                    && !operation.float_unchecked() =>
            {
                let types = &self.checker.typed.types;
                let Shape::Item(_, signature, ..) = types.get(item) else {
                    unreachable!()
                };
                let Shape::Function { result, .. } = types.get(signature) else {
                    unreachable!()
                };
                let Shape::Primitive(Primitive::Float(kind)) = types.get(result) else {
                    return Err(self
                        .checker
                        .error(source, "floating intrinsic requires a primitive float"));
                };
                let b = pop_value(&mut self.values)?.bits();
                let a = pop_value(&mut self.values)?.bits();
                Value::scalar(float_binary(operator, kind, a, b))
            }
            FloatAbs => {
                let types = &self.checker.typed.types;
                let Shape::Item(_, signature, ..) = types.get(item) else {
                    unreachable!()
                };
                let Shape::Function { result, .. } = types.get(signature) else {
                    unreachable!()
                };
                let Shape::Primitive(Primitive::Float(kind)) = types.get(result) else {
                    return Err(self
                        .checker
                        .error(source, "floating intrinsic requires a primitive float"));
                };
                Value::scalar(const_float_bits(
                    FloatBits::Absolute,
                    kind,
                    pop_value(&mut self.values)?.bits(),
                    0,
                ))
            }
            Transmute | TransmuteUnchecked => return self.const_transmute(item, source),
            DiscriminantValue => self.const_discriminant_value(item, source)?,
            RawEq | CompareBytes => self.compare_raw_bytes(source, item, operation == RawEq)?,
            ConstEvalSelect => return self.const_select(item, source, origin),
            OverflowChecks => Value::scalar(1),
            ConstAllocate => self.const_allocate(source)?,
            ConstDeallocate => self.const_deallocate(source)?,
            ConstMakeGlobal => self.const_make_global(source)?,
            SizeOf | AlignOf | VariantCount => {
                let typed = &self.checker.typed;
                let Shape::Item(_, _, arguments, _) = typed.types.get(item) else {
                    unreachable!()
                };
                let [Argument::Type(ty)] = typed.types.arguments.get(arguments) else {
                    unreachable!()
                };
                let ty = ty.resolved_type()?;
                if !typed.types.sized(ty) {
                    return Err(self.checker.error(source, "generic argument must be sized"));
                }
                let value = match operation {
                    SizeOf => self.transfer_layout(ty)?.size,
                    AlignOf => u64::from(self.transfer_layout(ty)?.align()),
                    _ => typed.aggregates.variant_count(&typed.types, ty),
                };
                Value::scalar(value.into())
            }
            SizeOfVal | AlignOfVal => {
                self.const_value_layout(item, operation == SizeOfVal, source)?
            }
            CallerLocation => self.const_caller_location(origin),
            PtrMetadata | AggregateRawPtr => {
                self.const_pointer_parts(source, item, operation == AggregateRawPtr)?
            }
            BlackBox => return Ok(()),
            Forget => {
                self.values.pop();
                Value::scalar(0)
            }
            Abort
            | Breakpoint
            | RustcPeek
            | PtrMask
            | CatchUnwind
            | VtableSize
            | VtableAlign
            | SveTupleCreate2
            | SveTupleCreate3
            | SveTupleCreate4
            | SveTupleGet
            | SveTupleSet
            | SimdCarrylessMul
            | SimdReduceAddUnordered
            | SimdReduceMulUnordered
            | SimdExposeProvenance
            | SimdFsqrt
            | SimdFsin
            | SimdFcos
            | SimdFexp
            | SimdFexp2
            | SimdFlog10
            | SimdFlog2
            | SimdFlog
            | AtomicCompareExchange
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
            | AtomicSignalFence
            | VolatileCopyNonoverlapping
            | VolatileCopy
            | VolatileFill
            | VolatileLoad
            | VolatileStore
            | UnalignedVolatileLoad
            | UnalignedVolatileStore
            | FloatAddFast
            | FloatSubFast
            | FloatMulFast
            | FloatDivFast
            | FloatRemFast
            | FloatToIntUnchecked => {
                return Err(self.checker.error(
                    source,
                    "runtime-only intrinsic is not allowed during constant evaluation",
                ));
            }
            Unreachable => {
                self.runtime_fault = true;
                return Err(self.checker.error(
                    source,
                    "entered unreachable intrinsic during constant evaluation",
                ));
            }
            AssertInhabited | AssertZeroValid | AssertUninitializedValid => {
                let typed = &self.checker.typed;
                let Shape::Item(_, _, arguments, _) = typed.types.get(item) else {
                    unreachable!()
                };
                let [Argument::Type(ty)] = typed.types.arguments.get(arguments) else {
                    unreachable!()
                };
                let ty = ty.resolved_type()?;
                let work = self.memory_layout.get_or_insert_with(Box::default);
                if let Some(failure) = work.assertion_failure(
                    typed,
                    self.checker.graph,
                    ty,
                    operation
                        .type_assertion()
                        .ok_or(Missing("type assertion"))?,
                )? {
                    self.runtime_fault = true;
                    let name = super::super::attributes::describe_type(
                        self.checker.graph,
                        &typed.types,
                        ty,
                    );
                    return Err(self.checker.error(source, failure.message(&name)));
                }
                Value::scalar(0)
            }
            NeedsDrop => {
                let types = &self.checker.typed.types;
                let Shape::Item(_, _, arguments, _) = types.get(item) else {
                    unreachable!()
                };
                let [Argument::Type(ty)] = types.arguments.get(arguments) else {
                    unreachable!()
                };
                Value::scalar(types.storage_needs_drop(ty.resolved_type()?).into())
            }
            Offset
            | ArithOffset
            | SliceGetUnchecked
            | PtrOffsetFrom
            | PtrOffsetFromUnsigned
            | PtrGuaranteedCmp => {
                let result = self.const_scalar_pointer(item, operation, source);
                if result.is_err() {
                    self.runtime_fault = true;
                }
                result?
            }
            OffsetOf => {
                let field = pop_value(&mut self.values)?.bits() as u32;
                let variant = pop_value(&mut self.values)?.bits() as u32;
                let types = &self.checker.typed.types;
                let Shape::Item(_, _, arguments, _) = types.get(item) else {
                    unreachable!()
                };
                let [Argument::Type(owner)] = types.arguments.get(arguments) else {
                    unreachable!()
                };
                Value::scalar(
                    self.const_offset(
                        source,
                        owner.resolved_type()?,
                        &[OffsetStep { variant, field }],
                    )?
                    .into(),
                )
            }
            FieldOffset => {
                let typed = &self.checker.typed;
                let Shape::Item(_, _, arguments, _) = typed.types.get(item) else {
                    unreachable!()
                };
                let [Argument::Type(repr)] = typed.types.arguments.get(arguments) else {
                    unreachable!()
                };
                let field = typed
                    .implemented_field(self.checker.graph, repr.resolved_type()?)
                    .ok_or_else(|| {
                        self.checker.error(
                            source,
                            "field_offset requires a field of a sized unpacked structure or tuple",
                        )
                    })?;
                Value::scalar(self.const_offset(source, field.base, &[field.step])?.into())
            }
            operation
                if matches!(operation, RotateLeft | RotateRight)
                    || operation.int_bits().is_some()
                    || operation.int_arithmetic().is_some() =>
            {
                self.const_integer_intrinsic(item, source, operation)?
            }
            ThreeWayCompare => self.const_three_way_compare(item, source)?,
            SimdInsert | SimdInsertDyn | SimdExtract | SimdExtractDyn | SimdSplat => {
                self.const_simd_lane(item, source, operation)?
            }
            SimdAdd | SimdSub | SimdMul | SimdDiv | SimdRem | SimdShl | SimdShr | SimdFunnelShl
            | SimdFunnelShr | SimdAnd | SimdOr | SimdXor | SimdNeg | SimdFabs
            | SimdMinimumNumberNsz | SimdMaximumNumberNsz | SimdSaturatingAdd
            | SimdSaturatingSub | SimdBswap | SimdBitreverse | SimdCtlz | SimdCtpop | SimdCttz
            | SimdCeil | SimdFloor | SimdRound | SimdRoundTiesEven | SimdTrunc | SimdFma
            | SimdRelaxedFma => self.const_simd_arithmetic(
                item,
                source,
                operation
                    .simd_arithmetic()
                    .ok_or(Missing("SIMD arithmetic operation"))?,
            )?,
            SimdCast | SimdAs => self.const_simd_cast(item, source, operation == SimdCast)?,
            SimdEq | SimdNe | SimdLt | SimdLe | SimdGt | SimdGe => self.const_simd_compare(
                item,
                source,
                operation
                    .simd_comparison()
                    .ok_or(Missing("SIMD comparison operation"))?,
            )?,
            SimdShuffle => self.const_simd_shuffle(item, source)?,
            SimdGather | SimdScatter | SimdMaskedLoad | SimdMaskedStore => {
                self.const_simd_memory(item, source, operation)?
            }
            SimdReduceAddOrdered | SimdReduceMulOrdered | SimdReduceAll | SimdReduceAny
            | SimdReduceMin | SimdReduceMax | SimdReduceAnd | SimdReduceOr | SimdReduceXor => self
                .const_simd_reduce(
                    item,
                    source,
                    operation
                        .simd_reduction()
                        .ok_or(Missing("SIMD reduction operation"))?,
                )?,
            SimdBitmask | SimdSelect | SimdSelectBitmask => {
                self.const_simd_mask(item, source, operation)?
            }
            SimdArithOffset | SimdCastPtr | SimdWithExposedProvenance => {
                self.const_simd_pointer(item, source, operation)?
            }
            ColdPath
            | SelectUnpredictable
            | UbChecks
            | Assume
            | PrefetchReadData
            | PrefetchWriteData
            | PrefetchReadInstruction
            | PrefetchWriteInstruction => unreachable!(),
            _ => unreachable!("unknown constant source intrinsic"),
        };
        self.values.push(value);
        Ok(())
    }

    fn const_select(&mut self, item: TypeId, source: Site, origin: CallSite) -> Result<()> {
        let types = &self.checker.typed.types;
        let Shape::Item(_, signature, ..) = types.get(item) else {
            unreachable!()
        };
        let (tuple, callable, _) =
            super::super::instances::const_select_parameters(types, signature)
                .map_err(|message| self.checker.error(source, message))?;
        let Shape::Item(def, ..) = types.get(callable) else {
            unreachable!()
        };
        let Shape::Tuple(fields) = types.get(tuple) else {
            unreachable!()
        };
        let arity = types.lists.get(fields).len();
        if let CallSite::Local(site) = origin {
            self.require_const_api(site, def, None)?;
        }
        self.values.truncate(self.values.len() - 2);
        let data = pop_value(&mut self.values)?;
        for index in 0..arity {
            self.values.push(self.products.field(
                &self.checker.typed.aggregates,
                data,
                AggregateOp::TupleField(u32::try_from(index)?),
            ));
        }
        if self.checker.typed.imported_const_functions.contains(&def)
            || self
                .checker
                .typed
                .aggregates
                .constructors
                .contains_key(&def)
        {
            let arguments = self.values.split_off(self.values.len() - arity);
            let value =
                self.execute_imported_const(source, origin, callable, &arguments, &mut 16_000_000)?;
            self.values.push(value);
            Ok(())
        } else {
            let floor = self.tasks.len();
            self.invoke_const(Call::direct(def, callable, source), source)?;
            let value = self.evaluate_tasks_above(source, false, floor)?;
            self.values.push(value);
            Ok(())
        }
    }

    fn const_discriminant_value(&mut self, item: TypeId, source: Site) -> Result<Value> {
        let value = pop_value(&mut self.values)?;
        let types = &self.checker.typed.types;
        let Shape::Item(_, signature, ..) = types.get(item) else {
            unreachable!()
        };
        let Shape::Function { parameters, .. } = types.get(signature) else {
            unreachable!()
        };
        let Shape::Reference(_, _, ty) = types.get(types.lists.get(parameters)[0]) else {
            unreachable!()
        };
        if !matches!(types.get(ty), Shape::Aggregate(_, nominal, ..)
            if self.checker.typed.aggregates.nominals[nominal as usize].is_enum)
        {
            return Ok(Value::scalar(0));
        }
        let place = self.dereference_place(source, value)?;
        let value = self.pattern_place_value(place, source)?;
        let variant = match value {
            Value::Variant(variant) => variant,
            Value::Product(_) => self.products.variant(value),
            _ => {
                return Err(self
                    .checker
                    .error(source, "constant discriminant requires an initialized enum"));
            }
        };
        Ok(Value::scalar(self.constant_discriminant(variant, source)?))
    }

    pub(super) fn constant_discriminant(&mut self, variant: u32, source: Site) -> Result<u128> {
        let key = Key::Variant(variant);
        if let Some(value) = self.value(key) {
            return Ok(value.bits());
        }
        let floor = self.tasks.len();
        self.tasks.push(Task::Need(key));
        Ok(self.evaluate_tasks_above(source, true, floor)?.bits())
    }

    fn const_scalar_pointer(
        &mut self,
        item: TypeId,
        operation: SourceIntrinsic,
        source: Site,
    ) -> Result<Value> {
        let types = &self.checker.typed.types;
        let plan = super::super::layout::pointer::intrinsic(types, item, operation)
            .map_err(|message| self.checker.error(source, message))?;
        let operand = pop_value(&mut self.values)?;
        let pointer = pop_value(&mut self.values)?;
        if operation == SourceIntrinsic::PtrGuaranteedCmp {
            return self.const_pointer_comparison(source, (pointer, operand), plan.pointee);
        }
        if operation.pointer_difference() {
            return self.const_pointer_difference(
                source,
                (pointer, operand),
                plan.pointee,
                plan.unsigned,
            );
        }
        let operand = operand.bits() as u64;
        if operation == SourceIntrinsic::SliceGetUnchecked {
            let Shape::Item(_, signature, ..) = types.get(item) else {
                unreachable!()
            };
            let Shape::Function { result, .. } = types.get(signature) else {
                unreachable!()
            };
            return self.const_slice_element(source, pointer, operand, plan.pointee, result);
        }
        let stride = self.const_offset_stride(plan.pointee)?;
        if operation == SourceIntrinsic::ArithOffset {
            self.const_offset_pointer(source, pointer, plan.pointee, operand.wrapping_mul(stride))
        } else {
            let count = if plan.unsigned {
                i128::from(operand)
            } else {
                i128::from(operand as i64)
            };
            self.const_checked_offset(source, pointer, plan.pointee, (count, stride))
        }
    }

    fn const_simd_lane(
        &mut self,
        item: TypeId,
        source: Site,
        operation: SourceIntrinsic,
    ) -> Result<Value> {
        use super::super::layout::simd;
        use SourceIntrinsic::*;
        let typed = &self.checker.typed;
        let Shape::Item(_, signature, ..) = typed.types.get(item) else {
            unreachable!()
        };
        if let query::Access::Query(checker) | query::Access::Complete(checker) = &mut self.checker
        {
            checker.prepare_simd_signature(signature, source)?;
        }
        let typed = &self.checker.typed;
        let plan = simd::lane_intrinsic(&typed.types, &typed.aggregates, signature, operation)
            .map_err(|message| self.checker.error(source, message))?;
        if operation == SimdSplat {
            let scalar = pop_value(&mut self.values)?;
            let storage = self
                .products
                .storage(self.active.is_empty() && !self.retaining_promotion);
            let array = storage.repeat(scalar, u64::from(plan.count));
            return Ok(storage.pack(Some(plan.variant), std::iter::once(array)));
        }

        let insert = matches!(operation, SimdInsert | SimdInsertDyn);
        let replacement = insert.then(|| self.values.pop().unwrap());
        let index = pop_value(&mut self.values)?.bits() as u64;
        let vector = pop_value(&mut self.values)?;
        if index >= u64::from(plan.count) {
            self.runtime_fault = true;
            return Err(self
                .checker
                .error(source, "SIMD lane index is out of bounds"));
        }
        if let Value::Image(id) = vector {
            let offset = index as usize * plan.width as usize;
            return self.constant_image_lane(id, offset, plan.lane, replacement, source);
        }
        let array = self.products.element(vector, 0).ok_or_else(|| {
            self.checker
                .error(source, "constant SIMD vector has no lane storage")
        })?;
        let Some(replacement) = replacement else {
            let lane = self
                .products
                .element(array, index)
                .filter(|lane| *lane != Value::Unfilled)
                .ok_or_else(|| {
                    self.checker
                        .error(source, "constant SIMD lane is uninitialized")
                })?;
            return Ok(lane);
        };
        let Shape::Function { result, .. } = typed.types.get(signature) else {
            unreachable!()
        };
        let field = typed.aggregates.variants[plan.variant as usize]
            .fields
            .start;
        let array_type = typed.aggregates.field_type(result, field);
        let field_projection = StorageProjection::Field(result, AggregateOp::Field(field));
        let (vector, at) = self
            .products
            .writable_field(&typed.aggregates, vector, field_projection)
            .ok_or_else(|| {
                self.checker
                    .error(source, "constant SIMD update exceeds the storage limit")
            })?;
        let (array, lane) = self
            .products
            .writable_field(
                &typed.aggregates,
                array,
                StorageProjection::Index(array_type, index),
            )
            .ok_or_else(|| {
                self.checker
                    .error(source, "constant SIMD update exceeds the storage limit")
            })?;
        self.products.set_field(array, lane, replacement);
        self.products.set_field(vector, at, Value::Product(array));
        Ok(Value::Product(vector))
    }

    fn const_caller_location(&mut self, origin: CallSite) -> Value {
        let origin = self.caller_origin(origin);
        let values = self.caller_values.get_or_insert_with(Box::default);
        if let Some(&value) = values.get(&origin) {
            return value;
        }
        let typed = &self.checker.typed;
        let layout = typed.caller_layout.as_ref().unwrap();
        let (path, position) = origin.resolve(self.checker.graph, &typed.patterns.text);
        let length = path.len() as u64;
        let mut bytes = path.into_owned().into_bytes();
        bytes.push(0);
        let storage = self.products.storage(false);
        let Value::Reference(referent) = storage.text_literal(&bytes, Some(Primitive::Str.ty()))
        else {
            unreachable!()
        };
        let pointer = storage.pointer(ConstantPointer {
            address: PointerAddress::Referent(referent),
            metadata: length,
        });
        let filename = storage.pack(Some(layout.filename_variant), std::iter::once(pointer));
        let value = storage.pack(
            Some(layout.variant),
            [
                filename,
                Value::scalar(position.line.into()),
                Value::scalar(position.column.into()),
                Value::Variant(layout.phantom),
            ]
            .into_iter(),
        );
        let value = storage.owned_reference(layout.location, value);
        values.insert(origin, value);
        value
    }

    fn const_integer_intrinsic(
        &mut self,
        item: TypeId,
        source: Site,
        operation: SourceIntrinsic,
    ) -> Result<Value> {
        let types = &self.checker.typed.types;
        let Shape::Item(_, signature, ..) = types.get(item) else {
            unreachable!()
        };
        let Shape::Function { parameters, .. } = types.get(signature) else {
            unreachable!()
        };
        let inputs = types.lists.get(parameters);
        let Shape::Primitive(Primitive::Integer(integer)) = types.get(inputs[0]) else {
            return Err(self
                .checker
                .error(source, "integer intrinsic requires a primitive integer"));
        };
        let rhs = self
            .values
            .pop()
            .ok_or_else(|| {
                self.checker
                    .error(source, "missing integer intrinsic argument")
            })?
            .bits();
        if let Some(bits) = operation.int_bits() {
            let rhs = rhs & mask(integer);
            if rhs == 0 && operation.bit_count_requires_nonzero() {
                self.runtime_fault = true;
                return Err(self.checker.error(
                    source,
                    "zero argument to nonzero bit count during constant evaluation",
                ));
            }
            return Ok(Value::scalar(bits.evaluate(rhs, integer.width())));
        }
        let lhs = self
            .values
            .pop()
            .ok_or_else(|| {
                self.checker
                    .error(source, "missing integer intrinsic argument")
            })?
            .bits()
            & mask(integer);
        if matches!(
            operation,
            SourceIntrinsic::RotateLeft | SourceIntrinsic::RotateRight
        ) {
            let width = integer.width();
            let count = rhs & u128::from(width - 1);
            let reverse = count.wrapping_neg() & u128::from(width - 1);
            let (left, right) = if operation == SourceIntrinsic::RotateLeft {
                (count, reverse)
            } else {
                (reverse, count)
            };
            return Ok(Value::scalar((lhs << left | lhs >> right) & mask(integer)));
        }
        let (mode, operator) = operation.int_arithmetic().ok_or_else(|| {
            self.checker
                .error(source, "unknown integer intrinsic operation")
        })?;
        let Shape::Primitive(Primitive::Integer(right)) = types.get(inputs[1]) else {
            return Err(self
                .checker
                .error(source, "integer intrinsic requires a primitive integer"));
        };
        let rhs = rhs & mask(right);
        let value = match mode {
            IntArithmetic::Wrapping => wrapping_integer(operator, integer, lhs, rhs),
            IntArithmetic::Saturating => {
                saturating_integer(operator == BinaryOp::Add, integer, lhs, rhs)
            }
            IntArithmetic::Exact | IntArithmetic::Unchecked => {
                integer_binary(operator, integer, right, lhs, rhs, false)
                    .and_then(|value| {
                        if matches!(mode, IntArithmetic::Exact)
                            && integer_binary(BinaryOp::Rem, integer, right, lhs, rhs, false)? != 0
                        {
                            Err("exact division has a remainder")
                        } else {
                            Ok(value)
                        }
                    })
                    .map_err(|message| {
                        self.runtime_fault = true;
                        let diagnostic = match operator {
                            BinaryOp::Add => {
                                "unchecked addition overflows during constant evaluation"
                            }
                            BinaryOp::Sub => {
                                "unchecked subtraction overflows during constant evaluation"
                            }
                            BinaryOp::Mul => {
                                "unchecked multiplication overflows during constant evaluation"
                            }
                            _ => message,
                        };
                        self.checker.error(source, diagnostic)
                    })?
            }
            IntArithmetic::Overflowing => {
                let overflow = integer_binary(operator, integer, integer, lhs, rhs, false).is_err();
                let result = wrapping_integer(operator, integer, lhs, rhs);
                return Ok(self.metadata_product(
                    None,
                    [Value::scalar(result), Value::scalar(overflow.into())].into_iter(),
                ));
            }
        };
        Ok(Value::scalar(value))
    }

    fn const_three_way_compare(&mut self, item: TypeId, source: Site) -> Result<Value> {
        let types = &self.checker.typed.types;
        let Shape::Item(_, signature, ..) = types.get(item) else {
            unreachable!()
        };
        let Shape::Function {
            parameters, result, ..
        } = types.get(signature)
        else {
            unreachable!()
        };
        let (width, signed) = match types.get(types.lists.get(parameters)[0]) {
            Shape::Primitive(Primitive::Integer(integer)) => (integer.width(), integer.is_signed()),
            Shape::Primitive(Primitive::Char) => (32, false),
            _ => {
                return Err(self.checker.error(
                    source,
                    "three_way_compare requires a primitive integer or char",
                ));
            }
        };
        let mask = u128::MAX >> (128 - width);
        let sign = u128::from(signed) << (width - 1);
        let rhs = (pop_value(&mut self.values)?.bits() & mask) ^ sign;
        let lhs = (pop_value(&mut self.values)?.bits() & mask) ^ sign;
        let ordinal = (lhs.cmp(&rhs) as i8 + 1) as u32;
        Ok(Value::Variant(
            self.checker
                .typed
                .const_unit_variant(result, ordinal)
                .ok_or(Missing("constant unit variant"))?,
        ))
    }

    pub(in crate::names::types) fn const_offset(
        &mut self,
        source: Site,
        owner: TypeId,
        steps: &[OffsetStep],
    ) -> Result<u64> {
        self.prepare_offset(owner)?;
        self.offset_value(source, owner, steps)
    }

    pub(super) fn syntax_offset(&mut self, source: Site, ty: Site) -> Result<()> {
        let owner = self.specialized_constant_type(ty)?;
        self.prepare_offset(owner)?;
        let steps = &self
            .checker
            .typed
            .layout_offsets
            .as_ref()
            .ok_or(Missing("layout offsets"))?[&source];
        let value = self.offset_value(source, owner, steps)?;
        self.values.push(Value::scalar(value.into()));
        Ok(())
    }

    pub(super) fn prepare_offset(&mut self, owner: TypeId) -> Result<()> {
        if let query::Access::Query(checker) | query::Access::Complete(checker) = &mut self.checker
        {
            checker.prepare_storage_use(owner)?;
        }
        let typed = &self.checker.typed;
        let work = self.memory_layout.get_or_insert_with(Box::default);
        work.prepare_roots(typed, self.checker.graph, std::iter::once(owner))
    }

    pub(super) fn offset_value(
        &self,
        source: Site,
        owner: TypeId,
        steps: &[OffsetStep],
    ) -> Result<u64> {
        let typed = &self.checker.typed;
        self.memory_layout
            .as_ref()
            .ok_or(Missing("constant memory layout"))?
            .layouts
            .offset_path(&typed.types, &typed.aggregates, owner, steps)
            .ok_or_else(|| {
                self.checker
                    .error(source, "invalid field or variant in offset_of intrinsic")
            })
    }
}

pub(super) fn wrapping_integer(operator: BinaryOp, kind: IntType, lhs: u128, rhs: u128) -> u128 {
    let result = match operator {
        BinaryOp::Add => lhs.wrapping_add(rhs),
        BinaryOp::Sub => lhs.wrapping_sub(rhs),
        BinaryOp::Mul => lhs.wrapping_mul(rhs),
        _ => unreachable!(),
    };
    result & mask(kind)
}

pub(super) fn saturating_integer(add: bool, kind: IntType, lhs: u128, rhs: u128) -> u128 {
    let max = int_max(kind);
    if kind.is_signed() {
        let (lhs, rhs) = (extend(lhs, kind) as i128, extend(rhs, kind) as i128);
        let value = if add {
            lhs.saturating_add(rhs)
        } else {
            lhs.saturating_sub(rhs)
        };
        value.clamp(-(max as i128) - 1, max as i128) as u128 & mask(kind)
    } else if add {
        lhs.saturating_add(rhs).min(max)
    } else {
        lhs.saturating_sub(rhs)
    }
}

pub(super) fn const_float_math(
    operation: crate::names::source_bindings::FloatMath,
    kind: FloatType,
    first: u128,
    second: Option<u128>,
    third: Option<u128>,
) -> u128 {
    use crate::names::source_bindings::FloatMath::*;
    use crate::numeric::float::{IntegralRounding, fused_multiply_add, round_to_integral};
    if let Some(bits) = operation.bits() {
        return const_float_bits(bits, kind, first, second.unwrap());
    }
    let mode = match operation {
        Ceil => IntegralRounding::Ceil,
        Floor => IntegralRounding::Floor,
        Round => IntegralRounding::Away,
        RoundEven => IntegralRounding::Even,
        Trunc => IntegralRounding::Trunc,
        Fma => return fused_multiply_add(kind, first, second.unwrap(), third.unwrap()),
        _ => unreachable!("runtime-only math intrinsic"),
    };
    round_to_integral(kind, first, mode)
}

fn const_float_bits(operation: FloatBits, kind: FloatType, a: u128, b: u128) -> u128 {
    let encoding = crate::numeric::float::encoding(kind);
    let magnitude = encoding.sign - 1;
    match operation {
        FloatBits::Absolute => a & magnitude,
        FloatBits::CopySign => (a & magnitude) | (b & encoding.sign),
        FloatBits::Extremum {
            maximum,
            propagate_nan,
        } => {
            let a_nan = a & magnitude > encoding.infinity;
            let b_nan = b & magnitude > encoding.infinity;
            if propagate_nan && (a_nan || b_nan) {
                return (if a_nan { a } else { b }) | encoding.quiet;
            }
            if a_nan || b_nan {
                return if a_nan { b } else { a };
            }
            let key = |bits: u128| {
                if bits & encoding.sign == 0 {
                    bits | encoding.sign
                } else {
                    !bits & (magnitude | encoding.sign)
                }
            };
            let order = key(a).cmp(&key(b));
            let choose_left = if maximum {
                order.is_gt()
            } else {
                order.is_lt()
            };
            if choose_left { a } else { b }
        }
    }
}
