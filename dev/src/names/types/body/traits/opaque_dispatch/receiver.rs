use super::parent::OpaqueImplementation;
use super::{
    Body, DefId, Goal, GoalOrigin, List, Missing, Result, Shape, Site, Syntax, Term, store,
};
use crate::names::types::body::methods::{ReceiverInspection, SelectedReceiver};

impl Body<'_, '_> {
    fn owned_opaque_member(&self, method: DefId) -> Option<store::OpaqueId> {
        if !self.has_trait_opaque_result(method)
            || self.checker.parameterized(method)
            || self
                .method_receiver_shape(method)
                .is_none_or(|(_, depth)| depth != 0)
        {
            return None;
        }
        let typed = &self.checker.typed;
        let Shape::Item(_, signature, ..) = typed.types.get(typed.definitions[method.index()]?)
        else {
            return None;
        };
        let Shape::Function {
            binders: 0,
            parameters,
            result,
            ..
        } = typed.types.get(signature)
        else {
            return None;
        };
        if typed.types.lists.get(parameters).len() != 1 {
            return None;
        }
        let Shape::Opaque(id, ..) = typed.types.get(result) else {
            return None;
        };
        Some(id)
    }

    pub(in crate::names::types::body) fn open_owned_opaque_constructor(
        &mut self,
        source: Site,
        def: DefId,
    ) -> Result<bool> {
        if !self.checker.inspect_generics
            || !self
                .checker
                .typed
                .opaque_returns
                .as_ref()
                .is_some_and(|returns| returns.has_trait_results)
        {
            return Ok(false);
        }
        let Some(context) = self.direct_receiver.as_ref() else {
            return Ok(false);
        };
        let Some(name) = context.method else {
            return Ok(false);
        };
        let Syntax::Call(callee, _) = self.checker.syntax(context.source) else {
            return Ok(false);
        };
        if self.transparent(context.source.child(callee)) != source {
            return Ok(false);
        }
        let typed = &self.checker.typed;
        let &(subject, _) = &typed.aggregates.constructors[&def];
        let candidates = self.checker.trait_visibility.candidates(
            self.checker.graph,
            &typed.traits,
            context.source.child(context.call),
            name,
        )?;
        let selected = self
            .checker
            .trait_visibility
            .get(candidates)
            .iter()
            .any(|&definition| {
                typed.traits.identities[&definition].lifetimes == List::EMPTY
                    && typed
                        .traits
                        .has_open_header(&typed.types, definition, subject)
                    && typed
                        .traits
                        .method_names
                        .get(&(definition, name))
                        .is_some_and(|&method| self.owned_opaque_member(method).is_some())
            });
        self.direct_receiver
            .as_mut()
            .ok_or(Missing("direct receiver"))?
            .owned_constructor = selected;
        Ok(selected)
    }

    pub(in crate::names::types::body) fn owned_opaque_constructor(&self, site: Site) -> bool {
        self.direct_receiver
            .as_ref()
            .is_some_and(|context| context.source == site && context.owned_constructor)
    }

    pub(in crate::names::types::body) fn stage_owned_opaque_receiver(
        &mut self,
        source: Site,
        method: DefId,
        goal: &mut Goal,
    ) -> Result<Option<OpaqueImplementation>> {
        if !self.checker.inspect_generics
            || self.const_query
            || goal.lifetimes != List::EMPTY
            || !goal.arguments.is_empty()
            || goal.assumption_only
            || self
                .checker
                .typed
                .traits
                .supertraits
                .contains_key(&goal.definition)
        {
            return Ok(None);
        }
        let Some(id) = self.owned_opaque_member(method) else {
            return Ok(None);
        };
        let (subject, shape) = self.shape(goal.subject);
        let Some(Shape::Aggregate(_, _, captures, _)) = shape else {
            return Ok(None);
        };
        if captures == List::EMPTY || subject.concrete().is_none() {
            return Ok(None);
        }
        goal.subject = subject;
        goal.origin = Some(GoalOrigin::Dispatch {
            scoped_result: false,
        });
        self.stage_opaque_implementation(source, goal, id, captures)
    }

    pub(in crate::names::types::body) fn finish_owned_opaque_receiver(
        &mut self,
        source: Site,
        item: Term,
        selection: OpaqueImplementation,
        receiver: &mut SelectedReceiver,
    ) -> Result<()> {
        let Some(Shape::Item(method, written, ..)) = self.shape(item).1 else {
            unreachable!()
        };
        let (written, shape) = self.shape(written);
        let Some(Shape::Function {
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
            binders,
        }) = shape
        else {
            unreachable!()
        };
        let selected = self.caller_opaque_result(source, method, result, selection.evidence)?;
        let terms = &mut self.scratch.terms;
        let parameter = terms.list_child(&self.checker.typed.types, written, parameters, 0);
        let signature = terms.defer_structure(
            Shape::Function {
                parameters: List::EMPTY,
                result: selected.into(),
                unsafe_,
                abi,
                variadic,
                binders,
            },
            &[parameter],
        );
        terms.select_item_signature(item, signature);
        let mut dispatch = selection.dispatch();
        dispatch.comparison = Some(selection.evidence.0.application.subject);
        dispatch.input_borrows = receiver.argument_borrows.take();
        self.scratch
            .opaque_capture_uses
            .get_or_insert_with(Box::default)
            .parent_dispatch
            .push(dispatch);
        receiver.inspection = ReceiverInspection::OpaqueSelf;
        Ok(())
    }
}
