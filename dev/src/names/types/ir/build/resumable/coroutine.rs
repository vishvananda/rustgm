use super::{
    Argument, Builder, DefId, Graph, LocalRole, Place, Shape, Syntax, TypeId, TypedCrate, future,
};
use crate::names::source_bindings::Role;
use crate::names::types::ir::build::BuildResult;

impl TypedCrate {
    pub(in crate::names::types) fn coroutine_types(&self, ty: TypeId) -> Option<[TypeId; 3]> {
        let Shape::Coroutine(_, arguments) = self.types.get(ty) else {
            return None;
        };
        let [
            Argument::Type(input),
            Argument::Type(item),
            Argument::Type(output),
            ..,
        ] = self.types.arguments.get(arguments)
        else {
            unreachable!();
        };
        Some([input.concrete()?, item.concrete()?, output.concrete()?])
    }

    pub(in crate::names::types) fn coroutine_resume_receiver(
        &self,
        graph: &Graph,
        method: DefId,
        signature: TypeId,
    ) -> Option<TypeId> {
        if graph.role(Role::CoroutineResume) != Some(method) {
            return None;
        }
        let frame = self.pinned_resume_receiver(graph, signature)?;
        let frame = self.types.revealed(frame).unwrap_or(frame);
        matches!(self.types.get(frame), Shape::Coroutine(..)).then_some(frame)
    }
}

impl Builder<'_> {
    pub(super) fn finish_coroutine(mut self, input: TypeId) -> BuildResult<()> {
        let source = self.body.source.node;
        let Syntax::Closure {
            parameters, body, ..
        } = self.syntax(source)
        else {
            unreachable!()
        };
        let local = self.local(
            source,
            input,
            None,
            LocalRole::Parameter(future::RESUME_PARAMETER),
        );
        self.poll_context = Some(local);
        if let Some(parameter) = self
            .arena
            .children(parameters)
            .find(|&node| self.active(node))
        {
            let Syntax::Parameter(pattern, _) = self.syntax(self.pattern(parameter)) else {
                unreachable!()
            };
            if let Some(pattern) = self.typed.patterns.root(self.body.source.child(pattern)) {
                self.bind_selected(pattern, Some(Place::Local(local)), true)?;
            }
        }
        self.finish_at(body)?;
        Ok(())
    }
}
