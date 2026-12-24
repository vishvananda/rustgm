use super::super::generics::substitute::DeferredProjection;
use super::{
    Application, Argument, Assumptions, Checker, Conditions, Evidence, Failure, Goal, List,
    Outcome, Predicate, Relation, Result, Shape, Site, Term, Terms, TraitProof, TypeId, cap_holds,
    projections, regions, substitute_type,
};
use crate::names::types::store::ObjectBound;

use crate::names::types::declarations::traits::ProofContext;

impl Goal {
    pub(in crate::names::types) fn object_input(
        types: &super::Types,
        bound: ObjectBound,
        subject: Term,
    ) -> Option<Self> {
        let ObjectBound::Principal(definition, inputs) = bound else {
            return None;
        };
        if inputs.binders != 0 {
            return None;
        }
        Some(Self {
            definition,
            assumption_only: false,
            origin: None,
            subject,
            lifetimes: inputs.lifetimes,
            arguments: types.arguments.get(inputs.arguments).to_vec(),
        })
    }
}

impl TraitProof {
    pub(super) fn infer_pointee_unsize(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: &Goal,
    ) -> Result<Option<Outcome>> {
        if let Some(outcome) = self.infer_array_unsize(checker, source, terms, goal)? {
            return Ok(Some(outcome));
        }
        let [Argument::Type(target)] = goal.arguments.as_slice() else {
            return Ok(None);
        };
        if goal.lifetimes != List::EMPTY
            || !matches!(
                terms.shape(&checker.typed.types, terms.find_root(goal.subject)),
                Some(Shape::Aggregate(..))
            )
        {
            return Ok(None);
        }
        let Some(target) = terms
            .finish_known(&mut checker.typed.types, *target)
            .map_err(|failure| checker.error(source, failure.message()))?
        else {
            return Ok(None);
        };
        let checkpoint = terms.checkpoint();
        let equalities = self.equalities.len();
        let result = (|| {
            if !self.infer_unsized_tail(
                checker,
                source,
                terms,
                assumptions,
                goal.subject,
                target,
            )? {
                return Ok(None);
            }
            let Some(application) = goal
                .resolve(&mut checker.typed.types, terms)
                .map_err(|failure| checker.error(source, failure.message()))?
            else {
                return Ok(None);
            };
            self.prove_pointee_unsize(checker, source, terms, assumptions, application)
                .map(Some)
        })();
        let proven = matches!(result, Ok(Some(Outcome::Proven(_))));
        if !proven {
            self.equalities.truncate(equalities);
        }
        terms.resolve_checkpoint(checkpoint, proven);
        result
    }

    fn infer_unsized_tail(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        mut from: Term,
        mut to: TypeId,
    ) -> Result<bool> {
        for _ in 0..128 {
            let types = &checker.typed.types;
            from = terms.find_root(from);
            if from.concrete().is_some() {
                return Ok(false);
            }
            match (terms.shape(types, from), types.get(to)) {
                (
                    Some(Shape::Array(element, _) | Shape::DependentArray(element, _)),
                    Shape::Slice(wanted),
                ) => {
                    // Nested array tails get the same element context as
                    // a direct array. The enclosing proof still checks
                    // every prefix before committing these bindings.
                    return Ok(matches!(
                        self.relate_unsize_elements(
                            checker,
                            source,
                            terms,
                            element,
                            wanted.into()
                        )?,
                        Outcome::Proven(_)
                    ));
                }
                (Some(Shape::Aggregate(..)), Shape::Object(_, bounds)) => {
                    return self.infer_object_arguments(
                        (checker, source, terms),
                        assumptions,
                        from,
                        to,
                        bounds,
                    );
                }
                (
                    Some(Shape::Aggregate(owner, nominal, lifetimes, arguments)),
                    Shape::Aggregate(target_owner, target, target_regions, target_arguments),
                ) if nominal == target => {
                    let Some(tail) = checker.typed.aggregates.struct_tail(nominal) else {
                        return Ok(false);
                    };
                    let arguments = terms.item_arguments(types, from, arguments).to_vec();
                    let lifetimes = types.region_lists.get(lifetimes).to_vec();
                    let target_arguments = types.arguments.get(target_arguments).to_vec();
                    let target_regions = types.region_lists.get(target_regions).to_vec();
                    let template = checker.typed.aggregates.fields[tail as usize].ty;
                    from = substitute_type(
                        checker,
                        source,
                        terms,
                        template,
                        Some(owner),
                        &lifetimes,
                        &arguments,
                    )?;
                    // Preview only the selected field. The eventual concrete
                    // proof is responsible for completing storage layouts.
                    to = substitute_type(
                        checker,
                        source,
                        terms,
                        template,
                        Some(target_owner),
                        &target_regions,
                        &target_arguments,
                    )?
                    .resolved_type()?;
                }
                _ => return Ok(false),
            }
        }
        Ok(false)
    }

