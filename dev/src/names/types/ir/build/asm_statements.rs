use super::{
    AggregateOp, Builder, Cast, Children, Kind, NEVER, NodeId, Operation, Place, ProjectionKind,
    Rvalue, Shape, Syntax, Task, Terminator, UNIT, ValueId,
};

impl Builder<'_> {
    pub(super) fn begin_assembly(&mut self, source: NodeId, syntax: Syntax) {
        match syntax {
            Syntax::StreamingStore(_, [first, second], _)
            | Syntax::CpuId([first, second], _)
            | Syntax::ScalarAssembly(_, [Some(first), Some(second)], _) => {
                self.push(Task::PairLeft(source, second));
                self.push(Task::Eval(first));
            }
            Syntax::StreamingLoad(op, address) => {
                self.push(Task::StreamingLoad(source, op));
                self.push(Task::Eval(address));
            }
            Syntax::AssemblyAssignment(_, output) => {
                self.push(Task::Assign(source));
                self.push(Task::Eval(output));
            }
            Syntax::AssemblyOutputs(packet, assignments) => {
                self.push(Task::AssemblyOutputs(source, assignments));
                self.push(Task::Eval(packet));
            }
            Syntax::InlineAssembly(..) | Syntax::GlobalAssembly(..) | Syntax::NakedAssembly(..) => {
                self.inline_assembly_operands(source, 0, self.scratch.arguments.len());
            }
            Syntax::MemoryAssembly(_, inputs, _) => {
                self.push(Task::MemoryAssemblyOperand(source, [None; 5], 0));
                self.push(Task::Eval(self.arena.child_at(inputs, 0).unwrap()));
            }
            Syntax::MaskedAssembly(_, [Some(first), ..], _)
            | Syntax::DivideWide([first, ..], _)
            | Syntax::FloatAssembly(_, [Some(first), ..], _) => {
                self.push(Task::AssemblyOperand(source, [None; 3], 0));
                self.push(Task::Eval(first));
            }
            Syntax::ScalarAssembly(op, [Some(input), None], _) => {
                self.push(Task::UnaryScalarAssembly(source, op));
                self.push(Task::Eval(input));
            }
            Syntax::ScalarAssembly(op, [None, None], _) => {
                self.eval(
                    source,
                    self.ty(source),
                    Rvalue::ScalarAssembly(op, [None, None]),
                );
            }
            _ => unreachable!(),
        }
    }

    fn inline_assembly_operands(&mut self, source: NodeId, next: usize, base: usize) {
        let (template, inputs) = match self.syntax(source) {
            Syntax::InlineAssembly(template, inputs)
            | Syntax::GlobalAssembly(template, inputs)
            | Syntax::NakedAssembly(template, inputs) => (template, inputs),
            _ => unreachable!(),
        };
        if next != 0 {
            let Some(value) = self.value else {
                self.scratch.arguments.truncate(base);
                return;
            };
            self.scratch.arguments.push(value);
        }
        if let Some(input) = self.arena.child_at(inputs, next) {
            if let Some(Operation::AssemblySymbol(def)) =
                self.scratch.facts.operation_at(self.typed, input)
            {
                let ty = if self.graph.def(def).kind == Kind::Static {
                    UNIT
                } else {
                    self.ty(input)
                };
                self.eval(input, ty, Rvalue::AssemblySymbol(def));
                self.push(Task::InlineAssemblyOperands(source, next + 1, base));
                return;
            }
            self.push(Task::InlineAssemblyOperands(source, next + 1, base));
            self.push(Task::Eval(input));
            return;
        }
        let first = self.model.arguments.len() as u32;
        self.model
            .arguments
            .extend_from_slice(&self.scratch.arguments[base..]);
        self.scratch.arguments.truncate(base);
        let ty = self.ty(source);
        self.eval(source, ty, Rvalue::InlineAssembly(template, first));
        if ty == NEVER {
            self.terminate(source, Terminator::Unreachable);
        }
    }

    fn assembly_outputs(&mut self, source: NodeId, assignments: Children) {
        let Some(packet) = self.value else { return };
        if matches!(
            self.model.value(&self.body, packet).kind,
            Rvalue::InlineAssembly(..)
        ) {
            self.inline_assembly_write(source, assignments, packet, 0);
            return;
        }
        let packet_ty = self.model.value(&self.body, packet).ty;
        let Shape::Tuple(words) = self.typed.types.get(packet_ty) else {
            unreachable!()
        };
        let mut index = 0;
        while let Some(assignment) = self.arena.child_at(assignments, index) {
            let Syntax::AssemblyAssignment(_, result) = self.syntax(assignment) else {
                unreachable!()
            };
            let (word, cast) = match self.syntax(result) {
                Syntax::AssemblyWord(word, _) => (word, Some(Cast::IntegerToInteger)),
                Syntax::AssemblyPointer(word) => (word, Some(Cast::RawPointer)),
                Syntax::AssemblyRegisterValue(word) => (word, None),
                _ => unreachable!(),
            };
            let word_ty = self.typed.types.lists.get(words)[usize::from(word)];
            let place = self.new_projection(
                result,
                Place::Temporary(packet),
                word_ty,
                ProjectionKind::Field {
                    owner: packet_ty,
                    selection: AggregateOp::TupleField(u32::from(word)),
                },
            );
            let mut value = self.read(result, word_ty, place);
            let expected = self.ty(result);
            if expected != word_ty {
                value = self.eval(
                    result,
                    expected,
                    Rvalue::Cast(cast.expect("typed assembly register changed type"), value),
                );
            }
            self.finish_named_assignment(assignment, value);
            index += 1;
        }
        self.unit(source);
    }

    fn inline_assembly_write(
        &mut self,
        source: NodeId,
        assignments: Children,
        packet: ValueId,
        index: u8,
    ) {
        if self.value.is_none() {
            return;
        }
        let Some(assignment) = self.arena.child_at(assignments, usize::from(index)) else {
            let ty = self.ty(source);
            if ty == UNIT {
                self.unit(source);
            } else {
                self.eval(source, ty, Rvalue::InlineOutput(packet, index));
            }
            return;
        };
        let Syntax::AssemblyAssignment(place, result) = self.syntax(assignment) else {
            unreachable!()
        };
        let value = self.eval(result, self.ty(result), Rvalue::InlineOutput(packet, index));
        self.push(Task::InlineAssemblyWrites(
            source,
            assignments,
            packet,
            index + 1,
        ));
        if let Operation::AssignProject(..) = self.operation(assignment) {
            self.start_projected_assignment(assignment, place);
        } else {
            self.finish_named_assignment(assignment, value);
        }
    }

    fn assembly_operand(&mut self, source: NodeId, mut values: [Option<ValueId>; 3], index: u8) {
        let syntax = self.syntax(source);
        let (inputs, order) = match syntax {
            Syntax::MaskedAssembly(_, inputs, order) | Syntax::FloatAssembly(_, inputs, order) => {
                (inputs, order)
            }
            Syntax::DivideWide(inputs, order) => (inputs.map(Some), order),
            _ => unreachable!(),
        };
        let role = (order >> (2 * index)) & 3;
        values[role as usize] = self.value;
        let next = index + 1;
        if let Some(input) = inputs.get(next as usize).copied().flatten() {
            self.push(Task::AssemblyOperand(source, values, next));
            self.push(Task::Eval(input));
        } else {
            let kind = match syntax {
                Syntax::MaskedAssembly(op, ..) => Rvalue::MaskedAssembly(op, values),
                Syntax::FloatAssembly(op, ..) => Rvalue::FloatAssembly(op, values),
                _ => Rvalue::DivideWide(values.map(Option::unwrap)),
            };
            self.eval(source, self.ty(source), kind);
        }
    }

    fn memory_assembly_operand(
        &mut self,
        source: NodeId,
        mut values: [Option<ValueId>; 5],
        index: u8,
    ) {
        let Syntax::MemoryAssembly(op, inputs, order) = self.syntax(source) else {
            unreachable!()
        };
        let role = (order >> (3 * index)) & 7;
        values[role as usize] = self.value;
        let next = index + 1;
        if let Some(input) = self.arena.child_at(inputs, next as usize) {
            self.push(Task::MemoryAssemblyOperand(source, values, next));
            self.push(Task::Eval(input));
        } else {
            let first = self.model.arguments.len() as u32;
            self.model.arguments.extend(
                values[..op.operands().len()]
                    .iter()
                    .map(|input| input.unwrap()),
            );
            self.eval(source, self.ty(source), Rvalue::MemoryAssembly(op, first));
        }
    }

    pub(super) fn assembly_step(&mut self, task: Task) {
        match task {
            Task::StreamingLoad(source, op) => {
                self.eval(
                    source,
                    self.ty(source),
                    Rvalue::StreamingLoad(op, self.value.unwrap()),
                );
            }
            Task::UnaryScalarAssembly(source, op) => {
                let inputs = [self.value, None];
                self.eval(source, self.ty(source), Rvalue::ScalarAssembly(op, inputs));
            }
            Task::AssemblyOutputs(source, assignments) => {
                self.assembly_outputs(source, assignments);
            }
            Task::InlineAssemblyWrites(source, assignments, packet, index) => {
                self.inline_assembly_write(source, assignments, packet, index);
            }
            Task::AssemblyOperand(source, values, index) => {
                self.assembly_operand(source, values, index);
            }
            Task::InlineAssemblyOperands(source, next, base) => {
                self.inline_assembly_operands(source, next, base);
            }
            Task::MemoryAssemblyOperand(source, values, index) => {
                self.memory_assembly_operand(source, values, index);
            }
            _ => unreachable!(),
        }
    }
}
