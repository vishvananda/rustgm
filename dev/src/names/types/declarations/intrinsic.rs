mod headers;
use super::{
    Abi, Checker, DefId, FileId, GenericKind, Graph, IntType, List, Missing, Primitive, Result,
    Shape, Site, TypeId, UNIT, generics, regions, store,
};
use crate::fasthash::HashSet;
use crate::names::metadata::WireResult;
use crate::names::source_bindings::{IntArithmetic, Role, SourceIntrinsic};
use crate::names::{Kind, ScopeFlags};
use crate::syntax::configuration::NameAttribute;

impl Checker<'_> {
    fn boxed_uninit_signature(&self, boxed: TypeId, input: TypeId) -> bool {
        let types = &self.typed.types;
        let Shape::Aggregate(owner, _, _, arguments) = types.get(boxed) else {
            return false;
        };
        // The standalone type view also admits the one-parameter Box
        // declaration. In an executable graph the second argument must be Global.
        let storage = match types.arguments.get(arguments) {
            [generics::Argument::Type(storage)] if self.graph.source_options.inspection.types => storage,
            [generics::Argument::Type(storage), generics::Argument::Type(allocator)]
                if allocator.concrete().is_some_and(|allocator| matches!(types.get(allocator),
                    Shape::Aggregate(def, ..) if Some(def) == self.graph.role(Role::GlobalAllocatorType))) => storage,
            _ => return false,
        };
        Some(owner) == self.graph.role(Role::OwnedBox)
            && storage.concrete().is_some_and(|storage| matches!(types.get(storage),
                Shape::Aggregate(def, _, _, args) if Some(def) == self.graph.role(Role::MaybeUninit)
                    && matches!(types.arguments.get(args), [generics::Argument::Type(arg)] if arg.concrete() == Some(input))))
    }

    pub(super) fn validate_source_intrinsic(
        &self,
        def: DefId,
        source: Site,
        signature: TypeId,
        operation: SourceIntrinsic,
        (constant, body): (bool, bool),
    ) -> Result<()> {
        // The source sysroot declares this without a body. A source provider
        // may also supply a placeholder, which both execution paths override.
        let valid_body = operation == SourceIntrinsic::ConstEvalSelect
            || body == (operation.overrides_body() || !operation.direct());
        let valid_form = constant == operation.declaration_const() && valid_body;
        if operation.transmute() {
            return self.validate_transmute_declaration(def, source, signature, constant && !body);
        }
        if !(valid_form
            || self.graph.source_options.inspection.headers
                && operation.direct()
                && body
                && constant == operation.declaration_const())
        {
            return Err(self.error(source, "incorrect source intrinsic declaration form"));
        }
        self.check_intrinsic_signature(def, signature, operation)
            .and_then(|()| {
                if operation == SourceIntrinsic::ThreeWayCompare {
                    // Its nominal fields and discriminants are completed after checking headers.
                    Ok(())
                } else {
                    self.check_intrinsic_enum(def, signature, operation)
                }
            })
            .map_err(|message| self.error(source, message))
    }

    pub(in crate::names::types) fn check_intrinsic_signature(
        &self,
        def: DefId,
        signature: TypeId,
        operation: SourceIntrinsic,
    ) -> WireResult<()> {
        use SourceIntrinsic as Op;
        let types = &self.typed.types;
        let Shape::Function {
            binders,
            parameters,
            result,
            unsafe_,
            abi: Abi::Rust,
            variadic: false,
        } = types.get(signature)
        else {
            return Err("incorrect source intrinsic signature");
        };
        let formals = &self.generics.parameters[self.generics.range(def)];
        if matches!(operation, Op::VaArg | Op::VaCopy | Op::VaEnd) {
            return self.check_variadic_intrinsic(
                operation,
                (binders, unsafe_),
                formals,
                (types.lists.get(parameters), result),
            );
        }
        let expected_binders = match operation {
            Op::DiscriminantValue => 1,
            Op::RawEq => 2,
            _ => 0,
        };
        if binders != expected_binders {
            return Err("incorrect source intrinsic lifetime binders");
        }
        if let Some((math, width)) = operation.float_math() {
            use crate::names::source_bindings::FloatMath;
            let float = Primitive::Float(width).ty();
            let inputs = types.lists.get(parameters);
            let valid = formals.is_empty()
                && !unsafe_
                && result == float
                && inputs.len() == math.arity()
                && inputs.iter().enumerate().all(|(index, &ty)| {
                    ty == if math == FloatMath::PowI && index == 1 {
                        Primitive::Integer(IntType::I32).ty()
                    } else {
                        float
                    }
                });
            return if valid {
                Ok(())
            } else {
                Err("incorrect scalar floating intrinsic signature")
            };
        }
        if let Some(operation) = operation.atomic() {
            return self
                .check_atomic_intrinsic_signature(formals, parameters, result, unsafe_, operation);
        }
        let type_count = operation.type_parameters();
        let integer_index =
            matches!(operation, Op::SveTupleGet | Op::SveTupleSet) || operation.prefetch();
        let simd_arithmetic = operation.simd_arithmetic();
        let simd_reduction = operation.simd_reduction();
        let masked = operation.simd_masked_memory();
        if formals.len() != type_count + usize::from(integer_index || masked)
            || formals[..type_count]
                .iter()
                .any(|parameter| !matches!(parameter.kind, GenericKind::Type))
            || integer_index
                && (!matches!(formals[type_count].kind, GenericKind::Const)
                    || self.typed.definitions[formals[type_count].def.index()]
                        != Some(Primitive::Integer(IntType::I32).ty()))
            || unsafe_
                != (matches!(
                    operation,
                    Op::Transmute
                        | Op::TransmuteUnchecked
                        | Op::SimdShuffle
                        | Op::Assume
                        | Op::Unreachable
                        | Op::Offset
                        | Op::ArithOffset
                        | Op::SliceGetUnchecked
                        | Op::DisjointBitOr
                        | Op::UncheckedFunnelShl
                        | Op::UncheckedFunnelShr
                        | Op::CatchUnwind
                        | Op::PtrOffsetFrom
                        | Op::PtrOffsetFromUnsigned
                        | Op::RawEq
                        | Op::CompareBytes
                        | Op::ConstAllocate
                        | Op::ConstDeallocate
                        | Op::ConstMakeGlobal
                        | Op::VtableSize
                        | Op::VtableAlign
                        | Op::SizeOfVal
                        | Op::AlignOfVal
                ) || matches!(
                    operation.int_arithmetic(),
                    Some((IntArithmetic::Exact | IntArithmetic::Unchecked, _))
                ) || operation.scalable_vector()
                    || operation.simd_lane()
                    || operation.simd_conversion()
                    || operation.simd_memory()
                    || operation.simd_comparison().is_some()
                    || simd_arithmetic.is_some()
                    || simd_reduction.is_some()
                    || operation.simd_mask()
                    || operation.simd_pointer()
                    || operation.volatile_memory()
                    || operation.memory().is_some()
                    || operation.float_unchecked()
                    || operation.bit_count_requires_nonzero())
        {
            return Err("incorrect source intrinsic parameters");
        }
        if masked && !matches!(formals[type_count].kind, GenericKind::Const) {
            return Err("incorrect SIMD alignment const parameter type");
        }
        let inputs = types.lists.get(parameters);
        if operation == Op::ConstEvalSelect {
            return self.check_const_selector(def, formals, inputs, result);
        }
        let first = formals
            .first()
            .and_then(|p| self.typed.definitions[p.def.index()]);
        let second = formals
            .get(1)
            .and_then(|p| self.typed.definitions[p.def.index()]);
        let third = formals
            .get(2)
            .and_then(|p| self.typed.definitions[p.def.index()]);
        if matches!(operation, Op::Autodiff | Op::Offload | Op::ReturnAddress) {
            let parameter_type = |index: usize| {
                let formal = formals
                    .get(index)
                    .ok_or("missing target intrinsic parameter")?;
                self.typed
                    .definition_type(formal.def)
                    .map_err(|missing| missing.0)
            };
            let u32_ty = Primitive::Integer(IntType::U32).ty();
            let dimensions = |ty| {
                matches!(types.get(ty), Shape::Array(element, length)
                if element == u32_ty && store::array_length(length) == 3)
            };
            let valid = match (operation, inputs) {
                (Op::Autodiff, [target, derivative, arguments]) => {
                    [*target, *derivative, *arguments, result]
                        == [
                            parameter_type(0)?,
                            parameter_type(1)?,
                            parameter_type(2)?,
                            parameter_type(3)?,
                        ]
                }
                (Op::Offload, [kernel, workgroups, threads, cache, arguments]) => {
                    [*kernel, *arguments, result]
                        == [parameter_type(0)?, parameter_type(1)?, parameter_type(2)?]
                        && dimensions(*workgroups)
                        && dimensions(*threads)
                        && *cache == u32_ty
                }
                (Op::ReturnAddress, []) => {
                    matches!(types.get(result), Shape::Pointer(false, store::UNIT))
                }
                _ => false,
            };
            return if valid {
                Ok(())
            } else {
                Err("incorrect target intrinsic signature")
            };
        }
        if operation == Op::TypeName {
            return if !formals[0].sized
                && inputs.is_empty()
                && matches!(types.get(result), Shape::Reference(false, store::Region::Static, target) if target == Primitive::Str.ty())
            {
                Ok(())
            } else {
                Err("incorrect type name intrinsic signature")
            };
        }
        if matches!(
            operation,
            Op::TypeIdentity
                | Op::TypeIdentityEq
                | Op::TypeIdentitySize
                | Op::TypeIdentityVariants
                | Op::TypeIdentityFields
                | Op::FieldActualIdentity
                | Op::TypeIdentityVtable
                | Op::TypeIdentityField
                | Op::TypeInfo
        ) {
            let valid = self.type_identity_signature(operation, inputs, result)
                && (operation != Op::TypeIdentity || !formals[0].sized);
            return if valid {
                Ok(())
            } else {
                Err("incorrect type reflection intrinsic signature")
            };
        }
        let boolean = Primitive::Bool.ty();
        let u32_ty = Primitive::Integer(IntType::U32).ty();
        let u8_ty = Primitive::Integer(IntType::U8).ty();
        let usize_ty = Primitive::Integer(IntType::Usize).ty();
        let isize_ty = Primitive::Integer(IntType::Isize).ty();
        let pointer_to_first = |ty, mutable| {
            matches!(types.get(ty), Shape::Pointer(flag, target)
            if flag == mutable && Some(target) == first)
        };
        let byte_pointer = |ty, mutable| {
            matches!(types.get(ty), Shape::Pointer(flag, target)
            if flag == mutable && target == u8_ty)
        };
        if let Some(operation) = simd_arithmetic {
            return if inputs.len() == operation.arity()
                && Some(result) == first
                && inputs.iter().all(|&input| input == result)
            {
                Ok(())
            } else {
                Err("incorrect source intrinsic signature")
            };
        }
        let valid = match (operation, inputs) {
            (Op::FloatToIntUnchecked, [value]) => Some(*value) == first && Some(result) == second,
            (Op::FloatAbs, [value]) => Some(*value) == first && result == *value,
            (operation, [a, b]) if operation.float_binary().is_some() => Some(*a) == first && a == b && *a == result,
            (Op::Transmute | Op::TransmuteUnchecked, [input]) => Some(*input) == first && Some(result) == second,
            (Op::WriteBoxViaMove, [boxed, input]) => result == *boxed && Some(*input) == first
                && self.boxed_uninit_signature(*boxed, *input),
            (Op::OffsetOf, [variant, field]) => *variant == u32_ty && *field == u32_ty && result == usize_ty,
            (Op::FieldOffset, []) => result == usize_ty && formals[0].sized && self.graph.role(Role::Field).is_some(),
            (Op::PtrMetadata, [pointer]) => matches!(types.get(*pointer), Shape::Pointer(false, target_type)
                if Some(target_type) == first && Some(result) == second
                    && self.check_pointer_metadata_contract(def, target_type, result)),
            (Op::AggregateRawPtr, [data, metadata]) => Some(result) == first && Some(*data) == second && Some(*metadata) == third,
            (Op::Abort | Op::Unreachable, []) => result == store::NEVER,
            (Op::CallerLocation, []) => self.caller_location_type(result).is_some(),
            (Op::ColdPath | Op::Breakpoint, []) => result == UNIT,
            (Op::OverflowChecks | Op::UbChecks, []) => result == boolean,
            (Op::SizeOf | Op::AlignOf | Op::VariantCount, []) => result == usize_ty && formals[0].sized,
            (Op::SizeOfVal | Op::AlignOfVal, [ptr]) => result == usize_ty && !formals[0].sized && pointer_to_first(*ptr, false),
            (Op::VtableSize | Op::VtableAlign, [table]) => result == usize_ty
                && matches!(types.get(*table), Shape::Pointer(false, target) if target == UNIT),
            (Op::ConstAllocate, [size, align]) => *size == usize_ty && *align == usize_ty && byte_pointer(result, true),
            (Op::ConstDeallocate, [ptr, size, align]) => byte_pointer(*ptr, true) && *size == usize_ty && *align == usize_ty && result == UNIT,
            (Op::ConstMakeGlobal, [ptr]) => byte_pointer(*ptr, true) && byte_pointer(result, false),
            (Op::ContractCheckRequires, [cond]) => Some(*cond) == first && result == UNIT,
            (Op::ContractCheckEnsures, [cond, value]) => Some(*value) == second && result == *value
                && matches!(types.get(*cond), Shape::Aggregate(owner, _, _, args)
                    if Some(owner) == self.graph.role(Role::Option)
                        && matches!(types.arguments.get(args), [generics::Argument::Type(arg)] if arg.concrete() == first)),
            (Op::AssertInhabited | Op::AssertZeroValid | Op::AssertUninitializedValid, []) => result == UNIT && formals[0].sized,
            (Op::NeedsDrop, []) => result == boolean && !formals[0].sized,
            (Op::DiscriminantValue, [reference]) => matches!(types.get(*reference), Shape::Reference(false, _, ty)
                if Some(ty) == first && matches!(types.get(result), Shape::Projection(member, subject, List::EMPTY, List::EMPTY)
                    if subject == ty && Some(member) == self.graph.role(Role::Discriminant))),
            (Op::CatchUnwind, [run, data, catch]) => pointer_to_first(*data, true) && result == boolean
                && self.catch_unwind_callbacks((*run, *catch), *data),
            (Op::Offset, [pointer, delta]) => Some(*pointer) == first && Some(*delta) == second && result == *pointer,
            (Op::ArithOffset | Op::PtrMask, [pointer, operand]) => matches!(types.get(*pointer),
                Shape::Pointer(false, target_type) if Some(target_type) == first)
                && *operand == if operation == Op::ArithOffset { isize_ty } else { usize_ty }
                && result == *pointer,
            (Op::SliceGetUnchecked, [slice, index]) => Some(*slice) == second && *index == usize_ty && Some(result) == first,
            (Op::PtrOffsetFrom | Op::PtrOffsetFromUnsigned | Op::PtrGuaranteedCmp, [pointer, base]) =>
                pointer_to_first(*pointer, false) && pointer == base && result == match operation {
                    Op::PtrOffsetFrom => isize_ty,
                    Op::PtrOffsetFromUnsigned => usize_ty,
                    _ => u8_ty,
                },
            (Op::RawEq, [a, b]) => result == boolean && [a, b].into_iter().all(|&ty| {
                matches!(types.get(ty), Shape::Reference(false, _, target) if Some(target) == first)
            }),
            (Op::CompareBytes, [a, b, count]) => a == b && matches!(types.get(*a), Shape::Pointer(false, byte) if byte == u8_ty)
                && *count == usize_ty && result == Primitive::Integer(IntType::I32).ty(),
            (Op::IsValStaticallyKnown, [input]) => Some(*input) == first && result == boolean,
            (Op::ReadViaCopy | Op::VolatileLoad | Op::UnalignedVolatileLoad, [source]) =>
                pointer_to_first(*source, false) && Some(result) == first,
            (Op::TypedSwapNonoverlapping, [left, right]) =>
                left == right && pointer_to_first(*left, true) && result == UNIT,
            (Op::WriteViaMove | Op::NontemporalStore | Op::VolatileStore | Op::UnalignedVolatileStore, [target, value]) =>
                pointer_to_first(*target, true) && Some(*value) == first && result == UNIT,
            (Op::Copy | Op::CopyNonoverlapping, [source, target, count]) =>
                pointer_to_first(*source, false) && pointer_to_first(*target, true) && *count == usize_ty && result == UNIT,
            (Op::VolatileCopyNonoverlapping | Op::VolatileCopy, [target, source, count]) =>
                pointer_to_first(*target, true) && pointer_to_first(*source, false) && *count == usize_ty && result == UNIT,
            (Op::WriteBytes | Op::VolatileFill, [target, value, count]) =>
                pointer_to_first(*target, true) && *value == u8_ty && *count == usize_ty && result == UNIT,
            (Op::Assume, [condition]) => *condition == boolean && result == UNIT,
            (Op::Forget, [input]) => Some(*input) == first && result == UNIT,
            (Op::PrefetchReadData | Op::PrefetchWriteData | Op::PrefetchReadInstruction | Op::PrefetchWriteInstruction, [pointer]) =>
                matches!(types.get(*pointer), Shape::Pointer(false, target) if Some(target) == first) && result == UNIT,
            (operation, [input]) if let Some(bits) = operation.int_bits() =>
                Some(*input) == first && result == if bits.returns_count() { u32_ty } else { *input },
            (Op::ThreeWayCompare, [a, b]) => Some(*a) == first && a == b
                && matches!(types.get(result), Shape::Aggregate(owner, ..) if Some(owner) == self.graph.role(Role::OrderingEnum)),
            (Op::BlackBox | Op::RustcPeek, [input]) => Some(*input) == first && result == *input,
            (Op::DisjointBitOr | Op::CarrylessMul, [a, b]) => Some(*a) == first && a == b && result == *a,
            (Op::CarryingMulAdd, [a, b, c, d]) => Some(*a) == first && a == b && a == c && a == d
                && match types.get(result) {
                    Shape::Tuple(fields) => matches!(types.lists.get(fields), [low, high] if Some(*low) == second && high == a),
                    _ => false,
                },
            (Op::RotateLeft | Op::RotateRight, [a, shift]) => Some(*a) == first && *shift == u32_ty && result == *a,
            (Op::UncheckedFunnelShl | Op::UncheckedFunnelShr, [a, b, shift]) =>
                Some(*a) == first && a == b && *shift == u32_ty && result == *a,
            (operation, [a, b]) if let Some((mode, operator)) = operation.int_arithmetic() => Some(*a) == first
                && if matches!(operator, crate::syntax::BinaryOp::Shl | crate::syntax::BinaryOp::Shr) {
                    Some(*b) == second && result == *a
                } else if matches!(mode, IntArithmetic::Overflowing) {
                    a == b && matches!(types.get(result), Shape::Tuple(fields) if types.lists.get(fields) == [*a, boolean])
                } else { a == b && result == *a },
            (Op::SelectUnpredictable, [condition, yes, no]) =>
                *condition == boolean && Some(*yes) == first && yes == no && result == *yes,
            (Op::SveTupleCreate2, [a, b]) => Some(*a) == first && a == b && Some(result) == second,
            (Op::SveTupleCreate3, [a, b, c]) => Some(*a) == first && a == b && a == c && Some(result) == second,
            (Op::SveTupleCreate4, [a, b, c, d]) => Some(*a) == first && a == b && a == c && a == d && Some(result) == second,
            (Op::SveTupleGet, [tuple]) => Some(*tuple) == first && Some(result) == second,
            (Op::SveTupleSet, [tuple, vector]) => Some(*tuple) == first && Some(*vector) == second && result == *tuple,
            (Op::SimdInsert | Op::SimdInsertDyn, [vector, index, lane]) =>
                Some(*vector) == first && *index == u32_ty && Some(*lane) == second && result == *vector,
            (Op::SimdExtract | Op::SimdExtractDyn, [vector, index]) =>
                Some(*vector) == first && *index == u32_ty && Some(result) == second,
            (Op::SimdSplat, [lane]) => Some(*lane) == second && Some(result) == first,
            (Op::SimdCast | Op::SimdAs | Op::SimdCastPtr | Op::SimdExposeProvenance | Op::SimdWithExposedProvenance, [input]) => Some(*input) == first && Some(result) == second,
            (Op::SimdEq | Op::SimdNe | Op::SimdLt | Op::SimdLe | Op::SimdGt | Op::SimdGe, [a, b]) =>
                a == b && Some(*a) == first && Some(result) == second,
            (Op::SimdShuffle, [a, b, index]) => a == b && Some(*a) == first && Some(*index) == second && Some(result) == third,
            (Op::SimdGather | Op::SimdScatter | Op::SimdMaskedLoad | Op::SimdMaskedStore, [a, pointer, b]) =>
                Some(*a) == first && Some(*pointer) == second && Some(*b) == third
                    && result == if operation.simd_writes() { UNIT } else if masked { *b } else { *a },
            (Op::SimdReduceAddOrdered | Op::SimdReduceMulOrdered, [vector, initial]) =>
                Some(*vector) == first && Some(*initial) == second && *initial == result,
            (Op::SimdReduceAddUnordered | Op::SimdReduceMulUnordered | Op::SimdReduceMin | Op::SimdReduceMax
                | Op::SimdReduceAnd | Op::SimdReduceOr | Op::SimdReduceXor | Op::SimdBitmask, [vector]) => Some(*vector) == first && Some(result) == second,
            (Op::SimdReduceAll | Op::SimdReduceAny, [vector]) => Some(*vector) == first && result == boolean,
            (Op::SimdSelect | Op::SimdSelectBitmask, [mask, yes, no]) =>
                Some(*mask) == first && Some(*yes) == second && *yes == *no && *yes == result,
            (Op::SimdArithOffset, [ptr, offset]) => Some(*ptr) == first && Some(*offset) == second && *ptr == result,
            _ => false,
        };
        if valid {
            Ok(())
        } else {
            Err("incorrect source intrinsic signature")
        }
    }

    fn type_identity_signature(
        &self,
        operation: SourceIntrinsic,
        inputs: &[TypeId],
        result: TypeId,
    ) -> bool {
        use SourceIntrinsic::{
            FieldActualIdentity, TypeIdentity, TypeIdentityEq, TypeIdentityField,
            TypeIdentityFields, TypeIdentitySize, TypeIdentityVariants, TypeIdentityVtable,
            TypeInfo,
        };
        let types = &self.typed.types;
        let identity = |ty| matches!(types.get(ty), Shape::Aggregate(def, ..) if self.graph.role(Role::TypeId) == Some(def));
        let usize_ty = Primitive::Integer(IntType::Usize).ty();
        let option = |ty| match types.get(ty) {
            Shape::Aggregate(owner, _, _, args) if self.graph.role(Role::Option) == Some(owner) => {
                match types.arguments.get(args) {
                    [generics::Argument::Type(arg)] => arg.concrete(),
                    _ => None,
                }
            }
            _ => None,
        };
        match (operation, inputs) {
            (TypeIdentity, []) => identity(result),
            (TypeInfo, [id]) => identity(*id)
                && matches!(types.get(result), Shape::Aggregate(owner, ..) if self.graph.role(Role::Type) == Some(owner)),
            (TypeIdentityEq, [a, b]) => identity(*a) && a == b && result == Primitive::Bool.ty(),
            (TypeIdentityVariants, [id]) => identity(*id) && result == usize_ty,
            (TypeIdentityFields, [id, index]) => identity(*id) && *index == usize_ty && result == usize_ty,
            (TypeIdentityField, [id, variant, field]) => identity(*id) && *id == result && *variant == usize_ty && *field == usize_ty,
            (FieldActualIdentity, [id]) => identity(*id) && *id == result,
            (TypeIdentitySize, [id]) => identity(*id) && option(result) == Some(usize_ty),
            (TypeIdentityVtable, [id, trait_id]) => identity(*id) && id == trait_id && option(result).is_some_and(|ty|
                matches!(types.get(ty), Shape::Aggregate(owner, _, _, args)
                    if self.graph.role(Role::DynMetadata) == Some(owner)
                    && matches!(types.arguments.get(args), [generics::Argument::Type(arg)]
                        if arg.concrete().is_some_and(|ptr| types.get(ptr) == Shape::Pointer(false, UNIT))))),
            _ => false,
        }
    }

    fn catch_unwind_callbacks(&self, (run, catch): (TypeId, TypeId), data: TypeId) -> bool {
        let types = &self.typed.types;
        let arguments = |ty| match types.get(ty) {
            Shape::Function {
                binders: 0,
                parameters,
                result: UNIT,
                unsafe_: true,
                abi: Abi::Rust,
                variadic: false,
            } => Some(types.lists.get(parameters)),
            _ => None,
        };
        arguments(run) == Some(&[data][..])
            && matches!(arguments(catch), Some([context, exception]) if *context == data &&
                matches!(types.get(*exception), Shape::Pointer(true, ty) if ty == Primitive::Integer(IntType::U8).ty()))
    }

    fn check_variadic_intrinsic(
        &self,
        operation: SourceIntrinsic,
        (binders, unsafe_): (u32, bool),
        formals: &[generics::ParameterDecl],
        (inputs, result): (&[TypeId], TypeId),
    ) -> WireResult<()> {
        use SourceIntrinsic::{VaArg, VaCopy, VaEnd};
        let error = "incorrect variadic intrinsic signature";
        let types = &self.typed.types;
        let [input] = inputs else {
            return Err(error);
        };
        let Shape::Reference(mutable, store::Region::Bound { depth: 0, .. }, cursor) =
            types.get(*input)
        else {
            return Err(error);
        };
        let Shape::Aggregate(owner, _, regions, args) = types.get(cursor) else {
            return Err(error);
        };
        if self.graph.role(Role::VaList) != Some(owner)
            || args != List::EMPTY
            || types.region_lists.get(regions).len() != 1
            || binders != 2
            || mutable != (operation != VaCopy)
            || unsafe_ != mutable
        {
            return Err(error);
        }
        let valid = match operation {
            VaArg => matches!(formals, [formal] if matches!(formal.kind, GenericKind::Type)
                && self.typed.definitions[formal.def.index()] == Some(result)),
            VaCopy => result == cursor,
            VaEnd => result == UNIT,
            _ => unreachable!(),
        };
        if valid { Ok(()) } else { Err(error) }
    }

    pub(in crate::names::types) fn check_intrinsic_enum(
        &self,
        def: DefId,
        signature: TypeId,
        operation: SourceIntrinsic,
    ) -> WireResult<()> {
        if operation == SourceIntrinsic::ThreeWayCompare {
            let Shape::Function { result, .. } = self.typed.types.get(signature) else {
                unreachable!()
            };
            return self.check_ordering_enum(result);
        }
        let (count, error) = if operation.simd_masked_memory() {
            (3, "incorrect SIMD alignment const parameter type")
        } else if operation.atomic().is_some() {
            (5, "incorrect atomic ordering const parameter type")
        } else {
            return Ok(());
        };
        self.generics.parameters[self.generics.range(def)]
            .last()
            .and_then(|parameter| self.typed.definitions[parameter.def.index()])
            .filter(|&ty| self.typed.is_ordinal_enum(ty, count))
            .ok_or(error)?;
        Ok(())
    }

    fn check_ordering_enum(&self, result: TypeId) -> WireResult<()> {
        let Shape::Aggregate(_, nominal, ..) = self.typed.types.get(result) else {
            unreachable!()
        };
        let aggregates = &self.typed.aggregates;
        let nominal = &aggregates.nominals[nominal as usize];
        if nominal.is_enum
            && nominal.variants_info.fieldless
            && nominal.repr.integer == Some(IntType::I8)
            && nominal.variants.len() == 3
            && nominal.discriminants.discr_start.is_some()
            && nominal
                .variants
                .clone()
                .zip([u8::MAX, 0, 1])
                .all(|(variant, tag)| aggregates.discriminant(variant).to_le_bytes()[0] == tag)
        {
            Ok(())
        } else {
            Err("three_way_compare requires Ordering with i8 discriminants -1, 0, and 1")
        }
    }

    pub(in crate::names::types) fn complete_ordering_intrinsic(&self) -> Result<()> {
        let Some(owner) = self.graph.role(Role::OrderingEnum) else {
            return Ok(());
        };
        let Some(result) = self.typed.definitions[owner.index()] else {
            return Ok(());
        };
        if self
            .graph
            .source_intrinsics
            .iter()
            .any(|&(_, operation)| operation == SourceIntrinsic::ThreeWayCompare)
        {
            let Shape::Aggregate(_, nominal, ..) = self.typed.types.get(result) else {
                unreachable!()
            };
            let source = self.typed.aggregates.nominals[nominal as usize].source;
            self.check_ordering_enum(result)
                .map_err(|message| self.error(source, message))?;
        }
        Ok(())
    }

    fn check_const_selector(
        &self,
        def: DefId,
        formals: &[generics::ParameterDecl],
        inputs: &[TypeId],
        result: TypeId,
    ) -> WireResult<()> {
        use crate::syntax::BoundConst;
        use regions::Predicate;
        let &[tuple, constant, runtime] = inputs else {
            return Err("incorrect source intrinsic signature");
        };
        if formals.iter().any(|formal| !formal.sized) {
            return Err("source const_eval_select has a foreign or unsized parameter slot");
        }
        if formals
            .iter()
            .zip([tuple, constant, runtime, result])
            .any(|(formal, ty)| self.typed.definitions[formal.def.index()] != Some(ty))
        {
            return Err("incorrect source intrinsic signature");
        }
        let callbacks = [constant, runtime];
        let missing =
            "source selector requires ARG:Tuple and exact ordinary/const FnOnce Output equalities";
        let unsupported = "source selector has an unsupported defining constraint";
        let tuple_trait = self.graph.role(Role::Tuple).ok_or(missing)?;
        let call = self.graph.role(Role::FnOnce).ok_or(missing)?;
        let output = self.graph.role(Role::FnOnceOutput).ok_or(missing)?;
        let contract = self.typed.contracts.signatures.get(&def).ok_or(missing)?;
        let types = &self.typed.types;
        let tuple_argument = |args| {
            matches!(types.arguments.get(args),
            [generics::Argument::Type(ty)] if ty.concrete() == Some(tuple))
        };
        let mut tuple_bound = false;
        let mut callable_bounds = [false; 2];
        let mut equalities = [false; 2];
        for &(_, predicate) in &contract.predicates {
            match predicate {
                Predicate::Trait(goal)
                    if goal.definition == tuple_trait
                        && goal.subject == tuple
                        && goal.arguments == List::EMPTY
                        && goal.lifetimes == List::EMPTY =>
                {
                    tuple_bound = true;
                }
                Predicate::Trait(goal)
                    if goal.definition == call
                        && goal.lifetimes == List::EMPTY
                        && tuple_argument(goal.arguments) =>
                {
                    let index = callbacks
                        .iter()
                        .position(|ty| *ty == goal.subject)
                        .ok_or(unsupported)?;
                    let expected = [BoundConst::Always, BoundConst::None][index];
                    let mut qualifiers = self
                        .typed
                        .const_callable_bounds(def)
                        .filter_map(|(bound, qualifier)| (bound == goal).then_some(qualifier));
                    if qualifiers.next().unwrap_or(BoundConst::None) != expected
                        || qualifiers.next().is_some()
                    {
                        return Err(unsupported);
                    }
                    callable_bounds[index] = true;
                }
                Predicate::ProjectionEq(left, right) if right == result => {
                    let Shape::Projection(member, subject, List::EMPTY, args) = types.get(left)
                    else {
                        return Err(unsupported);
                    };
                    if member != output || !tuple_argument(args) {
                        return Err(unsupported);
                    }
                    let index = callbacks
                        .iter()
                        .position(|ty| *ty == subject)
                        .ok_or(unsupported)?;
                    equalities[index] = true;
                }
                _ => return Err(unsupported),
            }
        }
        if tuple_bound && callable_bounds == [true; 2] && equalities == [true; 2] {
            Ok(())
        } else {
            Err(missing)
        }
    }

    fn check_pointer_metadata_contract(&self, def: DefId, pointee: TypeId, result: TypeId) -> bool {
        use regions::Predicate;
        let Some(trait_def) = self.graph.role(Role::Pointee) else {
            return false;
        };
        let Some(member) = self.graph.role(Role::Metadata) else {
            return false;
        };
        let types = &self.typed.types;
        if types.sized(pointee) || !types.sized(result) {
            return false;
        }
        let Some(contract) = self.typed.contracts.signatures.get(&def) else {
            return false;
        };
        let mut owner = false;
        let mut equation = false;
        for &(_, predicate) in &contract.predicates {
            match predicate {
                Predicate::Trait(goal) => {
                    owner |= goal.definition == trait_def
                        && goal.subject == pointee
                        && goal.arguments == List::EMPTY
                        && goal.lifetimes == List::EMPTY;
                }
                Predicate::ProjectionEq(left, right) if right == result => {
                    equation |= matches!(
                        types.get(left), Shape::Projection(def, subject, List::EMPTY, List::EMPTY)
                            if def == member && subject == pointee
                                && types.projection_header(def).is_some_and(|(owner, _)| owner == trait_def)
                    );
                }
                _ => {}
            }
        }
        owner && equation
    }
}

