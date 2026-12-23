use super::super::super::patterns::{Arm as SelectedArm, Kind};
use super::selected::CapturePhase;
use super::{
    BlockId, BorrowKind, Builder, DereferenceUse, Edges, Guard, Instruction, Join, LocalId,
    LocalRole, MatchArms, NodeId, PatternId, Place, PlaceExpression, ProjectionKind, Rvalue, Shape,
    Task, Terminator,
};
use crate::names::types::ir::build::BuildResult;
use crate::source::{Missing, output_index};

pub(super) struct Success {
    guard: u32,
    source: NodeId,
    block: BlockId,
    root: PatternId,
    place: Option<Place>,
    value: NodeId,
    join: Join,
    choices: usize,
}

pub(super) struct Fallback {
    pub(super) entry: BlockId,
    pub(super) release: Option<Instruction>,
    pub(super) extra: usize,
}

impl Builder<'_> {
    pub(super) fn guard_tests(&mut self, arms: Edges, place: Option<Place>) -> BuildResult<Edges> {
        let patterns = &self.typed.patterns;
        let start = self.model.guard_tests.len();
        if patterns.arms[arms.indices()]
            .iter()
            .all(|arm| arm.guard.is_none())
        {
            return Ok(Edges::new(start, start));
        }
        if let Some(Place::Projection(id)) = place {
            let source = patterns.arms[arms.start as usize].source.node;
            self.select_place(source, id);
        }
        self.scratch.guard_tests.extend(
            patterns.arms[arms.indices()]
                .iter()
                .rev()
                .map(|arm| (arm.pattern, place)),
        );
        while let Some((root, place)) = self.scratch.guard_tests.pop() {
            let node = self.selected(root);
            let place = place.or_else(|| self.captured_pattern_place(root));
            match node.kind {
                Kind::Bind {
                    subpattern: Some(child),
                    ..
                } => {
                    self.scratch.guard_tests.push((child, place));
                }
                Kind::Deref { pattern, .. } => {
                    let Shape::Reference(mutable, region, ty) = self.typed.types.get(node.input)
                    else {
                        unreachable!()
                    };
                    let place = place.map(|base| {
                        Place::Projection(self.projection(
                            base,
                            ty,
                            ProjectionKind::Dereference {
                                region,
                                mutable,
                                usage: DereferenceUse::Place,
                                raw: false,
                            },
                        ))
                    });
                    self.scratch.guard_tests.push((pattern, place));
                }
                Kind::Product { fields, .. } | Kind::Slice { fields, .. } => {
                    let tested = match node.kind {
                        Kind::Product { variant, .. } => {
                            variant.is_some_and(|variant| self.has_tag(variant))
                        }
                        Kind::Slice { minimum, exact, .. } => minimum != 0 || exact,
                        _ => unreachable!(),
                    };
                    if tested {
                        self.model
                            .guard_tests
                            .push(place.ok_or(Missing("lowered place"))?);
                    }
                    if !patterns.unconditional_repeat(node, fields) {
                        for field in patterns.fields[fields.indices()].iter().rev() {
                            let part = self.selected(field.pattern);
                            // A bare wildcard or capture has no decision read.
                            if matches!(
                                part.kind,
                                Kind::Wildcard
                                    | Kind::Bind {
                                        subpattern: None,
                                        ..
                                    }
                            ) || matches!(part.kind, Kind::Range(_)) && self.total(field.pattern)
                            {
                                continue;
                            }
                            let kind = self.member_kind(node, field.member);
                            let place = place.map(|base| {
                                Place::Projection(self.projection(base, part.input, kind))
                            });
                            self.scratch.guard_tests.push((field.pattern, place));
                        }
                    }
                }
                Kind::Or(edges) => {
                    self.scratch.guard_tests.extend(
                        patterns.alternatives[edges.indices()]
                            .iter()
                            .rev()
                            .map(|&child| (child, place)),
                    );
                }
                Kind::Range(_) | Kind::Text(_) if !self.total(root) => {
                    self.model
                        .guard_tests
                        .push(place.ok_or(Missing("lowered place"))?);
                }
                _ => {}
            }
        }
        Ok(Edges::new(start, self.model.guard_tests.len()))
    }

    pub(super) fn decision_position(&self) -> BuildResult<u32> {
        output_index(self.model.values.len() - self.body.values.first())
    }

    pub(super) fn guard_decision(
        &mut self,
        match_id: u32,
        start: u32,
        end: u32,
    ) -> BuildResult<()> {
        if self.typed.loan_profile
            && !self.scratch.matches[match_id as usize]
                .guard_tests
                .indices()
                .is_empty()
        {
            let captures_end = self.decision_position()?;
            self.model
                .guard_decisions
                .push(super::super::GuardDecision {
                    match_id,
                    tests: start..end,
                    captures_end,
                });
        }
        Ok(())
    }

    pub(super) fn guarded_arm(
        &mut self,
        match_id: u32,
        state: MatchArms,
        arm: SelectedArm,
        blocks: [BlockId; 2],
    ) -> BuildResult<()> {
        let source = arm.guard.ok_or(Missing("match guard"))?.node;
        let [matched, failed] = blocks;
        self.scratch.choices.clear();
        self.scratch.capture_locals.clear();
        let entry = self.block(source);
        let resume = self.block(source);
        let first_test = self.decision_position()?;
        self.retry_decision(
            arm.pattern,
            state.place,
            source,
            [matched, failed, entry, resume],
        )?;
        let end = self.scratch.storage.len();
        let extra = self.scratch.guard_storage_ends.len();
        let release = (end > state.join.scope).then(|| {
            let (mut start, release) = self.storage_end_run(state.join.scope, end);
            while start > state.join.scope {
                let (next, instruction) = self.storage_end_run(state.join.scope, start);
                self.scratch.guard_storage_ends.push(instruction);
                start = next;
            }
            release
        });
        let fallback = Fallback {
            entry: self.block(source),
            release,
            extra,
        };
        self.enter(matched);
        let attempt_scope = self.scratch.storage.len();
        let guard = output_index(self.model.guards.len())?;
        let first_view = output_index(self.model.guard_views.len())?;
        let first_binding = output_index(self.model.guard_bindings.len())?;
        let tests_end = self.decision_position()?;
        self.declare_captures(arm.pattern, Some(guard));
        self.capture_in(arm.pattern, state.place, CapturePhase::GuardView)?;
        self.guard_decision(match_id, first_test, tests_end)?;
        self.model.guards.push(Guard {
            tests: state.guard_tests.start..state.guard_tests.end,
            views: first_view..output_index(self.model.guard_views.len())?,
            bindings: first_binding..output_index(self.model.guard_bindings.len())?,
        });
        let start = if self.typed.loan_profile {
            self.selected(arm.pattern).source.node
        } else {
            source
        };
        self.emit(start, Instruction::GuardStart(guard));

        let choices = self.scratch.saved_choices.len();
        self.scratch
            .saved_choices
            .extend(self.scratch.choices.drain());
        self.scratch.capture_locals.clear();
        self.push(Task::MatchNext(match_id, failed, Some(fallback)));
        let yes = self.block(source);
        let no = self.block(source);
        self.push(Task::GuardSuccess(Success {
            guard,
            source,
            block: yes,
            root: arm.pattern,
            place: state.place,
            value: arm.value.node,
            join: state.join,
            choices,
        }));
        let chain = self.is_chain(source);
        // A value guard has a single branch after evaluation. Its success
        // edge already contributes the use that protects that evaluation.
        let release_at_branch = self.typed.loan_profile && !chain;
        self.push(Task::GuardFailure(
            source,
            no,
            resume,
            (!release_at_branch).then_some((guard, attempt_scope)),
        ));
        if chain {
            let scope = self.scratch.storage.len();
            self.push_chain(source, [yes, no], scope, false);
        } else {
            self.push(Task::MatchGuard(
                source,
                [yes, no],
                release_at_branch.then_some(attempt_scope),
            ));
            if self.model.plan_destruction {
                self.eval_full_expression(source);
            } else {
                self.eval_scoped_value(source, false);
            }
        }
        Ok(())
    }

    pub(super) fn direct_guard_borrow(&self, operand: NodeId) -> Option<Place> {
        if self.typed.loan_profile
            && self.guard_body.guards.first() < self.model.guards.len()
            && let Some(PlaceExpression::Definition(def)) = self.place_expression(operand)
            && let Some(local) = self.scratch.locals[def.index()]
            && !self.model.guard_origins(&self.body, local).is_empty()
        {
            return Some(Place::Local(local));
        }
        None
    }

    pub(super) fn bind_view(
        &mut self,
        source: NodeId,
        local: LocalId,
        place: Place,
    ) -> BuildResult<()> {
        let LocalRole::GuardView(id) =
            self.model.locals[self.body.locals.first() + local.index()].role
        else {
            unreachable!()
        };
        let origin = if let Some(&(_, held)) = self.scratch.guard_borrows.get(&id) {
            let ty = self.model.locals[self.body.locals.first() + held.index()].ty;
            let mutable = matches!(self.typed.types.get(ty), Shape::Reference(true, ..));
            let value = self.eval(source, ty, Rvalue::Borrow(place, BorrowKind::new(mutable)));
            self.emit(source, Instruction::Store(Place::Local(held), value));
            if mutable {
                self.project(source, Place::Local(held), ty)
            } else {
                // A shared reference is Copy. View the saved binding directly
                // to avoid materializing a second pointer slot.
                self.model.guard_views[id as usize].by_ref = false;
                Place::Local(held)
            }
        } else {
            // A deferred capture must keep its source unchanged through the
            // guard. A reference binding has its own loan and last use.
            self.model.guard_bindings.push(place);
            place
        };
        let view = &mut self.model.guard_views[id as usize];
        if !view.by_ref {
            if view.multiple {
                self.model
                    .guard_aliases
                    .get_mut(&id)
                    .ok_or(Missing("guard alias"))?
                    .push(origin);
                self.model.guard_alias_count += 1;
            } else if let Some(previous) = view.origin {
                if previous != origin {
                    view.origin = None;
                    view.multiple = true;
                    self.model.guard_aliases.insert(id, vec![previous, origin]);
                    self.model.guard_alias_count += 2;
                }
            } else {
                view.origin = Some(origin);
            }
        }
        self.emit(source, Instruction::BindView(local, origin));
        Ok(())
    }

    pub(super) fn branch_on_guard(
        &mut self,
        guard: NodeId,
        [yes, no]: [BlockId; 2],
        release: Option<usize>,
    ) {
        if let Some(test) = self.value {
            let rejected = self.block(guard);
            self.terminate(guard, Terminator::Branch(test, yes, rejected));
            self.enter(rejected);
            if let Some(scope) = release {
                self.end_storage(scope, guard);
            }
            self.terminate(guard, Terminator::Jump(no));
        }
    }

    pub(super) fn guard_failure(
        &mut self,
        source: NodeId,
        no: BlockId,
        failed: BlockId,
        release: Option<(u32, usize)>,
    ) {
        self.enter(no);
        if self.current.is_some() {
            if let Some((guard, scope)) = release {
                self.emit(source, Instruction::GuardEnd(guard));
                self.end_storage(scope, source);
            }
            self.terminate(source, Terminator::Jump(failed));
        }
    }

    pub(super) fn guard_success(&mut self, success: &Success) -> BuildResult<()> {
        self.scratch.choices.clear();
        self.scratch
            .choices
            .extend(self.scratch.saved_choices.drain(success.choices..));
        self.scratch.capture_locals.clear();
        if !self.scratch.guard_borrows.is_empty() {
            for id in self.model.guards[success.guard as usize].views.clone() {
                if let Some((def, held)) = self.scratch.guard_borrows.remove(&id) {
                    self.scratch.locals[def.index()] = Some(held);
                    self.scratch.capture_locals.insert(def, held);
                }
            }
        }
        self.enter(success.block);
        if self.current.is_none() {
            self.end_scope(success.join.scope, success.source);
            return Ok(());
        }
        self.emit(success.source, Instruction::GuardEnd(success.guard));
        if !self.scratch.choices.is_empty() {
            self.declare_captures(success.root, None);
        }
        self.capture_in(success.root, success.place, CapturePhase::GuardSuccess)?;
        self.push(Task::FinishArm(success.join));
        self.eval_scoped_value(success.value, success.join.discarded);
        Ok(())
    }
}
