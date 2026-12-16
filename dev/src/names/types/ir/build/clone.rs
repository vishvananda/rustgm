use super::{
    AggregateOp, BodyKind, BorrowKind, Builder, DefId, Graph, LocalRole, Model, Place,
    ProjectionKind, Rvalue, Scratch, Shape, Site, TypeId, TypedCrate,
};
use crate::names::types::ir::build::BuildResult;
use crate::source::{Missing, output_index};

impl TypedCrate {
    pub(super) fn build_tuple_clone(
        &self,
        graph: &Graph,
        model: &mut Model,
        scratch: &mut Scratch,
        def: DefId,
        signature: TypeId,
        calls: &[TypeId],
    ) -> BuildResult<()> {
        let Shape::Function {
            parameters, result, ..
        } = self.types.get(signature)
        else {
            unreachable!()
        };
        let receiver = self.types.lists.get(parameters)[0];
        let (storage, fields) = self
            .types
            .tuple_storage(self.types.callable_storage(result))
            .ok_or(Missing("tuple storage"))?;
        let fields = self.types.lists.get(fields);
        debug_assert_eq!(fields.len(), calls.len());
        let site = if let Some(site) = graph.def(def).site {
            site
        } else {
            let root = graph.modules.get(crate::names::ROOT);
            Site {
                file: root.file,
                node: graph
                    .modules
                    .file(root.file)
                    .expansion
                    .as_ref()
                    .ok_or(Missing("root module item"))?
                    .root,
            }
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
        let receiver_local = builder.local(source, receiver, None, LocalRole::Parameter(0));
        let tuple = builder.project(source, Place::Local(receiver_local), receiver);
        let start = builder.scratch.fields.len();
        for (index, (&field, &item)) in fields.iter().zip(calls).enumerate() {
            let index = output_index(index)?;
            let place = builder.new_projection(
                source,
                tuple,
                field,
                ProjectionKind::Field {
                    owner: storage,
                    selection: AggregateOp::TupleField(index),
                },
            );
            let Shape::Item(_, callee, ..) = self.types.get(item) else {
                unreachable!()
            };
            let Shape::Function { parameters, .. } = self.types.get(callee) else {
                unreachable!()
            };
            let argument = self.types.lists.get(parameters)[0];
            let borrowed = builder.eval(
                source,
                argument,
                Rvalue::Borrow(place, BorrowKind::SharedReceiver),
            );
            let cloned = builder.call_generated_item(source, item, &[borrowed])?;
            builder.scratch.fields.push((index, cloned));
        }
        builder.make_aggregate(source, result, None, start)?;
        builder.scratch.fields.truncate(start);
        builder.return_value(
            source,
            builder.value.ok_or(Missing("lowered expression value"))?,
        );
        builder.commit()?;
        Ok(())
    }
}