impl Graph {
    pub(in crate::names::types) fn resolve_source_intrinsics(
        &mut self,
        source_core: bool,
    ) -> Result<()> {
        let mut marked = HashSet::default();
        for (index, file) in self.modules.files.iter().enumerate() {
            for &(owner, attribute) in &file.configuration.name_attributes {
                if matches!(attribute, NameAttribute::SourceIntrinsic)
                    && file.configuration.is_active(owner)
                    && let Some(node) = file.unwrap(owner)
                {
                    marked.insert(Site {
                        file: FileId::new(index),
                        node,
                    });
                }
            }
        }
        if marked.is_empty() {
            return Ok(());
        }
        let root = &self.modules.files[0];
        let root_node = root
            .expansion
            .as_ref()
            .ok_or(Missing("macro expansion state"))?
            .root;
        let (mut no_core, mut rustc_attrs, mut intrinsics) = (false, false, false);
        for &(owner, attribute) in &root.configuration.name_attributes {
            if owner == root_node && root.configuration.is_active(owner) {
                match attribute {
                    NameAttribute::NoCore => no_core = true,
                    NameAttribute::CrateFeatures {
                        rustc_attrs: attrs,
                        intrinsics: feature,
                        ..
                    } => {
                        rustc_attrs |= attrs;
                        intrinsics |= feature;
                    }
                    _ => {}
                }
            }
        }
        let mut operations = [0; SourceIntrinsic::CLAIM_WORDS];
        let mut headers = HashSet::default();
        for (index, definition) in self.definitions.iter().enumerate() {
            let Some(site) = definition.site.filter(|site| marked.contains(site)) else {
                continue;
            };
            let name = self.names.get(definition.name);
            // Earlier constant inspection exposes only the original transmute binding.
            if !self.has_source_sysroot() && name != "transmute" {
                continue;
            }
            if self.source_options.inspection.headers && !headers.insert(definition.name) {
                return Err(self.type_diagnostic(site, "duplicate source intrinsic binding"));
            }
            // Inspection of a declaration has no execution authority. Its
            // abstract signature can intentionally omit the implementation
            // details required by the real sysroot (e.g. AtomicOrdering).
            if self.source_options.inspection.headers
                && source_core
                && no_core
                && rustc_attrs
                && intrinsics
                && definition.kind == Kind::Function
                && !self
                    .scope(definition.scope)
                    .flags
                    .has(ScopeFlags::ASSOCIATED)
                && matches!(
                    self.item_kind_at(site),
                    Some(crate::syntax::items::ItemKind::Function { body: None, .. })
                )
                && headers::profile(name).is_some()
            {
                self.intrinsic_headers.push(DefId::new(index));
                continue;
            }
            let operation = SourceIntrinsic::named(name)
                .ok_or_else(|| self.type_diagnostic(site, "unsupported source intrinsic"))?;
            let alloc_intrinsic = operation == SourceIntrinsic::WriteBoxViaMove
                && self.source_client()
                && self
                    .role(Role::OwnedBox)
                    .is_some_and(|owner| self.def(owner).site.is_some());
            if !source_core && !alloc_intrinsic {
                return Err(self.project_type_diagnostic(
                    FileId::new(0),
                    0,
                    "compiler bindings require an explicit source-core provider",
                ));
            }
            if source_core && !no_core {
                return Err(self.project_type_diagnostic(
                    FileId::new(0),
                    0,
                    "source-core provider requires no_core",
                ));
            }
            if !rustc_attrs || !intrinsics {
                return Err(self
                    .type_diagnostic(site, "intrinsic binding requires explicit source features"));
            }
            let def = DefId::new(index);
            if definition.kind != Kind::Function
                || self
                    .scope(definition.scope)
                    .flags
                    .has(ScopeFlags::ASSOCIATED)
                || operation
                    .binding_role()
                    .is_some_and(|role| self.role(role) != Some(def))
            {
                return Err(self.type_diagnostic(site, "invalid owner of source intrinsic"));
            }
            if !operation.claim(&mut operations) {
                return Err(self.type_diagnostic(site, "duplicate source intrinsic binding"));
            }
            self.source_intrinsics.push((def, operation));
        }
        Ok(())
    }
}
