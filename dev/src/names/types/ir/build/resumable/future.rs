use super::{
    AggregateOp, Argument, AwaitPoint, BodyKind, BorrowKind, Builder, CallOperands, DefId, Graph,
    Instruction, List, LocalId, LocalRole, Model, NodeId, Operation, Place, ProjectionKind,
    ReadKind, Rvalue, Scratch, Shape, Site, Terminator, TypeId, TypedCrate, ValueId, selected,
};
use crate::names::source_bindings::Role;
use crate::names::types::Function;
use crate::names::types::instances::Instance;
use crate::names::types::ir::build::BuildResult;
use crate::source::{Missing, output_index};

// The context is supplied on every poll. Its storage never enters the frame.
pub(in crate::names::types::ir) const RESUME_PARAMETER: u32 = u32::MAX;

impl TypedCrate {
    pub(in crate::names::types) fn tracks_destruction(&self) -> bool {
        !self.aggregates.destructors.is_empty() || self.await_variants.is_some()
    }

    pub(in crate::names::types) fn async_function(&self, def: DefId) -> Option<(TypeId, TypeId)> {
        self.async_functions.as_ref()?.get(&def).copied()
    }

    pub(in crate::names::types) fn named_future_storage(
        &self,
        id: crate::names::types::store::OpaqueId,
        arguments: List,
    ) -> Option<Shape<TypeId>> {
        let (template, _) = self.async_function(id.owner)?;
        let Shape::Future(owner, regions, _) = self.types.get(template) else {
            unreachable!();
        };
        // The body uses its declaration's lifetime slots. Call-site
        // regions carry the caller's loan but cannot change frame layout.
        (owner == id).then_some(Shape::Future(id, regions, arguments))
    }

    pub(in crate::names::types) fn future_output(&self, ty: TypeId) -> Option<TypeId> {
        let Shape::Future(id, _, arguments) = self.types.get(ty) else {
            return None;
        };
        if let Some((frame, output)) = self.async_function(id.owner) {
            return if frame == ty {
                Some(output)
            } else {
                self.future_outputs.as_ref()?.get(&ty).copied()
            };
        }
        let [Argument::Type(output), ..] = self.types.arguments.get(arguments) else {
            return None;
        };
        output.concrete()
    }

    pub(in crate::names::types::ir) fn poll_context_type(&self, graph: &Graph) -> Option<TypeId> {
        let poll = graph.role(Role::FuturePoll)?;
        let Shape::Item(_, signature, ..) = self.types.get(self.definitions[poll.index()]?) else {
            return None;
        };
        let Shape::Function { parameters, .. } = self.types.get(signature) else {
            return None;
        };
        self.types.lists.get(parameters).get(1).copied()
    }

    pub(in crate::names::types) fn reveal_constructed_future(
        &mut self,
        signature: TypeId,
        frame: TypeId,
    ) {
        let Shape::Function { result, .. } = self.types.get(signature) else {
            unreachable!()
        };
        let declared = match self.types.get(result) {
            Shape::Opaque(id, _, _, arguments) => self
                .named_future_storage(id, arguments)
                .map(|shape| self.types.intern(shape)),
            _ => None,
        };
        let previous = self.types.revealed(result);
        let storage = self.types.opaque_storage.get_or_insert_with(Box::default);
        for view in [declared, previous].into_iter().flatten() {
            if view != frame {
                storage.insert(view, frame);
            }
        }
        storage.insert(result, frame);
    }

    pub(in crate::names::types) fn future_poll_receiver(
        &self,
        graph: &Graph,
        method: DefId,
        signature: TypeId,
    ) -> Option<TypeId> {
        if graph.role(Role::FuturePoll) != Some(method) {
            return None;
        }
        let frame = self.pinned_resume_receiver(graph, signature)?;
        match self.types.get(frame) {
            Shape::Opaque(id, _, _, arguments) if self.async_function(id.owner).is_some() => {
                self.types.revealed(frame).or_else(|| {
                    self.types
                        .find_shape(self.named_future_storage(id, arguments)?)
                })
            }
            Shape::Future(..) => self.types.revealed(frame).or(Some(frame)),
            _ => self
                .types
                .revealed(frame)
                .filter(|&ty| matches!(self.types.get(ty), Shape::Future(..))),
        }
    }

