use super::{Argument, Body, Function, Role, Shape, Syntax};

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn retain_source_resume_body_regions(
        &mut self,
        function: Function,
    ) {
        if !self.checker.inspect_source_types() || self.universal_slots == 0 {
            return;
        }
        let typed = &self.checker.typed;
        let Some(owner) = typed.associated.method_predicate_owner(function.def) else {
            return;
        };
        let application = typed
            .traits
            .results
            .as_ref()
            .and_then(|results| results.impl_application(owner));
        let Some(member) = typed.associated.member(function.def) else {
            return;
        };
        let graph = self.checker.graph;
        let mut input = application
            .filter(|application| Some(application.definition) == graph.role(Role::Deref))
            .and_then(|application| self.checker.legacy_reference_input(application.subject));
        let resumable = self.checker.inspect_source_resumables()
            && application.is_some_and(|application| {
                [Role::Future, Role::Coroutine]
                    .into_iter()
                    .any(|role| graph.role(role) == Some(application.definition))
            });
        if self.checker.inspect_legacy_receivers()
            && input.is_none()
            && !resumable
            && let Some((mut receiver, depth)) = member.receiver
        {
            for _ in 0..depth {
                let Shape::Reference(_, _, child) = typed.types.get(receiver) else {
                    input = self.checker.legacy_reference_input(receiver);
                    break;
                };
                receiver = child;
            }
        }
        if input.is_none() && !resumable || function.parameters.0 == function.parameters.1 {
            return;
        }
        let parameter = typed.parameters[function.parameters.0 as usize];
        let receiver = function.body.child(parameter.source);
        let source = if resumable {
            let tail = self.reborrow_source(function.body);
            if matches!(self.checker.syntax(tail), Syntax::Call(..)) {
                tail
            } else {
                receiver
            }
        } else {
            receiver
        };
        self.retain_universal_aliases(source);
        if let Some(pointer) = input {
            let mut arguments = [Argument::Type(pointer.into())];
            self.alias_callable_type_arguments(&mut arguments);
        }
    }
}
