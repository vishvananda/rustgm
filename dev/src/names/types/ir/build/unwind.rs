use super::{
    BinaryOp, Body, BodyKind, Builder, Instruction, LocalId, NodeId, Place, ProjectionId, ReadKind,
    Rvalue, Shape, Terminator, TypeId, UnaryOp, ValueId,
};

use crate::names::source_bindings::Role;
use crate::names::types::store::Primitive;

enum OperationPoint {
    Value(ValueId),
    Bounds(ProjectionId),
    Drop(Option<LocalId>),
}

impl Builder<'_> {
    pub(super) fn invalidate_unwind_scope(&mut self, instruction: Instruction) {
        let owned_value = match instruction {
            Instruction::Store(_, value) => Some(value),
            Instruction::Eval(value)
                if matches!(
                    self.model.value(&self.body, value).kind,
                    Rvalue::Read(_, ReadKind::Move)
                ) =>
            {
                Some(value)
            }
            Instruction::TransferTemporary(_) => {
                self.scratch.unwind_scopes.clear();
                None
            }
            _ => None,
        };
        if owned_value.is_some_and(|value| {
            self.typed
                .types
                .storage_needs_drop(self.model.value(&self.body, value).ty)
        }) {
            // The same lexical scope can hold different owners before and
            // after a move or replacement. Keep their cleanup proofs separate.
            self.scratch.unwind_scopes.clear();
        }
    }

    pub(super) fn value_unwind_edge(&mut self, source: NodeId, kind: Rvalue, value: ValueId) {
        let role = match kind {
            Rvalue::Call { signature, .. } => {
                return self.call_unwind_edge(source, signature, value);
            }
            Rvalue::InlineAssembly(template, _)
                if self.typed.inline_assembly.as_ref().unwrap()[template as usize].may_unwind() =>
            {
                return self.effect_unwind_edge(source, value);
            }
            Rvalue::Binary(op, ..) => match op {
                BinaryOp::Add => Role::PanicAddOverflow,
                BinaryOp::Sub => Role::PanicSubOverflow,
                BinaryOp::Mul => Role::PanicMulOverflow,
                BinaryOp::Div => Role::PanicDivZero,
                BinaryOp::Rem => Role::PanicRemZero,
                BinaryOp::Shl => Role::PanicShlOverflow,
                BinaryOp::Shr => Role::PanicShrOverflow,
                _ => return,
            },
            Rvalue::Unary(UnaryOp::Negate, _, false) => Role::PanicNegOverflow,
            _ => return,
        };
        if matches!(
            self.typed.types.get(self.model.value(&self.body, value).ty),
            Shape::Primitive(Primitive::Integer(_))
        ) {
            self.guard_unwind_edge(source, role, OperationPoint::Value(value));
        }
    }

    pub(super) fn bounds_unwind_edge(&mut self, source: NodeId, projection: ProjectionId) {
        let value = self.value;
        self.guard_unwind_edge(
            source,
            Role::PanicBoundsCheck,
            OperationPoint::Bounds(projection),
        );
        self.value = value;
    }

    fn guard_unwind_edge(&mut self, source: NodeId, role: Role, operation: OperationPoint) {
        if self.graph.source_options.unwind
            && let BodyKind::Function(signature) = self.body.kind
            && self.graph.role(role).is_some()
            && (self.scope_has_owned_storage(0..self.scratch.storage.len())
                || matches!(self.typed.types.get(signature), Shape::Function { abi, .. } if !abi.permits_unwind()))
        {
            self.unwind_edge(source, self.scratch.storage.len(), operation);
        }
    }

    fn call_unwind_edge(&mut self, source: NodeId, signature: TypeId, value: ValueId) {
        if !self.can_unwind_call(signature) {
            return;
        }
        self.effect_unwind_edge(source, value);
    }

    fn effect_unwind_edge(&mut self, source: NodeId, value: ValueId) {
        let BodyKind::Function(owner) = self.body.kind else {
            return;
        };
        if !self.explicit_unwind_boundaries()
            && self.graph.source_options.unwind
            && matches!(self.typed.types.get(owner), Shape::Function { abi, .. } if abi.permits_unwind())
            && !self.scope_has_owned_storage(0..self.scratch.storage.len())
        {
            // The original runtime can cross this frame directly.
            return;
        }
        self.unwind_edge(
            source,
            self.scratch.storage.len(),
            OperationPoint::Value(value),
        );
    }

    pub(super) fn can_unwind_call(&self, signature: TypeId) -> bool {
        let Shape::Function { abi, .. } = self.typed.types.get(signature) else {
            unreachable!();
        };
        abi.is_ffi_unwind() || self.graph.source_options.unwind && abi.permits_unwind()
    }

    pub(super) fn scope_has_owned_storage(&self, range: std::ops::Range<usize>) -> bool {
        self.body.has(Body::DESTRUCTION)
            && self.scratch.storage[range].iter().rev().any(|&local| {
                let ty = self.model.locals[self.body.locals.first() + local.index()].ty;
                self.typed.types.storage_needs_drop(ty)
            })
    }

    pub(super) fn can_unwind_drops(&self) -> bool {
        self.model.native_calls
            && self.graph.source_options.unwind
            && self.body.has(Body::DESTRUCTION)
            && matches!(self.body.kind, BodyKind::Function(_))
    }

    pub(super) fn explicit_unwind_boundaries(&self) -> bool {
        // Standalone LowIR units expose the lexical unwind boundaries.
        // Whole-source programs can omit handlers with no action.
        !self.graph.has_source_sysroot()
            || self.graph.source_provider() && !self.graph.compact_layout()
    }

    pub(super) fn begin_drop_scope(&mut self, source: NodeId) {
        let value = self.value;
        let start = self.block(source);
        self.terminate(source, Terminator::Jump(start));
        self.enter(start);
        self.value = value;
    }

    pub(super) fn end_drop_scope(&mut self, remaining: usize, source: NodeId) {
        self.end_drop_scope_with_result(remaining, source, None);
    }

    pub(super) fn end_drop_scope_with_result(
        &mut self,
        remaining: usize,
        source: NodeId,
        result: Option<LocalId>,
    ) {
        let value = self.value;
        self.unwind_edge(source, remaining, OperationPoint::Drop(result));
        self.value = value;
    }

    pub(super) fn replace_storage(
        &mut self,
        source: NodeId,
        place: Place,
        value: ValueId,
        held: Option<LocalId>,
    ) {
        let drops = self.can_unwind_drops()
            && self
                .typed
                .types
                .storage_needs_drop(self.model.value(&self.body, value).ty);
        if drops {
            self.begin_drop_scope(source);
        }
        self.emit(source, Instruction::Store(place, value));
        if let Some(local) = held {
            self.emit(source, Instruction::TransferTemporary(local));
        }
        if drops {
            self.end_drop_scope(self.scratch.storage.len(), source);
        }
    }

    fn unwind_edge(&mut self, source: NodeId, remaining: usize, operation: OperationPoint) {
        let BodyKind::Function(owner) = self.body.kind else {
            unreachable!();
        };
        let Shape::Function { abi, .. } = self.typed.types.get(owner) else {
            unreachable!();
        };
        let propagates = self.graph.source_options.unwind && abi.permits_unwind();
        let (exit, new_exit) = match self.unwind_exit {
            Some(exit) => (exit, false),
            None => {
                let exit = self.block(source);
                self.unwind_exit = Some(exit);
                (exit, true)
            }
        };
        let normal = self.block(source);
        let storage = self.scratch.storage[..remaining].last().copied();
        let result = match operation {
            OperationPoint::Drop(result) => result,
            _ => None,
        };
        let shared = storage.filter(|_| {
            (!matches!(operation, OperationPoint::Drop(_)) || !self.explicit_unwind_boundaries())
                && !self.split_storage
                && !self.arena.has_super_let
        });
        let (cleanup, new_cleanup) = if let Some(&cleanup) =
            shared.and_then(|local| self.scratch.unwind_scopes.get(&local))
        {
            (cleanup, false)
        } else if result.is_none() && !self.scope_has_owned_storage(0..remaining) {
            (exit, false)
        } else {
            let cleanup = self.block(source);
            if let Some(local) = shared {
                self.scratch.unwind_scopes.insert(local, cleanup);
            }
            (cleanup, true)
        };
        self.terminate(
            source,
            match operation {
                OperationPoint::Value(value) => Terminator::Invoke(value, normal, cleanup),
                OperationPoint::Bounds(projection) => {
                    Terminator::CheckBounds(projection, normal, cleanup)
                }
                OperationPoint::Drop(_) => Terminator::DropScope(normal, cleanup),
            },
        );
        if new_cleanup {
            self.enter(cleanup);
            if let Some(result) = result {
                self.emit(source, Instruction::Dead(result));
            }
            self.emit_ordered_storage_ends(0, remaining, source);
            self.terminate(source, Terminator::Jump(exit));
        }
        if new_exit {
            self.enter(exit);
            self.terminate(
                source,
                if propagates {
                    Terminator::Resume
                } else {
                    Terminator::TerminateUnwind
                },
            );
        }
        self.enter(normal);
    }
}
