use super::super::super::patterns::{Arm as SelectedArm, Kind};
use super::selected::CapturePhase;
use super::{
    BlockId, Builder, DereferenceUse, Edges, Guard, Instruction, Join, LocalId, LocalRole,
    MatchArms, NodeId, PatternId, Place, PlaceExpression, ProjectionKind, Shape, Task,
};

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
    pub(super) fn guard_tests(&mut self, arms: Edges, place: Option<Place>) -> Edges {
        let patterns = &self.typed.patterns;
        let start = self.model.guard_tests.len();
        if patterns.arms[arms.indices()]
            .iter()
            .all(|arm| arm.guard.is_none())
        {
            return Edges::new(start, start);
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
                        self.model.guard_tests.push(place.unwrap());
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
                    self.model.guard_tests.push(place.unwrap());
                }
                _ => {}
            }
        }
        Edges::new(start, self.model.guard_tests.len())
    }

    pub(super) fn guarded_arm(
        &mut self,
        match_id: u32,
        state: MatchArms,
        arm: SelectedArm,
        blocks: [BlockId; 2],
    ) {
        let source = arm.guard.unwrap().node;
        let [matched, failed] = blocks;
        self.scratch.choices.clear();
        self.scratch.capture_locals.clear();
        let entry = self.block(source);
        let resume = self.block(source);
        self.retry_decision(
            arm.pattern,
            state.place,
            source,
            [matched, failed, entry, resume],
        );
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
        let guard = self.model.guards.len() as u32;
        let first_view = self.model.guard_views.len() as u32;
        let first_binding = self.model.guard_bindings.len() as u32;
        self.declare_captures(arm.pattern, Some(guard));
        self.capture_in(arm.pattern, state.place, CapturePhase::GuardView);
        self.model.guards.push(Guard {
            tests: state.guard_tests.start..state.guard_tests.end,
            views: first_view..self.model.guard_views.len() as u32,
            bindings: first_binding..self.model.guard_bindings.len() as u32,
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

    pub(super) fn bind_view(&mut self, source: NodeId, local: LocalId, place: Place) {
        let LocalRole::GuardView(id) =
            self.model.locals[self.body.locals.first() + local.index()].role
        else {
            unreachable!()
        };
        let view = &mut self.model.guard_views[id as usize];
        if !view.by_ref {
            if view.multiple {
                self.model.guard_aliases.get_mut(&id).unwrap().push(place);
                self.model.guard_alias_count += 1;
            } else if let Some(origin) = view.origin {
                if origin != place {
                    view.origin = None;
                    view.multiple = true;
                    self.model.guard_aliases.insert(id, vec![origin, place]);
                    self.model.guard_alias_count += 2;
                }
            } else {
                view.origin = Some(place);
            }
        }
        self.model.guard_bindings.push(place);
        self.emit(source, Instruction::BindView(local, place));
    }

    pub(super) fn guard_success(&mut self, success: Success) {
        self.scratch.choices.clear();
        self.scratch
            .choices
            .extend(self.scratch.saved_choices.drain(success.choices..));
        self.scratch.capture_locals.clear();
        self.enter(success.block);
        if self.current.is_none() {
            self.end_scope(success.join.scope, success.source);
            return;
        }
        self.emit(success.source, Instruction::GuardEnd(success.guard));
        if !self.scratch.choices.is_empty() {
            self.declare_captures(success.root, None);
        }
        self.capture_in(success.root, success.place, CapturePhase::GuardSuccess);
        self.push(Task::FinishArm(success.join));
        self.eval_scoped_value(success.value, success.join.discarded);
    }
}
