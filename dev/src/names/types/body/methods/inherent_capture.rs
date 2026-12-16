use super::{
    Body, DefId, List, Region, RegionFact, RegionOrigin, Result, Shape, Site, Term, TypeId,
};
use crate::names::types::declarations::generics::{split_path_arguments, substitute::Substitute};
use crate::names::types::terms::Relation;

impl Body<'_, '_> {
    pub(super) fn open_captured_inherent_path(
        &mut self,
        site: Site,
        prefix: Site,
        method: Site,
        nominal_type: TypeId,
    ) -> Result<Option<(Term, Vec<Region>)>> {
        if !self.checker.inspect_semantics || self.direct_callee != Some(site) {
            return Ok(None);
        }
        let types = &self.checker.typed.types;
        let Shape::Aggregate(def, nominal, nominal_regions, arguments) = types.get(nominal_type)
        else {
            return Ok(None);
        };
        if nominal_regions == List::EMPTY || arguments == List::EMPTY {
            return Ok(None);
        }
        let Some(name) = self.method_name(method) else {
            return Ok(None);
        };
        self.checker.demand_inherent_member(site, def, name)?;
        let types = &self.checker.typed.types;
        let Some(candidates) = self.checker.inherent.names.get(&(def, name)) else {
            return Ok(None);
        };
        if candidates.count(None) != 1 {
            return Ok(None);
        }
        let method = candidates.candidate(None, 0);
        if !self.checker.has_projected_signature(method)
            || self.method_receiver_shape(method).is_some()
        {
            return Ok(None);
        }
        let implementation = self.checker.inherent.methods[&method];
        let target = self.checker.typed.definition_type(implementation)?;
        let Shape::Aggregate(_, _, impl_regions, _) = types.get(target) else {
            return Ok(None);
        };
        let count = types.region_lists.get(nominal_regions).len();
        if impl_regions != nominal_regions
            || types.contains_projection(target)
            || self
                .checker
                .typed
                .contracts
                .arities
                .get(&implementation)
                .copied()
                != Some(u32::try_from(count)?)
            || !self.checker.parameterized(implementation)
        {
            return Ok(None);
        }
        let is_enum = self.checker.typed.aggregates.nominals[nominal as usize].is_enum;
        let (written, explicit) = split_path_arguments(self.checker, prefix, is_enum)?;
        if !written.is_empty() || explicit.len() != self.checker.generics.range(def).len() {
            return Ok(None);
        }
        // The item and its written qualifier open independently. Selection
        // probes the qualifier term before publishing the chosen signature.
        let captures = (0..count)
            .map(|_| self.region_var(site, RegionOrigin::ItemArgument))
            .collect();
        let regions = self.open_nominal_regions(
            prefix,
            nominal_regions,
            &written,
            (site, RegionOrigin::ItemArgument),
        )?;
        let arguments = self.nominal_value_arguments(prefix, def, &explicit, regions)?;
        let actual = self
            .scratch
            .terms
            .defer_nominal(def, nominal, regions, &arguments);
        self.scratch.generic_items.push((prefix, actual));
        Ok(Some((actual, captures)))
    }

    pub(super) fn captured_inherent_item(
        &mut self,
        site: Site,
        method: DefId,
        qualifier: Term,
        captures: &[Region],
    ) -> Result<Term> {
        let opened = self.open_associated_item(site, method, captures, true)?;
        let implementation = self.checker.inherent.methods[&method];
        let mut arguments = self.value_arguments(site, implementation, &[])?;
        let target = self.checker.typed.definition_type(implementation)?;
        let target = self.inherent_target(target, captures);
        let generics = &self.checker.generics;
        let pattern = Substitute::new(
            &mut self.checker.typed.types,
            &mut self.scratch.terms,
            self.checker.graph,
            site,
            |def| generics.argument(implementation, &arguments, def),
        )
        .apply_reusing(target, &mut self.scratch.call_substitution)?;
        let mut completed_qualifier = self.known_method_subject(site, qualifier)?;
        self.relate(pattern, qualifier, Relation::TraitEqual, site)?;
        let first = self.scratch.terms.region_pairs.iter();
        let root = self.regions.root;
        self.scratch
            .inherent_path_equalities
            .get_or_insert_with(Box::default)
            .extend(first.map(|&(left, right)| RegionFact::equality(root, root, left, right)));
        self.scratch.inferred_well_formed.push((site, pattern));
        arguments.extend(self.method_value_arguments(site, method)?);
        let item = self.specialize_open_associated_item(
            site,
            method,
            opened,
            &mut arguments,
            (false, None),
        )?;
        let completed_target = self.known_method_subject(site, pattern)?;
        let checkpoint = self.scratch.terms.checkpoint();
        let result = self.known_method_subject(site, item);
        self.scratch.terms.resolve_checkpoint(checkpoint, false);
        result?;
        if completed_qualifier.is_none() {
            completed_qualifier = self.known_method_subject(site, qualifier)?;
        }
        // The path consumes the method, so complete the nominal shapes with
        // the field properties. An exact field consumer can open them later.
        for owner in [Some(target), completed_target, completed_qualifier]
            .into_iter()
            .flatten()
        {
            self.checker.prepare_scoped_application(owner)?;
        }
        Ok(item)
    }

    pub(in crate::names::types::body) fn finish_inherent_path_equalities(&mut self) {
        // The item first proves its inherited predicates under the capture.
        if let Some(equalities) = &mut self.scratch.inherent_path_equalities {
            self.checker.typed.regions.append(equalities);
        }
    }
}
