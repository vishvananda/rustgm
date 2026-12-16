use super::model::Inst;
use super::{
    BlockId, Body, BodyKind, Builder, Callee, DefId, End, HashMap, Lower, Operand, SignatureId,
    Slot, Symbol, Terminator, Ty, TypeId, ValueId, model,
};
use crate::names::source_bindings::Role;
use crate::names::types::ir::lowir::LowerResult;
use crate::source::Missing;

#[derive(Clone, Copy)]
pub(super) struct RuntimeCall {
    target: Callee,
    signature: SignatureId,
    caller: Option<Operand>,
}

impl RuntimeCall {
    pub(super) fn emit(self, build: &mut Builder, arguments: impl IntoIterator<Item = Operand>) {
        build.call(
            self.target,
            self.signature,
            Ty::Void,
            arguments.into_iter().chain(self.caller),
        );
    }
}

#[derive(Default)]
pub(super) struct Exceptions {
    cleanups: HashMap<BlockId, Option<BlockId>>,
    landings: Vec<(BlockId, BlockId)>,
    resume: Option<Slot>,
    propagates: bool,
    exit: Option<BlockId>,
}

#[derive(Default)]
pub(super) struct BlockLayout {
    pub(super) order: Vec<BlockId>,
    pub(super) numbers: Vec<BlockId>,
    traversal: super::super::flow::Traversal,
}

impl Exceptions {
    pub(super) fn collect(blocks: &[super::super::Block], order: &[BlockId]) -> Self {
        let mut exceptions = Self::default();
        for &id in order {
            match blocks[id.index()].terminator {
                Terminator::Invoke(_, _, cleanup)
                | Terminator::CheckBounds(_, _, cleanup)
                | Terminator::DropScope(_, cleanup) => {
                    exceptions.cleanups.insert(cleanup, None);
                }
                Terminator::Resume => {
                    exceptions.propagates = true;
                    exceptions.exit = Some(id);
                }
                Terminator::TerminateUnwind => exceptions.exit = Some(id),
                _ => {}
            }
        }
        exceptions
    }

    pub(super) fn layout(&self, blocks: &[super::super::Block], layout: &mut BlockLayout) {
        let BlockLayout {
            order,
            numbers,
            traversal,
        } = layout;
        order.clear();
        numbers.clear();
        let Some(exit) = self.exit else { return };
        // Keep the ordinary CFG and its shared exit together. A cleanup
        // has no successor in the ordinary CFG except that exit.
        traversal.order_with(blocks, order, |terminator| match terminator {
            Terminator::Invoke(_, normal, _)
            | Terminator::CheckBounds(_, normal, _)
            | Terminator::DropScope(normal, _) => [Some(normal), Some(exit)],
            Terminator::FalseEdge(real, _) => [Some(real), None],
            _ => terminator.successors(),
        });
        numbers.resize(blocks.len(), BlockId::new(0));
        let mut next = 0;
        for cleanup_group in [false, true] {
            for (index, number) in numbers.iter_mut().enumerate() {
                let id = BlockId::new(index);
                let cleanup = id != exit && self.is_cleanup(id);
                if cleanup == cleanup_group {
                    *number = BlockId::new(next);
                    next += 1;
                    if cleanup {
                        order.push(id);
                    }
                }
            }
        }
    }

    pub(super) fn begin_invoke(
        &mut self,
        build: &mut Builder,
        cleanup: BlockId,
    ) -> LowerResult<()> {
        let landing = *self
            .cleanups
            .get_mut(&cleanup)
            .ok_or(Missing("exception cleanup block"))?
            .get_or_insert_with(|| {
                let landing = build.allocate_block();
                self.landings.push((landing, cleanup));
                landing
            });
        build.body.insts.push(if self.propagates {
            Inst::EhCleanup(landing)
        } else {
            Inst::EhTry(landing)
        });
        build.unwind_protected = true;
        Ok(())
    }

    pub(super) fn begin_cleanup(&self, block: BlockId, build: &mut Builder) -> Option<BlockId> {
        if !self.is_cleanup(block) {
            return None;
        }
        let landing = build.allocate_block();
        build.body.insts.push(Inst::EhTry(landing));
        build.unwind_protected = true;
        Some(landing)
    }

    pub(super) fn is_cleanup(&self, id: BlockId) -> bool {
        self.cleanups.contains_key(&id)
    }

    pub(super) fn abort_exit(&self) -> Option<BlockId> {
        self.exit.filter(|_| !self.propagates)
    }

    pub(super) fn begin_drop_scope(&self, build: &mut Builder) {
        build.begin_drop_sequence(self.propagates);
    }

    pub(super) fn end_drop_scope(
        &mut self,
        lower: &mut Lower<'_>,
        build: &mut Builder,
        normal: BlockId,
        cleanup: BlockId,
    ) -> LowerResult<End> {
        Ok(
            if let Some((exception, pending)) = build.end_drop_sequence()? {
                let done = build.allocate_block();
                let unwinding = build.allocate_block();
                build.end(End::Branch(pending, unwinding, done));
                build.current = unwinding;
                let slot = self.resume_slot(build);
                build.store(Ty::Ptr, exception, slot);
                build.end(End::Jump(cleanup));
                lower.finish_drop_handlers(build, self.propagates)?;
                build.current = done;
                End::Jump(normal)
            } else {
                End::Jump(normal)
            },
        )
    }

