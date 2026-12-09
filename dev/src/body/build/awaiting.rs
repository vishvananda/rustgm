//! Preserve evaluation order around suspension in authored resumable bodies.
use super::{
    Action, Builder, Error, Kind as Syntax, LocalId, LocalKind, NodeFacts, NodeId, NodeKey,
    Operation, Owner, Place, Rvalue, Type, ValueId, Work,
};
use crate::{
    resolve::unit::Unit,
    sema::protocol_plans::{self, Kind},
    support::hash::HashMap,
    syntax::ast::BlockFlavor,
};

#[derive(Default)]
pub(super) struct Suspensions {
    nodes: HashMap<NodeId, bool>,
    children: Vec<NodeId>,
    pending: Vec<(NodeId, bool)>,
    operands: Vec<SavedOperand>,
}

#[derive(Clone, Copy)]
struct SavedOperand {
    owner: NodeId,
    operand: NodeId,
    storage: LocalId,
}

#[derive(Clone, Copy)]
pub(super) enum Operands {
    Call(NodeId),
    Elements,
    Fields { base: Option<NodeId> },
}

impl Suspensions {
    /// Record whether an expression reaches a suspension in this body.
    fn contains(&mut self, unit: &Unit, facts: &[NodeFacts], root: NodeId) -> bool {
        self.pending.push((root, false));
        let ast = &unit.configured.ast;
        while let Some((node, finish)) = self.pending.pop() {
            if self.nodes.contains_key(&node) {
                continue;
            }
            let index = node.get() as usize;
            let syntax = ast.node(node).kind;
            if !unit.configured.active[index] || deferred(syntax) {
                self.nodes.insert(node, false);
                continue;
            }
            if matches!(syntax, Syntax::Yield(_))
                || matches!(
                    facts.get(index).and_then(|fact| fact.operation),
                    Some(Operation::Await { .. })
                )
            {
                self.nodes.insert(node, true);
                continue;
            }
            self.children.clear();
            ast.push_children(node, &mut self.children);
            if finish {
                let found = self
                    .children
                    .iter()
                    .any(|child| self.nodes.get(child) == Some(&true));
                self.nodes.insert(node, found);
            } else {
                self.pending.push((node, true));
                self.pending
                    .extend(self.children.iter().map(|&child| (child, false)));
            }
        }
        self.nodes.get(&root) == Some(&true)
    }

    fn take_operand(&mut self, owner: NodeId) -> Option<SavedOperand> {
        if self
            .operands
            .last()
            .is_some_and(|saved| saved.owner == owner)
        {
            self.operands.pop()
        } else {
            None
        }
    }
}

const fn deferred(syntax: Syntax) -> bool {
    matches!(
        syntax,
        Syntax::Item(_)
            | Syntax::Closure { .. }
            | Syntax::ConstClosure { .. }
            | Syntax::Block {
                flavor: BlockFlavor::Const
                    | BlockFlavor::Async
                    | BlockFlavor::AsyncMove
                    | BlockFlavor::Gen
                    | BlockFlavor::GenMove,
                ..
            }
    )
}

