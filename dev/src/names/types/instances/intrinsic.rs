use super::super::store::UNIT;
use super::{
    Argument, Checker, ConstArgument, DefId, List, NonZeroU32, Primitive, Result, Selection, Shape,
    Site, TypeId, TypedCrate, Types, ir, store, table_slot,
};
use crate::literal::number::IntType;
use crate::names::external::{AtomicOp, MemoryOp};
use crate::names::source_bindings::{IntBits, Role, SimdIntrinsic, SourceAtomic, SourceIntrinsic};

impl Checker<'_> {
    pub(super) fn prepare_box_write(&mut self, signature: TypeId, site: Site) -> Result<u32> {
        let Shape::Function { result, .. } = self.typed.types.get(signature) else {
            unreachable!()
        };
        let Shape::Aggregate(_, nominal, _, arguments) = self.typed.types.get(result) else {
            unreachable!()
        };
        let Argument::Type(storage) = self.typed.types.arguments.get(arguments)[0] else {
            unreachable!()
        };
        let storage = storage.resolved_type()?;
        self.prepare_application(result)?;
        let first_field = |typed: &TypedCrate, nominal| {
            typed
                .aggregates
                .variants(nominal)
                .first()?
                .fields
                .clone()
                .next()
        };
        let error = |checker: &Self| {
            checker.error(site, "owned box field must hold a pointer to its contents")
        };
        let field = first_field(&self.typed, nominal).ok_or_else(|| error(self))?;
        let mut ty = self.typed.aggregates.field_type(result, field);
        for _ in 0..128 {
            match self.typed.types.get(ty) {
                Shape::Pointer(_, pointee) if pointee == storage => return Ok(field),
                Shape::Pattern(base, _) => ty = base,
                Shape::Aggregate(_, nominal, _, _)
                    if self.typed.aggregates.nominals[nominal as usize]
                        .repr
                        .transparent =>
                {
                    self.prepare_application(ty)?;
                    let inner = first_field(&self.typed, nominal).ok_or_else(|| error(self))?;
                    ty = self.typed.aggregates.field_type(ty, inner);
                }
                _ => break,
            }
        }
        Err(error(self))
    }

    pub(super) fn check_runtime_scalar_intrinsic(
        &self,
        site: Site,
        signature: TypeId,
        operation: SourceIntrinsic,
    ) -> Result<()> {
        use SourceIntrinsic::{
            AggregateRawPtr, FieldOffset, FloatAbs, FloatToIntUnchecked, OffsetOf, RotateLeft,
            RotateRight, ThreeWayCompare, VaArg,
        };
        let types = &self.typed.types;
        let Shape::Function {
            parameters, result, ..
        } = types.get(signature)
        else {
            unreachable!()
        };
        let inputs = types.lists.get(parameters);
        let integer = |ty| matches!(types.get(ty), Shape::Primitive(Primitive::Integer(_)));
        let error = |message| self.error(site, message);
        if let Some(message) = operation.unavailable_backend() {
            return Err(error(message));
        }
        match operation {
            OffsetOf => return Err(error("offset_of intrinsic requires constant evaluation")),
            FieldOffset => {
                return Err(error("field_offset intrinsic requires constant evaluation"));
            }
            AggregateRawPtr => {
                self.typed
                    .raw_pointer_parts(self.graph, inputs[0], result, inputs[1])
                    .map_err(error)?;
            }
            ThreeWayCompare
                if !matches!(
                    types.get(inputs[0]),
                    Shape::Primitive(Primitive::Integer(_) | Primitive::Char)
                ) =>
            {
                return Err(error(
                    "three_way_compare requires a primitive integer or char",
                ));
            }
            VaArg
                if !matches!(
                    types.get(result),
                    Shape::Primitive(
                        Primitive::Integer(
                            IntType::I32
                                | IntType::U32
                                | IntType::I64
                                | IntType::U64
                                | IntType::Isize
                                | IntType::Usize
                        ) | Primitive::Float(crate::literal::number::FloatType::F64)
                    )
                ) && !matches!(types.get(result), Shape::Pointer(_, target) if types.thin_pointee(target)) =>
            {
                return Err(error("va_arg requires a promoted C scalar argument type"));
            }
            _ => {}
        }
        if (matches!(operation, RotateLeft | RotateRight)
            || operation.int_bits().is_some()
            || operation.int_arithmetic().is_some())
            && inputs.iter().any(|&ty| !integer(ty))
        {
            return Err(error("integer intrinsic requires a primitive integer"));
        }
        if operation.float_binary().is_some() || matches!(operation, FloatToIntUnchecked | FloatAbs)
        {
            if !matches!(types.get(inputs[0]), Shape::Primitive(Primitive::Float(_))) {
                return Err(error("floating intrinsic requires a primitive float"));
            }
            if operation == FloatToIntUnchecked && !integer(result) {
                return Err(error(
                    "unchecked float conversion requires a primitive integer result",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(in crate::names::types) enum IntrinsicOp {
    Memory(MemoryOp),
    Atomic(AtomicOp),
    SourceAtomic(AtomicInstance),
    TypeAssertion(SourceIntrinsic, Option<NonZeroU32>),
    NeedsDrop(bool),
    DropGlue(Option<ir::RecipeId>),
    AsyncDropStart(TypeId),
    AsyncDropPoll(Option<ir::RecipeId>),
    LayoutQuery(SourceIntrinsic, TypeId),
    Pointer(SourceIntrinsic, TypeId),
    Volatile(SourceIntrinsic, TypeId),
    Transmute,
    WriteBox(u32),
    IntegerBits(IntBits, u32),
    Pause,
    Xgetbv,
    X86(super::super::x86_intrinsics::Operation),
    Source(SourceIntrinsic),
    FloatExtremum(SourceIntrinsic),
    SimdLane(SimdIntrinsic, u16),
    SimdArithmetic(SimdIntrinsic, u16, TypeId),
    SimdReduction(SimdIntrinsic, u16, TypeId),
    SimdMask(SimdIntrinsic, u16, u8, u8),
    SimdPointer(SimdIntrinsic, u16, TypeId),
    SimdCast(SimdIntrinsic, u16, Primitive, Primitive),
    SimdCompare(SimdIntrinsic, u16, Primitive, Primitive),
    SimdShuffle {
        input: u16,
        output: u16,
        width: u8,
    },
    SimdMemory {
        operation: SimdIntrinsic,
        lanes: u16,
        width: u8,
        mask_width: u8,
    },
}

impl IntrinsicOp {
    pub(in crate::names::types) fn layout_root(self) -> Option<TypeId> {
        match self {
            Self::SimdPointer(op, _, ty) if op.source() == SourceIntrinsic::SimdArithOffset => {
                Some(ty)
            }
            Self::Pointer(op, ty) if op != SourceIntrinsic::PtrMask => Some(ty),
            Self::Volatile(_, ty) => Some(ty),
            Self::LayoutQuery(op, ty) if op != SourceIntrinsic::VariantCount => Some(ty),
            _ => None,
        }
    }

    pub(in crate::names::types) fn name(self) -> &'static str {
        match self {
            Self::Memory(op) => op.name(),
            Self::Atomic(op) => op.name(),
            Self::SourceAtomic(instance) => instance.intrinsic.name(),
            Self::TypeAssertion(operation, _)
            | Self::LayoutQuery(operation, _)
            | Self::Pointer(operation, _)
            | Self::Volatile(operation, _) => operation.name(),
            Self::NeedsDrop(_) => SourceIntrinsic::NeedsDrop.name(),
            Self::DropGlue(_) => "drop_glue",
            Self::AsyncDropStart(_) => "async_drop_in_place",
            Self::AsyncDropPoll(..) => "async_drop_poll",
            Self::Transmute => "transmute",
            Self::WriteBox(_) => SourceIntrinsic::WriteBoxViaMove.name(),
            Self::IntegerBits(bits, _) => match bits {
                IntBits::Population => "ctpop",
                IntBits::Reverse => "bitreverse",
                IntBits::SwapBytes => "bswap",
                IntBits::LeadingZeros => "ctlz",
                IntBits::TrailingZeros => "cttz",
            },
            Self::Pause => "pause",
            Self::Xgetbv => "xgetbv",
            Self::X86(operation) => operation.name(),
            Self::SimdShuffle { .. } => SourceIntrinsic::SimdShuffle.name(),
            Self::SimdMemory { operation, .. } => operation.source().name(),
            Self::Source(op) | Self::FloatExtremum(op) => op.name(),
            Self::SimdLane(op, _)
            | Self::SimdArithmetic(op, ..)
            | Self::SimdCast(op, ..)
            | Self::SimdCompare(op, ..)
            | Self::SimdReduction(op, ..)
            | Self::SimdMask(op, ..)
            | Self::SimdPointer(op, ..) => op.source().name(),
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::names::types) struct AtomicInstance {
    pub(in crate::names::types) integer: Option<IntType>,
    pub(in crate::names::types) intrinsic: SourceIntrinsic,
    pub(in crate::names::types) orders: [u8; 2],
}

#[derive(Clone, Copy)]
pub(in crate::names::types) struct Intrinsic {
    pub(in crate::names::types) operation: IntrinsicOp,
    pub(in crate::names::types) signature: TypeId,
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<Intrinsic>() == 12);

impl Selection {
    pub(super) fn select_target_intrinsic(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        def: DefId,
        item: TypeId,
        operation: IntrinsicOp,
    ) -> Result<()> {
        let types = &checker.typed.types;
        let Shape::Item(_, signature, ..) = types.get(item) else {
            unreachable!()
        };
        if let Some(&symbol) = self.intrinsic_symbols.get(&(def, signature)) {
            self.instances.symbols.insert(item, symbol);
            return Ok(());
        }
        let Shape::Function {
            parameters,
            result,
            abi,
            variadic,
            ..
        } = types.get(signature)
        else {
            unreachable!()
        };
        if matches!(operation, IntrinsicOp::X86(_)) {
            checker.prepare_simd_signature(signature, site)?;
        }
        let types = &checker.typed.types;
        let valid = !variadic
            && match operation {
                IntrinsicOp::IntegerBits(_, width) => {
                    let same_width = |ty| matches!(types.get(ty), Shape::Primitive(Primitive::Integer(int)) if int.width() == width);
                    (abi.uses_sysv() || abi == store::Abi::Unadjusted)
                        && matches!(types.lists.get(parameters), [ty] if same_width(*ty))
                        && same_width(result)
                }
                _ if abi != store::Abi::Unadjusted => false,
                IntrinsicOp::Pause => parameters == List::EMPTY && result == UNIT,
                IntrinsicOp::Xgetbv => {
                    types.lists.get(parameters) == [Primitive::Integer(IntType::U32).ty()]
                        && result == Primitive::Integer(IntType::I64).ty()
                }
                IntrinsicOp::X86(operation) => operation.instruction().matches(
                    &checker.typed,
                    types.lists.get(parameters),
                    result,
                ),
                _ => unreachable!(),
            };
        if !valid {
            let message = match operation {
                IntrinsicOp::IntegerBits(..) => {
                    "LLVM bit operation requires one integer input and result of the declared width"
                }
                IntrinsicOp::Pause => {
                    "x86 pause requires an unadjusted unit signature with no arguments"
                }
                IntrinsicOp::Xgetbv => {
                    "x86 xgetbv requires an unadjusted u32 argument and i64 result"
                }
                _ => "x86 intrinsic declaration has an incompatible unadjusted signature",
            };
            return Err(checker.error(site, message));
        }
        self.select_intrinsic(
            &mut checker.typed.types,
            def,
            item,
            Intrinsic {
                operation,
                signature,
            },
        );
        Ok(())
    }
}

pub(in crate::names::types) fn const_select_parameters(
    types: &Types,
    signature: TypeId,
) -> std::result::Result<(TypeId, TypeId, TypeId), &'static str> {
    let Shape::Function { parameters, .. } = types.get(signature) else {
        unreachable!()
    };
    let &[tuple, constant, runtime] = types.lists.get(parameters) else {
        unreachable!()
    };
    let Shape::Tuple(fields) = types.get(tuple) else {
        return Err("const_eval_select requires a tuple of arguments");
    };
    let arity = types.lists.get(fields).len();
    for item in [constant, runtime] {
        let Shape::Item(_, callback, ..) = types.get(item) else {
            return Err("const_eval_select requires function items");
        };
        if !matches!(types.get(callback), Shape::Function { parameters, abi: store::Abi::Rust, unsafe_: false, variadic: false, .. }
            if types.lists.get(parameters).len() == arity)
        {
            return Err("const_eval_select requires Rust callbacks matching the argument tuple");
        }
    }
    Ok((tuple, constant, runtime))
}

impl Intrinsic {
    // These selection keys occupy a band below callable adapters and closures.
    const FIRST_SYMBOL: usize = 1 << 29;

    pub(in crate::names::types) fn symbol(index: usize) -> DefId {
        DefId::new(Self::FIRST_SYMBOL + index)
    }

    pub(in crate::names::types) fn get(entries: &[Self], symbol: DefId) -> Option<Self> {
        entries.get(Self::ordinal(symbol)?).copied()
    }

    pub(in crate::names::types) fn ordinal(symbol: DefId) -> Option<usize> {
        symbol.index().checked_sub(Self::FIRST_SYMBOL)
    }
}

impl Selection {
    pub(super) fn select_fn_pointer_addr(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        def: DefId,
        item: TypeId,
    ) -> Result<()> {
        let types = &checker.typed.types;
        let Shape::Item(_, signature, ..) = types.get(item) else {
            unreachable!()
        };
        let Shape::Function {
            parameters, result, ..
        } = types.get(signature)
        else {
            unreachable!()
        };
        let [receiver] = types.lists.get(parameters) else {
            return Err(checker.error(site, "function pointer address requires one receiver"));
        };
        if !matches!(types.get(*receiver), Shape::Function { .. })
            || !matches!(types.get(result), Shape::Pointer(false, pointee) if pointee == UNIT)
        {
            return Err(checker.error(site, "function pointer address requires a function pointer and a raw unit pointer result"));
        }
        self.select_intrinsic(
            &mut checker.typed.types,
            def,
            item,
            Intrinsic {
                operation: IntrinsicOp::Transmute,
                signature,
            },
        );
        Ok(())
    }

    pub(super) fn select_drop_glue(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        def: DefId,
        item: TypeId,
    ) -> Result<()> {
        let types = &checker.typed.types;
        let Shape::Item(_, signature, ..) = types.get(item) else {
            unreachable!()
        };
        let Shape::Function {
            parameters,
            result,
            abi: store::Abi::Rust,
            unsafe_: true,
            ..
        } = types.get(signature)
        else {
            return Err(checker.error(site, "drop_glue requires an unsafe Rust function"));
        };
        let &[receiver] = types.lists.get(parameters) else {
            return Err(checker.error(site, "drop_glue requires one mutable reference"));
        };
        let Shape::Reference(true, _, target) = types.get(receiver) else {
            return Err(checker.error(site, "drop_glue requires one mutable reference"));
        };
        if result != UNIT {
            return Err(checker.error(site, "drop_glue must return unit"));
        }
        let recipe = self.callable_storage_recipe(checker, site, target, false)?;
        self.select_intrinsic(
            &mut checker.typed.types,
            def,
            item,
            Intrinsic {
                operation: IntrinsicOp::DropGlue(recipe),
                signature,
            },
        );
        Ok(())
    }

    pub(super) fn select_const_runtime(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        requester: Option<(DefId, DefId)>,
        signature: TypeId,
    ) -> Result<()> {
        let types = &checker.typed.types;
        let (_, constant, runtime) = const_select_parameters(types, signature)
            .map_err(|message| checker.error(site, message))?;
        let Shape::Item(constant, ..) = types.get(constant) else {
            unreachable!()
        };
        let Shape::Item(runtime_def, _, runtime_args, _) = types.get(runtime) else {
            unreachable!()
        };
        if !checker.const_facts.functions.contains_key(&constant)
            && !checker.typed.imported_const_functions.contains(&constant)
            && !checker
                .graph
                .source_intrinsic(constant)
                .is_some_and(SourceIntrinsic::const_callable)
            && !checker
                .typed
                .aggregates
                .constructors
                .contains_key(&constant)
        {
            return Err(checker.error(site, "const_eval_select requires a constant callback"));
        }
        self.select_callable(checker, site, requester, runtime, runtime_def, runtime_args)
    }

    pub(super) fn select_builtin_intrinsic(
        &mut self,
        checker: &mut Checker<'_>,
        def: DefId,
        item: TypeId,
    ) -> Result<bool> {
        let (operation, signature) = if let Some(operation) = checker.graph.memory_op(def) {
            let Shape::Item(_, signature, ..) = checker.typed.types.get(item) else {
                unreachable!()
            };
            (IntrinsicOp::Memory(operation), signature)
        } else if let Some(operation) = checker.graph.atomic_op(def) {
            let declared = checker.typed.definition_type(def)?;
            let Shape::Item(_, signature, ..) = checker.typed.types.get(declared) else {
                unreachable!()
            };
            (IntrinsicOp::Atomic(operation), signature)
        } else {
            return Ok(false);
        };
        self.select_intrinsic(
            &mut checker.typed.types,
            def,
            item,
            Intrinsic {
                operation,
                signature,
            },
        );
        Ok(true)
    }

    pub(super) fn select_intrinsic(
        &mut self,
        types: &mut Types,
        def: DefId,
        item: TypeId,
        intrinsic: Intrinsic,
    ) {
        // These operations depend on generic inputs that the signature can erase.
        let key = if matches!(
            intrinsic.operation,
            IntrinsicOp::SourceAtomic(_)
                | IntrinsicOp::TypeAssertion(..)
                | IntrinsicOp::NeedsDrop(_)
                | IntrinsicOp::LayoutQuery(..),
        ) {
            item
        } else if types.has_regions(intrinsic.signature) {
            self.regions.reset();
            self.regions
                .rewrite(types, intrinsic.signature, 0, &super::erase_free_region)
        } else {
            intrinsic.signature
        };
        let symbol = *self.intrinsic_symbols.entry((def, key)).or_insert_with(|| {
            let symbol = Intrinsic::symbol(self.instances.intrinsics.len());
            self.instances.intrinsics.push(intrinsic);
            symbol
        });
        self.instances.symbols.insert(item, symbol);
    }

    pub(super) fn select_type_query(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        def: DefId,
        item: TypeId,
        intrinsic: SourceIntrinsic,
    ) -> Result<()> {
        if let Some(&symbol) = self.intrinsic_symbols.get(&(def, item)) {
            self.instances.symbols.insert(item, symbol);
            return Ok(());
        }
        let Shape::Item(_, signature, arguments, _) = checker.typed.types.get(item) else {
            unreachable!()
        };
        let [Argument::Type(ty)] = checker.typed.types.arguments.get(arguments) else {
            unreachable!()
        };
        let ty = ty.resolved_type()?;
        if let Shape::Aggregate(.., arguments) = checker.typed.types.get(ty)
            && arguments != List::EMPTY
            && !checker.typed.aggregates.has_applied_fields(ty)
        {
            checker.prepare_application(ty)?;
        }
        let operation = if let Some(requirement) = intrinsic.type_assertion() {
            let work = if let Some(cleanups) = &mut self.cleanups {
                cleanups.layout_work()
            } else {
                self.instances
                    .cleanup_layout
                    .get_or_insert_with(Box::default)
            };
            let failure = work.assertion_failure(&checker.typed, checker.graph, ty, requirement)?;
            let text = if let Some(failure) = failure {
                self.demand_validity_panic(checker, site)?;
                let name = super::super::attributes::describe_type(
                    checker.graph,
                    &checker.typed.types,
                    ty,
                );
                let message = failure.message(&name);
                let text = checker.typed.patterns.text.intern(message.as_bytes());
                Some(table_slot(text)?)
            } else {
                None
            };
            IntrinsicOp::TypeAssertion(intrinsic, text)
        } else if intrinsic == SourceIntrinsic::NeedsDrop {
            Self::ensure_storage_drop_properties(checker, site, ty)?;
            IntrinsicOp::NeedsDrop(checker.typed.types.storage_needs_drop(ty))
        } else {
            IntrinsicOp::LayoutQuery(intrinsic, ty)
        };
        self.select_intrinsic(
            &mut checker.typed.types,
            def,
            item,
            Intrinsic {
                operation,
                signature,
            },
        );
        Ok(())
    }

    fn demand_validity_panic(&mut self, checker: &mut Checker<'_>, site: Site) -> Result<()> {
        if self.instances.validity_panic.is_some() {
            return Ok(());
        }
        let Some(def) = checker.graph.role(Role::PanicNounwind) else {
            return Ok(());
        };
        if checker.typed.definitions[def.index()].is_none() {
            checker.demand_imported_declaration(def, site)?;
        }
        let types = &checker.typed.types;
        let callable =
            checker.typed.definitions[def.index()].and_then(|item| match types.get(item) {
                Shape::Item(_, signature, ..) => Some((item, signature)),
                _ => None,
            });
        let (item, signature) = callable.filter(|&(_, signature)| {
            matches!(types.get(signature),
                Shape::Function { abi: store::Abi::Rust, variadic: false, binders: 0, parameters, result: store::NEVER, .. }
                if matches!(types.lists.get(parameters), [text] if
                    matches!(types.get(*text), Shape::Reference(false, store::Region::Static, target)
                        if target == Primitive::Str.ty())))
        }).ok_or_else(|| checker.error(site, "panic_nounwind requires a static string parameter and a never result"))?;
        self.select_callable(checker, site, None, item, def, List::EMPTY)?;
        let symbol = self.instances.symbols.get(&item).copied().unwrap_or(def);
        self.instances.validity_panic = Some((symbol, signature));
        Ok(())
    }

    pub(super) fn select_source_atomic(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        def: DefId,
        item: TypeId,
        intrinsic: SourceIntrinsic,
        atomic: SourceAtomic,
    ) -> Result<()> {
        if let Some(&symbol) = self.intrinsic_symbols.get(&(def, item)) {
            self.instances.symbols.insert(item, symbol);
            return Ok(());
        }
        let crate_data = &checker.typed;
        let types = &crate_data.types;
        let Shape::Item(_, signature, arguments, _) = types.get(item) else {
            unreachable!()
        };
        let (values, orderings) = types
            .arguments
            .get(arguments)
            .split_at(atomic.type_parameters());
        let value = match values {
            [Argument::Type(ty), ..] => ty.resolved_type()?,
            _ => UNIT,
        };
        let integer = match types.get(value) {
            Shape::Primitive(Primitive::Integer(kind)) => Some(kind),
            _ => None,
        };
        if !matches!(atomic, SourceAtomic::Fence { .. }) {
            let pointer =
                matches!(types.get(value), Shape::Pointer(_, target) if types.thin_pointee(target));
            if integer.is_none() && !pointer {
                return Err(checker.error(
                    site,
                    "atomic intrinsic requires an integer or thin raw pointer",
                ));
            }
            if let SourceAtomic::Extremum { signed, .. } = atomic
                && integer.is_none_or(|kind| kind.is_signed() != signed)
            {
                return Err(checker.error(
                    site,
                    "atomic min or max requires an integer with the designated signedness",
                ));
            }
            if let [_, Argument::Type(operand)] = values {
                let expected = if pointer {
                    Primitive::Integer(IntType::Usize).ty()
                } else {
                    value
                };
                if operand.concrete() != Some(expected) {
                    return Err(checker.error(
                        site,
                        "atomic update operand does not match the storage type",
                    ));
                }
            }
        }
        let mut orders = [0; 2];
        for (index, argument) in orderings.iter().enumerate() {
            let ordering = match *argument {
                Argument::Const(ConstArgument::Variant { ty, ordinal }) => crate_data
                    .const_unit_variant(ty, ordinal)
                    .and_then(|variant| {
                        usize::try_from(crate_data.aggregates.discriminant(variant)).ok()
                    }),
                _ => None,
            }
            .filter(|&ordering| ordering < AtomicOp::LOWIR_ORDER.len())
            .ok_or_else(|| checker.error(site, "atomic intrinsic requires a concrete ordering"))?;
            let valid = match atomic {
                SourceAtomic::Memory(operation) => operation.valid_order(ordering, index == 1),
                SourceAtomic::Fence { .. } => ordering != 0,
                SourceAtomic::Extremum { .. } => true,
            };
            if !valid {
                return Err(checker.error(site, "invalid ordering for atomic intrinsic"));
            }
            orders[index] = AtomicOp::LOWIR_ORDER[ordering];
        }
        let operation = IntrinsicOp::SourceAtomic(AtomicInstance {
            integer,
            intrinsic,
            orders,
        });
        self.select_intrinsic(
            &mut checker.typed.types,
            def,
            item,
            Intrinsic {
                operation,
                signature,
            },
        );
        Ok(())
    }
}
