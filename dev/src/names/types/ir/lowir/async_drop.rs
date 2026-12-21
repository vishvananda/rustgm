use super::super::destruction::RecipeId;
use super::model::{Cmp, Inst};
use super::{
    Address, BlockId, BodyCrate, Builder, Callee, DefId, End, Lower, Memory, Operand, Procedure,
    Shape, Slot, Symbol, Ty, TypeId, model,
};
use crate::names::types::declarations::generics::Argument;
use crate::names::types::instances::AsyncDropBody;
use crate::names::types::ir::lowir::LowerResult;
use crate::source::Missing;
mod components;

impl BodyCrate {
    pub(super) fn async_drop_receiver(&self, signature: TypeId) -> LowerResult<TypeId> {
        let types = &self.types;
        let Shape::Function { parameters, .. } = types.get(signature) else {
            unreachable!()
        };
        let Shape::Aggregate(_, _, _, arguments) = types.get(types.lists.get(parameters)[0]) else {
            unreachable!()
        };
        let [Argument::Type(reference)] = types.arguments.get(arguments) else {
            unreachable!()
        };
        let Shape::Reference(true, _, frame) = types.get(reference.resolved_type()?) else {
            unreachable!()
        };
        Ok(types.revealed(frame).unwrap_or(frame))
    }

    pub(super) fn async_drop_body(&self, frame: TypeId) -> Option<AsyncDropBody> {
        self.types.async_drop_bodies.as_ref()?.get(&frame).copied()
    }
}

