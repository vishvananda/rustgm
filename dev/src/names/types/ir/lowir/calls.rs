use super::super::CallOperands;
use super::callable_abi::AggregateAbi;
use super::{
    Body, Builder, Callee, Intrinsic, IntrinsicOp, Lower, Memory, Operand, Shape, Symbol, Ty,
    TypeId, ValueId, immediates, model,
};
use super::{Missing, Result};
use crate::names::source_bindings::SourceIntrinsic;

pub(super) enum IntrinsicCall {
    Ordinary,
    Lowered(Option<Operand>),
}

impl Lower<'_> {
    pub(super) fn lower_call(
        &mut self,
        body: &Body,
        (id, source, result_ty): (ValueId, super::super::NodeId, TypeId),
        (signature, call_target, args): (TypeId, ValueId, CallOperands),
        build: &mut Builder,
    ) -> Result<Option<Operand>> {
        let model = &self.source.model;
        let value_type = |input| model.value(body, input).ty;
        let ty = self.ty(result_ty);
        let Shape::Function {
            parameters,
            abi,
            variadic,
            ..
        } = self.source.types.get(signature)
        else {
            return Err(Missing("call signature").into());
        };
        let expanded_parameter = self.expanded_rust_call_parameter(signature);
        let unsized_parameters = !self.source.types.function_io_sized(signature);
        let fixed_arity = self.source.types.lists.get(parameters).len();
        let c_abi = abi.uses_sysv();
        let callee_type = value_type(call_target);
        let operand_type = self.source.types.callable_leaf(callee_type);
        if let Shape::Item(method, ..) = self.source.types.get(operand_type)
            && self.source.async_call_methods.contains(&Some(method))
            && self.lower_async_closure_method(body, (id, result_ty), args, build)?
        {
            return Ok(None);
        }
        let captured = self.source.types.captured_callable(operand_type);
        let adapter = model
            .imported_call_targets
            .as_ref()
            .and_then(|targets| targets.get(&(body.values.first() + id.index())).copied())
            .or_else(|| {
                // A dereference call can share the invocation's source site.
                // Its function item already identifies the direct callee.
                if matches!(self.source.types.get(operand_type), Shape::Item(..)) {
                    return None;
                }
                self.source
                    .call_adapter_in(body.def, body.source.child(source))
            });
        // Only bypass a direct constructor item. Reification still demands
        // its callable body, and calls through a pointer keep the Rust ABI.
        let inputs = model.call_operands(args);
        if self.program.hosted()
            && adapter.is_none()
            && !c_abi
            && !variadic
            && !unsized_parameters
            && let Shape::Item(def, ..) = self.source.types.get(callee_type)
            && let Shape::Aggregate(_, owner, ..) = self.source.types.get(result_ty)
            && let Some(&(_, variant)) = self.source.aggregates.constructors.get(&def)
            && self.source.aggregates.variants[variant as usize].owner == owner
            && self.source.aggregates.variants[variant as usize]
                .fields
                .len()
                == inputs.len()
        {
            self.construct_variant(body, id, variant, inputs, build)?;
            return Ok(None);
        }
        let target = adapter.or_else(|| self.source.callable_in(body.def, operand_type));
        let intrinsic = target.and_then(|def| Intrinsic::get(&self.source.intrinsics, def));
        if let Some(intrinsic) = intrinsic
            && let IntrinsicCall::Lowered(result) =
                self.lower_intrinsic_call(body, (id, source, result_ty), (intrinsic, args), build)?
        {
            return Ok(result);
        }
        let tracked = target.is_some_and(|def| {
            self.source
                .tracks_caller(self.exact_aliases.get(&def).copied().unwrap_or(def))
        });
        let signature = self.call_signature(signature, tracked)?;
        let abi = self.program.signatures[signature.index()].result;
        let foreign_wide = self.program.signatures[signature.index()].foreign_wide_float;
        let caller = tracked
            .then(|| self.caller_operand(body, source, id, build))
            .transpose()?;
        let call_target = self.resolve_callee(
            body,
            id,
            (call_target, callee_type),
            (target, intrinsic, signature),
            build,
        )?;
        let result = self.object_layout(result_ty);
        let has_tail = variadic && inputs.len() > fixed_arity;
        if !unsized_parameters
            && !foreign_wide
            && !has_tail
            && !captured
            && result.is_none()
            && self.objects.is_empty()
            && expanded_parameter.is_none()
        {
            let args = inputs
                .iter()
                .filter_map(|id| self.values[id.index()])
                .chain(caller);
            return Ok(build.call(call_target, signature, ty.0, args));
        }
        self.call_args.clear();
        let slot = if let Some(layout) = result {
            let destination = if !c_abi && abi == Ty::Void && target.is_some() {
                self.result_place(body, id, layout, build)
            } else {
                None
            };
            let (slot, offset) = destination.unwrap_or_else(|| {
                let slot = build.object(layout.size, layout.align());
                self.objects.insert(id, slot);
                (slot, 0)
            });
            if abi == Ty::Void {
                let mut pointer = build.argument_address(slot, !c_abi);
                if offset != 0 {
                    let bytes = build.int(u128::from(offset));
                    pointer = build.byte_index(pointer, bytes);
                }
                self.call_args.push(pointer);
            }
            Some(slot)
        } else {
            None
        };
        for (index, &input) in inputs.iter().enumerate() {
            if expanded_parameter == Some(index) {
                self.push_rust_call_tuple(body, build, input, value_type(input))?;
            } else if unsized_parameters && !self.source.types.sized(value_type(input)) {
                let operands = self.unsized_call_operands(input, build)?;
                self.call_args.extend(operands);
            } else if let Some(&slot) = self.objects.get(&input) {
                let argument_abi = if c_abi {
                    self.c_aggregate(value_type(input))
                } else {
                    AggregateAbi::Ordinary
                };
                let operand = if let AggregateAbi::Object(object) = argument_abi {
                    if has_tail
                        && index >= fixed_arity
                        && let Some(classes) = object.classes
                        && !matches!(
                            classes,
                            model::ObjectClasses::Integer | model::ObjectClasses::IntegerInteger
                        )
                    {
                        build.classify_variadic_operand(self.call_args.len(), classes)?;
                    }
                    build.exact_object(slot, object.bytes, object.align)
                } else if let Some(tag) = argument_abi.scalar().or_else(|| {
                    if c_abi {
                        self.declared_tag(value_type(input))
                    } else {
                        self.abi_tag(value_type(input))
                    }
                }) {
                    if c_abi {
                        let value = build.load(tag, slot);
                        build.pack_float(tag, value)
                    } else if let Some((size, value)) = build.returned_argument(slot, tag)
                        && self
                            .object_layout(value_type(input))
                            .is_some_and(|layout| layout.size == size)
                    {
                        value
                    } else {
                        self.abi_load_slot(build, value_type(input), tag, slot)
                    }
                } else {
                    // Only a by-value Rust input can hand over its slot.
                    // A borrowed closure receiver remains a live view.
                    let indirect = !c_abi && (!captured || index != 0) && intrinsic.is_none();
                    let slot = if indirect {
                        self.owned_argument(body, input, slot, build)
                    } else {
                        slot
                    };
                    build.argument_address(slot, indirect)
                };
                self.call_args.push(operand);
            } else if let Some(mut value) = self.values[input.index()] {
                if has_tail && index >= fixed_arity {
                    let scalar = self.ty(value_type(input)).0;
                    value = if scalar.wide_float() {
                        build.pack_float(scalar, value)
                    } else {
                        build.variadic_operand(scalar, value)
                    };
                } else if foreign_wide {
                    value = build.pack_float(self.ty(value_type(input)).0, value);
                }
                if captured && adapter.is_none() && index == 0 {
                    let mut ty = callee_type;
                    // The last reference points at the environment.
                    // Additional references belong to the caller.
                    while let Shape::Reference(_, _, target) = self.source.types.get(ty)
                        && matches!(self.source.types.get(target), Shape::Reference(..))
                    {
                        value = build.load_memory(Ty::Ptr, Memory::Pointer(value));
                        ty = target;
                    }
                }
                self.call_args.push(value);
            }
        }
        self.call_args.extend(caller);
        let result = build.call(call_target, signature, abi, self.call_args.iter().copied());
        if let Some(slot) = slot {
            if let Some(result) = result {
                if abi == Ty::Object {
                    let layout = self
                        .object_layout(result_ty)
                        .ok_or(Missing("result object layout"))?;
                    build.copy_object(
                        layout.size,
                        layout.align(),
                        Memory::Pointer(result),
                        Memory::Slot(slot),
                    );
                } else {
                    let storage = foreign_wide
                        .then(|| self.c_aggregate(result_ty).scalar())
                        .flatten()
                        .filter(|ty| ty.wide_float())
                        .unwrap_or(abi);
                    let result = build.unpack_float(storage, result);
                    if c_abi {
                        build.store(storage, result, slot);
                    } else {
                        self.abi_store_slot(build, result_ty, storage, result, slot);
                    }
                }
            }
            return Ok(None);
        }
        Ok(result.map(|value| {
            if foreign_wide {
                build.unpack_float(ty.0, value)
            } else {
                value
            }
        }))
    }

    fn resolve_callee(
        &mut self,
        body: &Body,
        id: ValueId,
        (call_target, callee_type): (ValueId, TypeId),
        (target, intrinsic, call_signature): (
            Option<super::DefId>,
            Option<Intrinsic>,
            super::SignatureId,
        ),
        build: &mut Builder,
    ) -> Result<Callee> {
        Ok(match (target, intrinsic) {
            (
                Some(_),
                Some(Intrinsic {
                    operation: IntrinsicOp::X86(operation),
                    signature,
                }),
            ) if operation.instruction().has_immediate() => {
                let immediates::CheckedOperand::X86(immediates) = *self
                    .intrinsic_operands
                    .get(&(body.values.first() + id.index()))
                    .ok_or(Missing("checked immediate operand"))?
                else {
                    return Err(Missing("validated x86 immediate").into());
                };
                Callee::Direct(self.demand_x86_immediate(operation, signature, immediates)?)
            }
            (Some(def), _) => {
                let def = self.demand_rust(def)?;
                self.record_import_signature(def, call_signature);
                Callee::Direct(Symbol::Rust(def))
            }
            (None, _) => {
                let mut pointer = self.operand(call_target)?;
                let mut ty = callee_type;
                while let Shape::Reference(_, _, referent) = self
                    .source
                    .types
                    .get(self.source.types.callable_storage(ty))
                {
                    pointer = build.load_memory(Ty::Ptr, Memory::Pointer(pointer));
                    ty = referent;
                }
                Callee::Indirect(pointer)
            }
        })
    }

    fn lower_intrinsic_call(
        &mut self,
        body: &Body,
        (id, source, result_ty): (ValueId, super::super::NodeId, TypeId),
        (intrinsic, args): (Intrinsic, CallOperands),
        build: &mut Builder,
    ) -> Result<IntrinsicCall> {
        let model = &self.source.model;
        let value_type = |input| model.value(body, input).ty;

        if let Intrinsic {
            operation: IntrinsicOp::Pause,
            ..
        } = intrinsic
        {
            self.pause(build);
            return Ok(IntrinsicCall::Lowered(None));
        }
        if let Intrinsic {
            operation: IntrinsicOp::TypeAssertion(_, failure),
            ..
        } = intrinsic
        {
            if let Some(text) = failure {
                self.type_assertion_panic(text.get() - 1, build)?;
            }
            return Ok(IntrinsicCall::Lowered(None));
        }
        if let Intrinsic {
            operation: IntrinsicOp::NeedsDrop(needs_drop),
            ..
        } = intrinsic
        {
            return Ok(IntrinsicCall::Lowered(Some(build.int(needs_drop.into()))));
        }
        if let Intrinsic {
            operation: IntrinsicOp::LayoutQuery(operation, ty),
            ..
        } = intrinsic
        {
            return Ok(IntrinsicCall::Lowered(Some(self.layout_query(
                operation,
                ty,
                model.call_operands(args),
                build,
            )?)));
        }
        if let Intrinsic {
            operation: IntrinsicOp::Pointer(operation, pointee),
            ..
        } = intrinsic
        {
            return Ok(IntrinsicCall::Lowered(Some(self.inline_pointer(
                operation,
                pointee,
                model.call_operands(args),
                build,
            )?)));
        }
        if let Intrinsic {
            operation: IntrinsicOp::WriteBox(field),
            ..
        } = intrinsic
        {
            let [boxed, payload] = *model.call_operands(args) else {
                return Err(Missing("boxed value and payload").into());
            };
            self.write_box(
                (id, result_ty, field),
                (boxed, payload, value_type(payload)),
                build,
            )?;
            return Ok(IntrinsicCall::Lowered(None));
        }
        if let Intrinsic {
            operation: IntrinsicOp::Volatile(operation, element),
            signature,
            ..
        } = intrinsic
            && self.object_layout(element).is_none()
        {
            use crate::names::external::MemoryOp;
            let op = match operation {
                SourceIntrinsic::VolatileLoad | SourceIntrinsic::UnalignedVolatileLoad => {
                    Some(MemoryOp::ReadVolatile)
                }
                SourceIntrinsic::VolatileStore | SourceIntrinsic::UnalignedVolatileStore => {
                    Some(MemoryOp::WriteVolatile)
                }
                _ => None,
            };
            if let Some(op) = op
                && let IntrinsicCall::Lowered(result) =
                    self.inline_volatile(op, signature, model.call_operands(args), build)
            {
                return Ok(IntrinsicCall::Lowered(result));
            }
        }
        if let Intrinsic {
            operation: IntrinsicOp::SourceAtomic(instance),
            ..
        } = intrinsic
        {
            return Ok(IntrinsicCall::Lowered(self.inline_atomic(
                instance,
                (id, result_ty),
                model.call_operands(args),
                build,
            )?));
        }
        if matches!(intrinsic.operation, IntrinsicOp::Transmute) {
            let Shape::Function { parameters, .. } = self.source.types.get(intrinsic.signature)
            else {
                return Err(Missing("transmute signature").into());
            };
            let input = model.call_operands(args)[0];
            let from = self.source.types.lists.get(parameters)[0];
            return Ok(IntrinsicCall::Lowered(
                self.move_through_intrinsic_storage(false, (id, result_ty), (input, from), build)?,
            ));
        }
        if let IntrinsicCall::Lowered(result) =
            self.lower_simd_call(body, (id, result_ty), (intrinsic, args), build)?
        {
            return Ok(IntrinsicCall::Lowered(result));
        }
        if let Intrinsic {
            operation: IntrinsicOp::Source(operation),
            signature,
            ..
        } = intrinsic
        {
            if operation == SourceIntrinsic::CallerLocation {
                return Ok(IntrinsicCall::Lowered(Some(
                    self.caller_operand(body, source, id, build)?,
                )));
            }
            let inputs = model.call_operands(args);
            if operation == SourceIntrinsic::ConstEvalSelect {
                return Ok(IntrinsicCall::Lowered(self.const_select(
                    (body, id, source),
                    (signature, result_ty),
                    inputs[0],
                    build,
                )?));
            }
            let Shape::Function { parameters, .. } = self.source.types.get(signature) else {
                return Err(Missing("source intrinsic signature").into());
            };
            return Ok(IntrinsicCall::Lowered(self.inline_source_intrinsic(
                operation,
                (id, result_ty),
                (inputs, self.source.types.lists.get(parameters)),
                build,
            )?));
        }
        if let IntrinsicOp::Memory(operation) = intrinsic.operation {
            let inputs = model.call_operands(args);
            if operation.volatile() {
                return Ok(self.inline_volatile(operation, intrinsic.signature, inputs, build));
            }
            if self.inline_bulk(build, operation, intrinsic.signature, inputs)? {
                return Ok(IntrinsicCall::Lowered(None));
            }
        }
        Ok(IntrinsicCall::Ordinary)
    }

    fn lower_simd_call(
        &mut self,
        body: &Body,
        (id, result_ty): (ValueId, TypeId),
        (intrinsic, args): (Intrinsic, CallOperands),
        build: &mut Builder,
    ) -> Result<IntrinsicCall> {
        let model = &self.source.model;
        if let Intrinsic {
            operation: IntrinsicOp::SimdLane(operation, lanes),
            ..
        } = intrinsic
        {
            return Ok(IntrinsicCall::Lowered(self.simd_lane(
                operation.source(),
                lanes,
                (body, id, result_ty),
                model.call_operands(args),
                build,
            )?));
        }
        if let Intrinsic {
            operation: IntrinsicOp::SimdArithmetic(operation, lanes, lane),
            ..
        } = intrinsic
        {
            self.simd_arithmetic(
                operation
                    .source()
                    .simd_arithmetic()
                    .ok_or(Missing("SIMD arithmetic operation"))?,
                (lane, lanes),
                (id, result_ty),
                model.call_operands(args),
                build,
            )?;
            return Ok(IntrinsicCall::Lowered(None));
        }
        if let Intrinsic {
            operation: IntrinsicOp::SimdCast(operation, lanes, from, to),
            ..
        } = intrinsic
        {
            self.simd_cast(
                operation.source(),
                (lanes, from, to),
                (id, result_ty),
                model.call_operands(args)[0],
                build,
            )?;
            return Ok(IntrinsicCall::Lowered(None));
        }
        if let Intrinsic {
            operation: IntrinsicOp::SimdCompare(operation, lanes, from, to),
            ..
        } = intrinsic
        {
            self.simd_compare(
                operation
                    .source()
                    .simd_comparison()
                    .ok_or(Missing("SIMD comparison operation"))?,
                (lanes, from, to),
                (id, result_ty),
                model.call_operands(args),
                build,
            )?;
            return Ok(IntrinsicCall::Lowered(None));
        }
        if let Intrinsic {
            operation:
                IntrinsicOp::SimdShuffle {
                    input,
                    output,
                    width,
                },
            ..
        } = intrinsic
        {
            self.simd_shuffle(
                (input, output, width),
                (body, id, result_ty),
                model.call_operands(args),
                build,
            )?;
            return Ok(IntrinsicCall::Lowered(None));
        }
        if let Intrinsic {
            operation:
                IntrinsicOp::SimdMemory {
                    operation,
                    lanes,
                    width,
                    mask_width,
                },
            ..
        } = intrinsic
        {
            self.simd_memory(
                (operation.source(), lanes, width, mask_width),
                (id, result_ty),
                model.call_operands(args),
                build,
            )?;
            return Ok(IntrinsicCall::Lowered(None));
        }
        if let Intrinsic {
            operation: IntrinsicOp::SimdReduction(operation, lanes, lane),
            ..
        } = intrinsic
        {
            return Ok(IntrinsicCall::Lowered(Some(
                self.simd_reduce(
                    operation
                        .source()
                        .simd_reduction()
                        .ok_or(Missing("SIMD reduction operation"))?,
                    (lane, lanes),
                    model.call_operands(args),
                    build,
                )?,
            )));
        }
        if let Intrinsic {
            operation: IntrinsicOp::SimdMask(operation, lanes, width, mask),
            ..
        } = intrinsic
        {
            return Ok(IntrinsicCall::Lowered(self.simd_mask(
                (operation.source(), lanes, width, mask),
                (id, result_ty),
                (body, model.call_operands(args)),
                build,
            )?));
        }
        if let Intrinsic {
            operation: IntrinsicOp::SimdPointer(operation, lanes, pointee),
            ..
        } = intrinsic
        {
            let inputs = model.call_operands(args);
            self.simd_pointer(
                (operation.source(), lanes, pointee),
                (id, result_ty),
                inputs,
                build,
            )?;
            return Ok(IntrinsicCall::Lowered(None));
        }
        Ok(IntrinsicCall::Ordinary)
    }

    fn const_select(
        &mut self,
        (body, output, site): (&Body, ValueId, super::super::NodeId),
        (signature, result): (TypeId, TypeId),
        tuple: ValueId,
        build: &mut Builder,
    ) -> Result<Option<Operand>> {
        let types = &self.source.types;
        let (tuple_type, _, runtime) =
            crate::names::types::instances::const_select_parameters(types, signature)
                .map_err(Missing)?;
        let Shape::Item(_, callback, ..) = types.get(runtime) else {
            return Err(Missing("const selection callback").into());
        };
        let target = self
            .source
            .callable_in(body.def, runtime)
            .ok_or(Missing("runtime selection target"))?;
        let target = self.demand_rust(target)?;
        let tracked = self.source.tracks_caller(target);
        let caller = tracked
            .then(|| self.caller_operand(body, site, output, build))
            .transpose()?;
        let signature = self.call_signature(callback, tracked)?;
        self.record_import_signature(target, signature);
        let abi = self.program.signatures[signature.index()].result;
        self.call_args.clear();
        let slot = self.object_layout(result).map(|layout| {
            let slot = build.object(layout.size, layout.align());
            self.objects.insert(output, slot);
            if abi == Ty::Void {
                self.call_args
                    .push(build.memory_address(Memory::Slot(slot)));
            }
            slot
        });
        self.push_rust_call_tuple(body, build, tuple, tuple_type)?;
        self.call_args.extend(caller);
        let value = build.call(
            Callee::Direct(Symbol::Rust(target)),
            signature,
            abi,
            self.call_args.iter().copied(),
        );
        Ok(if let Some(slot) = slot {
            if let Some(value) = value {
                build.store(abi, value, slot);
            }
            None
        } else {
            value
        })
    }
}
