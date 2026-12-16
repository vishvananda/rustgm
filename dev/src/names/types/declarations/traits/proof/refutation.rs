use super::{
    Argument, CLONE, COPY, Checker, Class, ConstArgument, DefId, Region, Shape, Term, Terms,
};
use crate::names::types::terms::Checkpoint;

pub(super) fn covers_open_arguments(
    checker: &Checker<'_>,
    terms: &mut Terms,
    subject: Term,
    (owner, arguments): (DefId, &[Argument]),
    (checkpoint, equalities): (&Checkpoint, &[(Region, Region)]),
) -> bool {
    let types = &checker.typed.types;
    let mut sequence_element = None;
    let mut uses_formation = false;
    for (parameter, &argument) in checker.generics.range(owner).zip(arguments) {
        let Argument::Type(ty) = argument else {
            if matches!(argument, Argument::Const(ConstArgument::Infer(_))) {
                return false;
            }
            continue;
        };
        if ty.concrete().is_some() {
            continue;
        }
        let input = terms.find_root(ty);
        if matches!(
            terms.variable_class(input),
            Some(Class::Integer | Class::Float)
        ) {
            continue;
        }
        let element = *sequence_element.get_or_insert_with(|| {
            match terms.shape(types, terms.find_root(subject)) {
                Some(
                    Shape::Slice(element)
                    | Shape::Array(element, _)
                    | Shape::DependentArray(element, _),
                ) => Some(terms.find_root(element)),
                _ => None,
            }
        });
        // A well-formed sequence has a sized element even before the
        // element's type is resolved. It need not be Copy or Clone.
        if element != Some(input)
            || checker.generics.parameters[parameter].required & (COPY | CLONE) != 0
        {
            return false;
        }
        uses_formation = true;
    }
    // A negative probe may match an open header, but it cannot turn an
    // inference choice made by that probe into a fact about the caller.
    !uses_formation
        || terms.preserves_bindings(checkpoint)
            && equalities.iter().all(|(left, right)| left == right)
}
