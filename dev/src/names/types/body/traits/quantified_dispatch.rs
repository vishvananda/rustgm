use super::{
    Argument, Body, DefId, Goal, Missing, NonZeroU32, Predicate, ProjectedApplication,
    ProjectedApplicationKey, Region, RegionFact, RegionOrigin, Result, Shape, Site, Term, TypeId,
    store,
};
use crate::names::types::declarations::generics::substitute::Substitute;
use crate::names::types::declarations::traits::DispatchEquation;
use crate::names::types::regions::quantified::Clause;
mod family;

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn prepare_quantified_dispatch_result(
        &mut self,
        source: Site,
        goal: &Goal,
        receiver: &mut super::super::methods::SelectedReceiver,
        binders: u32,
    ) -> Result<bool> {
        let work = &mut self.scratch.trait_work;
        if !work.assumptions.has_quantified_equations() {
            return Ok(false);
        }
        let Some(projected) = work.projected_result(source) else {
            return Ok(false);
        };
        let Some(application) = goal
            .resolve(&mut self.checker.typed.types, &mut self.scratch.terms)
            .map_err(|failure| self.checker.error(source, failure.message()))?
        else {
            return Ok(false);
        };
        let types = &mut self.checker.typed.types;
        let checkpoint = types.checkpoint();
        let revision = types.publication_revision;
        let projection = types.intern(Shape::Projection(
            projected.declaration,
            application.subject,
            application.lifetimes,
            application.arguments,
        ));
        let results = work
            .projected_results
            .as_mut()
            .ok_or(Missing("projected results"))?;
        let mut equation = results.dispatch_equation.take().unwrap_or_default();
        let result =
            work.assumptions
                .dispatch_equation(self.checker, source, projection, &mut equation)?;
        let result = result.filter(|&ty| {
            !self.checker.typed.types.contains_projection(ty)
                && equation
                    .selected()
                    .is_some_and(|(clause, _)| clause.regions != 0)
        });
        let Some(result) = result else {
            let types = &mut self.checker.typed.types;
            if revision == types.publication_revision {
                types.rewind(checkpoint);
            }
            results.dispatch_equation = Some(equation);
            return Ok(false);
        };

        self.reserve_associated_receiver(source, receiver, binders)?;
        self.retain_quantified_dispatch_equation(source, result, &mut equation)?;
        let callable = self.projected_callable_result(result);
        let results = self
            .scratch
            .trait_work
            .projected_results
            .as_mut()
            .ok_or(Missing("projected results"))?;
        results.dispatch_equation = Some(equation);
        results.last_application = Some(ProjectedApplication {
            key: ProjectedApplicationKey::Assumed(projection),
            invocation: result,
            callable,
        });
        self.unify(projected.invocation, result.into(), source)?;
        self.unify(projected.callable, callable.into(), source)?;
        Ok(true)
    }

    fn retain_quantified_dispatch_equation(
        &mut self,
        source: Site,
        result: TypeId,
        equation: &mut DispatchEquation,
    ) -> Result<()> {
        let start = self
            .dispatch_proof_position()?
            .ok_or(Missing("dispatch proof position"))?;
        equation.compare_result(self.checker, source, result)?;
        let compared = equation.result_regions();
        self.checker.typed.regions.extend(
            compared
                .iter()
                .map(|&(left, right)| RegionFact::equality(self.regions.root, source, left, right)),
        );
        let (clause, bindings) = equation.selected().ok_or(Missing("selected clause"))?;
        self.retain_dispatch_equation_opening(
            source,
            clause,
            bindings,
            RegionOrigin::QuantifiedProof,
        );
        let index = self.checker.typed.contracts.dispatch_proofs.len();
        self.retain_dispatch_proof(source, Some(start))?;
        self.checker
            .typed
            .contracts
            .scoped_proofs
            .get_or_insert_with(Box::default)
            .push_explicit_binder(index, clause.regions)?;

        // The caller's copy has its own inference slots and carries the
        // same resolved result independently of the scoped comparison.
        self.checker.typed.regions.extend(
            compared
                .iter()
                .map(|&(left, right)| RegionFact::equality(self.regions.root, source, left, right)),
        );
        self.retain_dispatch_equation_opening(source, clause, bindings, RegionOrigin::Inference);
        Ok(())
    }

    fn retain_dispatch_equation_opening(
        &mut self,
        source: Site,
        clause: Clause,
        bindings: &[Option<Region>],
        origin: RegionOrigin,
    ) {
        let base = self.regions.root;
        let typed = &mut self.checker.typed;
        // The premise match and the returned equality each instantiate the
        // original slots. Only slots actually used by the premise get witnesses.
        let arguments = &mut self.scratch.call_binders;
        for _ in 0..2 {
            arguments.clear();
            for binding in bindings {
                let slot = binding.map_or(Region::Static, |actual| {
                    let witness = self.regions.fresh(&mut typed.regions, source, origin);
                    typed
                        .regions
                        .push(RegionFact::equality(base, source, actual, witness));
                    witness
                });
                arguments.push(slot);
            }
        }
        clause.open(&mut typed.types, &mut self.scratch.substitutions, arguments);
    }
}
