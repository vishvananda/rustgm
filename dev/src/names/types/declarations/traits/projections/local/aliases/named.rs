use super::{
    Argument, Assumptions, Checker, DefId, Goal, HeaderMatch, Implementation, LocalProjections,
    Predicate, Region, RegionOrigin, RegionUnit, ResolvedAlias, Result, Shape, Site, Substitution,
    Terms, regions,
};

impl LocalProjections {
    pub(super) fn open_named_alias(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        (source, member): (Site, DefId),
        goal: &Goal,
        implementation: Implementation,
        applied: &mut HeaderMatch,
        unit: &mut RegionUnit,
        aliases: &mut regions::BodyAliases<'_>,
        assumptions: &Assumptions,
        equalities: &mut Vec<(Region, Region)>,
    ) -> Result<Option<ResolvedAlias>> {
        if aliases.aliases.is_empty() {
            return Ok(None);
        }
        let [(.., Predicate::Trait(required))] = checker.owner_predicates(implementation.owner)
        else {
            return Ok(None);
        };
        let owner = implementation.owner;
        let crate_data = &checker.typed;
        let Some(template) = crate_data
            .traits
            .results()?
            .find_definition(owner, member)
            .and_then(|def| crate_data.definitions[def.index()])
        else {
            return Ok(None);
        };
        let types = &crate_data.types;
        let Shape::Reference(mutable, slot @ Region::Bound { depth: 0, index }, referent) =
            types.get(template)
        else {
            return Ok(None);
        };
        if types.has_regions(referent)
            || types.has_parameters(referent)
            || types.contains_projection(referent)
            || required.contains_projection(types)
            || types.region_lists.get(required.lifetimes) != [slot]
        {
            return Ok(None);
        }
        let Some(&written) = applied.lifetimes.get(index as usize) else {
            return Ok(None);
        };
        let Some(input) = aliases.alias(written) else {
            return Ok(None);
        };
        let Shape::Parameter(parameter, _) = types.get(required.subject) else {
            return Ok(None);
        };
        let Some(Argument::Type(actual)) =
            checker
                .generics
                .argument(owner, &applied.arguments, parameter)
        else {
            return Ok(None);
        };
        let Some(actual) = terms.root(actual).concrete() else {
            return Ok(None);
        };
        if !assumptions
            .for_subject(actual)
            .iter()
            .any(|candidate| candidate.definition == required.definition)
        {
            return Ok(None);
        }
        let Some(application) = goal
            .resolve(&mut checker.typed.types, terms)
            .map_err(|failure| checker.error(source, failure.message()))?
        else {
            return Ok(None);
        };
        // The ordinary premise solver must select the caller's proof. Its
        // equality decides which region reaches the normalized alias result.
        let Some(result) = self.proof.complete_alias_premise(
            checker,
            source,
            terms,
            assumptions,
            owner,
            applied,
            unit.next,
            (written, aliases.aliases),
        )?
        else {
            return Ok(None);
        };
        equalities.append(&mut self.proof.equalities);
        let crate_data = &mut checker.typed;
        let written_scope = unit.fresh(&mut crate_data.regions, source, RegionOrigin::Inference);
        let header = unit.fresh(&mut crate_data.regions, source, RegionOrigin::Inference);
        crate_data
            .types
            .intern(Shape::Reference(mutable, header, referent));
        let ty = crate_data
            .types
            .intern(Shape::Reference(mutable, result, referent));
        let original = Self::original(checker, member, application);
        let env = Substitution {
            arguments: aliases.aliases,
            captures: &[],
            remove_binder: false,
        };
        let opened =
            self.proof
                .rebase_projection_application(&mut checker.typed.types, application, &env);
        Self::original(checker, member, opened);
        let crate_data = &mut checker.typed;
        let proof = unit.fresh(&mut crate_data.regions, source, RegionOrigin::Inference);
        crate_data
            .types
            .intern(Shape::Reference(mutable, proof, referent));
        let named = aliases.named.get_or_insert_with(Box::default);
        if input != result {
            crate_data
                .types
                .intern(Shape::Reference(mutable, input, referent));
        }
        named.proofs.push(regions::NamedAliasProof {
            source,
            written,
            input,
            result,
            declaration: written_scope,
            header,
            premise: proof,
        });
        named.references.insert((ty, written));
        Ok(Some(ResolvedAlias {
            original,
            result: ty,
        }))
    }
}
