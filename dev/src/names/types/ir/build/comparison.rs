use crate::names::external::{ComparisonHeader, ComparisonMethod};
use crate::names::types::ir::build::BuildResult;
use crate::source::Missing;

use super::{
    AggregateOp, BinaryOp, BlockId, BodyKind, BorrowKind, Builder, CallArgs, Cast, Children, Graph,
    Instruction, LocalRole, Model, NodeId, Operation, Place, ProjectionKind, Rvalue, Scratch,
    Shape, Task, Terminator, TypeId, TypedCrate, UnaryOp, ValueId,
};
use crate::names::types::{
    declarations::traits::comparison::ComparisonForward, instances::ComparisonCalls,
    store::Primitive,
};
use crate::numeric::IntType;

mod derived;
mod sequences;

impl Builder<'_> {
    pub(super) fn begin_comparison_call(
        &mut self,
        source: NodeId,
        left: NodeId,
        right: NodeId,
    ) -> bool {
        let Some(Operation::ComparisonCall(item, signature)) =
            self.scratch.facts.operation_at(self.typed, source)
        else {
            return false;
        };
        let item = self.specialize(item);
        let signature = self.specialize(signature);
        let Shape::Item(method, ..) = self.typed.types.get(item) else {
            unreachable!()
        };
        let Shape::Function { parameters, .. } = self.typed.types.get(signature) else {
            unreachable!()
        };
        let borrow = self.typed.types.lists.get(parameters)[0];
        let callee = self.eval(source, item, Rvalue::Function(method));
        self.push(Task::CallArgs(CallArgs {
            source,
            children: Children::default(),
            operator_rhs: Some(right),
            index_result: false,
            borrowed_rhs: true,
            next: 0,
            callee: Some(callee),
            base: self.scratch.arguments.len(),
            signature,
            adapted_receiver: false,
        }));
        self.schedule_comparison_operand(left, borrow);
        true
    }

    pub(super) fn schedule_comparison_operand(&mut self, source: NodeId, borrow: TypeId) {
        self.push(Task::ComparisonOperand(source, borrow));
        if self.scratch.facts.adjustments(source).is_some() {
            self.push(Task::AsPlace(source, false));
            self.push(Task::Eval(source));
        } else {
            self.push(Task::EvalPlace(source));
        }
    }

    pub(super) fn comparison_operand(&mut self, source: NodeId, borrow: TypeId) {
        if let Some(place) = self.place.take() {
            self.eval(
                source,
                borrow,
                Rvalue::Borrow(place, BorrowKind::SharedComparison),
            );
        }
    }

    fn scalar_comparison_input(&mut self, source: NodeId, place: Place, ty: TypeId) -> ValueId {
        let Shape::Reference(_, _, referent) = self.typed.types.get(ty) else {
            unreachable!()
        };
        let place = self.project(source, place, ty);
        self.read(source, referent, place)
    }

    fn comparison_tag_value(&mut self, source: NodeId, value: ValueId) -> ValueId {
        let ty = self.model.value(&self.body, value).ty;
        if matches!(self.typed.types.get(ty), Shape::Aggregate(..)) {
            let tag = Primitive::Integer(IntType::I8).ty();
            self.eval(source, tag, Rvalue::Cast(Cast::EnumToInteger, value))
        } else {
            value
        }
    }

    pub(super) fn return_ordering(
        &mut self,
        source: NodeId,
        header: &ComparisonHeader,
        result: TypeId,
        ordinal: Option<usize>,
    ) -> BuildResult<()> {
        let ordering = self.typed.definitions[header.ordering()?.0.index()]
            .ok_or(Missing("Ordering definition"))?;
        let first = self.scratch.fields.len();
        if let Some(ordinal) = ordinal {
            let (_, variant) =
                self.typed.aggregates.constructors[&header.ordering()?.1[ordinal].value];
            self.make_aggregate(source, ordering, Some(variant), first)?;
        }
        if result != ordering {
            let def = if ordinal.is_some() {
                header
                    .option
                    .ok_or(Missing("comparison option type"))?
                    .some
                    .value
            } else {
                header
                    .option
                    .ok_or(Missing("comparison option type"))?
                    .none
                    .value
            };
            let (_, variant) = self.typed.aggregates.constructors[&def];
            if ordinal.is_some() {
                let field = self.typed.aggregates.variants[variant as usize]
                    .fields
                    .start;
                self.scratch.fields.push((
                    field,
                    self.value.ok_or(Missing("lowered expression value"))?,
                ));
            }
            self.make_aggregate(source, result, Some(variant), first)?;
            self.scratch.fields.truncate(first);
        }
        self.return_value(
            source,
            self.value.ok_or(Missing("lowered expression value"))?,
        );
        Ok(())
    }

    fn return_scalar_order(
        &mut self,
        source: NodeId,
        header: &ComparisonHeader,
        result: TypeId,
        left: ValueId,
        right: ValueId,
    ) -> BuildResult<()> {
        let optional = result
            != self.typed.definitions[header.ordering()?.0.index()]
                .ok_or(Missing("Ordering definition"))?;
        let less = self.block(source);
        let remaining = self.block(source);
        self.comparison_branch(source, BinaryOp::Lt, [left, right], [less, remaining]);
        self.enter(remaining);
        let equal = self.block(source);
        let remaining = self.block(source);
        self.comparison_branch(source, BinaryOp::Eq, [left, right], [equal, remaining]);
        self.enter(remaining);
        if optional {
            let greater = self.block(source);
            let unordered = self.block(source);
            self.comparison_branch(source, BinaryOp::Gt, [left, right], [greater, unordered]);
            self.enter(unordered);
            self.return_ordering(source, header, result, None)?;
            self.enter(greater);
        }
        self.return_ordering(source, header, result, Some(2))?;
        self.enter(equal);
        self.return_ordering(source, header, result, Some(1))?;
        self.enter(less);
        self.return_ordering(source, header, result, Some(0))?;
        Ok(())
    }

    fn comparison_branch(
        &mut self,
        source: NodeId,
        op: BinaryOp,
        [left, right]: [ValueId; 2],
        [yes, no]: [BlockId; 2],
    ) {
        let test = self.eval(
            source,
            Primitive::Bool.ty(),
            Rvalue::Binary(op, left, right),
        );
        self.terminate(source, Terminator::Branch(test, yes, no));
    }

    fn return_default_comparison(
        &mut self,
        source: NodeId,
        header: &ComparisonHeader,
        kind: ComparisonMethod,
        result: ValueId,
    ) -> BuildResult<()> {
        let boolean = Primitive::Bool.ty();
        if kind == ComparisonMethod::NotEqual {
            let value = self.eval(source, boolean, Rvalue::Unary(UnaryOp::Not, result, false));
            self.return_value(source, value);
            return Ok(());
        }
        let some = self.typed.aggregates.constructors[&header
            .option
            .ok_or(Missing("comparison option type"))?
            .some
            .value]
            .1;
        let owner = self.model.value(&self.body, result).ty;
        let place = Place::Local(self.local(source, owner, None, LocalRole::Merge));
        self.emit(source, Instruction::Store(place, result));
        let present = self.block(source);
        let next = if matches!(
            kind,
            ComparisonMethod::LessEqual | ComparisonMethod::GreaterEqual
        ) {
            Some(self.block(source))
        } else {
            None
        };
        let success = self.block(source);
        let failure = self.block(source);
        let test = self.eval(source, boolean, Rvalue::VariantTest(place, some));
        self.terminate(source, Terminator::Branch(test, present, failure));
        self.enter(present);
        let ordering = self.typed.definitions[header.ordering()?.0.index()]
            .ok_or(Missing("Ordering definition"))?;
        let field = self.typed.aggregates.variants[some as usize].fields.start;
        let place = self.new_projection(
            source,
            place,
            ordering,
            ProjectionKind::Field {
                owner,
                selection: AggregateOp::Field(field),
            },
        );
        let ordinal = usize::from(matches!(
            kind,
            ComparisonMethod::Greater | ComparisonMethod::GreaterEqual
        )) * 2;
        let variant = self.typed.aggregates.constructors[&header.ordering()?.1[ordinal].value].1;
        let test = self.eval(source, boolean, Rvalue::VariantTest(place, variant));
        self.terminate(
            source,
            Terminator::Branch(test, success, next.unwrap_or(failure)),
        );
        if let Some(next) = next {
            self.enter(next);
            let equal = self.typed.aggregates.constructors[&header.ordering()?.1[1].value].1;
            let test = self.eval(source, boolean, Rvalue::VariantTest(place, equal));
            self.terminate(source, Terminator::Branch(test, success, failure));
        }
        self.enter(failure);
        let value = self.eval(source, boolean, Rvalue::Immediate(0));
        self.return_value(source, value);
        self.enter(success);
        let value = self.eval(source, boolean, Rvalue::Immediate(1));
        self.return_value(source, value);
        Ok(())
    }

    fn compare_owned_places(
        &mut self,
        source: NodeId,
        item: TypeId,
        inputs: [Place; 2],
    ) -> BuildResult<ValueId> {
        let Shape::Item(_, signature, ..) = self.typed.types.get(item) else {
            unreachable!()
        };
        let Shape::Function { parameters, .. } = self.typed.types.get(signature) else {
            unreachable!()
        };
        let types = self.typed.types.lists.get(parameters);
        let values = std::array::from_fn::<_, 2, _>(|index| {
            self.eval(
                source,
                types[index],
                Rvalue::Borrow(inputs[index], BorrowKind::SharedReceiver),
            )
        });
        self.call_generated_item(source, item, &values)
    }

    fn return_ord_helper(
        &mut self,
        source: NodeId,
        header: &ComparisonHeader,
        kind: ComparisonMethod,
        dependencies: [Option<TypeId>; 3],
        ty: TypeId,
        inputs: (Place, Place),
    ) -> BuildResult<()> {
        let (left, right) = inputs;
        let [first, second, third] = dependencies;
        let first = first.ok_or(Missing("first instruction operand"))?;
        if kind == ComparisonMethod::Clamp {
            let high = Place::Local(self.local(source, ty, None, LocalRole::Parameter(2)));
            let [valid, low_result, check_high, high_result, middle, invalid] =
                std::array::from_fn(|_| self.block(source));
            let bounds = self.compare_owned_places(source, first, [right, high])?;
            self.terminate(source, Terminator::Branch(bounds, valid, invalid));
            self.enter(valid);
            let below = self.compare_owned_places(
                source,
                second.ok_or(Missing("second instruction operand"))?,
                [left, right],
            )?;
            self.terminate(source, Terminator::Branch(below, low_result, check_high));
            self.enter(check_high);
            let above = self.compare_owned_places(
                source,
                third.ok_or(Missing("third instruction operand"))?,
                [left, high],
            )?;
            self.terminate(source, Terminator::Branch(above, high_result, middle));
            for (block, place) in [(middle, left), (high_result, high), (low_result, right)] {
                self.enter(block);
                let value = self.read(source, ty, place);
                self.return_value(source, value);
            }
            self.enter(invalid);
            self.terminate(source, Terminator::Abort);
        } else {
            let ordering = self.typed.definitions[header.ordering()?.0.index()]
                .ok_or(Missing("Ordering definition"))?;
            let value = self.compare_owned_places(source, first, [left, right])?;
            let place = Place::Local(self.local(source, ordering, None, LocalRole::Merge));
            self.emit(source, Instruction::Store(place, value));
            let greater = self.typed.aggregates.constructors[&header.ordering()?.1[2].value].1;
            let test = self.eval(
                source,
                Primitive::Bool.ty(),
                Rvalue::VariantTest(place, greater),
            );
            let yes = self.block(source);
            let no = self.block(source);
            self.terminate(source, Terminator::Branch(test, yes, no));
            let places = if kind == ComparisonMethod::Min {
                [left, right]
            } else {
                [right, left]
            };
            for (block, place) in [no, yes].into_iter().zip(places) {
                self.enter(block);
                let value = self.read(source, ty, place);
                self.return_value(source, value);
            }
        }
        Ok(())
    }

    fn comparison_referent(&mut self, source: NodeId, place: Place, ty: TypeId) -> Place {
        let Shape::Reference(_, _, reference) = self.typed.types.get(ty) else {
            unreachable!()
        };
        let place = self.project(source, place, ty);
        self.project(source, place, reference)
    }
}