    fn infer_object_arguments(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        from: Term,
        to: TypeId,
        bounds: List,
    ) -> Result<bool> {
        let mut projections = Vec::new();
        let types = &mut checker.typed.types;
        for index in 0..types.object_bound_list(bounds).len() {
            if let ObjectBound::Equality(member, inputs, result) =
                types.object_bound_list(bounds)[index]
                && inputs.binders == 0
            {
                projections.push(DeferredProjection {
                    member,
                    original: types.intern(Shape::Projection(
                        member,
                        to,
                        inputs.lifetimes,
                        inputs.arguments,
                    )),
                    depth: 0,
                    subject: from,
                    regions: inputs.lifetimes,
                    arguments: types.arguments.get(inputs.arguments).to_vec(),
                    result: result.into(),
                    family: None,
                });
            }
        }
        if projections.is_empty() {
            // The trait argument of dyn Read<T> can determine an open
            // parameter of its implementor without any associated items.
            let Some(goal) = types
                .object_bound_list(bounds)
                .iter()
                .find_map(|&bound| Goal::object_input(types, bound, from))
            else {
                return Ok(false);
            };
            return Ok(matches!(
                self.select(checker, source, terms, assumptions, &goal)?,
                Outcome::Proven(_)
            ));
        }
        // Infer through the selected members before validating the concrete
        // unsize and publishing its layout and lifetime requirements. Use a
        // fresh solver so previewing headers preserves this proof's witnesses.
        projections::LocalProjections::preview_projection_shapes(
            (&mut Self::default(), false),
            checker,
            (source, 0),
            terms,
            Some(assumptions),
            projections,
        )
    }

    fn infer_array_unsize(
        &mut self,
        checker: &Checker<'_>,
        source: Site,
        terms: &mut Terms,
        goal: &Goal,
    ) -> Result<Option<Outcome>> {
        let [Argument::Type(target)] = goal.arguments.as_slice() else {
            return Ok(None);
        };
        if goal.lifetimes != List::EMPTY {
            return Ok(None);
        }
        let types = &checker.typed.types;
        let (subject, target) = (terms.root(goal.subject), terms.root(*target));
        let Some(Shape::Array(element, _) | Shape::DependentArray(element, _)) =
            terms.shape(types, subject)
        else {
            return Ok(None);
        };
        let Some(Shape::Slice(wanted)) = terms.shape(types, target) else {
            return Ok(None);
        };
        // The slice fixes the element type even before the array has a
        // complete type. Leave other pointee conversions to normal lookup.
        let checkpoint = terms.checkpoint();
        let outcome = self.relate_unsize_elements(checker, source, terms, element, wanted);
        terms.resolve_checkpoint(checkpoint, matches!(outcome, Ok(Outcome::Proven(_))));
        outcome.map(Some)
    }

    fn relate_unsize_elements(
        &mut self,
        checker: &Checker<'_>,
        source: Site,
        terms: &mut Terms,
        left: Term,
        right: Term,
    ) -> Result<Outcome> {
        match terms.relate(
            &checker.typed.types,
            left,
            right,
            Relation::TraitEqual,
            true,
        ) {
            Ok(()) => {
                self.equalities.extend(terms.region_pairs.iter().copied());
                Ok(Outcome::Proven(Evidence::Builtin))
            }
            Err(Failure::Budget) => Err(checker.error(source, Failure::Budget.message())),
            Err(_) => Ok(Outcome::Missing),
        }
    }

