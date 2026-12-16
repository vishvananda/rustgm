use super::{
    Argument, Body, Checker, DefId, List, Predicate, ProjectionInputs, ProjectionSubstitution,
    Region, RegionOrigin, Result, Shape, Site, Term, TypeId, split_path_arguments,
};
use crate::names::types::aggregates::has_independent_reference_region;
use crate::names::types::declarations::generics::substitute::Substitute;

impl Body<'_, '_> {
    pub(super) fn contextual_projected_constructor(
        &mut self,
        site: Site,
        call: Site,
        def: DefId,
        item: Term,
        expected: Term,
    ) -> Result<Option<Term>> {
        if !self.checker.inspect_traits {
            return Ok(None);
        }
        let (expected, shape) = self.shape(expected);
        let Some(Shape::Aggregate(owner, nominal, regions, arguments)) = shape else {
            return Ok(None);
        };
        let crate_data = &self.checker.typed;
        if self.generic_owner(def) != owner
            || !self
                .checker
                .covariant_projected_tuple(owner, nominal, regions)
        {
            return Ok(None);
        }
        let types = &crate_data.types;
        let Some(Shape::Item(_, template, _, _)) = item.concrete().map(|item| types.get(item))
        else {
            return Ok(None);
        };
        let Shape::Function {
            parameters,
            binders,
            ..
        } = types.get(template)
        else {
            unreachable!();
        };
        let target = types.region_lists.get(regions);
        let constant = self.initializer.is_some_and(|member| {
            crate_data.traits.constant_owner(member).is_some()
                && crate_data.definitions[member.index()] == expected.concrete()
        }) && self.transparent(self.regions.root) == call
            && target.iter().all(|&region| region == Region::Static);
        if !constant
            && !target
                .iter()
                .all(|region| matches!(region, Region::Pending(_)))
        {
            return Ok(None);
        }
        if target.len() != binders as usize {
            return Ok(None);
        }
        let (written, explicit) = split_path_arguments(self.checker, site, false)?;
        if !written.is_empty() || !constant && explicit.is_empty() {
            return Ok(None);
        }
        let arguments = self
            .scratch
            .terms
            .item_arguments(types, expected, arguments);
        if arguments.is_empty()
            || !arguments.iter().all(|&argument| match argument {
                Argument::Type(ty) => ty.concrete().is_some_and(|ty| {
                    !types.has_parameters(ty)
                        && !types.has_regions(ty)
                        && !types.contains_projection(ty)
                }),
                Argument::Const(value) => value.is_closed(),
            })
        {
            return Ok(None);
        }
        let arguments = arguments.to_vec();
        if !explicit.is_empty() {
            let supplied = self.value_arguments(site, owner, &explicit)?;
            for (&written, &context) in supplied.iter().zip(&arguments).take(explicit.len()) {
                match (written, context) {
                    (Argument::Type(a), Argument::Type(b)) => self.unify(a, b, site)?,
                    (Argument::Const(a), Argument::Const(b)) => self
                        .scratch
                        .terms
                        .unify_consts(a, b)
                        .map_err(|failure| self.checker.error(site, failure.message()))?,
                    _ => unreachable!(),
                }
            }
        }
        self.scratch.call_binders.clear();
        for _ in 0..binders {
            let region = self.region_var(site, RegionOrigin::ItemArgument);
            self.scratch.call_binders.push(region);
        }
        if constant {
            self.retain_constructor_reference_context(parameters, regions);
        }
        let signature = self.open_covariant_constructor(site, owner, template, &arguments)?;
        if !constant {
            self.retain_constructor_reference_context(parameters, regions);
            self.finish_term(expected)?;
        }
        self.require_predicate(site, Predicate::WellFormed(signature));
        let types = &mut self.checker.typed.types;
        let lifetimes = types.region_lists.intern(&self.scratch.call_binders);
        let substitutions = types.arguments.intern(&arguments);
        let item = types.intern(Shape::Item(def, signature, substitutions, lifetimes));
        let Shape::Function { result, .. } = types.get(signature) else {
            unreachable!()
        };
        // The explicitly applied constructor and the constructed value
        // each own their nominal formation.
        self.scratch
            .nominal_formation_sites
            .entry(site)
            .or_default()
            .expression = Some(site.node);
        self.scratch.generic_items.push((site, item.into()));
        self.scratch.generic_items.push((call, result.into()));
        Ok(Some(item.into()))
    }

    fn open_covariant_constructor(
        &mut self,
        site: Site,
        owner: DefId,
        template: TypeId,
        arguments: &[Argument],
    ) -> Result<TypeId> {
        let mut pending = Vec::new();
        let types = &mut self.checker.typed.types;
        let generics = &self.checker.generics;
        let signature = Substitute::new(
            types,
            &mut self.scratch.terms,
            self.checker.graph,
            site,
            |parameter| generics.argument(owner, arguments, parameter),
        )
        .defer_nominals()
        .collect_projections(&mut pending)
        .open_call(
            template,
            &self.scratch.call_binders,
            (true, false),
            &mut self.scratch.call_substitution,
        )?;
        let signature = self.resolve_signature_projections(
            site,
            signature,
            pending,
            (
                true,
                ProjectionInputs::Fixed,
                Some(ProjectionSubstitution::DeferredConstructor),
            ),
        )?;
        let (signature, Some(Shape::Function { parameters, .. })) = self.shape(signature) else {
            unreachable!();
        };
        let count = self
            .scratch
            .terms
            .list_len(&self.checker.typed.types, signature, parameters);
        for index in 0..count {
            let input = self.scratch.terms.list_child(
                &self.checker.typed.types,
                signature,
                parameters,
                index,
            );
            self.finish_term(input)?;
        }
        self.finish_term(signature)
    }

    fn retain_constructor_reference_context(&mut self, parameters: List, regions: List) {
        let types = &mut self.checker.typed.types;
        for index in 0..types.lists.get(parameters).len() {
            let parameter = types.lists.get(parameters)[index];
            if has_independent_reference_region(types, parameter)
                && let Shape::Reference(mutable, Region::Bound { index, .. }, referent) =
                    types.get(parameter)
            {
                let expected = types.region_lists.get(regions)[index as usize];
                types.intern(Shape::Reference(mutable, expected, referent));
            }
        }
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn covariant_projected_tuple(
        &self,
        owner: DefId,
        nominal: u32,
        regions: List,
    ) -> bool {
        let crate_data = &self.typed;
        let types = &crate_data.types;
        let data = &crate_data.aggregates.nominals[nominal as usize];
        let Some(def) = data.constructor else {
            return false;
        };
        if data.is_enum
            || !data.projected_fields
            || regions == List::EMPTY
            || !types
                .region_lists
                .get(regions)
                .iter()
                .enumerate()
                .all(|(index, _)| crate_data.contracts.nominals[&owner].covariant_lifetime(index))
        {
            return false;
        }
        let Some(Shape::Item(_, signature, ..)) =
            crate_data.definitions[def.index()].map(|ty| types.get(ty))
        else {
            return false;
        };
        let Shape::Function { parameters, .. } = types.get(signature) else {
            return false;
        };
        let mut reference = false;
        for &parameter in types.lists.get(parameters) {
            if has_independent_reference_region(types, parameter) {
                reference = true;
            } else if types.has_regions(parameter) {
                return false;
            }
        }
        reference
    }
}
