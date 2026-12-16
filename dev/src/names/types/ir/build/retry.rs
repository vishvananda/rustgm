use super::super::super::patterns::Kind;
use super::super::super::{patterns::ranks, store::Primitive};
use super::selected::{BOOL, CHOICE, Choice};
use super::{
    BinaryOp, BlockId, Body, Builder, Edges, Instruction, LocalId, NodeId, PatternId, Place,
    ProjectionId, ProjectionKind, Rvalue, Shape, Terminator, TypeId, ValueId,
};
use crate::names::types::ir::build::BuildResult;
use crate::source::{Missing, output_index};

#[derive(Clone, Copy)]
struct Continuations {
    resume: BlockId,
    matched: BlockId,
    first_failure: BlockId,
    resume_failure: BlockId,
}

impl Builder<'_> {
    pub(super) fn retry_decision(
        &mut self,
        root: PatternId,
        place: Option<Place>,
        source: NodeId,
        [matched, failed, entry, resume]: [BlockId; 4],
    ) -> BuildResult<()> {
        let choices = self.typed.patterns.nodes[root.index()]
            .bindings
            .has_alternatives;
        if choices {
            self.allocate_retry_choices(root);
        }
        self.terminate(source, Terminator::Jump(entry));
        self.enter(entry);
        self.test_retry(
            root,
            place,
            Continuations {
                resume,
                matched,
                first_failure: failed,
                resume_failure: failed,
            },
        )?;
        if !choices && self.total(root) {
            // Retain the bypass for ownership only. A decision with a real
            // first failure already reaches the later arms without the guard.
            let start = self.body.blocks.first() + entry.index();
            if let Some(endpoint) = self.model.blocks[start..].iter_mut().find(
                |block| matches!(block.terminator, Terminator::Jump(target) if target == matched),
            ) {
                endpoint.terminator = Terminator::FalseEdge(matched, failed);
                self.body.flags |= Body::IMAGINARY;
            }
        }
        Ok(())
    }

    fn allocate_retry_choices(&mut self, root: PatternId) {
        let patterns = &self.typed.patterns;
        self.scratch.guard_choices.push(root);
        while let Some(root) = self.scratch.guard_choices.pop() {
            let node = self.selected(root);
            if !node.bindings.has_alternatives {
                continue;
            }
            match node.kind {
                Kind::Bind {
                    subpattern: Some(child),
                    ..
                }
                | Kind::Deref { pattern: child, .. } => {
                    self.scratch.guard_choices.push(child);
                }
                Kind::Product { fields, .. } | Kind::Slice { fields, .. } => {
                    self.scratch.guard_choices.extend(
                        patterns.fields[fields.indices()]
                            .iter()
                            .rev()
                            .map(|field| field.pattern),
                    );
                }
                Kind::Or(edges) => {
                    let choice = self.new_choice(node.source.node);
                    let first = self.scratch.next_guard_choice;
                    self.scratch
                        .choices
                        .insert(root, Choice::Saved(choice, first));
                    self.scratch.next_guard_choice += edges.end - edges.start;
                    self.scratch
                        .guard_choices
                        .extend(patterns.alternatives[edges.indices()].iter().rev().copied());
                }
                _ => unreachable!(),
            }
        }
    }

    fn test_retry(
        &mut self,
        root: PatternId,
        place: Option<Place>,
        steps: Continuations,
    ) -> BuildResult<()> {
        let patterns = &self.typed.patterns;
        let node = self.selected(root);
        let source = node.source.node;
        let place = place.or_else(|| self.captured_pattern_place(root));
        match node.kind {
            Kind::Bind {
                subpattern: Some(child),
                ..
            }
            | Kind::Deref { pattern: child, .. } => {
                let entry = self.block(source);
                let resume = self.block(source);
                self.terminate(source, Terminator::Jump(entry));
                self.enter(entry);
                let place = if matches!(node.kind, Kind::Deref { .. }) {
                    place.map(|place| self.project(source, place, node.input))
                } else {
                    place
                };
                self.test_retry(child, place, Continuations { resume, ..steps })?;
                self.connect_resume(source, steps.resume, resume);
            }
            Kind::Product { fields, variant } => {
                if variant.is_none() && patterns.unconditional_repeat(node, fields) {
                    self.terminate(source, Terminator::Jump(steps.matched));
                    self.connect_resume(source, steps.resume, steps.resume_failure);
                } else {
                    let test =
                        if let Some(variant) = variant.filter(|&variant| self.has_tag(variant)) {
                            let place = place.ok_or(Missing("variant test place"))?;
                            Some(self.eval(source, BOOL, Rvalue::VariantTest(place, variant)))
                        } else {
                            None
                        };
                    self.retry_fields(source, fields, place, node, steps, test)?;
                }
            }
            Kind::Slice {
                minimum,
                exact,
                fields,
            } => {
                let test = if minimum != 0 || exact {
                    let place = place.ok_or(Missing("slice test place"))?;
                    Some(self.slice_length_test(source, place, minimum, exact))
                } else {
                    None
                };
                self.retry_fields(source, fields, place, node, steps, test)?;
            }
            Kind::Or(edges) => self.retry_alternatives(root, source, edges, place, steps)?,
            Kind::Range(range)
                if self.typed.loan_profile
                    && let Some(bits) = self.retry_equality(node.input, range) =>
            {
                let left = self.read(source, node.input, place.ok_or(Missing("lowered place"))?);
                let right = self.eval(source, node.input, Rvalue::Immediate(bits));
                let equal = self.eval(source, BOOL, Rvalue::Binary(BinaryOp::Eq, left, right));
                self.terminate(
                    source,
                    Terminator::Branch(equal, steps.matched, steps.first_failure),
                );
                self.connect_resume(source, steps.resume, steps.resume_failure);
            }
            _ => {
                self.test_pattern(root, place, steps.matched, steps.first_failure)?;
                self.connect_resume(source, steps.resume, steps.resume_failure);
            }
        }
        Ok(())
    }

    fn retry_equality(&self, ty: TypeId, range: u32) -> Option<u32> {
        let bounds = self.typed.patterns.ranges[range as usize];
        let Shape::Primitive(primitive @ (Primitive::Integer(_) | Primitive::Char)) =
            self.typed.types.get(ty)
        else {
            return None;
        };
        if bounds.low != bounds.high {
            return None;
        }
        u32::try_from(ranks::bits(primitive, bounds.low)).ok()
    }

    fn connect_resume(&mut self, source: NodeId, entry: BlockId, next: BlockId) {
        self.activate(entry);
        self.enter(entry);
        self.terminate(source, Terminator::Jump(next));
    }

    pub(super) fn select_place(&mut self, source: NodeId, id: ProjectionId) {
        if matches!(
            self.model.projection(&self.body, id).kind,
            ProjectionKind::Field { .. }
                | ProjectionKind::Elements { .. }
                | ProjectionKind::Subarray { .. }
        ) {
            self.model.selections.push(id);
            self.emit(source, Instruction::Select(id));
        }
    }

    pub(super) fn select_member(
        &mut self,
        source: NodeId,
        base: Place,
        owner: super::super::super::patterns::Selected<TypeId>,
        ty: TypeId,
        member: super::super::super::patterns::Member,
    ) -> Place {
        let kind = self.member_kind(owner, member);
        if matches!(kind, ProjectionKind::Slice(_)) {
            self.new_projection(source, base, ty, kind)
        } else {
            let id = self.projection(base, ty, kind);
            self.select_place(source, id);
            Place::Projection(id)
        }
    }

    fn retry_fields(
        &mut self,
        source: NodeId,
        fields: Edges,
        base: Option<Place>,
        owner: super::super::super::patterns::Selected<TypeId>,
        steps: Continuations,
        test: Option<ValueId>,
    ) -> BuildResult<()> {
        let patterns = &self.typed.patterns;
        let mut fields = fields.indices().peekable();
        let mut entry = if fields.peek().is_none() {
            steps.matched
        } else {
            self.block(source)
        };
        let branch = test.map_or(Terminator::Jump(entry), |test| {
            Terminator::Branch(test, entry, steps.first_failure)
        });
        self.terminate(source, branch);

        let mut resume_failure = steps.resume_failure;
        while let Some(index) = fields.next() {
            let field = patterns.fields[index];
            let part = self.selected(field.pattern);
            let resume = self.block(part.source.node);
            let matched = if fields.peek().is_none() {
                steps.matched
            } else {
                self.block(source)
            };
            self.enter(entry);
            // A bare wildcard or binding never reads the input in this decision.
            let place = if self.capture_only(field.pattern) {
                base
            } else {
                base.map(|base| {
                    self.select_member(part.source.node, base, owner, part.input, field.member)
                })
            };
            // A failed first search in any field rejects the product.
            // Advancing previous choices cannot change that field.
            self.test_retry(
                field.pattern,
                place,
                Continuations {
                    resume,
                    matched,
                    first_failure: steps.first_failure,
                    resume_failure,
                },
            )?;
            resume_failure = resume;
            entry = matched;
        }
        self.connect_resume(source, steps.resume, resume_failure);
        Ok(())
    }

    fn capture_only(&self, mut root: PatternId) -> bool {
        loop {
            match self.typed.patterns.nodes[root.index()].kind {
                Kind::Bind {
                    subpattern: Some(child),
                    ..
                } => root = child,
                Kind::Wildcard
                | Kind::Bind {
                    subpattern: None, ..
                } => return true,
                _ => return false,
            }
        }
    }

    fn retry_alternatives(
        &mut self,
        root: PatternId,
        source: NodeId,
        edges: Edges,
        place: Option<Place>,
        steps: Continuations,
    ) -> BuildResult<()> {
        let Choice::Saved(choice, first) = self.scratch.choices[&root] else {
            unreachable!()
        };
        let sentinel = first + edges.end - edges.start;
        let mut entry = self.block(source);
        let exhausted = self.block(source);
        let mut dispatch = steps.resume;
        let patterns = &self.typed.patterns;

        // First search keeps a sentinel until some alternative matches.
        self.record_choice(source, choice, sentinel);
        self.terminate(source, Terminator::Jump(entry));
        self.activate(dispatch);
        for (ordinal, index) in edges.indices().enumerate() {
            let child = patterns.alternatives[index];
            let resume = self.block(source);
            let matched = self.block(source);
            let last = index + 1 == edges.end as usize;
            let next = if last { exhausted } else { self.block(source) };
            let selected = first + output_index(ordinal)?;
            self.enter(dispatch);
            if last {
                self.terminate(source, Terminator::Jump(resume));
            } else {
                let actual = self.read(source, CHOICE, Place::Local(choice));
                let expected = self.eval(source, CHOICE, Rvalue::Immediate(selected));
                let test = self.eval(source, BOOL, Rvalue::Binary(BinaryOp::Eq, actual, expected));
                dispatch = self.block(source);
                self.terminate(source, Terminator::Branch(test, resume, dispatch));
            }
            self.enter(entry);
            self.test_retry(
                child,
                place,
                Continuations {
                    resume,
                    matched,
                    first_failure: next,
                    resume_failure: next,
                },
            )?;
            self.enter(matched);
            self.record_choice(source, choice, selected);
            self.terminate(source, Terminator::FalseEdge(steps.matched, next));
            entry = next;
        }
        self.enter(exhausted);
        if steps.first_failure == steps.resume_failure {
            self.terminate(source, Terminator::Jump(steps.first_failure));
        } else {
            let selected = self.read(source, CHOICE, Place::Local(choice));
            let sentinel = self.eval(source, CHOICE, Rvalue::Immediate(sentinel));
            let first = self.eval(
                source,
                BOOL,
                Rvalue::Binary(BinaryOp::Eq, selected, sentinel),
            );
            self.terminate(
                source,
                Terminator::Branch(first, steps.first_failure, steps.resume_failure),
            );
        }
        Ok(())
    }

    fn record_choice(&mut self, source: NodeId, choice: LocalId, index: u32) {
        let value = self.eval(source, CHOICE, Rvalue::Immediate(index));
        self.emit(source, Instruction::Store(Place::Local(choice), value));
    }
}
