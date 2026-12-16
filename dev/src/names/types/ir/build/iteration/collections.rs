use super::{
    AggregateOp, BOOL, BinaryOp, BodyKind, BorrowKind, Builder, DefId, Graph, Instruction,
    LocalRole, Model, NodeId, Place, ProjectionKind, ReadKind, Rvalue, Scratch, Shape, Site,
    SliceProjection, Terminator, TypeId, TypedCrate, ValueId,
};
use crate::names::external::SliceCursorHeader;
use crate::names::types::ir::build::BuildResult;
use crate::names::types::store::Primitive;
use crate::source::Missing;

impl TypedCrate {
    pub(in crate::names::types::ir::build) fn build_copy_clone(
        &self,
        graph: &Graph,
        model: &mut Model,
        scratch: &mut Scratch,
        def: DefId,
        signature: TypeId,
    ) -> BuildResult<()> {
        let Shape::Function {
            parameters, result, ..
        } = self.types.get(signature)
        else {
            unreachable!()
        };
        let receiver = self.types.lists.get(parameters)[0];
        let root = graph.modules.get(crate::names::ROOT);
        let node = graph
            .modules
            .file(root.file)
            .arena
            .child_at(root.items, 0)
            .ok_or(Missing("syntax operand"))?;
        let site = Site {
            file: root.file,
            node,
        };
        let mut build = Builder::new(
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
        let input = build.local(node, receiver, None, LocalRole::Parameter(0));
        let referent = build.project(node, Place::Local(input), receiver);
        if graph.slice_cursor_parts(&self.types, result).is_some() {
            let (variant, field) = build.cursor_field(result);
            let rest = self.aggregates.field_type(result, field);
            let place = build.new_projection(
                node,
                referent,
                rest,
                ProjectionKind::Field {
                    owner: result,
                    selection: AggregateOp::Field(field),
                },
            );
            let value = build.read(node, rest, place);
            build.return_single_field(node, variant, field, value)?;
        } else {
            let value = build.read(node, result, referent);
            build.return_value(node, value);
        }
        build.commit()?;
        Ok(())
    }

    pub(in crate::names::types::ir::build) fn build_slice_cursor(
        &self,
        graph: &Graph,
        model: &mut Model,
        scratch: &mut Scratch,
        (def, site): (DefId, Site),
        signature: TypeId,
        header: SliceCursorHeader,
    ) -> BuildResult<()> {
        let Shape::Function {
            parameters, result, ..
        } = self.types.get(signature)
        else {
            unreachable!();
        };
        let receiver = self.types.lists.get(parameters)[0];
        let mut build = Builder::new(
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
        let source = site.node;
        let input = Place::Local(build.local(source, receiver, None, LocalRole::Parameter(0)));
        if def == header.next {
            build.slice_cursor_next(source, receiver, input)?;
        } else {
            let (variant, field) = build.cursor_field(result);
            let rest = self.aggregates.field_type(result, field);
            let value = if def == header.array {
                let array = build.project(source, input, receiver);
                let mutable = matches!(self.types.get(receiver), Shape::Reference(true, ..));
                build.eval(
                    source,
                    rest,
                    Rvalue::Borrow(array, BorrowKind::new(mutable)),
                )
            } else {
                build.read(source, receiver, input)
            };
            build.return_single_field(source, variant, field, value)?;
        }
        build.commit()?;
        Ok(())
    }
}

impl Builder<'_> {
    fn cursor_field(&self, ty: TypeId) -> (u32, u32) {
        let Shape::Aggregate(_, nominal, ..) = self.typed.types.get(ty) else {
            unreachable!();
        };
        let variant = self.typed.aggregates.nominals[nominal as usize]
            .variants
            .start;
        (
            variant,
            self.typed.aggregates.variants[variant as usize]
                .fields
                .start,
        )
    }

    fn return_single_field(
        &mut self,
        source: NodeId,
        variant: u32,
        field: u32,
        value: ValueId,
    ) -> BuildResult<()> {
        let first = self.scratch.fields.len();
        self.scratch.fields.push((field, value));
        self.make_aggregate(source, self.body.result, Some(variant), first)?;
        self.scratch.fields.truncate(first);
        self.return_value(
            source,
            self.value.ok_or(Missing("lowered expression value"))?,
        );
        Ok(())
    }

    fn slice_cursor_next(
        &mut self,
        source: NodeId,
        receiver: TypeId,
        input: Place,
    ) -> BuildResult<()> {
        let types = &self.typed.types;
        let Shape::Reference(_, _, cursor) = types.get(receiver) else {
            unreachable!()
        };
        let cursor_place = self.project(source, input, receiver);
        let (_, field) = self.cursor_field(cursor);
        let rest_type = self.typed.aggregates.field_type(cursor, field);
        let (mutable, _, element) = self
            .graph
            .slice_cursor_parts(types, cursor)
            .ok_or(Missing("slice cursor parameters"))?;
        let rest = self.new_projection(
            source,
            cursor_place,
            rest_type,
            ProjectionKind::Field {
                owner: cursor,
                selection: AggregateOp::Field(field),
            },
        );
        let snapshot = Place::Local(self.local(source, rest_type, None, LocalRole::Merge));
        if !mutable {
            let value = self.read(source, rest_type, rest);
            self.emit(source, Instruction::Store(snapshot, value));
        }
        let slice = self.project(source, if mutable { rest } else { snapshot }, rest_type);
        let length_type = Primitive::Integer(crate::numeric::IntType::Usize).ty();
        let length = self.eval(source, length_type, Rvalue::Length(slice));
        let zero = self.eval(source, length_type, Rvalue::Immediate(0));
        let empty = self.eval(source, BOOL, Rvalue::Binary(BinaryOp::Eq, length, zero));
        let exhausted = self.block(source);
        let advance = self.block(source);
        self.terminate(source, Terminator::Branch(empty, exhausted, advance));

        self.enter(advance);
        let slice = if mutable {
            // The nonempty path takes the old slice and immediately installs
            // its disjoint tail. Both projections are rooted in the old slice.
            let value = self.eval(source, rest_type, Rvalue::Read(rest, ReadKind::SliceCursor));
            self.emit(source, Instruction::Store(snapshot, value));
            self.project(source, snapshot, rest_type)
        } else {
            slice
        };
        let Shape::Reference(_, _, slice_type) = types.get(rest_type) else {
            unreachable!()
        };
        let option = self
            .graph
            .external_option
            .as_ref()
            .ok_or(Missing("Option language binding"))?
            .0;
        let some = self.typed.aggregates.constructors[&option.some.value].1;
        let field = self.typed.aggregates.variants[some as usize].fields.start;
        let item = self.typed.aggregates.field_type(self.body.result, field);
        let head = self.new_projection(
            source,
            slice,
            element,
            ProjectionKind::Slice(SliceProjection::Index(0)),
        );
        let tail = self.new_projection(
            source,
            slice,
            slice_type,
            ProjectionKind::Slice(SliceProjection::Subslice(1, 0)),
        );
        let remainder = self.eval(
            source,
            rest_type,
            Rvalue::Borrow(tail, BorrowKind::new(mutable)),
        );
        self.emit(source, Instruction::Store(rest, remainder));
        let value = self.eval(source, item, Rvalue::Borrow(head, BorrowKind::new(mutable)));
        self.return_single_field(source, some, field, value)?;

        self.enter(exhausted);
        let none = self.typed.aggregates.constructors[&option.none.value].1;
        let value = self.eval(source, self.body.result, Rvalue::Variant(none));
        self.return_value(source, value);
        Ok(())
    }
}