impl Lower<'_> {
    pub(super) fn async_drop_start(
        &mut self,
        symbol: Symbol,
        signature: TypeId,
        frame: TypeId,
    ) -> LowerResult<Procedure> {
        let Shape::Function { parameters, .. } = self.source.types.get(signature) else {
            unreachable!()
        };
        let reference = self.source.types.lists.get(parameters)[0];
        let signature = self.call_signature(signature, false)?;
        let storage = self
            .source
            .types
            .frame_storage(frame)
            .ok_or(Missing("resumable frame storage"))?;
        let mut build = Builder::new(1);
        let output = Address {
            memory: Memory::Pointer(Operand::parameter(0)),
            align: self
                .layouts
                .get(storage)
                .ok_or(Missing("native type layout"))?
                .align(),
            metadata: None,
        };
        let tag = output.offset(&mut build, self.layouts.tuple_offset(storage, 0));
        let initial = build.int(0);
        let Shape::Tuple(fields) = self.source.types.get(storage) else {
            unreachable!()
        };
        let flag = self.source.types.lists.get(fields)[0];
        build.store_memory(self.ty(flag).0, initial, tag.memory);
        let input = Operand::parameter(1);
        let field = output.offset(&mut build, self.layouts.tuple_offset(storage, 1));
        if self
            .program
            .params(&self.program.signatures[signature.index()])[1]
            == Ty::I128
        {
            build.store_memory(Ty::I128, input, field.memory);
        } else if self.wide_reference(reference) {
            let layout = self
                .layouts
                .get(reference)
                .ok_or(Missing("native type layout"))?;
            build.copy_object(
                layout.size,
                layout.align(),
                Memory::Pointer(input),
                field.memory,
            );
        } else {
            build.store_memory(Ty::Ptr, input, field.memory);
        }
        build.end(End::Return(None));
        Ok(Procedure {
            symbol,
            signature,
            body: Some(build.body),
        })
    }

    pub(super) fn async_drop_poll(
        &mut self,
        symbol: Symbol,
        signature: TypeId,
        recipe: Option<RecipeId>,
    ) -> LowerResult<Procedure> {
        let Shape::Function { result, .. } = self.source.types.get(signature) else {
            unreachable!()
        };
        let frame = self.source.async_drop_receiver(signature)?;
        let body = self.source.async_drop_body(frame);
        let components = self
            .source
            .types
            .async_drop_components
            .as_ref()
            .and_then(|plans| plans.get(&frame));
        let signature = self.call_signature(signature, false)?;
        let storage = self
            .source
            .types
            .frame_storage(frame)
            .ok_or(Missing("resumable frame storage"))?;
        let mut build = Builder::new(1);
        let layout = self
            .object_layout(result)
            .ok_or(Missing("aggregate layout"))?;
        let output = build.object(layout.size, layout.align());
        let ready = self
            .source
            .poll_ready
            .ok_or(Missing("Poll ready variant"))?;
        let mut return_to = None;
        if let Some(components) = components {
            let end = build.allocate_block();
            self.poll_drop_components(
                &mut build,
                (body, components, recipe),
                (result, output, ready),
                (storage, end),
            )?;
            return_to = Some(end);
        } else if let Some(body) = body {
            let end = build.allocate_block();
            self.poll_authored_drop(
                &mut build,
                body,
                recipe,
                (result, output, ready),
                (storage, end),
            )?;
            return_to = Some(end);
        }
        if return_to.is_none()
            && let Some(recipe) = recipe
        {
            let frame = Address {
                memory: Memory::Pointer(Operand::parameter(u32::from(self.indirect(result)))),
                align: self
                    .layouts
                    .get(storage)
                    .ok_or(Missing("native type layout"))?
                    .align(),
                metadata: None,
            };
            let tag = frame.offset(&mut build, self.layouts.tuple_offset(storage, 0));
            let done = build.load_memory(Ty::U8, tag.memory);
            let finish = build.allocate_block();
            let cleanup = build.allocate_block();
            build.end(End::Branch(done, finish, cleanup));
            build.current = cleanup;
            let complete = build.int(1);
            build.store_memory(Ty::U8, complete, tag.memory);
            let field = frame.offset(&mut build, self.layouts.tuple_offset(storage, 1));
            let target = build.load_memory(Ty::Ptr, field.memory);
            let plan = self.source.recipes.get(recipe);
            let metadata = self.drop_metadata(&plan.kind).map(|ty| {
                let metadata = field.offset(&mut build, 8);
                build.load_memory(ty, metadata.memory)
            });
            self.call_drop(
                &mut build,
                recipe,
                Address {
                    memory: Memory::Pointer(target),
                    align: plan.layout.align(),
                    metadata,
                },
            )?;
            build.end(End::Jump(finish));
            build.current = finish;
        }
        self.store_tag(&mut build, output, result, layout, ready);
        if let Some(end) = return_to {
            build.end(End::Jump(end));
            build.current = end;
        }
        let returned = if let Some(tag) = self.abi_tag(result) {
            Some(self.abi_load_slot(&mut build, result, tag, output))
        } else {
            build.copy_object(
                layout.size,
                layout.align(),
                Memory::Slot(output),
                Memory::Pointer(Operand::parameter(0)),
            );
            None
        };
        build.end(End::Return(returned));
        Ok(Procedure {
            symbol,
            signature,
            body: Some(build.body),
        })
    }

    fn poll_authored_drop(
        &mut self,
        build: &mut Builder,
        body: AsyncDropBody,
        recipe: Option<RecipeId>,
        (poll, output, ready): (TypeId, Slot, u32),
        (storage, returned): (TypeId, BlockId),
    ) -> LowerResult<()> {
        let receiver = u32::from(self.indirect(poll));
        let base = Address {
            memory: Memory::Pointer(Operand::parameter(receiver)),
            align: self
                .layouts
                .get(storage)
                .ok_or(Missing("native type layout"))?
                .align(),
            metadata: None,
        };
        let tag = base.offset(build, self.layouts.tuple_offset(storage, 0));
        let target = base.offset(build, self.layouts.tuple_offset(storage, 1));
        let target = build.load_memory(Ty::Ptr, target.memory);
        let child = base.offset(build, self.layouts.tuple_offset(storage, 2));
        let child_pointer = build.memory_address(child.memory);
        let state = build.load_memory(Ty::U8, tag.memory);
        let zero = build.int(0);
        let complete = build.int(2);
        let finish = build.allocate_block();
        let active = build.allocate_block();
        let start = build.allocate_block();
        let resume = build.allocate_block();
        let clean = build.allocate_block();
        let landing = (self.unwind && recipe.is_some()).then(|| build.allocate_block());
        if landing.is_some() {
            build.begin_drop_sequence(true);
        }
        let done = build.cmp(Cmp::Eq, Ty::U8, state, complete);
        build.end(End::Branch(done, finish, active));
        build.current = active;
        let fresh = build.cmp(Cmp::Eq, Ty::U8, state, zero);
        build.end(End::Branch(fresh, start, resume));
        build.current = start;
        let running = build.int(1);
        build.store_memory(Ty::U8, running, tag.memory);
        let Shape::Item(method, signature, ..) = self.source.types.get(body.constructor) else {
            unreachable!()
        };
        let method = self
            .source
            .instance_symbols
            .get(&body.constructor)
            .copied()
            .unwrap_or(method);
        self.call_async_drop_child(
            build,
            (method, signature),
            body.child,
            child,
            &[target],
            landing,
        )?;
        build.end(End::Jump(resume));
        build.current = resume;
        let context = Operand::parameter(receiver + 1);
        let output_address = Address::slot(
            output,
            self.layouts
                .get(poll)
                .ok_or(Missing("native type layout"))?
                .align(),
        );
        self.call_async_drop_child(
            build,
            body.resume.ok_or(Missing("drop resume block"))?,
            poll,
            output_address,
            &[child_pointer, context],
            landing,
        )?;
        let done = self.initialized_variant(build, output_address, poll, ready);
        build.end(End::Branch(done, clean, returned));
        if let Some(landing) = landing {
            build.current = landing;
            let exception = build.exception();
            build.end_unwind_region();
            build.store(
                Ty::Ptr,
                exception,
                build.pending_unwind.ok_or(Missing("pending unwind slot"))?,
            );
            build.end(End::Jump(clean));
        }
        build.current = clean;
        build.store_memory(Ty::U8, complete, tag.memory);
        if let Some(recipe) = recipe {
            let plan = self.source.recipes.get(recipe);
            let address = Address {
                memory: Memory::Pointer(target),
                align: plan.layout.align(),
                metadata: None,
            };
            self.drop_contents(build, &plan.kind, address)?;
        }
        if let Some((exception, pending)) = build.end_drop_sequence()? {
            let propagate = build.allocate_block();
            build.end(End::Branch(pending, propagate, finish));
            build.current = propagate;
            self.resume_unwind(build, exception)?;
            build.end(End::Unreachable);
            self.finish_drop_handlers(build, true)?;
        } else {
            build.end(End::Jump(finish));
        }
        build.current = finish;
        Ok(())
    }

    fn call_async_drop_child(
        &mut self,
        build: &mut Builder,
        (target, signature): (DefId, TypeId),
        result: TypeId,
        output: Address,
        operands: &[Operand],
        landing: Option<BlockId>,
    ) -> LowerResult<()> {
        let signature = self.call_signature(signature, false)?;
        let target = self.addressable_callable(target)?;
        let symbol = Symbol::Rust(target);
        if let Some(landing) = landing {
            build.body.insts.push(Inst::EhCleanup(landing));
        }
        if self.indirect(result) {
            let address = build.memory_address(output.memory);
            build.call(
                Callee::Direct(symbol),
                signature,
                Ty::Void,
                [address].into_iter().chain(operands.iter().copied()),
            );
        } else {
            let ty = self.abi_tag(result).unwrap_or_else(|| self.ty(result).0);
            let returned = build.call(
                Callee::Direct(symbol),
                signature,
                ty,
                operands.iter().copied(),
            );
            if let Some(returned) = returned {
                self.abi_store_memory(build, result, ty, returned, output.memory, output.align);
            }
        }
        if landing.is_some() {
            build.end_unwind_region();
        }
        Ok(())
    }
}
