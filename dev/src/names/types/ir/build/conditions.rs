use super::{
    Arm, BlockId, Body, Builder, Join, NodeId, PatternId, Place, Syntax, Task, Terminator,
};
use crate::names::types::ir::build::BuildResult;
use crate::source::Missing;

#[derive(Clone, Copy)]
pub(super) struct ConditionTarget {
    yes: BlockId,
    no: BlockId,
    scope: usize,
    imaginary: bool,
}

impl Builder<'_> {
    pub(super) fn if_let(
        &mut self,
        condition: NodeId,
        join: Join,
        blocks: [BlockId; 2],
        arms: [Arm; 2],
    ) {
        let condition = self.pattern(condition);
        let site = self.body.source.child(condition);
        if self.before_2024(join.source)
            && let Some(condition) = self.typed.patterns.condition_at(site)
        {
            self.begin_super_scope(condition.input.node, join.source);
            self.push(Task::LegacyIfLet(join, blocks, condition.pattern, arms));
            self.eval_pattern_subject(condition.input.node);
        } else {
            self.branch_arms(join, blocks, arms);
            self.push_chain(condition, blocks, join.scope, true);
        }
    }

    pub(super) fn legacy_if_let(
        &mut self,
        mut join: Join,
        blocks: [BlockId; 2],
        pattern: PatternId,
        arms: [Arm; 2],
    ) -> BuildResult<()> {
        let place = self.place.take();
        let [yes, no] = blocks;
        let matched = self.block(join.source);
        let choices = self.prepare_choices(pattern, false);
        let failed = self.block(join.source);
        let matched = self.condition_pattern(
            pattern,
            place,
            join.source,
            [matched, failed],
            choices,
            true,
        )?;
        self.enter(failed);
        if self.current.is_some() {
            self.terminate(join.source, Terminator::Jump(no));
        }
        join.scope = self.scratch.storage.len();
        self.enter(matched);
        if self.current.is_some() {
            self.capture_pattern(pattern, place)?;
            self.terminate(join.source, Terminator::Jump(yes));
        }
        self.branch_arms(join, blocks, arms);
        Ok(())
    }

    pub(super) fn is_chain(&self, source: NodeId) -> bool {
        self.typed
            .patterns
            .is_chain(self.body.source.child(self.pattern(source)))
    }

    pub(super) fn push_chain(
        &mut self,
        source: NodeId,
        [yes, no]: [BlockId; 2],
        scope: usize,
        imaginary: bool,
    ) {
        self.push(Task::Chain {
            entry: None,
            source,
            target: ConditionTarget {
                yes,
                no,
                scope,
                imaginary,
            },
        });
    }

    pub(super) fn chain(&mut self, mut source: NodeId, mut target: ConditionTarget) {
        while self.current.is_some() {
            if self.is_chain(source) {
                source = self.pattern(source);
                let site = self.body.source.child(source);
                if let Some(condition) = self.typed.patterns.condition_at(site) {
                    self.push(Task::ChainPattern(source, condition.pattern, target));
                    // The chain's edges end this storage after the pattern
                    // and any subsequent operands on the same path.
                    self.begin_super_condition(condition.input.node);
                    self.eval_pattern_subject(condition.input.node);
                    return;
                }
                let Syntax::Binary(_, left, right) = self.syntax(source) else {
                    unreachable!()
                };
                let next = self.block(right);
                self.push(Task::Chain {
                    entry: Some(next),
                    source: right,
                    target,
                });
                source = left;
                target.yes = next;
            } else {
                self.push(Task::ChainValue(source, target, self.scratch.storage.len()));
                self.eval_scoped_value(source, false);
                return;
            }
        }
    }

    fn finish_failure(&mut self, source: NodeId, target: ConditionTarget, cleanup: BlockId) {
        self.enter(cleanup);
        if self.current.is_some() {
            self.end_storage(target.scope, source);
            self.terminate(source, Terminator::Jump(target.no));
        }
    }

    pub(super) fn chain_value(&mut self, source: NodeId, target: ConditionTarget, scope: usize) {
        if self.model.plan_destruction {
            // A boolean operand has its own temporary scope. Pattern
            // bindings from earlier operands stay in the chain's scope.
            self.end_scope(scope, source);
        }
        if let Some(test) = self.value {
            let cleanup = self.block(source);
            self.terminate(source, Terminator::Branch(test, target.yes, cleanup));
            self.finish_failure(source, target, cleanup);
        }
    }

    pub(super) fn chain_pattern(
        &mut self,
        source: NodeId,
        pattern: PatternId,
        target: ConditionTarget,
    ) -> BuildResult<()> {
        if self.current.is_none() {
            return Ok(());
        }
        let place = self.place.take();
        let matched = self.block(source);
        let proof_choices = self.prepare_choices(pattern, false);
        let failed = self.block(source);
        let matched = self.condition_pattern(
            pattern,
            place,
            source,
            [matched, failed],
            proof_choices,
            target.imaginary,
        )?;
        self.finish_failure(source, target, failed);
        self.enter(matched);
        self.capture_pattern(pattern, place)?;
        self.terminate(source, Terminator::Jump(target.yes));
        Ok(())
    }

    pub(super) fn let_else(
        &mut self,
        source: NodeId,
        pattern: PatternId,
        otherwise: NodeId,
        input_scope: usize,
    ) -> BuildResult<()> {
        if self.current.is_none() {
            return Ok(());
        }
        let place = self.place.take();
        let scope = if self.model.plan_destruction {
            input_scope
        } else {
            self.scratch.storage.len()
        };
        let matched = self.block(source);
        let rejected = self.block(otherwise);
        let failure_body = self.block(otherwise);
        let resumed = self.block(source);
        let proof_choices = self.prepare_choices(pattern, false);
        let entry = self.current.ok_or(Missing("current basic block"))?;
        let matched = if self.total(pattern) && !proof_choices {
            self.condition_pattern(
                pattern,
                place,
                source,
                [matched, rejected],
                proof_choices,
                true,
            )?
        } else {
            self.test_pattern(pattern, place, matched, rejected)?;
            if !self.scratch.incoming[rejected.index()] {
                self.imaginary_failure(source, entry, rejected);
            }
            matched
        };
        let decision_scope = self.scratch.storage.len();
        self.enter(matched);
        self.capture_pattern(pattern, place)?;
        self.terminate(source, Terminator::Jump(resumed));
        let saved = self.scratch.saved_storage.len();
        self.scratch
            .saved_storage
            .extend_from_slice(&self.scratch.storage[scope..]);
        self.scratch.storage.truncate(decision_scope);

        self.enter(rejected);
        self.end_scope(scope, otherwise);
        self.terminate(otherwise, Terminator::Jump(failure_body));
        self.enter(failure_body);
        self.push(Task::LetElseResume(source, resumed, saved));
        self.eval_scoped_value(otherwise, false);
        Ok(())
    }

    fn condition_pattern(
        &mut self,
        pattern: PatternId,
        place: Option<Place>,
        source: NodeId,
        [matched, failed]: [BlockId; 2],
        proof_choices: bool,
        imaginary: bool,
    ) -> BuildResult<BlockId> {
        let node = self.selected(pattern);
        let reference = self.typed.loan_profile
            && matches!(node.kind, super::super::super::patterns::Kind::Deref { .. });
        let total = self.total(pattern) && !proof_choices;
        if total && imaginary && !reference {
            self.terminate(source, Terminator::FalseEdge(matched, failed));
            return Ok(matched);
        }
        let first = self.model.blocks.len();
        let entry = self.current.ok_or(Missing("current basic block"))?;
        self.test_pattern(pattern, place, matched, failed)?;
        if !imaginary || self.scratch.incoming[failed.index()] {
            return Ok(matched);
        }
        if total && reference {
            let parent = self.body.blocks.first() + entry.index();
            let endpoint = std::iter::once(parent)
                .chain(first..self.model.blocks.len())
                .find(|&index| matches!(self.model.blocks[index].terminator, Terminator::Jump(next) if next == matched));
            if let Some(endpoint) = endpoint {
                self.model.blocks[endpoint].terminator = Terminator::FalseEdge(matched, failed);
                self.body.flags |= Body::IMAGINARY;
                self.activate(failed);
                return Ok(matched);
            }
        }
        self.enter(matched);
        let next = self.block(source);
        self.terminate(source, Terminator::FalseEdge(next, failed));
        Ok(next)
    }
}
