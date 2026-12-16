use super::selected::BOOL;
use super::{
    ASSIGNMENT, AggregateOp, BinaryOp, BodyKind, BorrowKind, Builder, DefId, Graph, Instruction,
    LocalRole, Model, NodeId, Operation, Place, ProjectionKind, ReadKind, Rvalue, Scratch, Shape,
    Site, SliceProjection, Syntax, Target, Task, Terminator, TypeId, TypedCrate, UnaryOp, ValueId,
};
use crate::names::types::ir::build::BuildResult;
use crate::source::{Missing, output_index};

mod collections;

impl Builder<'_> {
    fn defer_index_place(&mut self, mut place: Place) -> BuildResult<usize> {
        let saved = self.scratch.index_projections.len();
        if !self.typed.loan_profile {
            return Ok(saved);
        }
        // Finish evaluating the base expression before the index, but
        // read the reference slots used to form the element place after it.
        let block =
            self.body.blocks.first() + self.current.ok_or(Missing("current basic block"))?.index();
        let first = self.model.blocks[block].statements.start as usize;
        let mut end = self.model.statements.len();
        let mut deferred = false;
        while end > first
            && let Place::Projection(id) = place
            && id.index() >= self.capture_projection_end
            && matches!(self.model.statements[end - 1].kind, Instruction::Project(found) if found == id)
        {
            let projection = self.model.projection(&self.body, id);
            if matches!(projection.kind, ProjectionKind::Index { .. }) {
                break;
            }
            deferred |= matches!(projection.kind, ProjectionKind::Dereference { .. });
            place = projection.base;
            end -= 1;
        }
        if deferred {
            self.scratch
                .index_projections
                .extend(self.model.statements.drain(end..).rev());
        }
        Ok(saved)
    }

    pub(super) fn index_base(
        &mut self,
        source: NodeId,
        index: NodeId,
        array: TypeId,
        read: bool,
        steps: std::ops::Range<u32>,
        range_receiver: Option<TypeId>,
    ) -> BuildResult<()> {
        let array = self.overloaded_deref_chain(source, array, steps)?;
        if let Some(receiver) = range_receiver
            && !self.literal_index_range(index)
        {
            let (base, array) = self.autoderef_place(source, array)?;
            let receiver = self.specialize(receiver);
            let mutable = matches!(self.typed.types.get(receiver), Shape::Reference(true, ..));
            // Bounds may read the borrowed array or change the reference slot.
            let value = self.eval(
                source,
                receiver,
                Rvalue::Borrow(base, BorrowKind::receiver(mutable)),
            );
            self.push(Task::RangeIndex(source, value, receiver, array, read));
            self.push(Task::Eval(index));
            return Ok(());
        }
        let base = self.place.ok_or(Missing("lowered place"))?;
        let projected_array = matches!(
            self.typed.types.get(array),
            Shape::Array(..) | Shape::Slice(_)
        ) && matches!(base, Place::Projection(id) if matches!(
            self.model.projection(&self.body, id).kind, ProjectionKind::Field { .. }
        ));
        let simple_dependent_index = self.instance.is_some()
            && matches!(self.syntax(source), Syntax::Index(base, _)
                if matches!(self.typed.types.get(
                    self.typed.facts[self.body.source.file.index()][base.index()].ok_or(Missing("index base type"))?
                ), Shape::DependentArray(..)));
        let simple_borrowed_index = matches!(self.typed.types.get(array),
            Shape::Reference(.., target) if matches!(self.typed.types.get(target), Shape::Array(..) | Shape::Slice(_)))
            && matches!(base, Place::Projection(id)
                if matches!(self.model.projection(&self.body, id).kind, ProjectionKind::Field { .. }));
        let raw_slice = matches!(self.typed.types.get(array), Shape::Slice(_))
            && matches!(base, Place::Projection(id) if matches!(
                self.model.projection(&self.body, id).kind,
                ProjectionKind::Dereference { raw: true, .. }
            ));
        let saved =
            if (projected_array || simple_dependent_index || simple_borrowed_index || raw_slice)
                && self.index_reads_only(index)
            {
                if projected_array {
                    self.emit(source, Instruction::Probe(base));
                }
                self.scratch.index_projections.len()
            } else {
                self.defer_index_place(base)?
            };
        self.push(Task::Index(source, base, array, read, saved));
        self.push(Task::Eval(index));
        Ok(())
    }

    // The index cannot modify the reference slots that supply the base.
    fn index_reads_only(&mut self, mut node: NodeId) -> bool {
        let pending = &mut self.scratch.index_reads;
        let operators = !self.graph.operators.is_empty();
        loop {
            if (operators || self.graph.comparison.is_some())
                && matches!(
                    self.scratch.facts.operation_at(self.typed, node),
                    Some(Operation::OperatorCall(..) | Operation::ComparisonCall(..))
                )
            {
                pending.clear();
                return false;
            }
            node = match self.arena.node(node).kind {
                Syntax::Name | Syntax::Literal(_) => {
                    let Some(next) = pending.pop() else {
                        return true;
                    };
                    next
                }
                Syntax::Field(inner, _)
                | Syntax::Group(inner)
                | Syntax::Cast(inner, _)
                | Syntax::Unary(UnaryOp::Negate | UnaryOp::Not, inner) => inner,
                Syntax::Binary(op, left, right) if op.kind.precedence() > ASSIGNMENT => {
                    // Left-associated chains need no worklist entry for a leaf operand.
                    if matches!(
                        self.arena.node(right).kind,
                        Syntax::Name | Syntax::Literal(_)
                    ) {
                        left
                    } else {
                        pending.push(left);
                        right
                    }
                }
                _ => {
                    pending.clear();
                    return false;
                }
            };
        }
    }

    pub(super) fn index_projection(
        &mut self,
        source: NodeId,
        base: Place,
        array: TypeId,
        read: bool,
        saved: usize,
    ) -> BuildResult<()> {
        let index = self.value.ok_or(Missing("lowered expression value"))?;
        self.model
            .statements
            .extend(self.scratch.index_projections.drain(saved..).rev());
        self.place = Some(base);
        let (base, array) = self.autoderef_place(source, array)?;
        let kind = if matches!(self.typed.types.get(self.ty(source)), Shape::Slice(_)) {
            self.range_index(source, array, index)
        } else {
            ProjectionKind::Index { array, index }
        };
        self.use_projected(source, base, kind, read);
        Ok(())
    }

    pub(super) fn literal_index_range(&self, index: NodeId) -> bool {
        let Syntax::Range(false, Some(start), Some(end)) = self.syntax(index) else {
            return false;
        };
        [start, end]
            .into_iter()
            .all(|bound| matches!(self.syntax(bound), Syntax::Literal(_)))
    }

    pub(super) fn range_index(
        &mut self,
        source: NodeId,
        array: TypeId,
        index: ValueId,
    ) -> ProjectionKind {
        let value = self.model.value(&self.body, index);
        let owner = value.ty;
        let Shape::Aggregate(_, nominal, ..) = self.typed.types.get(owner) else {
            unreachable!()
        };
        let first = self.typed.aggregates.variants(nominal)[0].fields.start;
        let bounds = if let Rvalue::Aggregate(id) = value.kind {
            let aggregate = &self.model.aggregates[id as usize];
            let [(field, left), (_, right)] =
                self.model.fields[aggregate.fields.start as usize..aggregate.fields.end as usize]
            else {
                unreachable!()
            };
            if field == first {
                [left, right]
            } else {
                [right, left]
            }
        } else {
            let ty =
                crate::names::types::store::Primitive::Integer(crate::numeric::IntType::Usize).ty();
            [first, first + 1].map(|field| {
                let place = self.new_projection(
                    source,
                    Place::Temporary(index),
                    ty,
                    ProjectionKind::Field {
                        owner,
                        selection: AggregateOp::Field(field),
                    },
                );
                self.read(source, ty, place)
            })
        };
        let constant = |id| match self.model.value(&self.body, id).kind {
            Rvalue::Immediate(bits) => Some(u64::from(bits)),
            Rvalue::Scalar(index) => {
                u64::try_from(u128::from_ne_bytes(self.typed.scalars[index as usize].bits)).ok()
            }
            _ => None,
        };
        if let Shape::Array(_, length) = self.typed.types.get(array)
            && let [Some(start), Some(end)] = bounds.map(constant)
            && start <= end
            && let Some(tail) = crate::names::types::store::array_length(length).checked_sub(end)
            && let (Ok(start), Ok(tail)) = (u32::try_from(start), u32::try_from(tail))
        {
            ProjectionKind::Slice(SliceProjection::Subslice(start, tail))
        } else {
            ProjectionKind::Slice(SliceProjection::Range(bounds[0], bounds[1]))
        }
    }

    pub(super) fn range_constructor(&mut self, source: NodeId) -> (TypeId, u32) {
        let ty = self.ty(source);
        let Shape::Aggregate(_, nominal, ..) = self.typed.types.get(ty) else {
            unreachable!()
        };
        (
            ty,
            self.typed.aggregates.nominals[nominal as usize]
                .variants
                .start,
        )
    }

    pub(super) fn range_start(&mut self, source: NodeId, end: NodeId) -> BuildResult<()> {
        let Some(value) = self.value else {
            return Ok(());
        };
        let (_, variant) = self.range_constructor(source);
        let field = self.typed.aggregates.variants[variant as usize]
            .fields
            .start;
        let first = output_index(self.scratch.fields.len())?;
        self.hold_for_transfer(source, value);
        self.scratch.fields.push((field, value));
        self.push(Task::RangeEnd(source, first));
        self.push(Task::Eval(end));
        Ok(())
    }

    pub(super) fn range_end(&mut self, source: NodeId, first: u32) -> BuildResult<()> {
        if let Some(value) = self.value {
            let (ty, variant) = self.range_constructor(source);
            let two_ends = matches!(self.syntax(source), Syntax::Range(_, Some(_), Some(_)));
            if two_ends && matches!(self.syntax(source), Syntax::Range(true, ..)) {
                let Operation::OperatorCall(item, signature) = self.operation(source) else {
                    unreachable!()
                };
                let signature = self.specialize(signature);
                let start = self.scratch.fields[first as usize].1;
                self.call_with_values(source, item, signature, ty, &[start, value], false)?;
                self.finish_transfer(source, value, true);
                self.finish_fields(source, first, true);
                return Ok(());
            }
            let field = self.typed.aggregates.variants[variant as usize]
                .fields
                .start;
            self.scratch
                .fields
                .push((field + u32::from(two_ends), value));
            self.make_aggregate(source, ty, Some(variant), first as usize)?;
        }
        self.finish_fields(source, first, self.current.is_some());
        Ok(())
    }

    pub(super) fn for_init(
        &mut self,
        source: NodeId,
        body: NodeId,
        base: usize,
        discarded: bool,
    ) -> BuildResult<()> {
        let Some(value) = self.value else {
            self.end_scope(base, source);
            return Ok(());
        };
        let Operation::For(index) = self.operation(source) else {
            unreachable!()
        };
        let calls = self.typed.for_calls[index as usize];
        let types = &self.typed.types;
        let conversion = self.specialize(calls.conversion.1);
        let Shape::Function {
            result: cursor_ty, ..
        } = types.get(conversion)
        else {
            unreachable!()
        };
        let cursor = Place::Local(self.local(source, cursor_ty, None, LocalRole::Merge));
        let cursor_value = self.call_with_values(
            source,
            calls.conversion.0,
            conversion,
            cursor_ty,
            &[value],
            true,
        )?;
        self.emit(source, Instruction::Store(cursor, cursor_value));

        let header = self.block(source);
        let exit = self.block(source);
        let present = self.block(source);
        let absent = self.block(source);
        let scope = self.scratch.storage.len();
        let target = Target {
            exit,
            header: Some(header),
            merge: None,
            scope,
            discarded,
        };
        self.scratch.targets.insert(source, target);
        self.terminate(source, Terminator::Jump(header));
        self.enter(header);

        let next = self.specialize(calls.next.1);
        let Shape::Function {
            parameters,
            result: option_ty,
            ..
        } = types.get(next)
        else {
            unreachable!()
        };
        let option = Place::Local(self.local(source, option_ty, None, LocalRole::Merge));
        let borrow = types.lists.get(parameters)[0];
        let receiver = self.eval(
            source,
            borrow,
            Rvalue::Borrow(cursor, BorrowKind::MutableReceiver),
        );
        let value =
            self.call_with_values(source, calls.next.0, next, option_ty, &[receiver], true)?;
        self.emit(source, Instruction::Store(option, value));
        let some = self
            .graph
            .role(crate::names::source_bindings::Role::OptionSome)
            .or_else(|| {
                self.graph
                    .external_option
                    .as_deref()
                    .map(|(item, _)| item.some.value)
            })
            .ok_or(Missing("Some constructor"))?;
        let aggregates = &self.typed.aggregates;
        let variant = aggregates.constructors[&some].1;
        let test = self.eval(source, BOOL, Rvalue::VariantTest(option, variant));
        self.terminate(source, Terminator::Branch(test, present, absent));

        self.enter(absent);
        self.end_storage(scope, source);
        self.terminate(source, Terminator::Jump(exit));
        self.enter(present);
        let pattern = self.selected(calls.pattern);
        let payload = self.new_projection(
            pattern.source.node,
            option,
            pattern.input,
            ProjectionKind::Field {
                owner: option_ty,
                selection: AggregateOp::Field(aggregates.variants[variant as usize].fields.start),
            },
        );
        self.emit(pattern.source.node, Instruction::Probe(payload));
        self.bind_selected(calls.pattern, Some(payload), true)?;
        self.push(Task::EndScope(source, base));
        self.push(Task::EndTarget(source, target));
        self.push(Task::LoopBack(source, target));
        self.eval_scoped_value(body, true);
        Ok(())
    }

    pub(super) fn call_with_values(
        &mut self,
        source: NodeId,
        item: TypeId,
        signature: TypeId,
        result: TypeId,
        arguments: &[ValueId],
        forward_call_arguments: bool,
    ) -> BuildResult<ValueId> {
        let item = self.specialize(item);
        let Shape::Item(method, ..) = self.typed.types.get(item) else {
            unreachable!()
        };
        let callee = self.eval(source, item, Rvalue::Function(method));
        let args = output_index(self.model.arguments.len())?;
        self.model.arguments.extend_from_slice(arguments);
        let args = crate::names::types::ir::CallOperands::new(
            &mut self.model.large_calls,
            args,
            output_index(arguments.len())?,
        )?;
        Ok(self.eval(
            source,
            result,
            Rvalue::Call {
                signature,
                callee,
                args,
                symbolic_result: false,
                forward_call_arguments,
                index_result: false,
            },
        ))
    }
}

