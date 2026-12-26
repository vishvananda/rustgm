use super::super::caller::CallSite;
use super::super::layout::OffsetStep;
use super::control::Call;
use super::places::StorageProjection;
use super::{
    AggregateOp, BinaryOp, ConstantPointer, Evaluation, FloatType, IntType, Key, Missing,
    PointerAddress, Primitive, Result, Shape, Site, Task, TypeId, Value, float_binary, int_max,
    integer_binary, mask, pop_value, query, signed_value,
};
use crate::names::source_bindings::{FloatBits, IntArithmetic, SourceIntrinsic};
use crate::names::types::FactResult;
use crate::names::types::declarations::generics::Argument;

impl Evaluation<'_, '_> {
    pub(super) fn const_source_intrinsic(
        &mut self,
        item: TypeId,
        source: Site,
        operation: SourceIntrinsic,
        origin: CallSite,
    ) -> Result<()> {
        use SourceIntrinsic as Op;
        if let Some(message) = operation.unavailable_backend() {
            return Err(self.checker.error(source, message));
        }
        let value = match operation {
            Op::TypeIdentity
            | Op::TypeIdentityEq
            | Op::TypeIdentitySize
            | Op::TypeIdentityVariants
            | Op::TypeIdentityFields
            | Op::FieldActualIdentity
            | Op::TypeIdentityVtable
            | Op::TypeIdentityField => self.const_reflection(item, source, operation)?,
            Op::TypeInfo => self.const_type_info(item, source)?,
            Op::TypeName => self.const_type_name(item, source)?,
            Op::VaArg => {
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
                let third = if math.arity() == 3 {
                    Some(pop_value(&mut self.values)?.bits())
                } else {
                    None
                };
                let second = if math.arity() >= 2 {
                    Some(pop_value(&mut self.values)?.bits())
                } else {
                    None
                };
                let first = pop_value(&mut self.values)?.bits();
                Value::scalar(const_float_math(math, kind, first, second, third)?)
            }
            operation
                if let Some(operator) = operation.float_binary()
                    && !operation.float_unchecked() =>
            {
                let kind = self.float_intrinsic_result(item, source)?;
                let b = pop_value(&mut self.values)?.bits();
                let a = pop_value(&mut self.values)?.bits();
                Value::scalar(float_binary(operator, kind, a, b))
            }
            Op::FloatAbs => {
                let kind = self.float_intrinsic_result(item, source)?;
                Value::scalar(const_float_bits(
                    FloatBits::Absolute,
                    kind,
                    pop_value(&mut self.values)?.bits(),
                    0,
                ))
            }
            Op::Transmute | Op::TransmuteUnchecked => return self.const_transmute(item, source),
            Op::DiscriminantValue => self.const_discriminant_value(item, source)?,
            Op::RawEq | Op::CompareBytes => {
                self.compare_raw_bytes(source, item, operation == Op::RawEq)?
            }
            Op::ConstEvalSelect => return self.const_select(item, source, origin),
            Op::OverflowChecks => Value::scalar(1),
            Op::ConstAllocate => self.const_allocate(source)?,
            Op::ConstDeallocate => self.const_deallocate(source)?,
            Op::ConstMakeGlobal => self.const_make_global(source)?,
            Op::SizeOf | Op::AlignOf | Op::VariantCount => {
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
                    Op::SizeOf => self.transfer_layout(ty)?.size,
                    Op::AlignOf => u64::from(self.transfer_layout(ty)?.align()),
                    _ => typed.aggregates.variant_count(&typed.types, ty),
                };
                Value::scalar(value.into())
            }
            Op::SizeOfVal | Op::AlignOfVal => {
                self.const_value_layout(item, operation == Op::SizeOfVal, source)?
            }
            Op::CallerLocation => self.const_caller_location(origin)?,
            Op::PtrMetadata | Op::AggregateRawPtr => {
                self.const_pointer_parts(source, item, operation == Op::AggregateRawPtr)?
            }
            Op::BlackBox => return Ok(()),
            Op::Forget => {
                self.values.pop();
                Value::scalar(0)
            }
            Op::Abort
            | Op::Breakpoint
            | Op::RustcPeek
            | Op::PtrMask
            | Op::CatchUnwind
            | Op::VtableSize
            | Op::VtableAlign
            | Op::SveTupleCreate2
            | Op::SveTupleCreate3
            | Op::SveTupleCreate4
            | Op::SveTupleGet
            | Op::SveTupleSet
            | Op::SimdCarrylessMul
            | Op::SimdReduceAddUnordered
            | Op::SimdReduceMulUnordered
            | Op::SimdExposeProvenance
            | Op::SimdFsqrt
            | Op::SimdFsin
            | Op::SimdFcos
            | Op::SimdFexp
            | Op::SimdFexp2
            | Op::SimdFlog10
            | Op::SimdFlog2
            | Op::SimdFlog
            | Op::AtomicCompareExchange
            | Op::AtomicCompareExchangeWeak
            | Op::AtomicLoad
            | Op::AtomicStore
            | Op::AtomicSwap
            | Op::AtomicAdd
            | Op::AtomicSub
            | Op::AtomicAnd
            | Op::AtomicNand
            | Op::AtomicOr
            | Op::AtomicXor
            | Op::AtomicMax
            | Op::AtomicMin
            | Op::AtomicUnsignedMin
            | Op::AtomicUnsignedMax
            | Op::AtomicFence
            | Op::AtomicSignalFence
            | Op::VolatileCopyNonoverlapping
            | Op::VolatileCopy
            | Op::VolatileFill
            | Op::VolatileLoad
            | Op::VolatileStore
            | Op::UnalignedVolatileLoad
            | Op::UnalignedVolatileStore
            | Op::FloatAddFast
            | Op::FloatSubFast
            | Op::FloatMulFast
            | Op::FloatDivFast
            | Op::FloatRemFast
            | Op::FloatToIntUnchecked => {
                return Err(self.checker.error(
                    source,
                    "runtime-only intrinsic is not allowed during constant evaluation",
                ));
            }
            Op::Unreachable => {
                self.outcome.runtime_fault = true;
                return Err(self.checker.error(
                    source,
                    "entered unreachable intrinsic during constant evaluation",
                ));
            }
            Op::AssertInhabited | Op::AssertZeroValid | Op::AssertUninitializedValid => {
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
                    self.outcome.runtime_fault = true;
                    let name = super::super::attributes::describe_type(
                        self.checker.graph,
                        &typed.types,
                        ty,
                    );
                    return Err(self.checker.error(source, failure.message(&name)));
                }
                Value::scalar(0)
            }
            Op::NeedsDrop => {
                let types = &self.checker.typed.types;
                let Shape::Item(_, _, arguments, _) = types.get(item) else {
                    unreachable!()
                };
                let [Argument::Type(ty)] = types.arguments.get(arguments) else {
                    unreachable!()
                };
                Value::scalar(types.storage_needs_drop(ty.resolved_type()?).into())
            }
            Op::Offset
            | Op::ArithOffset
            | Op::SliceGetUnchecked
            | Op::PtrOffsetFrom
            | Op::PtrOffsetFromUnsigned
            | Op::PtrGuaranteedCmp => {
                let result = self.const_scalar_pointer(item, operation, source);
                if result.is_err() {
                    self.outcome.runtime_fault = true;
                }
                result?
            }
            Op::OffsetOf => {
                let field = u32::try_from(pop_value(&mut self.values)?.bits())?;
                let variant = u32::try_from(pop_value(&mut self.values)?.bits())?;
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
            Op::FieldOffset => {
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
                if matches!(operation, Op::RotateLeft | Op::RotateRight)
                    || operation.int_bits().is_some()
                    || operation.int_arithmetic().is_some() =>
            {
                self.const_integer_intrinsic(item, source, operation)?
            }
            Op::ThreeWayCompare => self.const_three_way_compare(item, source)?,
            Op::SimdInsert
            | Op::SimdInsertDyn
            | Op::SimdExtract
            | Op::SimdExtractDyn
            | Op::SimdSplat => self.const_simd_lane(item, source, operation)?,
            Op::SimdAdd
            | Op::SimdSub
            | Op::SimdMul
            | Op::SimdDiv
            | Op::SimdRem
            | Op::SimdShl
            | Op::SimdShr
            | Op::SimdFunnelShl
            | Op::SimdFunnelShr
            | Op::SimdAnd
            | Op::SimdOr
            | Op::SimdXor
            | Op::SimdNeg
            | Op::SimdFabs
            | Op::SimdMinimumNumberNsz
            | Op::SimdMaximumNumberNsz
            | Op::SimdSaturatingAdd
            | Op::SimdSaturatingSub
            | Op::SimdBswap
            | Op::SimdBitreverse
            | Op::SimdCtlz
            | Op::SimdCtpop
            | Op::SimdCttz
            | Op::SimdCeil
            | Op::SimdFloor
            | Op::SimdRound
            | Op::SimdRoundTiesEven
            | Op::SimdTrunc
            | Op::SimdFma
            | Op::SimdRelaxedFma => self.const_simd_arithmetic(
                item,
                source,
                operation
                    .simd_arithmetic()
                    .ok_or(Missing("SIMD arithmetic operation"))?,
            )?,
            Op::SimdCast | Op::SimdAs => {
                self.const_simd_cast(item, source, operation == Op::SimdCast)?
            }
            Op::SimdEq | Op::SimdNe | Op::SimdLt | Op::SimdLe | Op::SimdGt | Op::SimdGe => self
                .const_simd_compare(
                    item,
                    source,
                    operation
                        .simd_comparison()
                        .ok_or(Missing("SIMD comparison operation"))?,
                )?,
            Op::SimdShuffle => self.const_simd_shuffle(item, source)?,
            Op::SimdGather | Op::SimdScatter | Op::SimdMaskedLoad | Op::SimdMaskedStore => {
                self.const_simd_memory(item, source, operation)?
            }
            Op::SimdReduceAddOrdered
            | Op::SimdReduceMulOrdered
            | Op::SimdReduceAll
            | Op::SimdReduceAny
            | Op::SimdReduceMin
            | Op::SimdReduceMax
            | Op::SimdReduceAnd
            | Op::SimdReduceOr
            | Op::SimdReduceXor => self.const_simd_reduce(
                item,
                source,
                operation
                    .simd_reduction()
                    .ok_or(Missing("SIMD reduction operation"))?,
            )?,
            Op::SimdBitmask | Op::SimdSelect | Op::SimdSelectBitmask => {
                self.const_simd_mask(item, source, operation)?
            }
            Op::SimdArithOffset | Op::SimdCastPtr | Op::SimdWithExposedProvenance => {
                self.const_simd_pointer(item, source, operation)?
            }
            Op::ColdPath
            | Op::SelectUnpredictable
            | Op::UbChecks
            | Op::Assume
            | Op::PrefetchReadData
            | Op::PrefetchWriteData
            | Op::PrefetchReadInstruction
            | Op::PrefetchWriteInstruction => unreachable!(),
            _ => unreachable!("unknown constant source intrinsic"),
        };
        self.values.push(value);
        Ok(())
    }

