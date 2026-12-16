use super::{Body, DefId, List, Missing, Predicate, Region, Result, Shape, Syntax, TypeId};
use crate::names::types::FactResult;

impl Body<'_, '_> {
    pub(super) fn inspects_opaque_body_call(
        &self,
        choice: &super::super::traits::BoundChoice,
    ) -> bool {
        let typed = &self.checker.typed;
        let method = choice.declaration;
        if !self.checker.inspect_generics
            || !self
                .opaque_return
                .is_some_and(|(owner, _)| self.method_returns_borrowed_opaque(owner))
            || !choice.is_plain_parameter_method(typed)
            || self.checker.parameterized(method)
            || !self.checker.owner_predicates(method).is_empty()
            || typed.traits.const_qualifications.is_some()
        {
            return false;
        }
        let Some(Shape::Item(_, signature, ..)) =
            typed.definitions[method.index()].map(|ty| typed.types.get(ty))
        else {
            return false;
        };
        matches!(typed.types.get(signature), Shape::Function { binders: 1.., result, .. }
            if matches!(typed.types.get(result), Shape::Primitive(_)))
    }

    pub(in crate::names::types::body) fn deferred_opaque_lookup(
        &self,
        subject: TypeId,
        method: DefId,
    ) -> bool {
        let typed = &self.checker.typed;
        self.checker.inspect_generics
            && !self.const_query
            && match typed.types.get(subject) {
                Shape::Opaque(_, _, regions, List::EMPTY) => regions != List::EMPTY,
                Shape::Parameter(def, _) => {
                    self.scratch.trait_work.universal_count != 0
                        && self.checker.graph.def(def).site.is_some_and(|site| {
                            matches!(self.checker.syntax(site), Syntax::TraitType(true, _))
                        })
                }
                _ => false,
            }
            && self.closed_shared_receiver_method(method)
    }

    fn closed_shared_receiver_method(&self, method: DefId) -> bool {
        let typed = &self.checker.typed;
        if self.checker.parameterized(method) {
            return false;
        }
        let Some(Shape::Item(_, signature, ..)) =
            typed.definitions[method.index()].map(|item| typed.types.get(item))
        else {
            return false;
        };
        let Shape::Function {
            binders: 1,
            parameters,
            result,
            ..
        } = typed.types.get(signature)
        else {
            return false;
        };
        let [receiver] = typed.types.lists.get(parameters) else {
            return false;
        };
        self.method_receiver_shape(method) == Some((*receiver, 1))
            && matches!(
                typed.types.get(*receiver),
                Shape::Reference(false, Region::Bound { depth: 0, index: 0 }, _)
            )
            && !typed.types.has_parameters(result)
            && !typed.types.has_regions(result)
            && !typed.types.contains_projection(result)
    }

    pub(in crate::names::types::body) fn retains_opaque_receiver_borrows(
        &self,
        result: TypeId,
    ) -> FactResult<bool> {
        let Some(name) = self
            .direct_receiver
            .as_ref()
            .and_then(|context| context.method)
        else {
            return Ok(false);
        };
        let typed = &self.checker.typed;
        let Shape::Opaque(id, _, regions, List::EMPTY) = typed.types.get(result) else {
            return Ok(false);
        };
        if regions == List::EMPTY || self.const_query {
            return Ok(false);
        }
        let opaque = typed.opaque_declaration(id)?;
        Ok(opaque.bounds.iter().any(|&(_, bound)| {
            let Predicate::Trait(goal) = bound else {
                return false;
            };
            goal.lifetimes == List::EMPTY
                && goal.arguments == List::EMPTY
                && typed
                    .traits
                    .method_names
                    .get(&(goal.definition, name))
                    .is_some_and(|&method| self.closed_shared_receiver_method(method))
        }))
    }

    pub(in crate::names::types::body) fn finish_opaque_lookups(&mut self) -> Result<()> {
        // The body has established each demanded receiver and producer
        // signature. Retain the lookup and invocation together in call order.
        let count = self
            .scratch
            .opaque_lookups
            .as_ref()
            .map_or(0, |lookups| lookups.len());
        for index in 0..count {
            let lookup = self
                .scratch
                .opaque_lookups
                .as_ref()
                .ok_or(Missing("opaque lookups"))?[index];
            let call = &self.scratch.method_calls[lookup.method as usize];
            let (callable, actual) = (call.callable, call.actual);
            self.publish_call_argument_borrows(lookup.argument_borrows)?;
            let Some(Shape::Reference(mutable, _, base)) = self.shape(actual).1 else {
                unreachable!()
            };
            let (base, shape) = self.shape(base);
            if matches!(shape, Some(Shape::Parameter(..))) {
                // The argument's borrow belongs to the defining binder.
                self.finish_term(actual)?;
            }
            self.retain_receiver_shape(base, mutable);
            for term in [callable, lookup.signature, actual] {
                self.finish_term(term)?;
            }
        }
        if let Some(lookups) = &mut self.scratch.opaque_lookups {
            lookups.clear();
        }
        Ok(())
    }
}
