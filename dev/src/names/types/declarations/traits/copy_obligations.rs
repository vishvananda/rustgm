use super::{
    Application, Assumptions, Checker, DefId, Goal, HashSet, Implementation, List, Missing,
    Outcome, Predicate, Result, Shape, Site, Terms, TraitProof, TypeId, regions, selection,
};
use crate::names::source_bindings::Role;
use crate::names::types::declarations::generics::{Argument, NominalApplications};

impl Checker<'_> {
    pub(in crate::names::types) fn copy_property_for_use(&mut self, ty: TypeId) -> Result<bool> {
        let types = &self.typed.types;
        let copy = types.is_copy(ty);
        if copy
            || !self.graph.has_source_sysroot()
            || !matches!(
                types.get(ty),
                Shape::Aggregate(..)
                    | Shape::Tuple(..)
                    | Shape::Array(..)
                    | Shape::DependentArray(..)
            )
        {
            return Ok(copy);
        }
        let Some(next) = self.source_copy_next else {
            return self.declared_copy(ty);
        };
        if ty.index() < next {
            return Ok(copy);
        }
        // Opening a capture's type can create a new application. Publish
        // the ordinary source proofs before using its Copy bit to decide
        // whether an access consumes the environment.
        self.prepare_applications()?;
        Ok(self.typed.types.is_copy(ty))
    }

    /// Declarations evaluate type-level constants, as in
    /// `Range<{ Date::MIN.to_julian_day() }>`, before the crate's Copy
    /// proofs are published. A struct with a declared Copy impl is already
    /// copied, not moved, by a read in those bodies.
    fn declared_copy(&mut self, ty: TypeId) -> Result<bool> {
        let Shape::Aggregate(_, nominal, ..) = self.typed.types.get(ty) else {
            return Ok(false);
        };
        let Some(copy) = self.graph.role(Role::Copy) else {
            return Ok(false);
        };
        if self.typed.aggregates.destructors.contains_key(&nominal) {
            return Ok(false);
        }
        let source = self.typed.aggregates.nominals[nominal as usize].source;
        self.has_copy_candidate(source, copy, ty)
    }

    pub(super) fn validate_source_copy_fields(
        &mut self,
        source: Site,
        implementation: Implementation,
        assumptions: &Assumptions,
        (solver, terms, regions): (&mut TraitProof, &mut Terms, &mut regions::Proof),
    ) -> Result<()> {
        let application = implementation.application;
        if self.graph.role(Role::Copy) != Some(application.definition)
            || self
                .graph
                .policy_flag(implementation.owner, crate::names::api_policy::NEGATIVE)
        {
            return Ok(());
        }
        let subject = application.subject;
        let Shape::Aggregate(_, nominal, ..) = self.typed.types.get(subject) else {
            return Ok(());
        };
        if self.typed.aggregates.destructors.contains_key(&nominal) {
            return Err(self.error(source, "a type cannot implement both Copy and Drop"));
        }
        let count = self.typed.aggregates.variants(nominal).len();
        for variant in 0..count {
            let fields = self.typed.aggregates.variants(nominal)[variant]
                .fields
                .clone();
            for field in fields {
                let field = self.typed.aggregates.field_type(subject, field);
                let goal = Application {
                    subject: field,
                    ..application
                };
                if !self.typed.types.is_copy(field)
                    && !solver.prove_type_requirement(
                        self,
                        source,
                        terms,
                        assumptions,
                        Predicate::Trait(goal),
                        regions,
                    )?
                {
                    return Err(self.error(source, "Copy requires every field to implement Copy"));
                }
            }
        }
        Ok(())
    }

    pub(in crate::names::types) fn publish_source_copy(&mut self) -> Result<()> {
        let Some(start) = self.source_copy_next else {
            return Ok(());
        };
        let end = self.typed.types.shapes.len();
        let copy = self
            .graph
            .role(Role::Copy)
            .ok_or(Missing("language item"))?;
        // Re-entrant type formation can request storage while proving Copy.
        self.source_copy_next = None;
        let result = self.prove_source_copy(copy, start..end);
        self.source_copy_next = Some(end);
        result
    }

    fn prove_source_copy(&mut self, copy: DefId, range: std::ops::Range<usize>) -> Result<()> {
        let mut scratch = None;
        for index in range {
            let ty = TypeId::new(index);
            let types = &self.typed.types;
            if let Shape::Aggregate(owner, nominal, ..) = types.get(ty)
                && !types.is_copy(ty)
                && types.sized(ty)
                && types.well_formed(ty)
                && !self.typed.aggregates.destructors.contains_key(&nominal)
                && !types.contains_projection(ty)
            {
                let source = self.typed.aggregates.nominals[nominal as usize].source;
                if !self.has_copy_candidate(source, copy, ty)? {
                    continue;
                }
                let (proof, terms, assumptions, predicates) = scratch.get_or_insert_with(|| {
                    (
                        TraitProof::default(),
                        Terms::default(),
                        Assumptions::default(),
                        Vec::new(),
                    )
                });
                assumptions.clear();
                let types = &self.typed.types;
                if (types.has_parameters(ty) || types.has_regions(ty))
                    && !self.owner_predicates(owner).is_empty()
                {
                    // A well-formed application already satisfies its own
                    // nominal bounds. Substitution keeps a bound such as
                    // R: Source<'data> tied to this application's lifetime.
                    predicates.clear();
                    predicates.extend(
                        self.nominal_requirements(source, ty, false)?
                            .into_iter()
                            .map(|predicate| (source, predicate)),
                    );
                    assumptions.extend_predicates(self, source, predicates)?;
                }
                terms.reset();
                let goal = Goal {
                    definition: copy,
                    assumption_only: false,
                    origin: None,
                    subject: ty.into(),
                    lifetimes: List::EMPTY,
                    arguments: Vec::new(),
                };
                let outcome = proof.prove(self, source, terms, assumptions, &goal, None)?;
                if matches!(outcome, Outcome::Proven(_))
                    && self.copy_requirements_are_formed(ty, proof, false)
                {
                    self.typed.types.retain_nominal_copy(ty);
                }
            } else if matches!(
                types.get(ty),
                Shape::Array(..) | Shape::DependentArray(..) | Shape::Tuple(_)
            ) {
                self.typed.types.refresh_properties(ty);
            }
        }
        Ok(())
    }

    pub(in crate::names::types) fn has_copy_candidate(
        &mut self,
        site: Site,
        copy: DefId,
        ty: TypeId,
    ) -> Result<bool> {
        self.demand_impls_for_subject(site, copy, ty)?;
        let head = selection::Head::of(&self.typed.types, ty);
        Ok(self.indexed_candidate(copy, head))
    }

    pub(in crate::names::types) fn copy_requirements_are_formed(
        &self,
        ty: TypeId,
        proof: &TraitProof,
        allow_outlives: bool,
    ) -> bool {
        let types = &self.typed.types;
        let Shape::Aggregate(_, _, _, arguments) = types.get(ty) else {
            unreachable!()
        };
        let mut nested = None;
        // Formation checked the receiver and its type arguments. A body
        // also has the lifetime facts for recursively selected Copy impls.
        (allow_outlives || proof.equalities.is_empty())
            && proof.requirements.iter().all(|&predicate| match predicate {
                Predicate::WellFormed(input) => {
                    input == ty
                        || types.well_formed(input)
                            && (types
                                .arguments
                                .get(arguments)
                                .contains(&Argument::Type(input.into()))
                                || allow_outlives
                                    && nested
                                        .get_or_insert_with(|| {
                                            let mut applications = NominalApplications::default();
                                            applications.start([ty]);
                                            std::iter::from_fn(|| applications.next(types))
                                                .filter_map(|(ty, depth)| {
                                                    (depth == 0).then_some(ty)
                                                })
                                                .collect::<HashSet<_>>()
                                        })
                                        .contains(&input))
                }
                Predicate::Type(ty, _) => {
                    allow_outlives || !types.has_regions(ty) && !types.has_parameters(ty)
                }
                Predicate::Region(..) => allow_outlives,
                _ => false,
            })
    }
}
