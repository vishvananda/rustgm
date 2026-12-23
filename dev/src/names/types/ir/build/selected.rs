use super::super::super::patterns::{Capture, Kind, Member};
use super::{
    AggregateOp, BinaryOp, BlockId, Body, BorrowKind, Builder, DereferenceUse, Edges, GuardView,
    Instruction, LocalId, LocalRole, MatchArms, NodeId, PatternId, Place, ProjectionKind, Rvalue,
    Shape, SliceProjection, Task, Terminator, TypeId, ValueId, guards,
};
use crate::names::types::ir::build::BuildResult;
use crate::source::{Missing, output_index};

#[derive(Clone, Copy, PartialEq, Eq)]
enum CaptureReference {
    None,
    Scrutinee,
    Nested,
}

pub(super) const BOOL: TypeId = TypeId::new(2);
pub(super) const CHOICE: TypeId = TypeId::new(13);

#[derive(Clone, Copy)]
pub(super) enum Choice {
    Saved(LocalId, u32),
    RetestVariant,
}

#[derive(Clone, Copy)]
pub(super) enum CapturePhase {
    Ordinary,
    Match,
    GuardView,
    GuardSuccess,
}

impl Builder<'_> {
    pub(super) fn match_start(&mut self, source: NodeId, discarded: bool) -> BuildResult<()> {
        if self.current.is_none() {
            return Ok(());
        }
        let info = self
            .typed
            .patterns
            .match_at(self.body.source.child(source))
            .ok_or(Missing("match pattern"))?;
        let place = self.place;
        if info.arms.start == info.arms.end {
            // Keep the match continuation in the CFG. Its empty arm list
            // leaves no predecessor, even when the scrutinee was a place.
            self.block(source);
            self.emit(
                source,
                Instruction::Validate(place.ok_or(Missing("lowered place"))?),
            );
            self.terminate(source, Terminator::Unreachable);
            return Ok(());
        }
        let merge = self.merge(source);
        let end = self.block(source);
        let join = self.join(source, end, merge, discarded);
        let guard_tests = self.guard_tests(info.arms, place)?;
        let input = self.typed.types.get(self.ty(info.input.node));
        let composite_edges = matches!(
            input,
            Shape::Aggregate(..) | Shape::Array(..) | Shape::Tuple(_) | Shape::Slice(_)
        ) || self.typed.loan_profile && matches!(input, Shape::Reference(..));
        let id = output_index(self.scratch.matches.len())?;
        self.scratch.matches.push(MatchArms {
            join,
            place,
            arms: info.arms,
            next: info.arms.start,
            guard_tests,
            composite_edges,
        });
        self.push(Task::FinishJoin(join));
        self.match_arm(id)?;
        Ok(())
    }

    pub(super) fn match_next(
        &mut self,
        id: u32,
        fail: BlockId,
        continuation: Option<guards::Fallback>,
    ) -> BuildResult<()> {
        let state = self.scratch.matches[id as usize];
        self.enter(fail);
        if let Some(fallback) = continuation {
            if self.current.is_some() {
                if let Some(release) = fallback.release {
                    self.emit(state.join.source, release);
                }
                for index in fallback.extra..self.scratch.guard_storage_ends.len() {
                    self.emit(state.join.source, self.scratch.guard_storage_ends[index]);
                }
                self.terminate(state.join.source, Terminator::Jump(fallback.entry));
                self.enter(fallback.entry);
            }
            self.scratch.guard_storage_ends.truncate(fallback.extra);
        }
        if self.current.is_some() {
            self.match_arm(id)?;
        }
        Ok(())
    }

    pub(super) fn match_arm(&mut self, id: u32) -> BuildResult<()> {
        let mut state = self.scratch.matches[id as usize];
        if state.next == state.arms.end {
            self.terminate(state.join.source, Terminator::Unreachable);
            return Ok(());
        }
        let arm = self.typed.patterns.arms[state.next as usize];
        let destination = self.branch_destination(&mut state.join, arm.value.node);
        let next = &mut self.scratch.matches[id as usize];
        next.next += 1;
        next.join = state.join;
        state.join = destination;
        let source = arm.source.node;
        let target = self.block(source);
        let failed = self.block(source);
        if arm.guard.is_some() {
            self.guarded_arm(id, state, arm, [target, failed])?;
            return Ok(());
        }
        let first_test = self.decision_position()?;
        let proof_choices = self.prepare_choices(arm.pattern, state.composite_edges);
        if self.total(arm.pattern)
            && !proof_choices
            && self.scratch.choices.is_empty()
            && state.next + 1 < state.arms.end
        {
            self.terminate(source, Terminator::FalseEdge(target, failed));
        } else {
            let entry = self.current.ok_or(Missing("current basic block"))?;
            self.test_pattern(arm.pattern, state.place, target, failed)?;
            if state.next + 1 < state.arms.end && !self.scratch.incoming[failed.index()] {
                self.imaginary_failure(source, entry, failed);
            }
        }
        // Reserve the next arm's entry before lowering this arm's result,
        // which may allocate its own nested match blocks.
        let fallback = state.composite_edges.then(|| guards::Fallback {
            entry: self.block(source),
            release: None,
            extra: self.scratch.guard_storage_ends.len(),
        });
        self.enter(target);
        let tests_end = self.decision_position()?;
        self.capture_in(arm.pattern, state.place, CapturePhase::Match)?;
        self.guard_decision(id, first_test, tests_end)?;
        self.push(Task::MatchNext(id, failed, fallback));
        self.push(Task::FinishArm(state.join));
        self.eval_scoped_value(arm.value.node, state.join.discarded);
        Ok(())
    }

    pub(super) fn total(&self, root: PatternId) -> bool {
        self.typed.patterns.unconditional(root)
    }

    pub(super) fn has_tag(&self, variant: u32) -> bool {
        let aggregates = &self.typed.aggregates;
        let nominal = &aggregates.nominals[aggregates.variants[variant as usize].owner as usize];
        nominal.is_enum && nominal.variants.len() > 1
    }

    pub(super) fn bind_local(&mut self, source: NodeId, pattern: NodeId) {
        if let Some(def) = self.scratch.facts.definition(pattern) {
            let local = self.local(
                pattern,
                self.ty(pattern),
                Some(def),
                LocalRole::Binding {
                    initialized: self.value.is_some(),
                },
            );
            if let Some(value) = self.value {
                self.emit(source, Instruction::Store(Place::Local(local), value));
            }
        } else if let Some(value) = self.value {
            self.end_temporary(source, value);
        }
        self.unit(source);
    }

    pub(super) fn bind_selected(
        &mut self,
        root: PatternId,
        place: Option<Place>,
        initialized: bool,
    ) -> BuildResult<()> {
        if !initialized {
            // Without an initializer there is no decision or saved
            // alternative. Every alternative declares the same bindings.
            self.scratch.choices.clear();
            self.scratch.capture_locals.clear();
            self.capture_pattern(root, None)?;
            return Ok(());
        }
        let proof_choices = self.prepare_choices(root, false);
        let node = self.selected(root);
        if !self.total(root)
            || proof_choices
            || matches!(node.kind, Kind::Range(_))
            || self.typed.loan_profile && node.specializes
        {
            let source = node.source.node;
            let matched = self.block(source);
            let failed = self.block(source);
            self.test_pattern(root, place, matched, failed)?;
            self.enter(failed);
            if self.current.is_some() {
                self.terminate(source, Terminator::Unreachable);
            }
            self.enter(matched);
        }
        self.capture_pattern(root, place)?;
        Ok(())
    }

    pub(super) fn imaginary_failure(&mut self, source: NodeId, entry: BlockId, failed: BlockId) {
        // Keep the state before any selected alternative commits captures.
        // Both continuations follow the original test's evaluations.
        let decision = self.block(source);
        let first = self.body.blocks.first();
        let branch = std::mem::replace(
            &mut self.model.blocks[first + entry.index()].terminator,
            Terminator::FalseEdge(decision, failed),
        );
        self.model.blocks[first + decision.index()].terminator = branch;
        self.activate(failed);
        self.body.flags |= Body::IMAGINARY;
    }

    pub(super) fn prepare_choices(&mut self, root: PatternId, composite_match: bool) -> bool {
        self.scratch.choices.clear();
        self.scratch.capture_locals.clear();
        self.scratch.proof_choices = false;
        self.scratch.composite_match_decision = composite_match;
        let mut next = 0;
        self.collect_choices(root, &mut next);
        if !self.scratch.choices.is_empty() {
            self.declare_captures(root, None);
        }
        self.scratch.proof_choices
    }

    fn retain_owned_alternatives(&self, input: TypeId) -> bool {
        // A Copy product has no independently movable value fields. Its
        // unconditional alternative already proves initialization for any
        // other value capture that accesses the same Copy place.
        !self.typed.types.is_copy(input)
    }

    pub(super) fn new_choice(&mut self, source: NodeId) -> LocalId {
        let choice = self.local(source, CHOICE, None, LocalRole::PatternChoice);
        // An inner alternative may be inactive on a predecessor of a
        // capture join. Give its slot a defined state on every predecessor.
        let initial = self.eval(source, CHOICE, Rvalue::Immediate(0));
        self.emit(source, Instruction::Store(Place::Local(choice), initial));
        choice
    }

    fn collect_choices(&mut self, root: PatternId, next: &mut u32) {
        let patterns = &self.typed.patterns;
        let node = self.selected(root);
        if !node.bindings.needs_capture {
            return;
        }
        match node.kind {
            Kind::Wildcard | Kind::Range(_) | Kind::Text(_) => {}
            Kind::Bind { subpattern, .. } => {
                if let Some(child) = subpattern {
                    self.collect_choices(child, next);
                }
            }
            Kind::Deref { pattern, .. } => self.collect_choices(pattern, next),
            Kind::Product { fields, .. } | Kind::Slice { fields, .. } => {
                for index in fields.indices() {
                    self.collect_choices(patterns.fields[index].pattern, next);
                }
            }
            Kind::Or(edges) => {
                if self.same_value_capture(edges) {
                    return;
                }
                let retain = self.retain_owned_alternatives(node.input);
                let first = patterns.alternatives[edges.start as usize];
                if self.total(first) && !retain && !self.scratch.composite_match_decision {
                    self.collect_choices(first, next);
                    return;
                }
                let choice = if self.distinct_variant_choices(edges) {
                    Choice::RetestVariant
                } else {
                    // Allocate each parent's interval before visiting its children.
                    let first = *next;
                    *next += edges.end - edges.start;
                    Choice::Saved(self.new_choice(node.source.node), first)
                };
                self.scratch.choices.insert(root, choice);
                for index in edges.indices() {
                    let child = patterns.alternatives[index];
                    self.collect_choices(child, next);
                    if self.total(child) && index + 1 < edges.end as usize {
                        self.scratch.proof_choices |= retain;
                        if !retain && !self.scratch.composite_match_decision {
                            break;
                        }
                    }
                }
            }
        }
    }

    fn same_value_capture(&self, edges: Edges) -> bool {
        let patterns = &self.typed.patterns;
        // Each successful test reads the same place into the same local.
        // A total alternative can also supply an ownership-only bypass.
        let binding = |id: PatternId| match patterns.nodes[id.index()].kind {
            Kind::Bind {
                def,
                local,
                mutable,
                capture: Capture::Value,
                subpattern: Some(child),
            } if !patterns.nodes[child.index()].bindings.needs_capture && !self.total(child) => {
                Some((def, local, mutable))
            }
            _ => None,
        };
        let alternatives = &patterns.alternatives[edges.indices()];
        let first = binding(alternatives[0]);
        first.is_some() && alternatives[1..].iter().all(|&id| binding(id) == first)
    }

    fn distinct_variant_choices(&mut self, edges: Edges) -> bool {
        self.scratch.variant_choices.clear();
        for index in edges.indices() {
            let child = self.typed.patterns.alternatives[index];
            let Some(variant) = self.selected_variant(child) else {
                return false;
            };
            if !self.has_tag(variant) || !self.scratch.variant_choices.insert(variant) {
                return false;
            }
        }
        true
    }

    fn selected_variant(&self, mut pattern: PatternId) -> Option<u32> {
        loop {
            match self.typed.patterns.nodes[pattern.index()].kind {
                Kind::Product { variant, .. } => return variant,
                Kind::Bind {
                    subpattern: Some(child),
                    ..
                } => pattern = child,
                _ => return None,
            }
        }
    }

    pub(super) fn declare_captures(&mut self, root: PatternId, guard: Option<u32>) {
        let patterns = &self.typed.patterns;
        let node = self.selected(root);
        if !node.bindings.needs_capture {
            return;
        }
        match node.kind {
            Kind::Bind {
                def,
                local,
                mutable,
                capture,
                subpattern,
            } => {
                if let Some(child) = subpattern {
                    self.declare_captures(child, guard);
                }
                if !self.scratch.capture_locals.contains_key(&def) {
                    let role = guard.map_or(LocalRole::Binding { initialized: false }, |_| {
                        LocalRole::GuardView(crate::arena_index::offset(
                            self.model.guard_views.len(),
                        ))
                    });
                    if self.typed.loan_profile
                        && let LocalRole::GuardView(id) = role
                        && matches!(capture, Capture::Ref(..))
                    {
                        // The guard and arm share one pattern borrow. Even a
                        // shared binding can be copied out by a failed guard.
                        let held = self.local(
                            node.source.node,
                            local,
                            Some(def),
                            LocalRole::Binding { initialized: false },
                        );
                        self.model.locals[self.body.locals.first() + held.index()].mutable =
                            mutable;
                        self.scratch.guard_borrows.insert(id, (def, held));
                    }
                    let binding = self.local(node.source.node, local, Some(def), role);
                    if let Some(guard) = guard {
                        self.model.guard_views.push(GuardView {
                            guard,
                            local: binding,
                            origin: None,
                            multiple: false,
                            by_ref: !matches!(capture, Capture::Value),
                        });
                    } else {
                        self.model.locals[self.body.locals.first() + binding.index()].mutable =
                            mutable;
                    }
                    self.scratch.capture_locals.insert(def, binding);
                }
            }
            Kind::Deref { pattern, .. } => self.declare_captures(pattern, guard),
            Kind::Product { fields, .. } | Kind::Slice { fields, .. } => {
                for index in fields.indices() {
                    self.declare_captures(patterns.fields[index].pattern, guard);
                }
            }
            Kind::Or(edges) => {
                self.declare_captures(patterns.alternatives[edges.start as usize], guard);
            }
            Kind::Wildcard | Kind::Range(_) | Kind::Text(_) => {}
        }
    }

    pub(super) fn test_pattern(
        &mut self,
        root: PatternId,
        place: Option<Place>,
        yes: BlockId,
        no: BlockId,
    ) -> BuildResult<()> {
        let patterns = &self.typed.patterns;
        let node = self.selected(root);
        let source = node.source.node;
        let place = place.or_else(|| self.captured_pattern_place(root));
        match node.kind {
            Kind::Wildcard
            | Kind::Bind {
                subpattern: None, ..
            } => self.terminate(source, Terminator::Jump(yes)),
            Kind::Bind {
                subpattern: Some(child),
                ..
            } => self.test_pattern(child, place, yes, no)?,
            Kind::Deref { pattern, .. } => {
                let place = place.map(|place| self.project(source, place, node.input));
                if self.typed.loan_profile
                    && matches!(patterns.nodes[pattern.index()].kind, Kind::Product { .. })
                    && self.total(pattern)
                    && let Some(place) = place
                {
                    self.emit(source, Instruction::Probe(place));
                }
                self.test_pattern(pattern, place, yes, no)?;
            }
            Kind::Text(source_text) => {
                let test = self.eval(
                    source,
                    BOOL,
                    Rvalue::TextTest(place.ok_or(Missing("lowered place"))?, source_text),
                );
                self.terminate(source, Terminator::Branch(test, yes, no));
            }
            Kind::Range(range) => {
                if self.total(root) {
                    self.terminate(source, Terminator::Jump(yes));
                } else {
                    let place = place.ok_or(Missing("lowered place"))?;
                    let test = if self.typed.loan_profile && node.input == BOOL {
                        let value = self.read(source, BOOL, place);
                        let expected = self.eval(
                            source,
                            BOOL,
                            Rvalue::Immediate(
                                u32::try_from(patterns.ranges[range as usize].low)
                                    .map_err(|_| Missing("boolean pattern value"))?,
                            ),
                        );
                        self.eval(source, BOOL, Rvalue::Binary(BinaryOp::Eq, value, expected))
                    } else {
                        self.eval(source, BOOL, Rvalue::RangeTest(place, range))
                    };
                    self.terminate(source, Terminator::Branch(test, yes, no));
                }
            }
            Kind::Product {
                variant: None,
                fields,
            } if patterns.unconditional_repeat(node, fields) => {
                self.terminate(source, Terminator::Jump(yes));
            }
            Kind::Product { variant, fields } => {
                if let Some(variant) = variant.filter(|&variant| self.has_tag(variant)) {
                    let matched = self.block(source);
                    let test = self.eval(
                        source,
                        BOOL,
                        Rvalue::VariantTest(place.ok_or(Missing("lowered place"))?, variant),
                    );
                    self.terminate(source, Terminator::Branch(test, matched, no));
                    self.enter(matched);
                }
                self.test_fields(fields, source, node, place, yes, no)?;
            }
            Kind::Slice {
                minimum,
                exact,
                fields,
            } => {
                if let Some(place) = place {
                    let matched = self.block(source);
                    let test = self.slice_length_test(source, place, minimum, exact);
                    self.terminate(source, Terminator::Branch(test, matched, no));
                    self.enter(matched);
                } else {
                    debug_assert!(minimum == 0 && !exact);
                }
                self.test_fields(fields, source, node, place, yes, no)?;
            }
            Kind::Or(edges) => {
                let choice = match self.scratch.choices.get(&root) {
                    Some(&Choice::Saved(local, first)) => Some((local, first)),
                    _ => None,
                };
                let retain = choice.is_some() && self.retain_owned_alternatives(node.input);
                let mut alternatives = edges.indices().peekable();
                while let Some(index) = alternatives.next() {
                    let child = patterns.alternatives[index];
                    let total = self.total(child);
                    let next = if alternatives.peek().is_none()
                        || (total && !retain && !self.scratch.composite_match_decision)
                    {
                        no
                    } else {
                        self.block(source)
                    };
                    let imaginary = total && retain && next != no;
                    let matched = if choice.is_some() || imaginary {
                        self.block(source)
                    } else {
                        yes
                    };
                    self.test_pattern(child, place, matched, next)?;
                    if matched != yes {
                        self.enter(matched);
                        if let Some((choice, first)) = choice {
                            let value = self.eval(
                                source,
                                CHOICE,
                                Rvalue::Immediate(first + (output_index(index)? - edges.start)),
                            );
                            self.emit(source, Instruction::Store(Place::Local(choice), value));
                        }
                        let end = if imaginary {
                            Terminator::FalseEdge(yes, next)
                        } else {
                            Terminator::Jump(yes)
                        };
                        self.terminate(source, end);
                    }
                    if next == no || (total && !retain) {
                        break;
                    }
                    self.enter(next);
                }
            }
        }
        Ok(())
    }

    fn test_fields(
        &mut self,
        fields: Edges,
        source: NodeId,
        owner: super::super::super::patterns::Selected<TypeId>,
        base: Option<Place>,
        yes: BlockId,
        no: BlockId,
    ) -> BuildResult<()> {
        let patterns = &self.typed.patterns;
        let slice = self.typed.loan_profile && matches!(owner.kind, Kind::Slice { .. });
        let slice_element = self.typed.loan_profile
            && matches!(base, Some(Place::Projection(id))
                if matches!(self.model.projection(&self.body, id).kind, ProjectionKind::Slice(_)));
        let mut tests = fields.indices().peekable();
        if tests.peek().is_none() {
            self.terminate(source, Terminator::Jump(yes));
            return Ok(());
        }
        while let Some(index) = tests.next() {
            let field = patterns.fields[index];
            let node = self.selected(field.pattern);
            let next = if tests.peek().is_some() {
                self.block(source)
            } else {
                yes
            };
            if slice && matches!(node.kind, Kind::Wildcard) {
                self.terminate(node.source.node, Terminator::Jump(next));
            } else {
                let kind = self.member_kind(owner, field.member);
                let binding = matches!(node.kind, Kind::Bind { .. });
                let place = base.map(|base| {
                    if slice_element && binding {
                        Place::Projection(self.projection(base, node.input, kind))
                    } else {
                        self.new_projection(node.source.node, base, node.input, kind)
                    }
                });
                if !slice
                    && binding
                    && let Some(place) = place
                {
                    self.emit(node.source.node, Instruction::ProbeValue(place));
                }
                self.test_pattern(field.pattern, place, next, no)?;
            }
            if next == yes {
                break;
            }
            self.enter(next);
        }
        Ok(())
    }

    pub(super) fn slice_length_test(
        &mut self,
        source: NodeId,
        place: Place,
        minimum: u32,
        exact: bool,
    ) -> ValueId {
        if !self.typed.loan_profile {
            return self.eval(source, BOOL, Rvalue::SliceTest(place, minimum, exact));
        }
        let usize_ty =
            super::super::super::store::Primitive::Integer(crate::numeric::IntType::Usize).ty();
        let length = self.eval(source, usize_ty, Rvalue::Length(place));
        let bound = self.eval(source, usize_ty, Rvalue::Immediate(minimum));
        let comparison = if exact { BinaryOp::Eq } else { BinaryOp::Ge };
        self.eval(source, BOOL, Rvalue::Binary(comparison, length, bound))
    }

    pub(super) fn capture_pattern(
        &mut self,
        root: PatternId,
        place: Option<Place>,
    ) -> BuildResult<()> {
        self.capture_in(root, place, CapturePhase::Ordinary)?;
        Ok(())
    }

    pub(super) fn capture_in(
        &mut self,
        root: PatternId,
        place: Option<Place>,
        phase: CapturePhase,
    ) -> BuildResult<()> {
        if self.typed.patterns.nodes[root.index()]
            .bindings
            .needs_capture
        {
            if (place.is_some() || self.environment.is_some())
                && self.typed.loan_profile
                && self.typed.patterns.nodes[root.index()].specializes
                && matches!(phase, CapturePhase::Ordinary | CapturePhase::Match)
            {
                self.declare_captures(root, None);
            }
            let mut through_reference = CaptureReference::None;
            let mut base = place;
            while let Some(Place::Projection(id)) = base {
                let projection = self.model.projection(&self.body, id);
                if matches!(projection.kind, ProjectionKind::Dereference { .. }) {
                    through_reference = CaptureReference::Scrutinee;
                    break;
                }
                base = Some(projection.base);
            }
            self.scratch.capture_variant_addresses.clear();
            self.scratch.captured_binding = false;
            self.capture_selected(root, place, phase, through_reference)?;
            if self.scratch.captured_binding {
                for &id in &self.scratch.capture_variant_addresses {
                    let projection =
                        &mut self.model.projections[self.body.projections.first() + id.index()];
                    let ProjectionKind::Dereference { usage, .. } = &mut projection.kind else {
                        unreachable!();
                    };
                    *usage = DereferenceUse::SelectedVariant;
                }
            }
        }
        Ok(())
    }

    fn capture_selected(
        &mut self,
        root: PatternId,
        place: Option<Place>,
        phase: CapturePhase,
        through_reference: CaptureReference,
    ) -> BuildResult<()> {
        let patterns = &self.typed.patterns;
        let node = self.selected(root);
        let place = place.or_else(|| self.captured_pattern_place(root));
        if !node.bindings.needs_capture && place.is_none() {
            return Ok(());
        }
        let source = node.source.node;
        match node.kind {
            Kind::Wildcard | Kind::Range(_) | Kind::Text(_) => {}
            Kind::Bind {
                def,
                local,
                mutable,
                capture,
                subpattern,
            } => {
                let in_arm = matches!(phase, CapturePhase::Match);
                if !in_arm && let Some(child) = subpattern {
                    self.capture_selected(child, place, phase, through_reference)?;
                }
                if matches!(phase, CapturePhase::GuardView) {
                    let binding = self.scratch.capture_locals[&def];
                    self.bind_view(source, binding, place.ok_or(Missing("lowered place"))?)?;
                    return Ok(());
                }
                if self.typed.loan_profile
                    && matches!(phase, CapturePhase::GuardSuccess)
                    && matches!(capture, Capture::Ref(..))
                {
                    return Ok(());
                }
                let binding = self
                    .scratch
                    .capture_locals
                    .get(&def)
                    .copied()
                    .unwrap_or_else(|| {
                        let binding = self.local(
                            source,
                            local,
                            Some(def),
                            LocalRole::Binding {
                                initialized: place.is_some(),
                            },
                        );
                        self.model.locals[self.body.locals.first() + binding.index()].mutable =
                            mutable;
                        binding
                    });
                // An arm declares the outer binding first. Its move must
                // follow any reads by inner bindings of the same place.
                let outer_copies = in_arm
                    && subpattern.is_some()
                    && matches!(capture, Capture::Value)
                    && self.typed.types.is_copy(local);
                if in_arm
                    && !outer_copies
                    && let Some(child) = subpattern
                {
                    self.capture_selected(child, place, phase, through_reference)?;
                }
                if let Some(place) = place {
                    self.scratch.captured_binding = true;
                    let value = match capture {
                        Capture::Value => Rvalue::Read(place, self.read_kind(local)),
                        Capture::Ref(_, mutable) => Rvalue::Borrow(place, BorrowKind::new(mutable)),
                    };
                    let value = self.eval(source, local, value);
                    self.emit(source, Instruction::Store(Place::Local(binding), value));
                }
                if outer_copies && let Some(child) = subpattern {
                    self.capture_selected(child, place, phase, through_reference)?;
                }
            }
            Kind::Deref { pattern, .. } => {
                let child = patterns.nodes[pattern.index()];
                let place = place.map(|base| self.project(source, base, node.input));
                if matches!(phase, CapturePhase::Match)
                    && !child.bindings.needs_capture
                    && matches!(child.kind, Kind::Product { variant: Some(variant), .. }
                        if self.has_tag(variant))
                    && let Some(Place::Projection(id)) = place
                {
                    // When the arm binds, its capture pass also forms the
                    // addresses of tested sibling variants without bindings.
                    self.scratch.capture_variant_addresses.push(id);
                }
                if self.typed.loan_profile
                    && through_reference == CaptureReference::Nested
                    && matches!(
                        child.kind,
                        Kind::Slice {
                            minimum: 0,
                            exact: true,
                            ..
                        }
                    )
                    && let Some(place) = place
                {
                    // An empty nested slice still selects a reference and
                    // carries metadata on the successful capture path.
                    self.emit(source, Instruction::Probe(place));
                }
                self.capture_selected(pattern, place, phase, CaptureReference::Nested)?;
            }
            Kind::Product { fields, .. } | Kind::Slice { fields, .. } => {
                if patterns.unconditional_repeat(node, fields) {
                    return Ok(());
                }
                for index in fields.indices() {
                    let field = patterns.fields[index];
                    let child = self.selected(field.pattern);
                    if matches!(child.kind, Kind::Wildcard)
                        || self.typed.loan_profile
                            && (through_reference != CaptureReference::None
                                || matches!(phase, CapturePhase::Match) && node.specializes)
                            && !child.bindings.needs_capture
                    {
                        continue;
                    }
                    let place = place.map(|base| {
                        let source = child.source.node;
                        let kind = self.member_kind(node, field.member);
                        if child.bindings.has_alternatives || !child.bindings.needs_capture {
                            // Form selected field addresses in capture order. An
                            // alternative can reuse its dominating parent address.
                            let place = Place::Projection(self.projection(base, child.input, kind));
                            self.emit(source, Instruction::Probe(place));
                            place
                        } else {
                            self.new_projection(source, base, child.input, kind)
                        }
                    });
                    self.capture_selected(field.pattern, place, phase, through_reference)?;
                }
            }
            Kind::Or(edges) => {
                if !node.bindings.needs_capture {
                    return Ok(());
                }
                let first = patterns.alternatives[edges.start as usize];
                let Some(choice) = self.scratch.choices.get(&root).copied() else {
                    self.capture_selected(first, place, phase, through_reference)?;
                    return Ok(());
                };
                let done = self.block(source);
                let retain = self.retain_owned_alternatives(node.input);
                let mut alternatives = edges.indices().peekable();
                while let Some(index) = alternatives.next() {
                    let child = patterns.alternatives[index];
                    let total = matches!(phase, CapturePhase::Ordinary | CapturePhase::Match)
                        && self.total(child);
                    if alternatives.peek().is_none()
                        || (total && !retain && !matches!(phase, CapturePhase::Match))
                    {
                        self.capture_selected(child, place, phase, through_reference)?;
                        self.terminate(source, Terminator::Jump(done));
                        break;
                    }
                    let matched = self.block(source);
                    let next = self.block(source);
                    let dispatch = if total && retain {
                        Terminator::FalseEdge(matched, next)
                    } else {
                        let equal = match choice {
                            Choice::RetestVariant => {
                                let variant = self
                                    .selected_variant(child)
                                    .ok_or(Missing("pattern variant"))?;
                                self.eval(
                                    source,
                                    BOOL,
                                    Rvalue::VariantTest(
                                        place.ok_or(Missing("lowered place"))?,
                                        variant,
                                    ),
                                )
                            }
                            Choice::Saved(local, first) => {
                                let actual = self.read(source, CHOICE, Place::Local(local));
                                let required = self.eval(
                                    source,
                                    CHOICE,
                                    Rvalue::Immediate(first + (output_index(index)? - edges.start)),
                                );
                                self.eval(
                                    source,
                                    BOOL,
                                    Rvalue::Binary(BinaryOp::Eq, actual, required),
                                )
                            }
                        };
                        Terminator::Branch(equal, matched, next)
                    };
                    self.terminate(source, dispatch);
                    self.enter(matched);
                    self.capture_selected(child, place, phase, through_reference)?;
                    self.terminate(source, Terminator::Jump(done));
                    self.enter(next);
                }
                self.enter(done);
            }
        }
        Ok(())
    }

    pub(super) fn member_kind(
        &self,
        pattern: super::super::super::patterns::Selected<TypeId>,
        member: Member,
    ) -> ProjectionKind {
        let owner = pattern.input;
        match member {
            Member::Tuple(index) => ProjectionKind::Field {
                owner,
                selection: AggregateOp::TupleField(index),
            },
            Member::Nominal(field) => ProjectionKind::Field {
                owner,
                selection: AggregateOp::Field(field),
            },
            Member::Index(first) if matches!(self.typed.types.get(owner), Shape::Array(..)) => {
                ProjectionKind::Elements {
                    array: owner,
                    first,
                }
            }
            Member::Index(index) => ProjectionKind::Slice(SliceProjection::Index(index[0])),
            Member::FromEnd(offset) => {
                let Kind::Slice { minimum, .. } = pattern.kind else {
                    unreachable!()
                };
                ProjectionKind::Slice(SliceProjection::FromEnd(offset, minimum))
            }
            Member::Subslice(prefix, suffix) => {
                ProjectionKind::Slice(SliceProjection::Subslice(prefix, suffix))
            }
            Member::Subarray(first, _) => ProjectionKind::Subarray {
                array: owner,
                first,
            },
        }
    }
}
