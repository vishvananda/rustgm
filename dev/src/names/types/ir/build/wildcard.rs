use super::{AggregateOp, Builder, Instruction, NodeId, Place, ProjectionKind, Shape};
use crate::names::types::ir::build::BuildResult;

impl Builder<'_> {
    pub(super) fn closure_mentions(&mut self, source: NodeId) -> BuildResult<()> {
        let site = self.body.source.child(source);
        let Some(mentions) = &self.typed.closure_mentions else {
            return Ok(());
        };
        for (root, fields) in mentions.places(site) {
            let mut place = self.place(source, root)?;
            let Place::Local(local) = place else {
                unreachable!()
            };
            let mut ty = self.model.locals[self.body.locals.first() + local.index()].ty;
            for &selection in fields {
                let owner = ty;
                ty = match selection {
                    AggregateOp::Field(field) => self.typed.aggregates.field_type(owner, field),
                    AggregateOp::TupleField(field) => {
                        let Shape::Tuple(fields) = self.typed.types.get(owner) else {
                            unreachable!()
                        };
                        self.typed.types.lists.get(fields)[field as usize]
                    }
                    AggregateOp::Constructor(_) => unreachable!(),
                };
                place = self.new_projection(
                    source,
                    place,
                    ty,
                    ProjectionKind::Field { owner, selection },
                );
            }
            self.emit(source, Instruction::CaptureInput(place));
        }
        Ok(())
    }
}
