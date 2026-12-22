use super::super::{Block, Instruction, Model};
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

enum Landing {
    Propagate,
    Local(Option<BlockId>),
}

#[derive(Default)]
pub(super) struct Exceptions {
    cleanups: HashMap<BlockId, Landing>,
    landings: Vec<(BlockId, BlockId)>,
    resume: Option<Slot>,
    cleanup_abort: Option<BlockId>,
    propagates: bool,
    exit: Option<BlockId>,
}

#[derive(Default)]
pub(super) struct BlockLayout {
    pub(super) order: Vec<BlockId>,
    pub(super) numbers: Vec<BlockId>,
    traversal: super::super::flow::Traversal,
}

fn bookkeeping(instruction: Instruction) -> bool {
    matches!(
        instruction,
        Instruction::Live(_)
            | Instruction::Dead(_)
            | Instruction::EndStorage { .. }
            | Instruction::TransferTemporary(_)
            | Instruction::EndBorrowedTemporary(_)
            | Instruction::RequireDestruction(_)
    )
}

// A generic owner may have required an unwind edge before drop elaboration.
// The builder points it either at the shared exit or at a storage cleanup
// that jumps there. Only bypass bookkeeping that emits no code. In particular
// a terminating ABI boundary and a partial drop both need their handlers.
fn resumes_without_cleanup(model: &Model, blocks: &[Block], id: BlockId) -> bool {
    let inert = |block: &Block| {
        model
            .statements(block)
            .iter()
            .all(|statement| bookkeeping(statement.kind))
    };
    let cleanup = &blocks[id.index()];
    let exit = match cleanup.terminator {
        Terminator::Jump(next) if inert(cleanup) => &blocks[next.index()],
        _ => cleanup,
    };
    matches!(exit.terminator, Terminator::Resume) && inert(exit)
}

// One whole-value drop emits one call. It can propagate directly if it
// is the only operation in the scope and the exceptional exit is empty.
// A partial drop can emit multiple calls. A replacement store may have to
// complete even when dropping the old value panics.
fn needs_drop_region(steps: impl Iterator<Item = Instruction>, direct: bool) -> bool {
    let mut actions = steps.filter(|&step| !bookkeeping(step));
    match actions.next() {
        Some(Instruction::Destroy(_)) => !direct || actions.next().is_some(),
        Some(Instruction::DestroyParts(_)) => true,
        _ => actions
            .any(|step| matches!(step, Instruction::Destroy(_) | Instruction::DestroyParts(_))),
    }
}

#[cfg(test)]
#[test]
fn single_drop_can_propagate_only_when_no_work_remains() {
    use super::super::LocalId;

    let dead = Instruction::Dead(LocalId::new(0));
    let drop = Instruction::Destroy(0);
    let parts = Instruction::DestroyParts(0);
    let flag = Instruction::DropFlag(0, false);
    assert!(!needs_drop_region([dead].into_iter(), false));
    assert!(!needs_drop_region([dead, drop, dead].into_iter(), true));
    assert!(needs_drop_region([drop].into_iter(), false));
    assert!(needs_drop_region([parts].into_iter(), true));
    assert!(needs_drop_region([drop, dead, drop].into_iter(), true));
    assert!(needs_drop_region([drop, flag].into_iter(), true));
    assert!(needs_drop_region([flag, drop].into_iter(), true));
}

#[cfg(test)]
#[test]
fn hosted_invoke_skips_only_empty_unwind_paths() {
    use super::super::{LocalId, NodeId, ProjectionId, Statement};

    // A runtime catch cannot distinguish direct propagation from catching
    // and resuming the same payload. Check the emitted region here.
    let source = NodeId::new(0);
    let entry = BlockId::new(0);
    let cleanup = BlockId::new(1);
    let exit = BlockId::new(2);
    let bounds = BlockId::new(3);
    let normal = BlockId::new(4);
    let block = |statements, terminator| Block {
        statements,
        terminator,
        source,
    };
    let protected = |direct, action, end| {
        let mut model = Model::default();
        model.statements.push(Statement {
            source,
            kind: action,
        });
        let blocks = [
            block(0..0, Terminator::Invoke(ValueId::new(0), bounds, cleanup)),
            block(0..1, Terminator::Jump(exit)),
            block(1..1, end),
            block(
                1..1,
                Terminator::CheckBounds(ProjectionId::new(0), normal, cleanup),
            ),
            block(1..1, Terminator::Return(ValueId::new(0))),
        ];
        let mut exceptions = Exceptions::collect(
            &model,
            &blocks,
            &[entry, bounds, normal, cleanup, exit],
            direct,
        );
        let mut build = Builder::new(blocks.len());
        let result = exceptions.begin_invoke(&mut build, cleanup);
        assert!(matches!(result, Ok(active) if active == build.unwind_protected));
        assert_eq!(build.unwind_protected, !build.body.insts.is_empty());
        build.unwind_protected
    };
    let dead = Instruction::Dead(LocalId::new(0));
    assert!(!protected(true, dead, Terminator::Resume));
    assert!(protected(false, dead, Terminator::Resume));
    assert!(protected(true, dead, Terminator::TerminateUnwind));
    assert!(protected(true, Instruction::Destroy(0), Terminator::Resume));
    assert!(protected(
        true,
        Instruction::DestroyParts(0),
        Terminator::Resume
    ));
}

