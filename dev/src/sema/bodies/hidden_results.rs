//! Hidden result inference belongs exclusively to the defining body.
#[cfg(test)]
#[path = "../../../tests/invariants/representation_publication.rs"]
mod tests;
use super::{Checker, Error, NodeId, TermId};
use crate::types::{
    infer::{Instantiation, Solved},
    parameters::{clauses::Clause, predicates::Bound},
};

/// Inferred representations remain private until every defining-body requirement completes.
#[derive(Default)]
pub(super) struct HiddenResults {
    values: Vec<Hidden>,
    result: Option<(super::DefId, super::TypeId)>,
}
struct Hidden {
    id: crate::types::opaque::OpaqueId,
    source: super::NodeKey,
    inferred: super::TypeId,
    free_regions: Vec<crate::types::RegionId>,
    closed: Option<super::TypeId>,
}

impl Checker<'_> {
    /// Apply a declared item equality before the nested yield terms default.
    /// The ordinary opaque result proof still selects and proves the bound.
    pub(super) fn expected_generator_item(
        &mut self,
        node: NodeId,
        expected: Option<TermId>,
    ) -> Result<
        Option<(
            crate::sema::compiler_items::for_roles::GeneratorOutput,
            super::TypeId,
        )>,
        Error,
    > {
        use crate::{sema::compiler_items::for_roles, types::Kind};
        let Some(expected) = expected.filter(|_| !self.state.opaque_terms.is_empty()) else {
            return Ok(None);
        };
        let root = self
            .state
            .infer
            .root(expected)
            .map_err(|e| self.error(node, e))?;
        let mut context = None;
        for index in 0..self.state.opaque_terms.len() {
            let (id, term) = self.state.opaque_terms[index];
            if self
                .state
                .infer
                .root(term)
                .map_err(|e| self.error(node, e))?
                != root
            {
                continue;
            }
            let bounds = self.facts.opaques.declarations[&id].bounds.clone();
            for clause in bounds {
                let Clause::Predicate(predicate) = self.defining_opaque_clause(node, id, clause)?
                else {
                    continue;
                };
                let (Some(Kind::Projection(member)), Bound::ProjectionEqual(result)) =
                    (self.facts.types.kind(predicate.ty), predicate.bound)
                else {
                    continue;
                };
                if !matches!(self.facts.types.kind(member.subject), Some(Kind::Opaque(owner, _)) if owner == id)
                {
                    continue;
                }
                let iterator = if let Some((iterator, _)) = context {
                    iterator
                } else {
                    for_roles::generator_output(self.report, self.facts, self.key(node).into())?
                };
                if member.item.0 != iterator.item.0 {
                    continue;
                }
                let item = self.alias_type(node, result)?;
                if context.is_some_and(|(_, previous)| previous != item) {
                    return Ok(None);
                }
                context = Some((iterator, item));
            }
        }
        Ok(context)
    }

    pub(super) fn prepare_function_result(
        &mut self,
        function: &crate::sema::model::Function,
        result: super::TypeId,
    ) -> Result<(), Error> {
        let output = self.facts.async_body_output(self.report, function)?;
        self.state.result = output.unwrap_or(result);
        let future = if output.is_some() {
            let Some(crate::types::Kind::Opaque(id, _)) = self.facts.types.kind(result) else {
                return Err(self.error(
                    self.state.body.node,
                    "async body has no opaque future identity",
                ));
            };
            Some(id)
        } else {
            None
        };
        self.prepare_opaque_results(self.state.body.node, future)
    }

    fn prepare_opaque_results(
        &mut self,
        node: NodeId,
        future: Option<crate::types::opaque::OpaqueId>,
    ) -> Result<(), Error> {
        self.state.opaque_terms.clear();
        self.state.opaque_callables = None;
        self.state.result_term = None;
        let ids = self
            .state
            .environment_owner
            .and_then(|owner| self.facts.opaques.owners.get(&owner));
        let Some(ids) = ids else {
            return Ok(());
        };
        let ids = if let Some(future) = future {
            let Some((actual, declared)) = ids.split_last() else {
                return Err(self.error(node, "missing async defining opaque identities"));
            };
            if *actual != future {
                return Err(self.error(node, "async future is not its final declared result"));
            }
            declared
        } else {
            ids.as_slice()
        };
        if ids.is_empty() {
            return Ok(());
        }
        let mut substitution =
            Instantiation::opaque_results(&mut self.state.infer, &self.facts.types, ids)
                .map_err(|e| self.error(node, e))?;
        let result = self
            .state
            .infer
            .instantiate_with(&mut self.facts.types, self.state.result, &mut substitution)
            .map_err(|e| self.error(node, e))?;
        self.state.opaque_terms.extend(substitution.opaque_terms());
        self.state.opaque_terms.sort_unstable_by_key(|(id, _)| id.0);
        for index in 0..self.state.opaque_terms.len() {
            let (id, term) = self.state.opaque_terms[index];
            let application = self.defining_opaque_application(node, id)?;
            let application = self.alias_type(node, application)?;
            self.state
                .infer
                .define_opaque(&self.facts.types, application, term)
                .map_err(|e| self.error(node, e))?;
            // Callable result bounds provide input context before nested closure
            // bodies finish. They are hints, not early proof obligations: the
            // hidden representation must still prove every bound after inference.
            let bounds = self.facts.opaques.declarations[&id].bounds.clone();
            for clause in bounds {
                let clause = self.defining_opaque_clause(node, id, clause)?;
                self.declared_closure_signature(node, id, term, clause)?;
            }
        }
        self.state.result_term = Some(result);
        Ok(())
    }

    /// Only unresolved representations need the declared output as context.
    /// Complete representations already prove their bounds after inference.
    pub(super) fn infer_associated_outputs(&mut self, node: NodeId) -> Result<(), Error> {
        let mut substitution = None;
        for index in 0..self.state.opaque_terms.len() {
            let (id, term) = self.state.opaque_terms[index];
            if self
                .state
                .infer
                .inputs_fixed(&self.facts.types, term)
                .map_err(|e| self.error(node, e))?
            {
                continue;
            }
            if substitution.is_none() {
                substitution = Some(
                    Instantiation::reuse_opaque_results(
                        &mut self.state.infer,
                        &self.facts.types,
                        &self.state.opaque_terms,
                    )
                    .map_err(|e| self.error(node, e))?,
                );
            }
            let substitution = substitution
                .as_mut()
                .ok_or_else(|| self.error(node, "missing defining opaque inference terms"))?;
            let bounds = self.facts.opaques.declarations[&id].bounds.clone();
            for clause in bounds {
                let clause = self.defining_opaque_clause(node, id, clause)?;
                self.infer_opaque_associated_result(node, id, clause, substitution)?;
            }
        }
        Ok(())
    }

    fn infer_opaque_associated_result(
        &mut self,
        node: NodeId,
        id: crate::types::opaque::OpaqueId,
        clause: Clause,
        substitution: &mut Instantiation,
    ) -> Result<(), Error> {
        use crate::types::Kind;

        let Clause::Predicate(value) = clause else {
            return Ok(());
        };
        let Some(Kind::Projection(projection)) = self.facts.types.kind(value.ty) else {
            return Ok(());
        };
        if !matches!(value.bound, Bound::ProjectionEqual(_))
            || !matches!(self.facts.types.kind(projection.subject), Some(Kind::Opaque(owner, _)) if owner == id)
            || self.facts.associated.callable_output() == Some(super::DefId(projection.item.0))
        {
            return Ok(());
        }
        let value = self.alias_predicate(node, value)?;
        let predicate = self
            .state
            .infer
            .instantiate_predicate(&mut self.facts.types, value, substitution)
            .map_err(|e| self.error(node, e))?;
        self.defer_bound_inputs(node, &predicate)
    }

    pub(super) fn result_term(&mut self, node: NodeId) -> Result<TermId, Error> {
        if let Some(term) = self.state.result_term {
            Ok(term)
        } else {
            self.known(node, self.state.result)
        }
    }

    pub(super) fn check_opaque_results(&mut self, solved: &Solved) -> Result<HiddenResults, Error> {
        let mut results = HiddenResults::default();
        if self.state.opaque_terms.is_empty() {
            return Ok(results);
        }
        let mut closing = self.hidden_region_closure(solved)?;
        for index in 0..self.state.opaque_terms.len() {
            let (id, term) = self.state.opaque_terms[index];
            let hidden = solved.types[term.0 as usize];
            let declaration = self.facts.opaques.declarations.get(&id).ok_or_else(|| {
                self.error(self.state.body.node, "missing opaque result declaration")
            })?;
            let source = declaration
                .source()
                .map_err(|e| self.error(self.state.body.node, e))?;
            let bounds = declaration.bounds.clone();
            let node = if self.facts.is_named_opaque(id) {
                self.state.body.node
            } else {
                source.node
            };
            let application = self.defining_opaque_application(node, id)?;
            let application = if self.facts.is_named_opaque(id) {
                self.alias_type(node, application)?
            } else {
                application
            };
            let mut substitution = crate::types::substitute::Bound::defining_results(
                &self.facts.types,
                crate::support::hash::HashMap::from_iter([(application, hidden)]),
            )
            .map_err(|e| self.error(node, e))?;
            self.prove_bound(node, hidden, Bound::Sized)?;
            let mut checked = super::bounds::Requirements::default();
            for clause in bounds {
                let clause = self.defining_opaque_clause(node, id, clause)?;
                let clause = substitution
                    .clause(&mut self.facts.types, clause)
                    .map_err(|e| self.error(node, e))?;
                match clause {
                    Clause::UnstableFeature(_) => {
                        self.defer_canonical_requirement(node, clause)?;
                    }
                    Clause::Predicate(value) => {
                        self.prove_bound(node, value.ty, value.bound)?;
                    }
                    Clause::ForAll(_) => {
                        self.prove_quantified_requirement(node, clause, &mut checked)?;
                    }
                }
            }
            checked.finish(self)?;
            let hidden = self.opaque_closure_arguments(node, application, hidden)?;
            let inferred = hidden;
            let mut uses = crate::types::bound_uses::Uses::including_free();
            uses.collect(&self.facts.types, hidden)
                .map_err(|e| self.error(node, e))?;
            let mut free_regions: Vec<_> = uses.free_regions().collect();
            free_regions.sort_unstable_by_key(|r| r.0);
            let hidden = if free_regions.is_empty() {
                Some(
                    closing
                        .apply(&mut self.facts.types, hidden)
                        .map_err(|e| self.error(node, e))?,
                )
            } else {
                None
            };
            results.values.push(Hidden {
                id,
                source,
                inferred,
                free_regions,
                closed: hidden,
            });
        }
        if let Some(term) = self.state.result_term {
            let owner = self.state.environment_owner.ok_or_else(|| {
                self.error(self.state.body.node, "opaque body has no defining owner")
            })?;
            results.result = Some((owner, solved.types[term.0 as usize]));
        }
        Ok(results)
    }

    pub(super) fn publish_hidden_results(&mut self, results: HiddenResults) -> Result<(), Error> {
        for mut value in results.values {
            let owner = self.state.environment_owner.ok_or_else(|| {
                self.error(value.source.node, "opaque result lost its defining body")
            })?;
            if self.facts.is_named_opaque(value.id) {
                if let Some(hidden) = value.closed {
                    let hidden = self
                        .facts
                        .close_named_hidden(self.report, owner, value.id, hidden)
                        .map_err(|e| self.error(value.source.node, e))?;
                    self.facts
                        .compare_named_hidden(value.id, hidden)
                        .map_err(|e| self.error(value.source.node, e))?;
                    value.closed = Some(hidden);
                    value.inferred = hidden;
                } else {
                    self.facts
                        .stage_named_hidden(self.report, owner, value.id)
                        .map_err(|e| self.error(value.source.node, e))?;
                }
            }
            let declaration = self
                .facts
                .opaques
                .declarations
                .get_mut(&value.id)
                .ok_or_else(|| {
                    super::Declarations::error(
                        self.report,
                        value.source,
                        "missing opaque declaration",
                    )
                })?;
            if let Some(hidden) = value.closed {
                declaration
                    .check_hidden_captures(&self.facts.types, hidden)
                    .map_err(|e| super::Declarations::error(self.report, value.source, e))?;
            }
            declaration.inferred = Some(value.inferred);
            declaration.free_regions = value.free_regions;
            declaration.hidden = value.closed;
            if value.closed.is_some() {
                self.facts
                    .wake_opaque_applications(value.id)
                    .map_err(|e| super::Declarations::error(self.report, value.source, e))?;
            }
        }
        if let Some((owner, result)) = results.result {
            self.facts.opaques.body_results.insert(owner, result);
        }
        Ok(())
    }

    fn defining_opaque_application(
        &self,
        node: NodeId,
        id: crate::types::opaque::OpaqueId,
    ) -> Result<super::TypeId, Error> {
        let declaration = self
            .facts
            .opaques
            .declarations
            .get(&id)
            .ok_or_else(|| self.error(node, "missing defining opaque application"))?;
        let actual = self
            .state
            .environment_owner
            .map(|owner| self.facts.require_named_application(owner, id))
            .transpose()
            .map_err(|e| self.error(node, e))?
            .flatten();
        if self.facts.is_named_opaque(id) && actual.is_none() {
            return Err(self.error(node, "named opaque is not authorized in this defining body"));
        }
        let application = actual.unwrap_or(declaration.application);
        if !matches!(self.facts.types.kind(application),Some(crate::types::Kind::Opaque(actual,_)) if actual==id)
        {
            return Err(self.error(
                node,
                "defining opaque application changed its canonical identity",
            ));
        }
        Ok(application)
    }
    fn defining_opaque_clause(
        &mut self,
        node: NodeId,
        id: crate::types::opaque::OpaqueId,
        clause: Clause,
    ) -> Result<Clause, Error> {
        let Some(owner) = self.state.environment_owner else {
            return Ok(clause);
        };
        let Some(mut opening) = self
            .facts
            .named_opaque_opening(self.report, owner, id)
            .map_err(|e| self.error(node, e))?
        else {
            return Ok(clause);
        };
        let clause = opening
            .clause_charged(&mut self.facts.types, clause, &|steps, bytes| {
                self.report.package.pay_named_opaque(steps, bytes)
            })
            .map_err(|e| self.error(node, e))?;
        self.alias_clause(node, clause)
    }

    fn opaque_closure_arguments(
        &mut self,
        node: NodeId,
        application: super::TypeId,
        hidden: super::TypeId,
    ) -> Result<super::TypeId, Error> {
        use crate::types::{Kind, bound_uses::Uses, substitute::Bound};
        if self.facts.types.contains_callables(hidden) != Some(true) {
            return Ok(hidden);
        }
        let Some(Kind::Opaque(id, captures)) = self.facts.types.kind(application) else {
            return Err(self.error(node, "missing closure result capture declaration"));
        };
        if self.facts.is_named_opaque(id) {
            return Ok(hidden);
        }
        let mut members = Uses::opaque_members();
        members
            .collect(&self.facts.types, hidden)
            .map_err(|e| self.error(node, e))?;
        let mut mask = Bound::opaque_arguments(
            &self.facts.types,
            captures,
            self.state.call_types.universal_aliases(),
            members.free_regions().collect(),
        )
        .map_err(|e| self.error(node, e))?;
        let hidden = mask
            .apply(&mut self.facts.types, hidden)
            .map_err(|e| self.error(node, e))?;
        self.facts.body_work.canonical_steps += members.steps + mask.steps;
        Ok(hidden)
    }

    fn hidden_region_closure(
        &self,
        solved: &Solved,
    ) -> Result<crate::types::substitute::Bound, Error> {
        let error = |message| self.error(self.state.body.node, message);
        let mut equations = crate::types::substitute::RegionEquations::default();
        equations
            .extend(solved.region_equalities.iter().copied())
            .map_err(error)?;
        let mut closing = crate::types::substitute::Bound::close_projection_regions(
            1,
            0,
            crate::support::hash::HashMap::default(),
        )
        .map_err(error)?;
        closing
            .exchange_projection_equations(&mut equations)
            .map_err(error)?;
        Ok(closing)
    }
}
