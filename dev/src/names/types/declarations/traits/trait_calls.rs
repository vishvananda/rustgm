use super::{
    Argument, Checker, DefId, Goal, Implementation, List, Missing, Result, Shape, Site, Substitute,
    Terms, TypeId, projections,
};

impl Checker<'_> {
    pub(in crate::names::types) fn source_clone_item(
        &mut self,
        site: Site,
        field: TypeId,
        terms: &mut Terms,
    ) -> Result<TypeId> {
        use crate::names::source_bindings::Role;

        let method = self
            .graph
            .role(Role::CloneFn)
            .ok_or(Missing("language item"))?;
        let owner = self
            .graph
            .role(Role::Clone)
            .ok_or(Missing("language item"))?;
        let subject = self.typed.traits.schemas[&owner].self_def;
        let types = &mut self.typed.types;
        let original = self.typed.definitions[method.index()]
            .ok_or(Missing("type of a resolved definition"))?;
        let Shape::Item(_, signature, ..) = types.get(original) else {
            unreachable!()
        };
        let arguments = types.arguments.intern(&[field.into()]);
        terms.reset();
        let mut substitute = Substitute::new(types, terms, self.graph, site, |def| {
            (def == subject).then_some(field.into())
        });
        let applied = substitute.apply(signature)?;
        let applied = substitute.finish_term(applied)?;
        Ok(types.intern(Shape::Item(method, applied, arguments, List::EMPTY)))
    }

    pub(in crate::names::types) fn trait_callable_goal(
        &mut self,
        definition: DefId,
        arguments: List,
        lifetimes: List,
    ) -> Goal {
        let types = &mut self.typed.types;
        let arguments = types.arguments.get(arguments);
        let Argument::Type(subject) = arguments[0] else {
            unreachable!()
        };
        let arguments = arguments[1..=self.generics.range(definition).len()].to_vec();
        let regions = types.region_lists.get(lifetimes);
        let captures = types
            .region_lists
            .get(self.typed.traits.identities[&definition].lifetimes)
            .len();
        let captures = regions.get(..captures).unwrap_or_default().to_vec();
        Goal {
            definition,
            assumption_only: false,
            origin: None,
            subject,
            lifetimes: types.region_lists.intern(&captures),
            arguments,
        }
    }

    pub(in crate::names::types) fn selected_trait_callable(
        &mut self,
        site: Site,
        (method, arguments, lifetimes): (DefId, List, List),
        implementation: Implementation,
        (captures, impl_lifetimes): (List, List),
    ) -> Result<(DefId, List, List)> {
        let selected = self
            .typed
            .traits
            .dispatched_method(implementation, method)?;
        if selected == method {
            return Ok((method, arguments, lifetimes));
        }
        let definition = implementation.application.definition;
        let applied = self.defining_method_application(
            site,
            definition,
            method,
            selected,
            projections::Selection::new(implementation.owner, captures, impl_lifetimes),
        )?;
        let types = &mut self.typed.types;
        let mut inputs = types.arguments.get(applied.arguments).to_vec();
        inputs.extend_from_slice(
            &types.arguments.get(arguments)[1 + self.generics.range(definition).len()..],
        );
        let arguments = types.arguments.intern(&inputs);
        let count = types
            .region_lists
            .get(self.typed.traits.identities[&definition].lifetimes)
            .len();
        let mut regions = types.region_lists.get(applied.lifetimes).to_vec();
        regions.extend_from_slice(
            types
                .region_lists
                .get(lifetimes)
                .get(count..)
                .unwrap_or_default(),
        );
        Ok((selected, arguments, types.region_lists.intern(&regions)))
    }
}