impl TypedCrate {
    pub(super) fn build_iterator_identity(
        &self,
        graph: &Graph,
        model: &mut Model,
        scratch: &mut Scratch,
        (def, site): (DefId, Site),
        signature: TypeId,
    ) -> BuildResult<()> {
        let Shape::Function { result, .. } = self.types.get(signature) else {
            unreachable!()
        };
        let source = site.node;
        let mut builder = Builder::new(
            graph,
            self,
            model,
            scratch,
            def,
            site,
            result,
            BodyKind::Function(signature),
            None,
        )?;
        let parameter = builder.local(source, result, None, LocalRole::Parameter(0));
        let value = builder.read(source, result, Place::Local(parameter));
        builder.return_value(source, value);
        builder.commit()?;
        Ok(())
    }

    pub(super) fn build_iterator_forward(
        &self,
        graph: &Graph,
        model: &mut Model,
        scratch: &mut Scratch,
        (def, site): (DefId, Site),
        signature: TypeId,
        next: TypeId,
    ) -> BuildResult<()> {
        let Shape::Function {
            parameters, result, ..
        } = self.types.get(signature)
        else {
            unreachable!()
        };
        let receiver = self.types.lists.get(parameters)[0];
        let Shape::Reference(_, _, inner) = self.types.get(receiver) else {
            unreachable!()
        };
        let Shape::Item(_, next_signature, ..) = self.types.get(next) else {
            unreachable!()
        };
        let Shape::Function { parameters, .. } = self.types.get(next_signature) else {
            unreachable!()
        };
        let borrow = self.types.lists.get(parameters)[0];
        let source = site.node;
        let mut builder = Builder::new(
            graph,
            self,
            model,
            scratch,
            def,
            site,
            result,
            BodyKind::Function(signature),
            None,
        )?;
        let parameter = builder.local(source, receiver, None, LocalRole::Parameter(0));
        let inner_place = builder.project(source, Place::Local(parameter), receiver);
        let referent = builder.project(source, inner_place, inner);
        let argument = builder.eval(
            source,
            borrow,
            Rvalue::Borrow(referent, BorrowKind::MutableReceiver),
        );
        let value =
            builder.call_with_values(source, next, next_signature, result, &[argument], true)?;
        builder.return_value(source, value);
        builder.commit()?;
        Ok(())
    }

