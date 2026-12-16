use super::{
    BinaryOp, Builder, Children, HashMap, Instruction, LocalId, LocalRole, NodeId, Statement,
    Syntax, Task, UnaryOp,
};
use crate::syntax::BlockFlavor;

#[derive(Clone, Copy)]
pub(super) struct CleanupGroup {
    pub(super) first: LocalId,
    latest: Option<LocalId>,
}

struct CleanupLocal {
    group: u32,
    position: u32,
    previous: Option<LocalId>,
    active: bool,
}

#[derive(Default)]
pub(super) struct Cleanup {
    pub(super) current: Option<usize>,
    groups: Vec<CleanupGroup>,
    locals: HashMap<LocalId, CleanupLocal>,
}

impl Cleanup {
    pub(super) fn clear(&mut self) {
        self.current = None;
        self.groups.clear();
        self.locals.clear();
    }

    fn begin(&mut self, start: usize, storage: &[LocalId]) {
        self.current = storage.get(start).map(|&first| {
            let group = self.groups.len();
            self.groups.push(CleanupGroup {
                first,
                latest: None,
            });
            for (offset, &local) in storage[start..].iter().enumerate() {
                self.register(group, local, start + offset);
            }
            group
        });
    }

    fn register(&mut self, group: usize, local: LocalId, position: usize) {
        self.locals.insert(
            local,
            CleanupLocal {
                group: crate::arena_index::offset(group),
                position: crate::arena_index::offset(position),
                previous: None,
                active: false,
            },
        );
    }

    pub(super) fn group(&self, local: LocalId) -> Option<CleanupGroup> {
        self.locals
            .get(&local)
            .map(|entry| self.groups[entry.group as usize])
    }

    pub(super) fn activate(&mut self, local: LocalId) {
        if let Some(entry) = self.locals.get_mut(&local)
            && !entry.active
        {
            entry.active = true;
            let group = &mut self.groups[entry.group as usize];
            entry.previous = group.latest.replace(local);
        }
    }

    pub(super) fn temporary(&mut self, local: LocalId, position: usize) {
        if let Some(group) = self.current {
            self.register(group, local, position);
            self.activate(local);
        }
    }
}

