use super::{
    AggregateDeclarations, Checker, DefId, GenericKind, IntType, List, NonZeroU32, Primitive,
    Region, Shape, TypeId, UNIT, generics, instances, store,
};
use crate::names::metadata::WireResult;
use crate::names::source_bindings::SourceAtomic;
use crate::names::{
    Access,
    external::{AtomicOp, MemoryOp},
};
use crate::source::{Missing, output_index};

impl Checker<'_> {
    pub(super) fn check_atomic_intrinsic_signature(
        &self,
        formals: &[generics::ParameterDecl],
        inputs: List,
        result: TypeId,
        unsafe_: bool,
        operation: SourceAtomic,
    ) -> WireResult<()> {
        use AtomicOp::{
            CompareExchange, CompareExchangeWeak, FetchAdd, FetchAnd, FetchNand, FetchOr, FetchSub,
            FetchXor, Load, Store, Swap,
        };
        let type_count = operation.type_parameters();
        if !unsafe_ || formals.len() != type_count + operation.order_parameters() {
            return Err("incorrect source intrinsic parameters");
        }
        let (types, orders) = formals.split_at(type_count);
        let declared =
            |formal: &generics::ParameterDecl| self.typed.definitions[formal.def.index()];
        let order = declared(&orders[0]);
        if types
            .iter()
            .any(|formal| !matches!(formal.kind, GenericKind::Type))
            || order.is_none()
            || orders.iter().any(|formal| {
                !matches!(formal.kind, GenericKind::Const) || declared(formal) != order
            })
        {
            return Err("incorrect source intrinsic parameters");
        }
        let type_store = &self.typed.types;
        let inputs = type_store.lists.get(inputs);
        let pointer = |parameter, mutable| {
            matches!(type_store.get(parameter), Shape::Pointer(flag, target)
            if flag == mutable && Some(target) == types.first().and_then(declared))
        };
        let first = || declared(&types[0]);
        let valid = match (operation, inputs) {
            (SourceAtomic::Fence { .. }, []) => result == UNIT,
            (SourceAtomic::Memory(Load), [target]) => {
                pointer(*target, false) && Some(result) == first()
            }
            (SourceAtomic::Memory(Store), [target, value]) => {
                pointer(*target, true) && Some(*value) == first() && result == UNIT
            }
            (SourceAtomic::Memory(CompareExchange | CompareExchangeWeak), [target, old, new]) => {
                pointer(*target, true)
                    && Some(*old) == first()
                    && old == new
                    && matches!(type_store.get(result), Shape::Tuple(fields)
                        if type_store.lists.get(fields) == [*old, Primitive::Bool.ty()])
            }
            (SourceAtomic::Memory(Swap) | SourceAtomic::Extremum { .. }, [target, value]) => {
                pointer(*target, true) && Some(*value) == first() && result == *value
            }
            (
                SourceAtomic::Memory(
                    FetchAdd | FetchSub | FetchAnd | FetchNand | FetchOr | FetchXor,
                ),
                [target, value],
            ) => {
                pointer(*target, true)
                    && Some(*value) == declared(&types[1])
                    && Some(result) == first()
            }
            _ => false,
        };
        if valid {
            Ok(())
        } else {
            Err("incorrect source intrinsic signature")
        }
    }

    pub(in crate::names::types) fn reserve_library_result(
        &mut self,
    ) -> std::result::Result<(), Missing> {
        if self.flow.regions
            && let Some(&(result, source)) = self.graph.external_result.as_deref()
            && self.typed.definitions[result.definition.index()].is_none()
        {
            self.reserve_library_parameters(result.definition, &result.parameters, source)?;
            AggregateDeclarations::declare_result(self, result, source)?;
        }
        Ok(())
    }

    pub(in crate::names::types) fn reserve_memory_declarations(
        &mut self,
    ) -> std::result::Result<(), Missing> {
        if (self.for_lowir || self.listing.types)
            && let Some(ordering) = &self.graph.atomic_ordering
        {
            if self.typed.definitions[ordering.definition.index()].is_none() {
                if self.graph.atomic.is_some() {
                    self.reserve_library_result()?;
                }
                self.reserve_atomics()?;
            }
        } else if self.flow.regions {
            self.reserve_memory_operations(|_| true)?;
        }
        Ok(())
    }

    fn reserve_atomics(&mut self) -> std::result::Result<(), Missing> {
        let Some(ordering) = self.graph.atomic_ordering.as_deref() else {
            return Ok(());
        };
        let atomic = self.graph.atomic.as_deref();
        let u32_ = Primitive::Integer(IntType::U32).ty();
        let storage = if let Some(atomic) = atomic {
            self.typed.aggregates.atomic_nominal = Some(
                NonZeroU32::MIN
                    .checked_add(output_index(self.typed.aggregates.nominals.len())?)
                    .ok_or(Missing("representable aggregate handle"))?,
            );
            AggregateDeclarations::declare_library_record(
                self,
                atomic.storage,
                atomic.source,
                (super::super::aggregates::Repr::default(), false, false),
                List::EMPTY,
                [("value", u32_, Access::LIBRARY_PRIVATE)],
            )?;
            let storage = self.typed.definition_type(atomic.storage)?;
            self.atomic_callable(atomic.new, 0, &[u32_], storage);
            self.typed
                .templates
                .insert(atomic.new, instances::Template::new(std::iter::empty()));
            Some(storage)
        } else {
            None
        };
        let order = AggregateDeclarations::declare_fieldless_library_enum(
            self,
            ordering.definition,
            ordering.source,
            IntType::U8,
            ordering.variants,
            [0, 1, 2, 3, 4],
        )?;
        let Some((atomic, storage)) = atomic.zip(storage) else {
            self.reserve_memory_operations(|_| true)?;
            return Ok(());
        };
        self.reserve_memory_operations(MemoryOp::volatile)?;
        let region = Region::Bound { depth: 0, index: 0 };
        let receiver = self
            .typed
            .types
            .intern(Shape::Reference(false, region, storage));
        for (def, operation) in atomic.methods {
            if operation == AtomicOp::FetchMin {
                self.reserve_memory_operations(|op| {
                    matches!(op, MemoryOp::Read | MemoryOp::Write)
                })?;
            }
            let (parameters, result): (&[_], _) = match operation {
                AtomicOp::Load => (&[receiver, order], u32_),
                AtomicOp::Store => (&[receiver, u32_, order], UNIT),
                _ if operation.exchange() => {
                    let template = self.typed.definition_type(atomic.result)?;
                    let Shape::Aggregate(def, nominal, regions, _) = self.typed.types.get(template)
                    else {
                        return Err(Missing("expected library atomics type"));
                    };
                    let args = self
                        .typed
                        .types
                        .arguments
                        .intern(&[u32_.into(), u32_.into()]);
                    let result = self
                        .typed
                        .types
                        .intern(Shape::Aggregate(def, nominal, regions, args));
                    (&[receiver, u32_, u32_, order, order], result)
                }
                _ => (&[receiver, u32_, order], u32_),
            };
            self.atomic_callable(def, 1, parameters, result);
            let name = self.graph.def(def).name;
            self.inherent.methods.insert(def, atomic.storage);
            self.inherent
                .names
                .entry((atomic.storage, name))
                .or_default()
                .insert(def, Some(storage));
        }
        self.reserve_memory_operations(|op| {
            !op.volatile() && !matches!(op, MemoryOp::Read | MemoryOp::Write)
        })?;
        Ok(())
    }

    fn atomic_callable(&mut self, def: DefId, binders: u32, parameters: &[TypeId], result: TypeId) {
        let types = &mut self.typed.types;
        let parameters = types.lists.intern(parameters);
        let signature = types.intern(Shape::Function {
            binders,
            parameters,
            result,
            unsafe_: false,
            abi: store::Abi::Rust,
            variadic: false,
        });
        self.typed.definitions[def.index()] =
            Some(types.intern(Shape::Item(def, signature, List::EMPTY, List::EMPTY)));
    }
}