    pub(super) fn build_range_next(
        &self,
        graph: &Graph,
        model: &mut Model,
        scratch: &mut Scratch,
        (def, site): (DefId, Site),
        signature: TypeId,
    ) -> BuildResult<()> {
        let Shape::Function {
            parameters, result, ..
        } = self.types.get(signature)
        else {
            unreachable!()
        };
        let receiver = self.types.lists.get(parameters)[0];
        let Shape::Reference(_, _, cursor) = self.types.get(receiver) else {
            unreachable!()
        };
        let Shape::Aggregate(_, nominal, ..) = self.types.get(cursor) else {
            unreachable!()
        };
        let element = graph
            .range_element(&self.types, cursor)
            .ok_or(Missing("range element"))?;
        let variant = self.aggregates.nominals[nominal as usize].variants.start;
        let first = self.aggregates.variants[variant as usize].fields.start;
        let option = graph
            .external_option
            .as_ref()
            .ok_or(Missing("Option language binding"))?
            .0;
        let none = self.aggregates.constructors[&option.none.value].1;
        let some = self.aggregates.constructors[&option.some.value].1;

        let source = site.node;
        let mut builder = Builder::new(
            graph,
            self,
            model,
            scratch,
            def,
            site,
            result,
            BodyKind::Function(signature),
            None,
        )?;
        let parameter = builder.local(source, receiver, None, LocalRole::Parameter(0));
        let cursor_place = builder.project(source, Place::Local(parameter), receiver);
        let [start, end] = [first, first + 1].map(|field| {
            builder.new_projection(
                source,
                cursor_place,
                element,
                ProjectionKind::Field {
                    owner: cursor,
                    selection: AggregateOp::Field(field),
                },
            )
        });
        builder.emit(source, Instruction::Probe(end));
        let current = builder.read(source, element, start);
        let limit = builder.read(source, element, end);
        let exhausted = builder.block(source);
        let yield_item = builder.block(source);
        let nonempty = builder.eval(source, BOOL, Rvalue::Binary(BinaryOp::Lt, current, limit));
        builder.terminate(source, Terminator::Branch(nonempty, yield_item, exhausted));
        builder.enter(exhausted);
        let empty = builder.eval(source, result, Rvalue::Variant(none));
        builder.return_value(source, empty);

        builder.enter(yield_item);
        let one = builder.eval(source, element, Rvalue::Immediate(1));
        let successor = builder.eval(source, element, Rvalue::Binary(BinaryOp::Add, current, one));
        builder.emit(source, Instruction::Store(start, successor));
        let first = builder.scratch.fields.len();
        let field = self.aggregates.variants[some as usize].fields.start;
        builder.scratch.fields.push((field, current));
        builder.make_aggregate(source, result, Some(some), first)?;
        builder.scratch.fields.truncate(first);
        builder.return_value(
            source,
            builder.value.ok_or(Missing("lowered expression value"))?,
        );
        builder.commit()?;
        Ok(())
    }
}
