use super::super::comparison::{
    ComparisonForward, comparison_application, equality_application, forwarded_comparison,
};
use super::{
    Application, Argument, Assumptions, Checker, Class, ConstArgument, Evidence, Failure, Goal,
    Outcome, Primitive, Relation, Result, Shape, Site, Term, Terms, TraitProof, store,
};
use crate::literal::number::IntType;
use crate::names::external::ComparisonTrait;

use crate::names::types::declarations::traits::ProofContext;

impl TraitProof {
    fn prove_product_equality(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        goal: Application,
    ) -> Result<Option<Outcome>> {
        let Some((kind, rhs)) = comparison_application(checker, goal) else {
            return Ok(None);
        };
        if !equality_application(kind, goal.subject, rhs) {
            return Ok(None);
        }
        let types = &mut checker.typed.types;
        let arguments = match types.get(goal.subject) {
            Shape::Tuple(fields) if types.lists.get(fields).len() <= 12 => {
                let premise = Goal::from_application(types, goal);
                let elements = (&premise, goal.subject.into(), fields);
                return self
                    .prove_tuple_elements(checker, source, terms, assumptions, elements)
                    .map(Some);
            }
            Shape::Aggregate(definition, _, _, arguments)
                if checker.derived_equality(kind, goal.subject, rhs).is_some()
                    || checker.library_equality_product(definition) =>
            {
                arguments
            }
            _ => return Ok(None),
        };
        // The derive's declaration validates its fields. Selecting that
        // implementation only needs the bounds on the applied type arguments.
        let inputs: Vec<_> = checker
            .typed
            .types
            .arguments
            .get(arguments)
            .iter()
            .filter_map(|argument| match argument {
                Argument::Type(ty) => ty.concrete(),
                Argument::Const(_) => None,
            })
            .collect();
        let inputs = checker.typed.types.lists.intern(&inputs);
        let premise = Goal::from_application(&checker.typed.types, goal);
        let elements = (&premise, goal.subject.into(), inputs);
        self.prove_tuple_elements(checker, source, terms, assumptions, elements)
            .map(Some)
    }

    pub(super) fn prove_scalar_comparison(
        checker: &Checker<'_>,
        terms: &mut Terms,
        goal: &Goal,
        key: Option<Application>,
    ) -> Option<Outcome> {
        if let Some(key) = key {
            let (_, rhs) = comparison_application(checker, key)?;
            return checker
                .builtin_comparison_scalar(key.definition, key.subject, rhs)
                .then_some(Outcome::Proven(Evidence::Builtin));
        }
        checker
            .graph
            .comparison
            .as_ref()?
            .trait_kind(goal.definition)?;
        let [Argument::Type(rhs)] = goal.arguments.as_slice() else {
            return None;
        };
        let left = terms.root(goal.subject);
        let right = terms.root(*rhs);
        for (variable, concrete) in [(right, left), (left, right)] {
            let Some(class) = terms.variable_class(variable) else {
                continue;
            };
            let Some(concrete) = concrete.concrete() else {
                continue;
            };
            if !checker.builtin_comparison_scalar(goal.definition, concrete, Some(concrete)) {
                continue;
            }
            // An unconstrained RHS may select a source implementation.
            // A numeric literal already excludes local RHS types.
            if class == Class::Any
                && variable == right
                && checker.has_comparison_source_candidates(goal.definition, concrete)
            {
                return Some(Outcome::Deferred);
            }
            if class != Class::Any || variable == right {
                let types = &checker.typed.types;
                if terms
                    .relate(types, variable, concrete.into(), Relation::Equal, true)
                    .is_ok()
                {
                    return Some(Outcome::Proven(Evidence::Builtin));
                }
            }
        }
        None
    }