#[cfg(test)]
#[test]
fn single_drop_keeps_the_normal_successor_out_of_the_handler() {
    // An executable can observe the panic and the replacement, but
    // cannot tell which continuation is reachable from the handler.
    let normal = BlockId::new(1);
    let cleanup = BlockId::new(2);
    for replace in [false, true] {
        let mut build = Builder::new(3);
        build.mode = model::CodegenMode::Hosted;
        build.begin_drop_sequence(true);
        let save = build.allocate_block();
        let done = build.allocate_block();
        build.end(End::Jump(done));
        build.current = done;
        let slot = build.slot(Ty::Ptr);
        let mut exceptions = Exceptions::default();
        let handler = DropHandler {
            save,
            stop: None,
            done,
        };
        let mut finish =
            |build: &mut Builder| exceptions.finish_single_drop(build, normal, cleanup);
        build.drop_handlers.push(handler);
        build.unwind_protected = true;
        assert!(finish(&mut build).is_none());
        build.unwind_protected = false;
        build.drop_handlers.push(handler);
        assert!(finish(&mut build).is_none());
        build.drop_handlers.pop();
        build.store(Ty::Ptr, Operand::NULL, slot);
        build.store(Ty::Ptr, Operand::NULL, slot);
        assert!(finish(&mut build).is_none());
        build.body.insts.pop();
        if !replace {
            build.body.insts.pop();
        }
        let landing = build.body.insts.len();
        assert!(matches!(finish(&mut build), Some(End::Jump(next)) if next == cleanup));
        assert!(matches!(
            build.body.blocks.last().map(|block| &block.terminator),
            Some(End::Jump(next)) if *next == normal
        ));
        assert_eq!(build.current, save);
        assert!(build.drop_handlers.is_empty());
        assert!(build.drop_unwind.is_none());
        let saved = &build.body.insts[landing..];
        if replace {
            assert!(matches!(
                saved,
                [Inst::Exception(_), Inst::EhEnd, Inst::Store(_, _, model::Memory::Slot(place)), Inst::Store(..)] if *place == slot
            ));
        } else {
            assert!(matches!(
                saved,
                [Inst::Exception(_), Inst::EhEnd, Inst::Store(..)]
            ));
        }
    }
}

