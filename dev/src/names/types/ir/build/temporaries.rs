use super::{
    Body, Builder, Instruction, LocalId, LocalRole, NodeId, Place, ReadKind, Rvalue, Shape,
    Statement, Syntax, TemporaryEnd, TypeId, UnaryOp, ValueId,
};
use crate::names::types::ir::build::BuildResult;
use crate::source::{Missing, output_index};

pub(super) enum ExtensionTask {
    Visit(NodeId),
    Backing(NodeId),
    SuperInitializer(NodeId, Option<NodeId>),
    SuperBinding(NodeId),
}

impl Builder<'_> {
    pub(super) fn end_storage(&mut self, scope: usize, source: NodeId) {
        let end = self.scratch.storage.len();
        let split = self.can_unwind_drops() && self.scope_has_owned_storage(scope..end);
        self.emit_ordered_storage_ends(scope, end, source);
        if split {
            self.storage_plan.unwind_exit = true;
            self.end_drop_scope(scope, source);
        }
    }

    pub(super) fn end_block_expression(&mut self, scope: usize, source: NodeId) {
        let end = self.scratch.storage.len();
        if self.current.is_some()
            && self.can_unwind_drops()
            && self.explicit_unwind_boundaries()
            && let Some(value) = self.value
            && self
                .typed
                .types
                .storage_needs_drop(self.model.value(&self.body, value).ty)
            && !self.scope_has_owned_storage(scope..end)
        {
            // Preserve the ownership snapshot after evaluating a block
            // that forwards its result. A block that drops locals keeps
            // its result in transit until those destructors finish.
            let result = self.temporary_local(source, value);
            self.scratch.short_drops.pop();
            self.emit_storage_ends(scope, end, source);
            self.end_drop_scope_with_result(scope, source, Some(result));
            self.emit(source, Instruction::TransferTemporary(result));
            self.scratch.storage.truncate(scope);
        } else {
            self.end_scope(scope, source);
        }
    }

    pub(super) fn emit_storage_ends(&mut self, scope: usize, mut end: usize, source: NodeId) {
        while end > scope {
            let local = self.scratch.storage[end - 1];
            if let Some(group) = self.scratch.super_cleanup.group(local) {
                if group.first == local {
                    self.emit_super_cleanup(source, group);
                }
                end -= 1;
                continue;
            }
            // Ordinary locals follow the active storage links, including
            // gaps left by other paths or scopes.
            let (start, instruction) = self.storage_end_run(scope, end);
            self.emit(source, instruction);
            end = start;
        }
    }

    pub(super) fn emit_ordered_storage_ends(
        &mut self,
        scope: usize,
        mut end: usize,
        source: NodeId,
    ) {
        if scope == end || self.scratch.legacy_temporaries.is_empty() {
            self.emit_storage_ends(scope, end, source);
            return;
        }
        let mut events = std::mem::take(&mut self.scratch.storage_end_events);
        let storage = &self.scratch.storage[scope..end];
        let temporaries = &self.scratch.legacy_temporaries;
        let first = temporaries.partition_point(|&(local, _)| local < storage[0]);
        for &(local, tail_scope) in &temporaries[first..] {
            if local > storage[storage.len() - 1] {
                break;
            }
            if let Ok(position) = storage.binary_search(&local) {
                // A borrowed tail temporary belongs to the surrounding
                // full expression. Its block locals expire before it.
                let boundary = storage[..position].partition_point(|&local| local < tail_scope);
                events.push((scope + position + 1, None));
                events.push((scope + boundary, Some(local)));
            }
        }
        events.sort_unstable();
        while let Some((position, deferred)) = events.pop() {
            self.emit_storage_ends(position, end, source);
            end = position;
            if let Some(local) = deferred {
                self.emit(source, Instruction::Dead(local));
            } else {
                end -= 1;
            }
        }
        self.emit_storage_ends(scope, end, source);
        self.scratch.storage_end_events = events;
    }

    pub(super) fn before_2024(&self, source: NodeId) -> bool {
        self.graph
            .edition_at(self.body.source.file, self.arena.node(source).span.start)
            < crate::edition::Edition::E2024
    }

    pub(super) fn end_legacy_tail(
        &mut self,
        source: NodeId,
        scope: usize,
        tail: usize,
        short: usize,
    ) {
        if self.current.is_none() || self.scratch.short_drops.len() == short {
            self.end_scope(scope, source);
            return;
        }
        // Locals declared by this block expire here. The still-active tail
        // temporaries belong to the surrounding full expression.
        let can_unwind = self.can_unwind_drops();
        let mut split = can_unwind && self.scope_has_owned_storage(scope..tail);
        let mut temporaries = std::mem::take(&mut self.scratch.tail_storage);
        let mut short = self.scratch.short_drops[short..].iter().rev().peekable();
        for &local in self.scratch.storage[tail..].iter().rev() {
            while short
                .peek()
                .is_some_and(|&&(_, temporary)| temporary > local)
            {
                short.next();
            }
            if short
                .peek()
                .is_some_and(|&&(_, temporary)| temporary == local)
            {
                temporaries.push(local);
            } else {
                if can_unwind && !split {
                    let ty = self.model.locals[self.body.locals.first() + local.index()].ty;
                    split = self.typed.types.storage_needs_drop(ty);
                }
                self.model.statements.push(Statement {
                    source,
                    kind: Instruction::Dead(local),
                });
            }
        }
        self.emit_storage_ends(scope, tail, source);
        self.scratch.storage.truncate(scope);
        self.storage_plan.split |= !temporaries.is_empty();
        self.scratch.storage.extend(temporaries.drain(..).rev());
        self.scratch.tail_storage = temporaries;
        if split {
            // These tail temporaries survive the local drops on the normal
            // edge. Include them with the outer locals on the unwind edge.
            self.storage_plan.unwind_exit = true;
            self.end_drop_scope(self.scratch.storage.len(), source);
        }
    }

    pub(super) fn end_call_temporaries(&mut self, start: usize) -> BuildResult<()> {
        let first = self.body.values.first();
        for temp in self.scratch.call_temporaries.drain(start..) {
            if let Some(block) = self.current {
                if self
                    .model
                    .promoted_temporaries
                    .contains_key(&(first + temp.index()))
                {
                    continue;
                }
                let entry = self.model.temporary_ends.entry(temp);
                if let std::collections::hash_map::Entry::Vacant(entry) = entry {
                    entry.insert(TemporaryEnd {
                        block,
                        statement: output_index(self.model.statements.len())?,
                    });
                } else {
                    continue;
                }
                if !self.block_tail && self.body.has(Body::DESTRUCTION) {
                    self.model.statements.push(Statement {
                        source: self.body.source.node,
                        kind: Instruction::EndBorrowedTemporary(temp),
                    });
                }
            }
        }
        Ok(())
    }
    pub(super) fn materialize_temporary(&mut self, source: NodeId, promoted: bool) {
        self.place = if let Some(value) = self.value.take() {
            let ty = self.model.value(&self.body, value).ty;
            if promoted {
                // The constant evaluator owns this backing storage. It
                // does not enter an executable scope that drops the value.
                Some(Place::Temporary(value))
            } else if let Some(&Some(local)) = self.scratch.extended_temporaries.get(&source) {
                self.scratch.super_cleanup.activate(local);
                let binding = &mut self.model.locals[self.body.locals.first() + local.index()];
                if matches!(binding.role, LocalRole::Temporary(None)) {
                    binding.role = LocalRole::Temporary(Some(value));
                }
                self.emit(source, Instruction::Store(Place::Local(local), value));
                Some(Place::Local(local))
            } else if (self.legacy_tail_scope.is_none() || !self.typed.types.storage_needs_drop(ty))
                && let Some(local) = self.borrowed_join_storage(value, ty)
            {
                Some(Place::Local(local))
            } else if self.model.plan_destruction
                && self.typed.types.storage_needs_drop(ty)
                && !self.body.drop_free_scrutinee(self.typed, source)
            {
                let position = self.scratch.storage.len();
                let local = self.temporary_local(source, value);
                self.scratch.super_cleanup.temporary(local, position);
                if let Some(scope) = self.legacy_tail_scope
                    && self.scratch.super_cleanup.group(local).is_none()
                {
                    self.scratch.legacy_temporaries.push((local, scope));
                }
                Some(Place::Local(local))
            } else {
                if self.scratch.extended_temporaries.contains_key(&source) {
                    // Calls used to form the place, such as overloaded indexing,
                    // share the initializer's lifetime extension.
                    self.scratch.extended_values.insert(value);
                } else if self.block_tail {
                    self.scratch.call_temporaries.push(value);
                }
                Some(Place::Temporary(value))
            }
        } else {
            None
        };
    }

    fn borrowed_join_storage(&mut self, value: ValueId, ty: TypeId) -> Option<LocalId> {
        if !self.graph.source_options.bodies.portable || self.typed.types.has_regions(ty) {
            return None;
        }
        let Rvalue::Read(Place::Local(local), ReadKind::Move) =
            self.model.value(&self.body, value).kind
        else {
            return None;
        };
        if self.scratch.storage.last() != Some(&local)
            || !matches!(
                self.model.locals[self.body.locals.first() + local.index()].role,
                LocalRole::Merge
            )
            || self.model.values.len() != self.body.values.first() + value.index() + 1
            || !self.model.statements.last().is_some_and(
                |statement| matches!(statement.kind, Instruction::Eval(id) if id == value),
            )
        {
            return None;
        }
        // The join already owns its result in the enclosing expression's
        // scope. Borrow that place and retain the owner's end-of-scope event.
        self.model.statements.pop();
        self.model.values.pop();
        self.value = None;
        Some(local)
    }

    pub(super) fn temporary_local(&mut self, source: NodeId, value: ValueId) -> LocalId {
        let ty = self.model.value(&self.body, value).ty;
        let storage = self.scratch.storage.len();
        let local = self.local(source, ty, None, LocalRole::Temporary(Some(value)));
        self.emit(source, Instruction::Store(Place::Local(local), value));
        self.scratch.short_drops.push((storage, local));
        local
    }

    pub(super) fn hold_value(&mut self, source: NodeId, value: ValueId) -> Option<LocalId> {
        // A later operand can exit through explicit control flow or unwind.
        // The operand belongs to its expression, inside the temporary scope.
        (self.storage_plan.explicit_transfers
            && self
                .typed
                .types
                .storage_needs_drop(self.model.value(&self.body, value).ty))
        .then(|| self.temporary_local(source, value))
    }

    pub(super) fn hold_for_transfer(&mut self, source: NodeId, value: ValueId) {
        if let Some(local) = self.hold_value(source, value) {
            self.scratch.pending_transfers.insert(value, local);
        }
    }

    pub(super) fn finish_transfer(&mut self, source: NodeId, value: ValueId, transferred: bool) {
        if let Some(local) = self.scratch.pending_transfers.remove(&value)
            && transferred
        {
            self.emit(source, Instruction::TransferTemporary(local));
        }
    }

    pub(super) fn end_short_drops(&mut self, source: NodeId, start: usize) -> BuildResult<()> {
        let scope = self.current.is_some()
            && self.can_unwind_drops()
            && (self.scratch.short_drops.len() > start
                || self.explicit_unwind_boundaries()
                    && matches!(self.syntax(self.pattern(source)), Syntax::Let { value: Some(value), .. }
                        if self.typed.types.storage_needs_drop(self.ty(value))));
        if !self.scratch.legacy_temporaries.is_empty()
            && let Some(&(_, first)) = self.scratch.short_drops.get(start)
        {
            let temporaries = &mut self.scratch.legacy_temporaries;
            let keep = temporaries.partition_point(|&(local, _)| local < first);
            temporaries.truncate(keep);
        }
        while self.scratch.short_drops.len() > start {
            let (index, local) = self
                .scratch
                .short_drops
                .pop()
                .ok_or(Missing("temporary destructor"))?;
            if self.current.is_some()
                && self.scratch.super_cleanup.group(local).is_none()
                && (self.scratch.storage.get(index) == Some(&local)
                    || self.storage_plan.split
                        && self.scratch.storage.binary_search(&local).is_ok())
            {
                self.emit(source, Instruction::Dead(local));
            }
        }
        if scope {
            self.end_drop_scope(self.scratch.storage.len(), source);
        }
        Ok(())
    }

    pub(super) fn extend_temporary_places(&mut self, root: NodeId, pattern: NodeId) {
        use ExtensionTask::{Backing, SuperBinding, SuperInitializer, Visit};
        let mut work = std::mem::take(&mut self.scratch.extension_work);
        let extend = self.super_pattern_borrows_storage(pattern);
        self.schedule_extension(&mut work, root, extend, self.arena.has_super_let);
        while let Some(task) = work.pop() {
            let node = match task {
                Visit(node) => node,
                Backing(node) => {
                    self.allocate_extended_place(node);
                    continue;
                }
                SuperBinding(pattern) => {
                    self.reserve_super_binding(pattern);
                    continue;
                }
                SuperInitializer(pattern, value) => {
                    work.push(SuperBinding(pattern));
                    if let Some(value) = value {
                        let extend = self.super_pattern_borrows_storage(pattern);
                        self.schedule_extension(&mut work, value, extend, true);
                    }
                    continue;
                }
            };
            match self.syntax(node) {
                Syntax::Unary(UnaryOp::Borrow | UnaryOp::BorrowMut, operand) => {
                    self.schedule_extension(&mut work, operand, true, self.arena.has_super_let);
                }
                Syntax::Group(child) | Syntax::Attributed(_, _, child) | Syntax::Cast(child, _) => {
                    work.push(Visit(child));
                }
                Syntax::Label(_, block) if self.arena.has_super_let => work.push(Visit(block)),
                Syntax::Block(_, statements, tail) | Syntax::Expansion(statements, tail) => {
                    work.extend(tail.map(Visit));
                    if self.arena.has_super_let {
                        let start = work.len();
                        self.visit_super_statements(statements, &mut |_, pattern, value| {
                            work.push(SuperInitializer(pattern, value));
                        });
                        work[start..].reverse();
                    }
                }
                Syntax::Array(items) | Syntax::Tuple(items) => {
                    work.extend(
                        self.arena
                            .children(items)
                            .rev()
                            .filter(|&node| self.active(node))
                            .map(Visit),
                    );
                }
                Syntax::Call(callee, arguments) => {
                    if let Some(operands) = self.graph.format_operands(self.body.source.child(node))
                    {
                        // The generated array borrow and the implicitly borrowed operands
                        // stay live until the surrounding binding scope ends.
                        let arena = self.arena;
                        let borrows = arena
                            .children(operands)
                            .chain(arena.children(arguments).skip(1))
                            .rev();
                        for borrow in borrows {
                            let Syntax::Unary(UnaryOp::Borrow, operand) = self.syntax(borrow)
                            else {
                                unreachable!();
                            };
                            self.schedule_extension(
                                &mut work,
                                operand,
                                true,
                                self.typed.loan_profile,
                            );
                        }
                    } else if matches!(self.typed.types.get(self.ty(callee)), Shape::Item(def, ..)
                        if self.typed.aggregates.constructors.contains_key(&def))
                    {
                        work.extend(
                            self.arena
                                .children(arguments)
                                .rev()
                                .filter(|&node| self.active(node))
                                .map(Visit),
                        );
                    }
                }
                Syntax::Struct(_, items, _) => {
                    for field in self
                        .arena
                        .children(items)
                        .rev()
                        .filter(|&node| self.active(node))
                    {
                        let field = self.pattern(field);
                        if let Syntax::FieldInit(_, child) = self.syntax(field) {
                            work.push(Visit(child));
                        }
                    }
                }
                Syntax::If(_, yes, no) => {
                    work.extend(no.map(Visit));
                    work.push(Visit(yes));
                }
                Syntax::Match(_, arms) => {
                    for arm in self
                        .arena
                        .children(arms)
                        .rev()
                        .filter(|&node| self.active(node))
                    {
                        if let Syntax::Arm(_, _, child) = self.syntax(self.pattern(arm)) {
                            work.push(Visit(child));
                        }
                    }
                }
                _ => {}
            }
        }
        self.scratch.extension_work = work;
    }

    fn schedule_extension(
        &mut self,
        work: &mut Vec<ExtensionTask>,
        node: NodeId,
        extend_storage: bool,
        local_storage: bool,
    ) {
        if extend_storage {
            self.extend_operand_storage(node, local_storage);
            // Visit operands before reserving the enclosing value's backing.
            // Expansion nodes can contain children allocated after siblings.
            work.extend(
                self.scratch
                    .extension_candidates
                    .drain(..)
                    .map(ExtensionTask::Backing),
            );
        }
        work.push(ExtensionTask::Visit(node));
    }

    pub(super) fn pattern_borrows_storage(&self, pattern: NodeId, work: &mut Vec<NodeId>) -> bool {
        work.push(pattern);
        while let Some(node) = work.pop() {
            match self.syntax(node) {
                Syntax::Binding { by_ref: true, .. } => {
                    work.clear();
                    return true;
                }
                Syntax::Binding { subpattern, .. } => work.extend(subpattern),
                Syntax::Group(child)
                | Syntax::Attributed(_, _, child)
                | Syntax::PatternField(_, child) => work.push(child),
                Syntax::Pattern(_, _, nodes) | Syntax::StructPattern(_, nodes, _) => {
                    work.extend(self.arena.children(nodes).filter(|&node| self.active(node)));
                }
                _ => {}
            }
        }
        false
    }

    pub(super) fn reserve_temporary_backing(&mut self, source: NodeId) {
        let start = self.scratch.extension_candidates.len();
        self.extend_place(source, true);
        if self.scratch.extension_candidates.len() > start
            && let Some(node) = self.scratch.extension_candidates.pop()
        {
            self.allocate_extended_place(node);
        }
    }

    fn allocate_extended_place(&mut self, node: NodeId) {
        if !matches!(self.scratch.extended_temporaries.get(&node), Some(Some(_))) {
            let ty = self.ty(node);
            let role = if self.model.plan_destruction && self.typed.types.storage_needs_drop(ty) {
                LocalRole::Temporary(None)
            } else {
                LocalRole::Merge
            };
            let local = self.local(node, ty, None, role);
            self.scratch.extended_temporaries.insert(node, Some(local));
        }
    }

    fn extend_operand_storage(&mut self, source: NodeId, local_storage: bool) {
        let mut node = self.extend_place(source, local_storage);
        // Place extension reaches through a direct borrow, as in `&*&value`.
        // A block reached through a dereference keeps its own tail scope.
        if self.pattern(node) == self.pattern(source) {
            return;
        }
        while let Syntax::Unary(UnaryOp::Borrow | UnaryOp::BorrowMut, operand) =
            self.syntax(self.pattern(node))
        {
            node = self.extend_place(operand, local_storage);
        }
    }

    fn extend_place(&mut self, mut node: NodeId, local_storage: bool) -> NodeId {
        loop {
            let ty = self.ty(node);
            let base = match self.syntax(node) {
                Syntax::Group(base)
                | Syntax::Attributed(_, _, base)
                | Syntax::Field(base, _)
                | Syntax::Index(base, _)
                | Syntax::Unary(UnaryOp::Deref, base) => Some(base),
                _ => None,
            };
            let drop = self.model.plan_destruction && self.typed.types.storage_needs_drop(ty);
            if self.place_expression(node).is_none() {
                if (drop || local_storage)
                    && !matches!(self.scratch.extended_temporaries.get(&node), Some(Some(_)))
                {
                    self.scratch.extension_candidates.push(node);
                    return node;
                }
                if self.typed.loan_profile {
                    self.scratch
                        .extended_temporaries
                        .entry(node)
                        .or_insert(None);
                }
            }
            let Some(base) = base else { return node };
            node = base;
        }
    }
}