impl TypedCrate {
    pub(super) fn build_comparison(
        &self,
        graph: &Graph,
        model: &mut Model,
        scratch: &mut Scratch,
        header: &ComparisonHeader,
        (kind, dependency): (ComparisonMethod, Option<ComparisonCalls>),
        signature: TypeId,
    ) -> BuildResult<()> {
        let Shape::Function {
            parameters, result, ..
        } = self.types.get(signature)
        else {
            unreachable!()
        };
        let site = header.source;
        let source = site.node;
        let mut builder = Builder::new(
            graph,
            self,
            model,
            scratch,
            header.method(kind)?,
            site,
            result,
            BodyKind::Function(signature),
            None,
        )?;
        let parameters = self.types.lists.get(parameters);
        let [left, right] = [0_u32, 1].map(|index| {
            Place::Local(builder.local(
                source,
                parameters[index as usize],
                None,
                LocalRole::Parameter(index),
            ))
        });
        match dependency {
            Some(ComparisonCalls::Default(items)) if kind.owned() => {
                builder.return_ord_helper(source, header, kind, items, result, (left, right))?;
            }
            Some(ComparisonCalls::Forward(ComparisonForward::Sequence, item)) => {
                builder.return_sequence_comparison(
                    source,
                    header,
                    kind,
                    item,
                    [(left, parameters[0]), (right, parameters[1])],
                    result,
                )?;
            }
            Some(ComparisonCalls::Forward(ComparisonForward::Reference, item)) => {
                let Shape::Item(_, signature, ..) = self.types.get(item) else {
                    unreachable!()
                };
                let Shape::Function {
                    parameters: borrowed,
                    ..
                } = self.types.get(signature)
                else {
                    unreachable!()
                };
                let borrowed = self.types.lists.get(borrowed);
                let left = builder.comparison_referent(source, left, parameters[0]);
                let right = builder.comparison_referent(source, right, parameters[1]);
                let left = builder.eval(
                    source,
                    borrowed[0],
                    Rvalue::Borrow(left, BorrowKind::SharedReceiver),
                );
                let right = builder.eval(
                    source,
                    borrowed[1],
                    Rvalue::Borrow(right, BorrowKind::SharedReceiver),
                );
                let value = builder.call_generated_item(source, item, &[left, right])?;
                builder.return_value(source, value);
            }
            Some(ComparisonCalls::Default(items)) => {
                let left = builder.read(source, parameters[0], left);
                let right = builder.read(source, parameters[1], right);
                let value = builder.call_generated_item(
                    source,
                    items[0].ok_or(Missing("first sequence element"))?,
                    &[left, right],
                )?;
                builder.return_default_comparison(source, header, kind, value)?;
            }
            Some(ComparisonCalls::Derived(items)) => builder.return_derived_equality(
                source,
                [(left, parameters[0]), (right, parameters[1])],
                self.types.lists.get(items),
            )?,
            None => {
                let left = builder.scalar_comparison_input(source, left, parameters[0]);
                let right = builder.scalar_comparison_input(source, right, parameters[1]);
                let left = builder.comparison_tag_value(source, left);
                let right = builder.comparison_tag_value(source, right);
                if let Some(op) = kind.binary() {
                    let value = builder.eval(source, result, Rvalue::Binary(op, left, right));
                    builder.return_value(source, value);
                } else {
                    builder.return_scalar_order(source, header, result, left, right)?;
                }
            }
        }
        builder.commit()?;
        Ok(())
    }
}