    pub(super) fn end_cleanup(
        landing: BlockId,
        next: End,
        lower: &mut Lower<'_>,
        build: &mut Builder,
    ) -> LowerResult<()> {
        build.end_unwind_region();
        build.end(next);
        build.current = landing;
        build.exception_for_termination();
        lower.terminate_unwind(build, true)?;
        build.end(End::Unreachable);
        Ok(())
    }

    fn resume_slot(&mut self, build: &mut Builder) -> Slot {
        *self.resume.get_or_insert_with(|| build.slot(Ty::Ptr))
    }

    pub(super) fn resume(&mut self, lower: &mut Lower<'_>, build: &mut Builder) -> LowerResult<()> {
        let slot = self.resume_slot(build);
        let exception = build.load(Ty::Ptr, slot);
        lower.resume_unwind(build, exception)?;
        Ok(())
    }

    pub(super) fn finish(self, build: &mut Builder) -> LowerResult<()> {
        for (landing, cleanup) in self.landings {
            build.current = landing;
            if self.propagates {
                let slot = self.resume.ok_or(Missing("exception resume slot"))?;
                let exception = build.exception();
                build.body.insts.push(Inst::EhEnd);
                build.store(Ty::Ptr, exception, slot);
            } else {
                build.exception_for_termination();
            }
            build.end(End::Jump(cleanup));
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(super) struct DropHandler {
    save: BlockId,
    stop: BlockId,
    done: BlockId,
}

impl Builder {
    pub(super) fn end_unwind_region(&mut self) {
        self.body.insts.push(Inst::EhEnd);
        self.unwind_protected = false;
    }

    pub(super) fn guard_with_runtime(
        &mut self,
        failed: Operand,
        runtime: Option<RuntimeCall>,
        arguments: impl IntoIterator<Item = Operand>,
    ) {
        let Some(runtime) = runtime else {
            self.guard(failed);
            return;
        };
        self.guard_with_effect(failed, |build| runtime.emit(build, arguments));
    }

    fn guard_with_effect<T>(&mut self, failed: Operand, emit: impl FnOnce(&mut Self) -> T) -> T {
        let panic = self.allocate_block();
        let next = self.allocate_block();
        self.end(End::Branch(failed, panic, next));
        self.current = panic;
        let emitted = emit(self);
        self.end(End::Unreachable);
        self.current = next;
        emitted
    }

    pub(super) fn begin_drop_sequence(&mut self, propagate: bool) {
        let slot = if let Some(slot) = self.pending_unwind {
            slot
        } else {
            let slot = self.slot(Ty::Ptr);
            self.pending_unwind = Some(slot);
            slot
        };
        self.store(Ty::Ptr, Operand::NULL, slot);
        self.drop_unwind = Some(propagate);
    }

    pub(super) fn end_drop_sequence(&mut self) -> LowerResult<Option<(Operand, Operand)>> {
        if self.drop_unwind.take().is_none() {
            return Ok(None);
        }
        let exception = self.load(
            Ty::Ptr,
            self.pending_unwind.ok_or(Missing("pending unwind slot"))?,
        );
        let pending = self.cmp(model::Cmp::Ne, Ty::Ptr, exception, Operand::NULL);
        Ok(Some((exception, pending)))
    }
}

impl Lower<'_> {
    pub(super) fn drop_call<const N: usize>(
        build: &mut Builder,
        target: Callee,
        signature: SignatureId,
        arguments: [Operand; N],
    ) -> LowerResult<()> {
        let Some(propagate) = build.drop_unwind else {
            build.call(target, signature, Ty::Void, arguments);
            return Ok(());
        };
        let slot = build.pending_unwind.ok_or(Missing("pending unwind slot"))?;
        let exception = build.load(Ty::Ptr, slot);
        let pending = build.cmp(model::Cmp::Ne, Ty::Ptr, exception, Operand::NULL);
        let normal = build.allocate_block();
        let cleanup = build.allocate_block();
        let save = build.allocate_block();
        let done = build.allocate_block();
        let stop = build.allocate_block();
        build.end(End::Branch(pending, cleanup, normal));
        build.current = normal;
        build.body.insts.push(if propagate {
            Inst::EhCleanup(save)
        } else {
            Inst::EhTry(save)
        });
        build.call(target, signature, Ty::Void, arguments);
        build.body.insts.push(Inst::EhEnd);
        build.end(End::Jump(done));
        build.current = cleanup;
        build.body.insts.push(Inst::EhTry(stop));
        build.call(target, signature, Ty::Void, arguments);
        build.body.insts.push(Inst::EhEnd);
        build.end(End::Jump(done));
        build.drop_handlers.push(DropHandler { save, stop, done });
        build.current = done;
        Ok(())
    }

    pub(super) fn finish_drop_handlers(
        &mut self,
        build: &mut Builder,
        propagate: bool,
    ) -> LowerResult<()> {
        let mut handlers = std::mem::take(&mut build.drop_handlers);
        if handlers.is_empty() {
            build.drop_handlers = handlers;
            return Ok(());
        }
        let abort = build.allocate_block();
        let slot = build.pending_unwind.ok_or(Missing("pending unwind slot"))?;
        for DropHandler { save, stop, done } in handlers.drain(..) {
            build.current = save;
            let exception = if propagate {
                let exception = build.exception();
                build.body.insts.push(Inst::EhEnd);
                exception
            } else {
                build.exception_for_termination()
            };
            build.store(Ty::Ptr, exception, slot);
            build.end(End::Jump(done));
            build.current = stop;
            build.exception_for_termination();
            build.end(End::Jump(abort));
        }
        build.current = abort;
        self.terminate_unwind(build, true)?;
        build.end(End::Unreachable);
        build.drop_handlers = handlers;
        Ok(())
    }

    pub(super) fn runtime_panic(
        &mut self,
        role: Role,
        source: Option<(&Body, super::super::NodeId, Option<ValueId>)>,
        build: &mut Builder,
    ) -> LowerResult<Option<RuntimeCall>> {
        if !self.unwind {
            return Ok(None);
        }
        self.panic_handler(role, source, build)
    }

    pub(super) fn guard_index_bounds(
        &mut self,
        build: &mut Builder,
        (body, node): (&Body, super::super::NodeId),
        failed: Operand,
        arguments: [Operand; 2],
    ) -> LowerResult<()> {
        let role = Role::PanicBoundsCheck;
        let source = Some((body, node, None));
        if self.unwind {
            let runtime = self.runtime_panic(role, source, build)?;
            build.guard_with_runtime(failed, runtime, arguments);
        } else if self.generator_result.is_some()
            && let Some(target) = self.panic_target(role)
        {
            build.guard_with_effect(failed, |build| -> LowerResult<()> {
                let caller = self
                    .source
                    .tracks_caller(target.0)
                    .then(|| self.caller_at(body, node, None, build))
                    .transpose()?;
                self.panic_call(target, caller)?.emit(build, arguments);
                Ok(())
            })?;
        } else {
            build.guard(failed);
        }
        Ok(())
    }

    pub(super) fn panic_handler(
        &mut self,
        role: Role,
        source: Option<(&Body, super::super::NodeId, Option<ValueId>)>,
        build: &mut Builder,
    ) -> LowerResult<Option<RuntimeCall>> {
        let Some(target) = self.panic_target(role) else {
            return Ok(None);
        };
        let caller = if self.source.tracks_caller(target.0) {
            let Some((body, source, value)) = source else {
                return Ok(None);
            };
            Some(self.caller_at(body, source, value, build)?)
        } else {
            None
        };
        Ok(Some(self.panic_call(target, caller)?))
    }

    pub(super) fn panic_target(&self, role: Role) -> Option<(DefId, TypeId)> {
        let graph = self.caller_graph?;
        let def = graph.role(role)?;
        let signature = if let Some(body) = self.index.get(&def)?.body {
            let BodyKind::Function(signature) =
                self.source.model.bodies[body.get() as usize - 1].kind
            else {
                return None;
            };
            signature
        } else {
            *self.imports.get(&def)?
        };
        Some((def, signature))
    }

    pub(super) fn panic_call(
        &mut self,
        (def, signature): (DefId, TypeId),
        caller: Option<Operand>,
    ) -> LowerResult<RuntimeCall> {
        Ok(RuntimeCall {
            target: Callee::Direct(Symbol::Rust(self.demand_rust(def)?)),
            signature: self.call_signature(signature, caller.is_some())?,
            caller,
        })
    }

    pub(super) fn terminate_unwind(
        &mut self,
        build: &mut Builder,
        during_cleanup: bool,
    ) -> LowerResult<()> {
        let role = if during_cleanup {
            Role::PanicInCleanup
        } else {
            Role::PanicCannotUnwind
        };
        if let Some(runtime) = self.runtime_panic(role, None, build)? {
            runtime.emit(build, []);
            return Ok(());
        }
        let signature = self.demand_abort()?;
        build.call(Callee::Direct(Symbol::Abort), signature, Ty::Void, []);
        Ok(())
    }

    pub(super) fn resume_unwind(
        &mut self,
        build: &mut Builder,
        exception: Operand,
    ) -> LowerResult<()> {
        let signature = if let Some(signature) = self.unwind_resume {
            signature
        } else {
            let signature = self.program.signature([Ty::Ptr], Ty::Void, true)?;
            self.unwind_resume = Some(signature);
            self.demand(Symbol::UnwindResume);
            signature
        };
        build.call(
            Callee::Direct(Symbol::UnwindResume),
            signature,
            Ty::Void,
            [exception],
        );
        Ok(())
    }
}