    pub(in crate::names::types) fn pinned_resume_receiver(
        &self,
        graph: &Graph,
        signature: TypeId,
    ) -> Option<TypeId> {
        let Shape::Function { parameters, .. } = self.types.get(signature) else {
            return None;
        };
        let &[receiver, _] = self.types.lists.get(parameters) else {
            return None;
        };
        self.pinned_mutable_target(graph, receiver)
    }

    pub(in crate::names::types) fn pinned_mutable_target(
        &self,
        graph: &Graph,
        receiver: TypeId,
    ) -> Option<TypeId> {
        let Shape::Aggregate(pin, _, _, arguments) = self.types.get(receiver) else {
            return None;
        };
        if graph.role(Role::Pin) != Some(pin) {
            return None;
        }
        let [Argument::Type(reference)] = self.types.arguments.get(arguments) else {
            return None;
        };
        let Shape::Reference(true, _, frame) = self.types.get(reference.concrete()?) else {
            return None;
        };
        Some(frame)
    }

    pub(super) fn poll_variants(&self) -> BuildResult<[u32; 2]> {
        Ok(self
            .await_variants
            .ok_or(Missing("await variants"))?
            .map(|def| self.aggregates.constructors[&def].1))
    }

    pub(in crate::names::types::ir::build) fn build_future_cfg(
        &self,
        graph: &Graph,
        (model, scratch): (&mut Model, &mut Scratch),
        function: &Function,
        (signature, instance): (TypeId, Option<&Instance>),
        frame: TypeId,
    ) -> BuildResult<()> {
        let closure = crate::names::types::ClosureId::from_symbol(function.def, self.closure_count)
            .is_some_and(|id| self.is_async_closure(id));
        let output = if closure {
            let Shape::Function { result, .. } = self.types.get(function.signature) else {
                unreachable!()
            };
            result
        } else {
            self.async_function(function.def)
                .ok_or(Missing("async function"))?
                .1
        };
        let output = instance.map_or(output, |instance| instance.ty(output));
        scratch.generator_loop_exits.clear();
        scratch.await_children.clear();
        let mut builder = Builder::new(
            graph,
            self,
            model,
            scratch,
            function.def,
            function.body,
            output,
            BodyKind::Function(signature),
            None,
        )?;
        builder.instance = instance;
        let offset = if closure {
            let Shape::Future(id, ..) = self.types.get(frame) else {
                unreachable!()
            };
            builder.capture_frame_receiver(function.signature, id.index == 1)?
        } else {
            0
        };
        builder.future_parameters(function, offset);
        builder.bind_poll_context()?;
        let parameters =
            &self.parameters[function.parameters.0 as usize..function.parameters.1 as usize];
        for (index, parameter) in parameters.iter().enumerate() {
            if let Some(pattern) = self.patterns.root(function.body.child(parameter.source)) {
                let local = LocalId::new(index + offset as usize);
                builder.bind_selected(pattern, Some(Place::Local(local)), true)?;
            }
        }
        builder.finish()?;
        Ok(())
    }

    pub(in crate::names::types::ir::build) fn build_imported_future_constructor(
        &self,
        graph: &Graph,
        (model, scratch): (&mut Model, &mut Scratch),
        instance: &Instance,
        source: Site,
    ) -> BuildResult<()> {
        let Shape::Function {
            parameters, result, ..
        } = self.types.get(instance.signature)
        else {
            unreachable!();
        };
        let frame = self
            .types
            .revealed(result)
            .ok_or(Missing("revealed return type"))?;
        let mut builder = Builder::new(
            graph,
            self,
            model,
            scratch,
            instance.def,
            source,
            result,
            BodyKind::Function(instance.signature),
            None,
        )?;
        for (index, &ty) in self.types.lists.get(parameters).iter().enumerate() {
            builder.local(
                source.node,
                ty,
                None,
                LocalRole::Parameter(output_index(index)?),
            );
        }
        builder.finish_frame_constructor(frame)?;
        Ok(())
    }
}

