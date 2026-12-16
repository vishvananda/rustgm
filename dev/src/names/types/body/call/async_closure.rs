use super::{
    Argument, Body, CallTrait, CalleeAdjustment, CalleeDemand, ClosureId, DefId, Graph, Region,
    Shape, Term, TypeId, TypedCrate, declarations, store,
};
use crate::names::source_bindings::Role;
use crate::names::types::FactResult;
use store::List;

impl Body<'_, '_> {
    pub(super) fn explicit_async_closure_result(
        &mut self,
        callable: Option<Term>,
        signature: Term,
        result: Term,
    ) -> Option<Term> {
        let resolved = self.shape(result).1;
        if matches!(resolved, Some(Shape::Future(..))) {
            return None;
        }
        let Shape::Item(method, ..) = self.shape(callable?).1? else {
            return None;
        };
        let kind = self
            .checker
            .typed
            .async_closure_call_method(self.checker.graph, method)?;
        let (signature, shape) = self.shape(signature);
        let Shape::Function { parameters, .. } = shape? else {
            return None;
        };
        let receiver =
            self.scratch
                .terms
                .list_child(&self.checker.typed.types, signature, parameters, 0);
        let (receiver, shape) = self.shape(receiver);
        let (closure, borrow) = match (kind, shape?) {
            (CallTrait::Once, _) => (receiver, None),
            (_, Shape::Reference(_, _, referent)) if kind != CallTrait::Once => {
                (referent, Some(receiver))
            }
            _ => return None,
        };
        let (closure, shape) = self.shape(closure);
        let Shape::Closure(_, closure_signature, ..) = shape? else {
            if resolved.is_some() {
                return None;
            }
            let tuple =
                self.scratch
                    .terms
                    .list_child(&self.checker.typed.types, signature, parameters, 1);
            return self.explicit_async_bound_result(closure, borrow, tuple);
        };
        let Shape::Function { result: output, .. } = self.shape(closure_signature).1? else {
            return None;
        };
        self.async_closure_result((closure, shape), borrow, output)
    }

    fn explicit_async_bound_result(
        &mut self,
        subject: Term,
        borrow: Option<Term>,
        tuple: Term,
    ) -> Option<Term> {
        let subject = subject.concrete()?;
        if !matches!(self.checker.typed.types.get(subject), Shape::Parameter(..)) {
            return None;
        }
        let region = borrow.and_then(|borrow| match self.shape(borrow).1 {
            Some(Shape::Reference(_, region, _)) => Some(region),
            _ => None,
        });
        let tuple = self
            .scratch
            .terms
            .finish_known(&mut self.checker.typed.types, tuple)
            .ok()??;
        let arguments = self
            .checker
            .typed
            .types
            .arguments
            .intern(&[Argument::Type(tuple.into())]);
        self.async_bound_future(subject, (List::EMPTY, arguments), region)
            .map(Term::from)
    }

    pub(super) fn async_bound_future(
        &mut self,
        subject: TypeId,
        (lifetimes, arguments): (List, List),
        region: Option<Region>,
    ) -> Option<TypeId> {
        let (definition, member) = if region.is_some() {
            (Role::AsyncFnMut, Role::CallRefFuture)
        } else {
            (Role::AsyncFnOnce, Role::CallOnceFuture)
        };
        let regions = region.map_or(List::EMPTY, |region| {
            self.checker.typed.types.region_lists.intern(&[region])
        });
        let graph = self.checker.graph;
        let application = declarations::traits::Application {
            definition: graph.role(definition)?,
            subject,
            lifetimes,
            arguments,
        };
        Some(self.checker.family_projection(
            graph.role(member)?,
            application,
            (regions, List::EMPTY),
        ))
    }

    pub(super) fn async_closure_dependencies(
        &mut self,
        mut adjustment: CalleeAdjustment,
        callable: Option<Term>,
        result: Term,
        direct: bool,
    ) -> (CalleeAdjustment, Option<Term>) {
        if direct {
            // Construction happens inline and poll owns the body's dependencies.
            adjustment.demand = CalleeDemand::None;
        }
        let callable = callable.filter(|&item| {
            let (_, Some(Shape::Item(method, ..))) = self.shape(item) else {
                return true;
            };
            let (_, Some(Shape::Future(id, ..))) = self.shape(result) else {
                return true;
            };
            let typed = &self.checker.typed;
            !ClosureId::from_symbol(id.owner, typed.closure_count)
                .is_some_and(|closure| typed.is_async_closure(closure))
                || typed
                    .async_closure_call_method(self.checker.graph, method)
                    .is_none()
        });
        (adjustment, callable)
    }

    pub(super) fn async_closure_result(
        &mut self,
        (closure, shape): (Term, Option<Shape<Term>>),
        receiver: Option<Term>,
        output: Term,
    ) -> Option<Term> {
        let Shape::Closure(id, ..) = shape? else {
            return None;
        };
        if !self.checker.typed.is_async_closure(id) {
            return None;
        }
        let types = &mut self.checker.typed.types;
        let arguments = [Argument::Type(output), Argument::Type(closure)];
        let mut regions = List::EMPTY;
        if let Some(receiver) = receiver
            && let Some(Shape::Reference(_, region, _)) = self.scratch.terms.shape(types, receiver)
        {
            regions = types.region_lists.intern(&[region]);
        }
        let owner = store::OpaqueId {
            owner: id.symbol(),
            index: u32::from(receiver.is_none()),
        };
        Some(self.scratch.terms.future(types, owner, regions, &arguments))
    }
}

impl TypedCrate {
    pub(in crate::names::types) fn is_async_closure(&self, id: ClosureId) -> bool {
        self.async_closures
            .as_ref()
            .is_some_and(|ids| ids.contains(&id))
    }

    pub(in crate::names::types) fn async_closure_owner(&self, ty: TypeId) -> Option<ClosureId> {
        let Shape::Future(id, ..) = self.types.get(ty) else {
            return None;
        };
        let closure = ClosureId::from_symbol(id.owner, self.closure_count)
            .or_else(|| ClosureId::imported(id.owner))?;
        self.is_async_closure(closure).then_some(closure)
    }

    pub(in crate::names::types) fn imported_async_closure_frame(
        &self,
        frame: TypeId,
    ) -> Option<(DefId, u32)> {
        let closure = self.async_closure_owner(frame)?;
        let Shape::Future(id, ..) = self.types.get(frame) else {
            unreachable!()
        };
        self.imported_async_closure_frames.as_ref()?.get(&closure)?[id.index as usize]
    }

    pub(in crate::names::types) fn async_closure_type(&self, frame: TypeId) -> FactResult<TypeId> {
        let Shape::Future(_, _, arguments) = self.types.get(frame) else {
            unreachable!()
        };
        let [_, Argument::Type(closure)] = self.types.arguments.get(arguments) else {
            unreachable!()
        };
        closure.resolved_type()
    }

    pub(in crate::names::types) fn async_closure_arguments(
        &self,
        frame: TypeId,
    ) -> FactResult<List> {
        let Shape::Closure(_, _, arguments, _) = self.types.get(self.async_closure_type(frame)?)
        else {
            unreachable!()
        };
        Ok(arguments)
    }

    pub(in crate::names::types) fn async_closure_call_method(
        &self,
        graph: &Graph,
        method: DefId,
    ) -> Option<CallTrait> {
        let &(definition, _) = self.traits.method_traits.get(&method)?;
        let kind = graph.source_async_call_kind(definition)?;
        let name = graph.names.find(kind.async_method().1)?;
        (self.traits.method_names.get(&(definition, name)) == Some(&method)).then_some(kind)
    }
}