impl Exceptions {
    pub(super) fn collect(
        model: &Model,
        blocks: &[Block],
        order: &[BlockId],
        direct_unwind: bool,
    ) -> Self {
        let mut exceptions = Self::default();
        for &id in order {
            match blocks[id.index()].terminator {
                Terminator::Invoke(_, _, cleanup)
                | Terminator::CheckBounds(_, _, cleanup)
                | Terminator::DropScope(_, cleanup) => {
                    exceptions.cleanups.entry(cleanup).or_insert_with(|| {
                        if direct_unwind && resumes_without_cleanup(model, blocks, cleanup) {
                            Landing::Propagate
                        } else {
                            Landing::Local(None)
                        }
                    });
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

    pub(super) fn layout(&self, blocks: &[Block], layout: &mut BlockLayout) {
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
    ) -> LowerResult<bool> {
        let Landing::Local(slot) = self
            .cleanups
            .get_mut(&cleanup)
            .ok_or(Missing("exception cleanup block"))?
        else {
            return Ok(false);
        };
        let landing = *slot.get_or_insert_with(|| {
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
        Ok(true)
    }

    pub(super) fn begin_drops(
        &self,
        model: &Model,
        block: &Block,
        id: BlockId,
        build: &mut Builder,
    ) -> Option<BlockId> {
        let cleanup = self.is_cleanup(id);
        if !cleanup && !matches!(block.terminator, Terminator::DropScope(..)) {
            return None;
        }
        let direct = !cleanup
            && matches!(block.terminator, Terminator::DropScope(_, target)
            if matches!(self.cleanups.get(&target), Some(Landing::Propagate)));
        let steps = model
            .statements(block)
            .iter()
            .map(|statement| statement.kind);
        if !needs_drop_region(steps, direct) {
            return None;
        }
        if matches!(block.terminator, Terminator::DropScope(..)) {
            build.begin_drop_sequence(self.propagates);
        }
        if !cleanup {
            return None;
        }
        let landing = build.allocate_block();
        build.body.insts.push(Inst::EhTry(landing));
        build.unwind_protected = true;
        Some(landing)
    }

    fn is_cleanup(&self, id: BlockId) -> bool {
        self.cleanups.contains_key(&id)
    }

    pub(super) fn abort_exit(&self) -> Option<BlockId> {
        self.exit.filter(|_| !self.propagates)
    }

    // After a single destructor, a panic must go to cleanup and only a
    // normal return can continue. Sharing a block that tests a pending
    // exception would make the ordinary continuation reachable from the
    // handler. A replacement, if present, must be installed on both exits.
    fn finish_single_drop(
        &mut self,
        build: &mut Builder,
        normal: BlockId,
        cleanup: BlockId,
    ) -> Option<End> {
        if build.mode != model::CodegenMode::Hosted
            || build.unwind_protected
            || build.drop_unwind != Some(true)
        {
            return None;
        }
        let [
            DropHandler {
                save,
                stop: None,
                done,
            },
        ] = build.drop_handlers[..]
        else {
            return None;
        };
        if build.current != done {
            return None;
        }
        // Only duplicate one nonthrowing write. Its operands precede the
        // void drop call, so they dominate both the return and the landing.
        let first = build.body.blocks.last()?.end as usize;
        let write = match build.body.insts[first..] {
            [] => None,
            [Inst::Store(ty, value, place)] => Some(Inst::Store(ty, value, place)),
            [Inst::CopyObj(index)] => Some(Inst::CopyObj(index)),
            _ => return None,
        };
        build.drop_unwind = None;
        build.drop_handlers.clear();
        build.end(End::Jump(normal));
        build.current = save;
        let exception = build.exception();
        build.body.insts.push(Inst::EhEnd);
        build.body.insts.extend(write);
        let slot = self.resume_slot(build);
        build.store(Ty::Ptr, exception, slot);
        Some(End::Jump(cleanup))
    }

    pub(super) fn end_drop_scope(
        &mut self,
        lower: &mut Lower<'_>,
        build: &mut Builder,
        normal: BlockId,
        cleanup: BlockId,
    ) -> LowerResult<End> {
        if let Some(end) = self.finish_single_drop(build, normal, cleanup) {
            return Ok(end);
        }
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
        &mut self,
        landing: BlockId,
        next: End,
        lower: &mut Lower<'_>,
        build: &mut Builder,
    ) -> LowerResult<()> {
        build.end_unwind_region();
        build.end(next);
        build.current = landing;
        build.exception_for_termination();
        if lower.program.hosted() && self.cleanups.len() > 1 {
            let abort = *self
                .cleanup_abort
                .get_or_insert_with(|| build.allocate_block());
            build.end(End::Jump(abort));
        } else {
            lower.terminate_unwind(build, true)?;
            build.end(End::Unreachable);
        }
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

    pub(super) fn finish(self, lower: &mut Lower<'_>, build: &mut Builder) -> LowerResult<()> {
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
        if let Some(abort) = self.cleanup_abort {
            build.current = abort;
            lower.terminate_unwind(build, true)?;
            build.end(End::Unreachable);
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(super) struct DropHandler {
    save: BlockId,
    stop: Option<BlockId>,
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
        self.drop_entry = Some(self.current);
    }

    fn pending_drop_path(&mut self, hosted: bool) -> LowerResult<Option<BlockId>> {
        // In the block that just cleared the slot the first destructor
        // cannot be unwinding yet. Even the first *emitted* call in a
        // different block can be a loop body or an async cleanup.
        if hosted && self.drop_entry.take() == Some(self.current) {
            return Ok(None);
        }
        let slot = self.pending_unwind.ok_or(Missing("pending unwind slot"))?;
        let exception = self.load(Ty::Ptr, slot);
        let pending = self.cmp(model::Cmp::Ne, Ty::Ptr, exception, Operand::NULL);
        let normal = self.allocate_block();
        let cleanup = self.allocate_block();
        self.end(End::Branch(pending, cleanup, normal));
        self.current = normal;
        Ok(Some(cleanup))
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
        &self,
        build: &mut Builder,
        target: Callee,
        signature: SignatureId,
        arguments: [Operand; N],
    ) -> LowerResult<()> {
        let Some(propagate) = build.drop_unwind else {
            build.call(target, signature, Ty::Void, arguments);
            return Ok(());
        };
        let cleanup = build.pending_drop_path(self.program.hosted())?;
        let save = build.allocate_block();
        let done = build.allocate_block();
        build.body.insts.push(if propagate {
            Inst::EhCleanup(save)
        } else {
            Inst::EhTry(save)
        });
        build.call(target, signature, Ty::Void, arguments);
        build.body.insts.push(Inst::EhEnd);
        build.end(End::Jump(done));
        let stop = cleanup.map(|cleanup| {
            // A second panic always terminates. Unlike a saved exception
            // it needs no continuation specific to the call site.
            let shared = build
                .drop_handlers
                .last()
                .and_then(|handler| handler.stop)
                .filter(|_| self.program.hosted());
            let stop = shared.unwrap_or_else(|| build.allocate_block());
            build.current = cleanup;
            build.body.insts.push(Inst::EhTry(stop));
            build.call(target, signature, Ty::Void, arguments);
            build.body.insts.push(Inst::EhEnd);
            build.end(End::Jump(done));
            stop
        });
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
        let mut emitted = None;
        let mut abort = None;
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
            if stop != emitted
                && let Some(stop) = stop
            {
                let abort = *abort.get_or_insert_with(|| build.allocate_block());
                build.current = stop;
                build.exception_for_termination();
                build.end(End::Jump(abort));
                emitted = Some(stop);
            }
        }
        if let Some(abort) = abort {
            build.current = abort;
            self.terminate_unwind(build, true)?;
            build.end(End::Unreachable);
        }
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