    fn float_intrinsic_result(&self, item: TypeId, source: Site) -> Result<FloatType> {
        let types = &self.checker.typed.types;
        let Shape::Item(_, signature, ..) = types.get(item) else {
            return Err(Missing("floating intrinsic item").into());
        };
        let Shape::Function { result, .. } = types.get(signature) else {
            return Err(Missing("floating intrinsic signature").into());
        };
        let Shape::Primitive(Primitive::Float(kind)) = types.get(result) else {
            return Err(self
                .checker
                .error(source, "floating intrinsic requires a primitive float"));
        };
        Ok(kind)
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
            self.values.push(
                self.products
                    .field(
                        &self.checker.typed.aggregates,
                        data,
                        AggregateOp::TupleField(u32::try_from(index)?),
                    )
                    .ok_or(crate::source::Missing("constant tuple field"))?,
            );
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
            Value::Product(_) => self.products.variant(value).ok_or_else(|| {
                self.checker
                    .error(source, "constant discriminant requires an initialized enum")
            })?,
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
        let operand = u64::try_from(operand.bits())?;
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
                i128::from(i64::from_ne_bytes(operand.to_ne_bytes()))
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
        use SourceIntrinsic::{SimdInsert, SimdInsertDyn, SimdSplat};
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
        let replacement = insert.then(|| pop_value(&mut self.values)).transpose()?;
        let index = u64::try_from(pop_value(&mut self.values)?.bits())?;
        let vector = pop_value(&mut self.values)?;
        if index >= u64::from(plan.count) {
            self.outcome.runtime_fault = true;
            return Err(self
                .checker
                .error(source, "SIMD lane index is out of bounds"));
        }
        if let Value::Image(id) = vector {
            let offset = usize::try_from(index)? * plan.width as usize;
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

    fn const_caller_location(&mut self, origin: CallSite) -> FactResult<Value> {
        let origin = self.caller_origin(origin);
        let values = self.caller_values.get_or_insert_with(Box::default);
        if let Some(&value) = values.get(&origin) {
            return Ok(value);
        }
        let typed = &self.checker.typed;
        let layout = typed
            .caller_layout
            .as_ref()
            .ok_or(Missing("caller location layout"))?;
        let (path, position) = origin.resolve(self.checker.graph, &typed.patterns.text)?;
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
        Ok(value)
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
                self.outcome.runtime_fault = true;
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
                        self.outcome.runtime_fault = true;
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
        let ordinal = match lhs.cmp(&rhs) {
            std::cmp::Ordering::Less => 0,
            std::cmp::Ordering::Equal => 1,
            std::cmp::Ordering::Greater => 2,
        };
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
        let max = signed_value(max, kind);
        let (lhs, rhs) = (signed_value(lhs, kind), signed_value(rhs, kind));
        let value = if add {
            lhs.saturating_add(rhs)
        } else {
            lhs.saturating_sub(rhs)
        };
        u128::from_ne_bytes(value.clamp(!max, max).to_ne_bytes()) & mask(kind)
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
) -> FactResult<u128> {
    use crate::names::source_bindings::FloatMath::{Ceil, Floor, Fma, Round, RoundEven, Trunc};
    use crate::numeric::float::{IntegralRounding, fused_multiply_add, round_to_integral};
    if let Some(bits) = operation.bits() {
        return Ok(const_float_bits(
            bits,
            kind,
            first,
            second.ok_or(Missing("second floating-point operand"))?,
        ));
    }
    let mode = match operation {
        Ceil => IntegralRounding::Ceil,
        Floor => IntegralRounding::Floor,
        Round => IntegralRounding::Away,
        RoundEven => IntegralRounding::Even,
        Trunc => IntegralRounding::Trunc,
        Fma => {
            return Ok(fused_multiply_add(
                kind,
                first,
                second.ok_or(Missing("second floating-point operand"))?,
                third.ok_or(Missing("third floating-point operand"))?,
            ));
        }
        _ => unreachable!("runtime-only math intrinsic"),
    };
    Ok(round_to_integral(kind, first, mode))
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
