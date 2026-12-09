//! A future application owes its actual function inputs, independently of body assumptions.
use crate::{
    resolve::model::DefId,
    sema::{declaration_inputs, model::Declarations, nominals::traits::State},
    types::{
        Kind, TypeId, lifetime_proof::Obligations, parameters::clauses::Clause, substitute::Bound,
    },
};

impl Declarations {
    pub(crate) fn require_closed_future_formation(
        &mut self,
        future: TypeId,
    ) -> Result<(), &'static str> {
        let Some(Kind::Future {
            identity,
            arguments,
        }) = self.types.kind(future)
        else {
            return Err("future formation requires its actual complete application");
        };
        let Some((application, _, _, _)) = self.types.authored_future_template(identity)? else {
            return Err("future formation lost its actual defining capture frame");
        };
        let Some(Kind::Opaque(formal, captures)) = self.types.kind(application) else {
            return Err("future formation lost its canonical defining capture frame");
        };
        if formal != identity
            || self.types.contains_parameters(future) != Some(false)
            || self.types.contains_projections(future) != Some(false)
        {
            return Err("future formation requires closed normalized captures");
        }
        let mut fold =
            Bound::captured_arguments_charged(&self.types, captures, arguments, &|work, bytes| {
                self.charge_caller_inputs(work, bytes)
            })?;
        if !self
            .authored_future_requirements(future, &mut fold, 0)?
            .is_empty()
        {
            return Err("future operation requires its actual closed formation proof");
        }
        Ok(())
    }

    /// Return a private proof unit, never insert these debts under callee assumptions.
    pub(crate) fn authored_future_requirements(
        &mut self,
        future: TypeId,
        fold: &mut Bound,
        universals: u32,
    ) -> Result<Obligations, &'static str> {
        let inputs = self.authored_future_inputs(future, fold)?;
        let mut state = if inputs.clauses.is_empty() {
            None
        } else {
            Some(State::instance(self, universals)?)
        };
        for clause in inputs.clauses {
            let state = state
                .as_mut()
                .ok_or("future formation lost its canonical selection")?;
            let before = state.selection_steps();
            let proven = state.prove_clause(self, clause, true);
            self.body_work.canonical_steps = self
                .body_work
                .canonical_steps
                .saturating_add(state.selection_steps().saturating_sub(before));
            if !proven? {
                return Err("future application does not satisfy its actual defining input clause");
            }
        }
        let mut proof = state.map_or_else(|| Obligations::new(1), State::finish);
        proof.outlives.extend(inputs.regions);
        if crate::sema::discharge::try_quantified(self, &proof, universals)? {
            // An ordinary selected concrete trait can allocate a nonempty
            // private proof. It owes nothing after that proof closes here.
            return Ok(Obligations::new(1));
        }
        Ok(proof)
    }

    /// Actual defining inputs in the supplied captured frame, never assumptions.
    pub(in crate::sema) fn authored_future_inputs(
        &mut self,
        future: TypeId,
        fold: &mut Bound,
    ) -> Result<crate::sema::projections::families::Requirements, &'static str> {
        let owner = self.checked_future_definition(future)?;
        let mut clauses = inputs(self, owner)?;
        let count = self
            .lifetimes
            .functions
            .get(&owner)
            .ok_or("future formation lost its actual function lifetime schema")?
            .bounds
            .len();
        crate::sema::header_attributes::reserve_source_contracts(
            self,
            clauses.len().saturating_add(count),
            count.saturating_mul(2 * size_of::<crate::types::outlives::Pair>()),
        )
        .map_err(|_| "future formation source storage budget exhausted")?;
        let bounds = self
            .lifetimes
            .functions
            .get(&owner)
            .ok_or("future formation lost its actual function lifetime schema")?
            .bounds
            .clone();
        let before = fold.steps;
        let result = (|| {
            for clause in &mut clauses {
                *clause = fold.clause(&mut self.types, *clause)?;
            }
            let mut regions = Vec::with_capacity(bounds.len());
            for (longer, shorter) in bounds {
                let longer = fold.region(longer, 0)?;
                let shorter = fold.region(shorter, 0)?;
                if longer != shorter && longer != crate::types::RegionId::STATIC {
                    regions.push((longer, shorter));
                }
            }
            Ok(crate::sema::projections::families::Requirements {
                steps: fold
                    .steps
                    .saturating_sub(before)
                    .saturating_add(clauses.len())
                    .saturating_add(count),
                clauses,
                regions,
            })
        })();
        self.body_work.canonical_steps = self
            .body_work
            .canonical_steps
            .saturating_add(fold.steps.saturating_sub(before));
        result
    }
}

fn inputs(facts: &mut Declarations, owner: DefId) -> Result<Vec<Clause>, &'static str> {
    let count =
        declaration_inputs::declared(&facts.generics, facts.crates.as_deref(), owner)?.count();
    crate::sema::header_attributes::reserve_source_contracts(
        facts,
        count,
        count.saturating_mul(size_of::<Clause>()),
    )
    .map_err(|_| "future formation source input budget exhausted")?;
    Ok(
        declaration_inputs::declared(&facts.generics, facts.crates.as_deref(), owner)?
            .map(|input| input.value)
            .collect(),
    )
}