impl Builder<'_> {
    pub(super) fn sequence_operands(
        &mut self,
        owner: NodeId,
        operands: impl DoubleEndedIterator<Item = NodeId>,
        form: Operands,
    ) -> Result<(), Error> {
        let base = match form {
            Operands::Fields { base } => base,
            _ => None,
        };
        let restore = self.scratch.work.len();
        self.scratch.work.extend(base.map(Work::Place));
        if !self.resumable_operands() {
            self.scratch.work.extend(operands.rev().map(Work::Enter));
            return Ok(());
        }
        let mut later_suspension = base.is_some_and(|base| self.reaches_suspension(base));
        for entry in operands.rev() {
            if !self.active(entry) {
                continue;
            }
            if later_suspension {
                let mut operand = entry;
                if matches!(form, Operands::Fields { .. }) {
                    while let Syntax::Attributed { value, .. } = self.kind(operand) {
                        operand = value;
                    }
                }
                if self.storable_operand(operand)? {
                    self.scratch.work.push(Work::SaveOperand { owner, operand });
                }
            } else {
                later_suspension = self.reaches_suspension(entry);
            }
            self.scratch.work.push(Work::Enter(entry));
        }
        if later_suspension {
            let callee = match form {
                Operands::Call(callee) => {
                    // An indirect target is an evaluated value, not an item
                    // identity we can re-form in the continuation.
                    if self.storable_operand(callee)? {
                        self.scratch.work.push(Work::SaveOperand {
                            owner,
                            operand: callee,
                        });
                    }
                    Some(callee)
                }
                _ => None,
            };
            self.scratch
                .work
                .insert(restore, Work::RestoreOperands { owner, callee });
        }
        Ok(())
    }

    /// The authored place is evaluated after the assignment's value. Keep
    /// that value if computing the place suspends, including compound and
    /// aggregate assignment, without replaying either operand.
    pub(super) fn stage_assignment_value(
        &mut self,
        owner: NodeId,
        place: NodeId,
        value: NodeId,
    ) -> Result<(), Error> {
        if self.resumable_operands()
            && self.reaches_suspension(place)
            && self.storable_operand(value)?
        {
            self.scratch.work.push(Work::RestoreOperands {
                owner,
                callee: None,
            });
            self.scratch.work.push(Work::Place(place));
            self.scratch.work.push(Work::SaveOperand {
                owner,
                operand: value,
            });
        } else {
            self.scratch.work.push(Work::Place(place));
        }
        self.scratch.work.push(Work::Enter(value));
        Ok(())
    }

    fn storable_operand(&self, operand: NodeId) -> Result<bool, Error> {
        let ty = self.ty(operand)?;
        let types = &self.facts.types;
        // The original ownership proof checks the synthetic local exactly
        // like an authored local. Lifetimes and destruction across suspend
        // still require their generated-frame proofs.
        Ok(ty != crate::types::TypeId::UNIT
            && types.is_sized(ty) == Some(true)
            && types.contains_regions(ty) == Some(false)
            && !matches!(
                types.kind(ty),
                Some(Type::Never | Type::FunctionItem { .. })
            ))
    }

    fn resumable_operands(&self) -> bool {
        self.authored_async_execution() || matches!(self.body.owner, Owner::GeneratorBody { .. })
    }

    fn authored_async_execution(&self) -> bool {
        matches!(self.body.owner, Owner::AsyncBody { .. })
            || matches!(self.body.owner, Owner::Closure { identity, .. }
                if self.facts.closures.identity(identity).is_some_and(|body| body.deferred().is_some()))
    }

    fn reaches_suspension(&mut self, node: NodeId) -> bool {
        let suspensions = self.suspension_nodes.get_or_insert_with(Box::default);
        suspensions.contains(self.unit, self.node_facts, node)
    }

    pub(super) fn save_operand(&mut self, owner: NodeId, operand: NodeId) -> Result<(), Error> {
        let value = self.value(operand)?;
        let ty = self.body.values[value.0 as usize].ty;
        let storage = self.local(owner, ty, LocalKind::Binding, None, false)?;
        self.store(operand, Place::Local(storage), value)?;
        let Some(suspensions) = self.suspension_nodes.as_deref_mut() else {
            return Err(self.error(owner, "saved operand lost its suspension analysis"));
        };
        suspensions.operands.push(SavedOperand {
            owner,
            operand,
            storage,
        });
        Ok(())
    }

    pub(super) fn restore_operands(
        &mut self,
        owner: NodeId,
        callee: Option<NodeId>,
    ) -> Result<(), Error> {
        while let Some(saved) = self
            .suspension_nodes
            .as_deref_mut()
            .and_then(|sites| sites.take_operand(owner))
        {
            if self.current.is_some() {
                let ty = self.body.locals[saved.storage.0 as usize].ty;
                let value =
                    self.evaluate(saved.operand, ty, Rvalue::Read(Place::Local(saved.storage)))?;
                // Evaluation already applied the operand's authored adjustments.
                self.set_restored_operand(saved.operand, value);
                if self.scratch.live.last() == Some(&saved.storage) {
                    self.statement(owner, Action::StorageDead(saved.storage))?;
                    self.scratch.live.pop();
                }
            }
        }
        if self.current.is_some()
            && let Some(callee) = callee
        {
            let evaluated = self.value(callee)?;
            let original = self.body.values[evaluated.0 as usize];
            if matches!(original.kind, Rvalue::Function(_)) {
                // Reuse the already selected item identity after resumption.
                let value = self.evaluate(callee, original.ty, original.kind)?;
                self.set_restored_operand(callee, value);
            }
        }
        Ok(())
    }

    fn set_restored_operand(&mut self, node: NodeId, value: ValueId) {
        self.scratch.values[self.source.file.0 as usize][node.get() as usize] = value.0;
    }

    pub(super) fn async_block(&mut self, node: NodeId) -> Result<ValueId, Error> {
        let source = NodeKey {
            file: self.source.file,
            node,
        };
        let checked = self
            .facts
            .async_block(source)
            .ok_or_else(|| self.error(node, "async expression lost its actual checked body"))?;
        let definition = checked.owner;
        let constructor = self.facts.definitions[definition.0 as usize]
            .ok_or_else(|| self.error(node, "async expression lost its checked constructor"))?;
        let Some(Type::FunctionItem { signature, .. }) = self.facts.types.kind(constructor) else {
            return Err(self.error(node, "async expression constructor has a different type"));
        };
        let result = self.ty(node)?;
        let callee = self.evaluate(node, constructor, Rvalue::Function(definition))?;
        let arguments = if let Some(environment) = checked.environment.as_deref() {
            self.capture_arguments(node, &environment.field_types, Some(environment))?
        } else {
            self.block_capture_arguments(node, &checked.inputs)?
        };
        self.evaluate(
            node,
            result,
            Rvalue::Call {
                signature,
                callee,
                arguments,
            },
        )
    }

    pub(super) fn block_capture_arguments(
        &mut self,
        node: NodeId,
        inputs: &[crate::sema::nested_outputs::BlockInput],
    ) -> Result<super::ValueList, Error> {
        let start = self.index(node, self.body.arguments.len())?;
        for input in inputs {
            let local = self.scratch.definitions[input.binding.0 as usize]
                .ok_or_else(|| self.error(node, "block capture has no live enclosing binding"))?;
            if self.body.locals[local.0 as usize].ty != input.ty {
                return Err(self.error(node, "block capture changed its checked enclosing type"));
            }
            let value = self.evaluate(node, input.ty, Rvalue::Read(Place::Local(local)))?;
            self.body.arguments.push(value);
        }
        let end = self.index(node, self.body.arguments.len())?;
        Ok(super::ValueList { start, end })
    }

    pub(super) fn block_capture_parameters(
        &mut self,
        inputs: &[crate::sema::nested_outputs::BlockInput],
    ) -> Result<(), Error> {
        let node = self.source.node;
        for (index, input) in inputs.iter().enumerate() {
            let ordinal = self.index(node, index)?;
            self.local(
                node,
                input.ty,
                LocalKind::Parameter(ordinal),
                Some(input.binding),
                input.mutable,
            )?;
        }
        Ok(())
    }

    pub(super) fn binary_suspends(
        &mut self,
        node: NodeId,
        left: NodeId,
        right: NodeId,
    ) -> Result<bool, Error> {
        if !self.resumable_operands()
            || !matches!(self.fact(node)?.operation, Some(Operation::Binary { .. }))
            || !matches!(
                self.facts.types.kind(self.ty(left)?),
                Some(Type::Primitive(_))
            )
        {
            return Ok(false);
        }
        Ok(self.reaches_suspension(right))
    }

    pub(super) fn save_binary_left(
        &mut self,
        node: NodeId,
        left: NodeId,
        right: NodeId,
    ) -> Result<(), Error> {
        let base = self.scratch.live.len();
        let value = self.value(left)?;
        let ty = self.body.values[value.0 as usize].ty;
        let saved = self.local(node, ty, LocalKind::Binding, None, false)?;
        // Preserve the evaluated value across suspension even when the
        // original left operand read mutable memory.
        self.store(node, Place::Local(saved), value)?;
        self.scratch.work.push(Work::FinishSavedBinary {
            node,
            left,
            right,
            saved,
            base,
        });
        self.scratch.work.push(Work::Enter(right));
        Ok(())
    }

    pub(super) fn finish_saved_binary(
        &mut self,
        node: NodeId,
        left: NodeId,
        right: NodeId,
        saved: LocalId,
        base: usize,
    ) -> Result<(), Error> {
        if self.current.is_some() {
            let ty = self.body.locals[saved.0 as usize].ty;
            let value = self.evaluate(left, ty, Rvalue::Read(Place::Local(saved)))?;
            let result = self.binary(node, left, right, Some(value))?;
            if self.scratch.live.last() == Some(&saved) {
                self.statement(node, Action::StorageDead(saved))?;
                self.scratch.live.pop();
            }
            self.save(node, result)?;
        } else {
            self.scratch.live.truncate(base);
        }
        Ok(())
    }

    pub(super) fn awaiting(&mut self, node: NodeId, operand: NodeId) -> Result<ValueId, Error> {
        if !self.authored_async_execution() {
            return Err(self.error(node, "await requires an authored async body"));
        }
        let Some(Operation::Await { plan }) = self.fact(node)?.operation else {
            return Err(self.error(node, "await lost its checked protocol plan"));
        };
        let checked = protocol_plans::checked(
            self.report,
            self.facts,
            self.source,
            NodeKey {
                node,
                ..self.source
            },
            plan,
        )?;
        let Kind::Await {
            operand: actual,
            into_future,
            poll,
            future,
            output,
            variants: [ready, _],
        } = checked.kind
        else {
            return Err(self.error(node, "await has another checked protocol operation"));
        };
        if actual != operand || output != self.ty(node)? {
            return Err(self.error(node, "await changed its checked operand or output"));
        }
        let converted = self.implicit_call(node, into_future, self.value(operand)?)?;
        if self.body.values[converted.0 as usize].ty != future {
            return Err(self.error(node, "await conversion changed its checked future type"));
        }
        let method = self.protocol_callee(node, poll.callable)?;
        self.evaluate(
            node,
            output,
            Rvalue::Await {
                future: converted,
                poll: method,
                signature: poll.signature,
                ready,
            },
        )
    }
}