    pub(super) fn prove_pointee_unsize(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        application: Application,
    ) -> Result<Outcome> {
        let types = &checker.typed.types;
        let [Argument::Type(target)] = types.arguments.get(application.arguments) else {
            return Ok(Outcome::Missing);
        };
        let from = application.subject;
        let to = target.resolved_type()?;
        let proven = Outcome::Proven(Evidence::Builtin);
        match (types.get(from), types.get(to)) {
            (Shape::Array(left, _) | Shape::DependentArray(left, _), Shape::Slice(right)) => {
                self.relate_unsize_elements(checker, source, terms, left.into(), right.into())
            }
            (Shape::Object(previous, available), Shape::Object(lifetime, required)) => {
                let available = types.object_bound_list(available);
                let supplied = types.object_bound_list(required).iter().all(|&need| {
                    available.contains(&need)
                        || match need {
                            ObjectBound::Principal(def, args) => {
                                available.contains(&ObjectBound::Supertrait(def, args))
                            }
                            ObjectBound::Marker(def) => {
                                available.contains(&ObjectBound::InheritedMarker(def))
                            }
                            ObjectBound::Supertrait(..) | ObjectBound::SelfOutlives(_) => true,
                            _ => false,
                        }
                });
                if !supplied {
                    return Ok(Outcome::Missing);
                }
                self.requirements
                    .push(Predicate::Region(previous, lifetime));
                Ok(proven)
            }
            (_, Shape::Object(lifetime, bounds)) => {
                checker.prepare_storage_use(from)?;
                if !cap_holds(
                    &checker.typed.types,
                    assumptions,
                    from,
                    regions::Capability::Sized,
                ) {
                    return Ok(Outcome::Missing);
                }
                let mut substitute = regions::substitute::Substituter::default();
                for index in 0..checker.typed.types.object_bound_list(bounds).len() {
                    let bound = checker.typed.types.object_bound_list(bounds)[index];
                    if let Some(clause) = checker.typed.types.object_clause(from, bound) {
                        let condition = if clause.regions == 0 {
                            self.check_opened_condition(
                                checker,
                                source,
                                terms,
                                assumptions,
                                clause.predicate,
                            )
                        } else {
                            self.check_applied_quantified(
                                checker,
                                source,
                                terms,
                                assumptions,
                                clause,
                                &mut substitute,
                            )
                        };
                        match condition? {
                            Conditions::Complete => {}
                            Conditions::Pending => return Ok(Outcome::Deferred),
                            _ => return Ok(Outcome::Missing),
                        }
                    }
                }
                self.requirements.push(Predicate::Type(from, lifetime));
                Ok(proven)
            }
            (Shape::Aggregate(_, left, ..), Shape::Aggregate(_, right, ..))
                if left == right && from != to =>
            {
                self.prove_tail_unsize(checker, source, terms, assumptions, (from, to), application)
            }
            _ => Ok(Outcome::Missing),
        }
    }

    fn prove_tail_unsize(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        (from, to): (TypeId, TypeId),
        application: Application,
    ) -> Result<Outcome> {
        let Shape::Aggregate(_, nominal, ..) = checker.typed.types.get(from) else {
            unreachable!()
        };
        let Some(tail) = checker.typed.aggregates.struct_tail(nominal) else {
            return Ok(Outcome::Missing);
        };
        checker.prepare_application(from)?;
        checker.prepare_application(to)?;
        let aggregates = &checker.typed.aggregates;
        let mut fields = aggregates.variants(nominal)[0].fields.clone();
        // A prefix field can carry separately inferred lifetimes. Relate
        // its complete type and retain the resulting lifetime equations.
        for field in fields.by_ref().take_while(|&field| field != tail) {
            let left = aggregates.field_type(from, field);
            let right = aggregates.field_type(to, field);
            if left != right
                && !matches!(
                    self.relate_unsize_elements(checker, source, terms, left.into(), right.into())?,
                    Outcome::Proven(_)
                )
            {
                return Ok(Outcome::Missing);
            }
        }
        let from = aggregates.field_type(from, tail);
        let to = aggregates.field_type(to, tail);
        let arguments = checker
            .typed
            .types
            .arguments
            .intern(&[Argument::Type(to.into())]);
        let goal = Goal::from_application(
            &checker.typed.types,
            Application {
                subject: from,
                arguments,
                ..application
            },
        );
        self.select(checker, source, terms, assumptions, &goal)
    }
}