    pub(super) fn prove_comparison(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        assumptions: &Assumptions,
        (goal, key): (&Goal, Option<Application>),
    ) -> Result<Option<Outcome>> {
        if let Some(key) = key
            && let Some(outcome) =
                self.prove_product_equality(checker, source, terms, assumptions, key)?
        {
            return Ok(Some(outcome));
        }
        let Some(kind) = checker
            .graph
            .comparison
            .as_ref()
            .and_then(|header| header.trait_kind(goal.definition))
        else {
            return Ok(None);
        };
        let rhs = match goal.arguments.as_slice() {
            [Argument::Type(rhs)] => Some(*rhs),
            [] => None,
            _ => return Ok(None),
        };
        let types = &checker.typed.types;
        let left = terms.shape(types, terms.find_root(goal.subject));
        let right = rhs.and_then(|rhs| terms.shape(types, terms.find_root(rhs)));
        let (Some(left), right) = (left, right) else {
            return Ok(None);
        };
        let match_length = sequence_length(left)
            .zip(right.and_then(sequence_length))
            .filter(|(left, right)| {
                matches!(left, ConstArgument::Infer(_)) || matches!(right, ConstArgument::Infer(_))
            });
        if let Some((left_length, right_length)) = match_length {
            let checkpoint = terms.checkpoint();
            let equalities = self.equalities.len();
            let requirements = self.requirements.len();
            let result = if terms.unify_consts(left_length, right_length).is_ok() {
                let left = normalize_length(terms, left);
                let right = right.map(|right| normalize_length(terms, right));
                self.prove_forwarded_comparison(
                    (checker, source, terms),
                    assumptions,
                    goal,
                    kind,
                    (left, right),
                )
            } else {
                Ok(None)
            };
            let proven = matches!(result, Ok(Some(Outcome::Proven(_))));
            terms.resolve_checkpoint(checkpoint, proven);
            if !proven {
                self.equalities.truncate(equalities);
                self.requirements.truncate(requirements);
            }
            result
        } else {
            self.prove_forwarded_comparison(
                (checker, source, terms),
                assumptions,
                goal,
                kind,
                (left, right),
            )
        }
    }

    fn prove_forwarded_comparison(
        &mut self,
        (checker, source, terms): ProofContext<'_, '_>,
        assumptions: &Assumptions,
        goal: &Goal,
        kind: ComparisonTrait,
        (left, right): (Shape<Term>, Option<Shape<Term>>),
    ) -> Result<Option<Outcome>> {
        let types = &checker.typed.types;
        let Some((forward, subject, mut rhs)) = forwarded_comparison(kind, left, right, |ty| {
            terms.shape(types, terms.find_root(ty))
        }) else {
            return Ok(None);
        };
        if forward == ComparisonForward::Sequence
            && kind == ComparisonTrait::PartialOrd
            && let Some(right) = rhs
        {
            match terms.relate(types, subject, right, Relation::TraitEqual, true) {
                Ok(()) => {
                    self.equalities.extend_from_slice(&terms.region_pairs);
                    rhs = Some(subject);
                }
                Err(Failure::Budget) => {
                    return Err(checker.error(source, Failure::Budget.message()));
                }
                Err(_) => return Ok(None),
            }
        }
        let child = Goal {
            subject,
            arguments: rhs.into_iter().map(Argument::Type).collect(),
            ..*goal
        };
        self.select(checker, source, terms, assumptions, &child)
            .map(|outcome| {
                Some(match outcome {
                    Outcome::Proven(_) => Outcome::Proven(Evidence::Builtin),
                    other => other,
                })
            })
    }
}

fn sequence_length(shape: Shape<Term>) -> Option<ConstArgument> {
    match shape {
        Shape::DependentArray(_, parameter) => Some(ConstArgument::from_array_parameter(parameter)),
        Shape::Array(_, length) => Some(ConstArgument::scalar(
            Primitive::Integer(IntType::Usize).ty(),
            store::array_length(length).into(),
        )),
        _ => None,
    }
}

fn normalize_length(terms: &mut Terms, shape: Shape<Term>) -> Shape<Term> {
    let Shape::DependentArray(element, parameter) = shape else {
        return shape;
    };
    match terms.const_root(ConstArgument::from_array_parameter(parameter)) {
        ConstArgument::Parameter(def) => Shape::DependentArray(element, def),
        ConstArgument::Infer(index) => {
            Shape::DependentArray(element, ConstArgument::inference_parameter(index))
        }
        value => value
            .array()
            .map_or(shape, |length| Shape::Array(element, length)),
    }
}
