use super::{
    AggregateOp, BinaryOp, BlockId, BorrowKind, Builder, ComparisonHeader, ComparisonMethod,
    Instruction, IntType, LocalRole, NodeId, Place, Primitive, ProjectionKind, Rvalue, Shape,
    Terminator, TypeId, ValueId,
};
use crate::names::types::ir::build::BuildResult;
use crate::source::Missing;

impl Builder<'_> {
    pub(super) fn return_sequence_comparison(
        &mut self,
        source: NodeId,
        header: &ComparisonHeader,
        kind: ComparisonMethod,
        item: TypeId,
        inputs: [(Place, TypeId); 2],
        result: TypeId,
    ) -> BuildResult<()> {
        let index_ty = Primitive::Integer(IntType::Usize).ty();
        let boolean = Primitive::Bool.ty();
        let counter = Place::Local(self.local(source, index_ty, None, LocalRole::Merge));
        let zero = self.eval(source, index_ty, Rvalue::Immediate(0));
        self.emit(source, Instruction::Store(counter, zero));
        let sequences = inputs.map(|(place, ty)| self.comparison_sequence(source, place, ty));
        let lengths =
            sequences.map(|(place, _, _)| self.eval(source, index_ty, Rvalue::Length(place)));
        let loop_head = self.block(source);
        let compare = self.block(source);

        if kind == ComparisonMethod::Equal {
            let advance = self.block(source);
            let success = self.block(source);
            let failure = self.block(source);
            self.comparison_branch(source, BinaryOp::Eq, lengths, [loop_head, failure]);
            self.enter(loop_head);
            let index = self.read(source, index_ty, counter);
            self.comparison_branch(
                source,
                BinaryOp::Lt,
                [index, lengths[0]],
                [compare, success],
            );
            self.enter(compare);
            let elements = self.borrow_sequence_elements(source, item, sequences, index);
            let different = self.call_generated_item(source, item, &elements)?;
            self.terminate(source, Terminator::Branch(different, failure, advance));
            self.enter(advance);
            self.advance_sequence(source, counter, index, loop_head);
            self.enter(success);
            let value = self.eval(source, boolean, Rvalue::Immediate(1));
            self.return_value(source, value);
            self.enter(failure);
            let value = self.eval(source, boolean, Rvalue::Immediate(0));
            self.return_value(source, value);
            return Ok(());
        }
        self.terminate(source, Terminator::Jump(loop_head));
        self.enter(loop_head);
        let index = self.read(source, index_ty, counter);
        let remaining = lengths
            .map(|length| self.eval(source, boolean, Rvalue::Binary(BinaryOp::Lt, index, length)));
        let both = self.eval(
            source,
            boolean,
            Rvalue::Binary(BinaryOp::BitAnd, remaining[0], remaining[1]),
        );
        let partial = kind == ComparisonMethod::PartialCompare;
        let inspect_payload = self.block(source);
        let advance = self.block(source);
        let return_result = self.block(source);
        let compare_lengths = self.block(source);
        self.terminate(source, Terminator::Branch(both, compare, compare_lengths));
        self.enter(compare);
        let elements = self.borrow_sequence_elements(source, item, sequences, index);
        let order = self.call_generated_item(source, item, &elements)?;
        let order_place = Place::Local(self.local(source, result, None, LocalRole::Merge));
        self.emit(source, Instruction::Store(order_place, order));
        let tag = if partial {
            let some = self.typed.aggregates.constructors[&header
                .option
                .ok_or(Missing("comparison option type"))?
                .some
                .value]
                .1;
            let present = self.eval(source, boolean, Rvalue::VariantTest(order_place, some));
            self.terminate(
                source,
                Terminator::Branch(present, inspect_payload, return_result),
            );
            self.enter(inspect_payload);
            let ordering = self.typed.definitions[header.ordering()?.0.index()]
                .ok_or(Missing("Ordering definition"))?;
            let field = self.typed.aggregates.variants[some as usize].fields.start;
            self.new_projection(
                source,
                order_place,
                ordering,
                ProjectionKind::Field {
                    owner: result,
                    selection: AggregateOp::Field(field),
                },
            )
        } else {
            self.terminate(source, Terminator::Jump(inspect_payload));
            self.enter(inspect_payload);
            order_place
        };
        let equal = self.typed.aggregates.constructors[&header.ordering()?.1[1].value].1;
        let equal = self.eval(source, boolean, Rvalue::VariantTest(tag, equal));
        self.terminate(source, Terminator::Branch(equal, advance, return_result));
        self.enter(return_result);
        let value = self.read(source, result, order_place);
        self.return_value(source, value);
        self.enter(advance);
        self.advance_sequence(source, counter, index, loop_head);
        self.enter(compare_lengths);
        self.return_scalar_order(source, header, result, lengths[0], lengths[1])?;
        Ok(())
    }

    fn comparison_sequence(
        &mut self,
        source: NodeId,
        base: Place,
        reference: TypeId,
    ) -> (Place, TypeId, TypeId) {
        let Shape::Reference(_, _, mut array) = self.typed.types.get(reference) else {
            unreachable!()
        };
        let mut place = self.project(source, base, reference);
        if let Shape::Reference(_, _, slice) = self.typed.types.get(array) {
            place = self.project(source, place, array);
            array = slice;
        }
        let element = match self.typed.types.get(array) {
            Shape::Array(element, _) | Shape::Slice(element) => element,
            Shape::Primitive(Primitive::Str) => Primitive::Integer(IntType::U8).ty(),
            _ => unreachable!(),
        };
        (place, array, element)
    }

    fn borrow_sequence_elements(
        &mut self,
        source: NodeId,
        item: TypeId,
        sequences: [(Place, TypeId, TypeId); 2],
        index: ValueId,
    ) -> [ValueId; 2] {
        let Shape::Item(_, signature, ..) = self.typed.types.get(item) else {
            unreachable!()
        };
        let Shape::Function { parameters, .. } = self.typed.types.get(signature) else {
            unreachable!()
        };
        let types = self.typed.types.lists.get(parameters);
        std::array::from_fn(|slot| {
            let (base, array, element) = sequences[slot];
            let place = self.new_projection(
                source,
                base,
                element,
                ProjectionKind::Index { array, index },
            );
            self.eval(
                source,
                types[slot],
                Rvalue::Borrow(place, BorrowKind::SharedReceiver),
            )
        })
    }

    fn advance_sequence(
        &mut self,
        source: NodeId,
        counter: Place,
        index: ValueId,
        loop_head: BlockId,
    ) {
        let index_ty = Primitive::Integer(IntType::Usize).ty();
        let one = self.eval(source, index_ty, Rvalue::Immediate(1));
        let next = self.eval(source, index_ty, Rvalue::Binary(BinaryOp::Add, index, one));
        self.emit(source, Instruction::Store(counter, next));
        self.terminate(source, Terminator::Jump(loop_head));
    }
}
