use super::{
    AggregateOp, BodyKind, BorrowKind, Builder, DefId, Graph, LocalRole, Model, Place,
    ProjectionKind, Rvalue, Scratch, Shape, Site, TypeId, TypedCrate,
};

impl TypedCrate {
    pub(super) fn build_tuple_clone(
        &self,
        graph: &Graph,
        model: &mut Model,
        scratch: &mut Scratch,
        def: DefId,
        signature: TypeId,
        calls: &[TypeId],
    ) {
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
            .unwrap();
        let fields = self.types.lists.get(fields);
        debug_assert_eq!(fields.len(), calls.len());
        let site = graph.def(def).site.unwrap_or_else(|| {
            let root = graph.modules.get(crate::names::ROOT);
            Site {
                file: root.file,
                node: graph
                    .modules
                    .file(root.file)
                    .expansion
                    .as_ref()
                    .unwrap()
                    .root,
            }
        });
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
        );
        let receiver_local = builder.local(source, receiver, None, LocalRole::Parameter(0));
        let tuple = builder.project(source, Place::Local(receiver_local), receiver);
        let start = builder.scratch.fields.len();
        for (index, (&field, &item)) in fields.iter().zip(calls).enumerate() {
            let index = index as u32;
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
            let cloned = builder.call_generated_item(source, item, &[borrowed]);
            builder.scratch.fields.push((index, cloned));
        }
        builder.make_aggregate(source, result, None, start);
        builder.scratch.fields.truncate(start);
        builder.return_value(source, builder.value.unwrap());
        builder.commit();
    }
}