impl Builder<'_> {
    pub(super) fn eval_scoped_value(&mut self, source: NodeId, discarded: bool) {
        self.eval_scoped_value_at(source, source, discarded);
    }

    pub(super) fn eval_scoped_value_at(
        &mut self,
        source: NodeId,
        scope_source: NodeId,
        discarded: bool,
    ) {
        if let Some(scope) = self.legacy_tail_scope.take() {
            self.push(Task::RestoreLegacyTailScope(scope));
        }
        self.begin_super_scope(source, scope_source);
        self.eval_value(source, discarded);
    }

    pub(super) fn begin_super_scope(&mut self, source: NodeId, scope_source: NodeId) {
        if self.arena.has_super_let && self.current.is_some() {
            let start = self.scratch.storage.len();
            let (end, previous) = self.reserve_super_cleanup(source, start);
            if start != end {
                self.push(Task::EndSuperScope(scope_source, start, end, previous));
            } else if previous.is_some() {
                self.push(Task::RestoreSuperScope(previous));
            }
        }
    }

    pub(super) fn begin_super_condition(&mut self, source: NodeId) {
        if self.arena.has_super_let {
            let start = self.scratch.storage.len();
            let (_, previous) = self.reserve_super_cleanup(source, start);
            if previous != self.scratch.super_cleanup.current {
                self.push(Task::RestoreSuperScope(previous));
            }
        }
    }

    fn reserve_super_cleanup(&mut self, source: NodeId, start: usize) -> (usize, Option<usize>) {
        let previous = self.scratch.super_cleanup.current;
        self.reserve_super_scope(source);
        if self.model.plan_destruction {
            self.scratch
                .super_cleanup
                .begin(start, &self.scratch.storage);
            self.storage_plan.split |= self.scratch.super_cleanup.current.is_some();
        }
        (self.scratch.storage.len(), previous)
    }

    fn reserve_super_scope(&mut self, source: NodeId) {
        // Reserve each binding's place in the outer cleanup order. Its
        // storage goes live only when the declaration is evaluated.
        let mut work = std::mem::take(&mut self.scratch.super_work);
        work.push((source, false));
        while let Some((node, initializer)) = work.pop() {
            if !self.active(node) {
                continue;
            }
            let mut push = |child| work.push((child, initializer));
            match self.syntax(node) {
                Syntax::Block(BlockFlavor::Plain | BlockFlavor::Unsafe, statements, tail)
                | Syntax::Expansion(statements, tail) => {
                    if matches!(self.syntax(node), Syntax::Expansion(..)) || self.before_2024(node)
                    {
                        tail.into_iter().for_each(push);
                    }
                    self.visit_super_statements(statements, &mut |builder, pattern, value| {
                        if let Some(value) = builder.reserve_super_initializer(pattern, value) {
                            work.push((value, true));
                        }
                        builder.reserve_super_binding(pattern);
                    });
                }
                Syntax::Unary(UnaryOp::Borrow | UnaryOp::BorrowMut, inner) if initializer => {
                    self.reserve_temporary_backing(inner);
                    push(inner);
                }
                Syntax::Statement(inner, _)
                | Syntax::Attributed(_, _, inner)
                | Syntax::Group(inner)
                | Syntax::Label(_, inner)
                | Syntax::Unary(_, inner)
                | Syntax::Field(inner, _)
                | Syntax::Cast(inner, _)
                | Syntax::FieldInit(_, inner)
                | Syntax::Repeat(inner, _) => push(inner),
                Syntax::Binary(op, left, right)
                    if !matches!(op.kind, BinaryOp::And | BinaryOp::Or) =>
                {
                    [right, left].into_iter().for_each(push);
                }
                Syntax::Index(base, index) => [index, base].into_iter().for_each(push),
                Syntax::Call(callee, args) | Syntax::MethodCall(callee, _, args) => {
                    self.arena.children(args).rev().for_each(&mut push);
                    push(callee);
                }
                Syntax::Array(items) | Syntax::Tuple(items) => {
                    self.arena.children(items).rev().for_each(push);
                }
                Syntax::Struct(_, fields, base) => {
                    base.into_iter().for_each(&mut push);
                    self.arena.children(fields).rev().for_each(push);
                }
                Syntax::Match(subject, _) => push(subject),
                Syntax::Range(_, first, last) => last.into_iter().chain(first).for_each(push),
                Syntax::Let { value, .. } | Syntax::Return(value) | Syntax::Break(_, value) => {
                    value.into_iter().for_each(push);
                }
                _ => {}
            }
        }
        self.scratch.super_work = work;
    }

    pub(super) fn visit_super_statements(
        &mut self,
        statements: Children,
        visit: &mut impl FnMut(&mut Self, NodeId, Option<NodeId>),
    ) {
        for mut node in self.arena.children(statements) {
            if !self.active(node) {
                continue;
            }
            // A statement expansion contributes its bindings to the
            // surrounding block even when the invocation has a semicolon.
            while let Syntax::Attributed(_, _, inner) | Syntax::Statement(inner, _) =
                self.syntax(node)
            {
                node = inner;
            }
            match self.syntax(node) {
                Syntax::Let {
                    super_let: true,
                    pattern,
                    value,
                    ..
                } => visit(self, pattern, value),
                Syntax::Expansion(children, _) => {
                    self.visit_super_statements(children, visit);
                }
                _ => {}
            }
        }
    }

    fn reserve_super_initializer(
        &mut self,
        pattern: NodeId,
        value: Option<NodeId>,
    ) -> Option<NodeId> {
        let value = value?;
        if self.super_pattern_borrows_storage(pattern) {
            self.reserve_temporary_backing(value);
        }
        Some(value)
    }

    pub(super) fn super_pattern_borrows_storage(&mut self, pattern: NodeId) -> bool {
        let mut work = std::mem::take(&mut self.scratch.super_pattern_work);
        let borrows = self.pattern_borrows_storage(pattern, &mut work);
        self.scratch.super_pattern_work = work;
        borrows
    }

    pub(super) fn reserve_super_binding(&mut self, pattern: NodeId) {
        let pattern = self.pattern(pattern);
        self.reserving_super_binding = true;
        if let Some(selected) = self.typed.patterns.root(self.body.source.child(pattern)) {
            let saved = std::mem::take(&mut self.scratch.capture_locals);
            self.declare_captures(selected, None);
            self.scratch
                .super_bindings
                .extend(self.scratch.capture_locals.drain());
            self.scratch.capture_locals = saved;
        } else if let Some(def) = self.scratch.facts.definition(pattern)
            && !self.scratch.super_bindings.contains_key(&def)
        {
            let local = self.local(
                pattern,
                self.ty(pattern),
                Some(def),
                LocalRole::Binding { initialized: false },
            );
            self.scratch.super_bindings.insert(def, local);
        }
        self.reserving_super_binding = false;
    }

    pub(super) fn end_super_scope(&mut self, source: NodeId, start: usize, end: usize) {
        let group = self
            .scratch
            .super_cleanup
            .group(self.scratch.storage[start]);
        let scope = self.current.is_some() && self.can_unwind_drops();
        if scope {
            self.begin_drop_scope(source);
        }
        if let Some(group) = group
            && self.current.is_some()
        {
            self.emit_super_cleanup(source, group);
        }
        let locals = &self.model.locals[self.body.locals.first()..];
        for &local in self.scratch.storage[start..end].iter().rev() {
            let data = &locals[local.index()];
            if let Some(def) = data.def {
                self.scratch.super_bindings.remove(&def);
            } else if self.scratch.extended_temporaries.get(&data.source) == Some(&Some(local)) {
                self.scratch.extended_temporaries.remove(&data.source);
            }
            if self.current.is_some() && group.is_none() {
                self.model.statements.push(Statement {
                    source,
                    kind: Instruction::Dead(local),
                });
            }
        }
        self.scratch.storage.drain(start..end);
        self.storage_plan.split = true;
        if scope {
            self.end_drop_scope(self.scratch.storage.len(), source);
        }
    }

    pub(super) fn emit_super_cleanup(&mut self, source: NodeId, group: CleanupGroup) {
        // Reservations anchor the outer cleanup scope while evaluation runs
        // in inner blocks. Drop the live members in reverse creation order.
        let mut next = group.latest;
        while let Some(local) = next {
            let entry = &self.scratch.super_cleanup.locals[&local];
            next = entry.previous;
            if self.scratch.storage.get(entry.position as usize) == Some(&local)
                || self.scratch.storage.binary_search(&local).is_ok()
            {
                self.emit(source, Instruction::Dead(local));
            }
        }
    }
}