impl Builder<'_> {
    pub(in crate::names::types::ir::build) fn bind_poll_context(&mut self) -> BuildResult<()> {
        let cx = self
            .typed
            .poll_context_type(self.graph)
            .ok_or(Missing("future context type"))?;
        // Await can interrupt any operand of the enclosing expression.
        // Give evaluated owned operands the same lexical cleanup records
        // as operands interrupted by an early return or unwind.
        self.storage_plan.explicit_transfers |= self.model.plan_destruction;
        self.poll_context = Some(self.local(
            self.body.source.node,
            cx,
            None,
            LocalRole::Parameter(RESUME_PARAMETER),
        ));
        Ok(())
    }

    fn future_parameters(&mut self, function: &Function, offset: u32) {
        let parameters =
            &self.typed.parameters[function.parameters.0 as usize..function.parameters.1 as usize];
        for parameter in parameters {
            self.local(
                parameter.source,
                parameter.ty,
                parameter.def,
                LocalRole::Parameter(parameter.index + offset),
            );
        }
    }

    pub(in crate::names::types::ir::build) fn finish_future_constructor(
        mut self,
        function: &Function,
        hidden: TypeId,
    ) -> BuildResult<()> {
        self.future_parameters(function, 0);
        self.finish_frame_constructor(hidden)?;
        Ok(())
    }

    fn finish_frame_constructor(mut self, hidden: TypeId) -> BuildResult<()> {
        let source = self.body.source.node;
        let first = self.body.locals.first();
        let end = self.model.locals.len();
        for index in first..end {
            let ty = self.model.locals[index].ty;
            let local = LocalId::new(index - first);
            let value = self.read(source, ty, Place::Local(local));
            self.capture_frame_field(ty, value, 0)?;
        }
        self.make_aggregate(source, hidden, None, 0)?;
        self.scratch.fields.clear();
        let frame = self.value.ok_or(Missing("lowered expression value"))?;
        let result = self.eval(source, self.body.result, Rvalue::Constrain(frame));
        self.return_value(source, result);
        self.commit()?;
        Ok(())
    }

    pub(in crate::names::types::ir::build) fn lower_await(
        &mut self,
        source: NodeId,
    ) -> BuildResult<()> {
        let Some(operand) = self.value else {
            return Ok(());
        };
        let Operation::Await(plan) = self.operation(source) else {
            unreachable!()
        };
        let plan = self.typed.await_plans[plan as usize];
        let depth = self.scratch.storage.len();
        let future = self.resumable_call(source, plan.conversion, &[operand])?;
        let future_type = self.model.value(&self.body, future).ty;
        let child = self.local(source, future_type, None, LocalRole::Merge);
        let child_place = Place::Local(child);
        self.emit(source, Instruction::Store(child_place, future));
        let poll = self.block(source);
        self.terminate(source, Terminator::Jump(poll));
        self.enter(poll);
        let status = self.poll_child(source, child_place, plan.poll)?;
        let state = self.model.value(&self.body, status).ty;
        let slot = Place::Local(self.local(source, state, None, LocalRole::Merge));
        self.emit(source, Instruction::Store(slot, status));
        let [ready, _] = self.typed.poll_variants()?;
        let test = self.eval(source, selected::BOOL, Rvalue::VariantTest(slot, ready));
        let proceed = self.block(source);
        let pending = self.block(source);
        self.terminate(source, Terminator::Branch(test, proceed, pending));
        self.enter(pending);
        self.end_storage(depth + 1, source);
        self.unit(source);
        // Dropping the poll result can split the pending branch for
        // unwinding. Record the block that actually suspends the frame.
        self.scratch.await_children.push(AwaitPoint {
            pending: self.current.ok_or(Missing("await suspension block"))?,
            child,
            poll: status,
        });
        self.terminate(
            source,
            Terminator::Yield(self.value.ok_or(Missing("lowered expression value"))?, poll),
        );
        self.enter(proceed);
        let field = self.typed.aggregates.variants[ready as usize].fields.start;
        let projection = ProjectionKind::Field {
            owner: state,
            selection: AggregateOp::Field(field),
        };
        self.use_projected(source, slot, projection, true);
        self.end_await_scope(source, depth)?;
        Ok(())
    }

    fn end_await_scope(&mut self, source: NodeId, depth: usize) -> BuildResult<()> {
        let end = self.scratch.storage.len();
        if !self.can_unwind_drops() || !self.scope_has_owned_storage(depth..end) {
            self.end_scope(depth, source);
            return Ok(());
        }
        let output = self.value.ok_or(Missing("lowered expression value"))?;
        let ty = self.model.value(&self.body, output).ty;
        let result = self.typed.types.storage_needs_drop(ty).then(|| {
            let result = self.temporary_local(source, output);
            self.scratch.short_drops.pop();
            result
        });
        self.emit_storage_ends(depth, end, source);
        self.end_drop_scope_with_result(depth, source, result);
        if let Some(result) = result {
            self.emit(source, Instruction::TransferTemporary(result));
        }
        self.scratch.storage.truncate(depth);
        self.value = Some(output);
        Ok(())
    }

    fn poll_child(
        &mut self,
        source: NodeId,
        child: Place,
        call: (TypeId, TypeId),
    ) -> BuildResult<ValueId> {
        let types = &self.typed.types;
        let signature = self.specialize(call.1);
        let Shape::Function { parameters, .. } = types.get(signature) else {
            unreachable!()
        };
        let &[pin, cx] = types.lists.get(parameters) else {
            unreachable!()
        };
        let Shape::Aggregate(_, nominal, _, arguments) = types.get(pin) else {
            unreachable!()
        };
        let [Argument::Type(reference)] = types.arguments.get(arguments) else {
            unreachable!()
        };
        let reference = reference
            .concrete()
            .ok_or(Missing("concrete reference type"))?;
        let pointer = self.eval(
            source,
            reference,
            Rvalue::Borrow(child, BorrowKind::Mutable),
        );
        let variant = self.typed.aggregates.nominals[nominal as usize]
            .variants
            .start;
        let field = self.typed.aggregates.variants[variant as usize]
            .fields
            .start;
        let first = self.scratch.fields.len();
        self.scratch.fields.push((field, pointer));
        self.make_aggregate(source, pin, Some(variant), first)?;
        self.scratch.fields.truncate(first);
        let pinned = self.value.ok_or(Missing("lowered expression value"))?;
        let context = Place::Local(self.poll_context.ok_or(Missing("coroutine context"))?);
        let context = self.eval(source, cx, Rvalue::Read(context, ReadKind::Copy));
        self.resumable_call(source, call, &[pinned, context])
    }

    fn resumable_call(
        &mut self,
        source: NodeId,
        (item, signature): (TypeId, TypeId),
        arguments: &[ValueId],
    ) -> BuildResult<ValueId> {
        let item = self.specialize(item);
        let signature = self.specialize(signature);
        let Shape::Item(def, ..) = self.typed.types.get(item) else {
            unreachable!()
        };
        let Shape::Function { result, .. } = self.typed.types.get(signature) else {
            unreachable!()
        };
        let callee = self.eval(source, item, Rvalue::Function(def));
        let first = self.model.arguments.len();
        self.model.arguments.extend_from_slice(arguments);
        let args = CallOperands::new(
            &mut self.model.large_calls,
            output_index(first)?,
            output_index(arguments.len())?,
        )?;
        if self.model.native_calls && self.can_unwind_call(signature) {
            self.transfer_call_inputs(source, callee, first);
        }
        let value = self.eval(
            source,
            result,
            Rvalue::Call {
                signature,
                callee,
                args,
                symbolic_result: false,
                forward_call_arguments: false,
                index_result: false,
            },
        );
        if !self.model.native_calls || !self.can_unwind_call(signature) {
            self.transfer_call_inputs(source, callee, first);
        }
        if self.typed.loan_profile {
            self.argument_temporaries(callee, output_index(first)?);
        }
        Ok(value)
    }
}
