use super::{Argument, ConstArgument, Failure, Shape, Term, Terms, TypeId, Types};

// The probe compares one result type with one expectation. A larger
// comparison keeps the call's formal inputs.
const EXPECTED_RESULT_LIMIT: usize = 256;

impl Terms {
    /// Compare a call's formal result with the type expected of the call
    /// without binding anything, as rustc's expected-inputs probe does
    /// inside a snapshot. Each open variable of the result that meets a
    /// known type is reported once with that type. Lifetimes are ignored:
    /// the call's result still coerces to the expectation afterwards.
    /// Returns false when the shapes conflict or when the comparison would
    /// need unification of the expectation itself, so the call keeps its
    /// formal inputs.
    pub(in crate::names::types) fn expected_result_bindings(
        &mut self,
        types: &Types,
        (formal, expected): (Term, Term),
        bindings: &mut Vec<(Term, TypeId)>,
    ) -> bool {
        self.pairs.clear();
        self.pairs.push((formal, expected, 0));
        let mut remaining = EXPECTED_RESULT_LIMIT;
        while let Some((formal, expected, _)) = self.pairs.pop() {
            let Some(next) = remaining.checked_sub(1) else {
                return false;
            };
            remaining = next;
            let formal = self.find_root(formal);
            let expected = self.find_root(expected);
            if formal == expected {
                continue;
            }
            if let Some(class) = self.variable_class(formal) {
                let Some(ty) = expected.concrete() else {
                    return false;
                };
                if !Self::accepts(class, self.shape(types, expected)) {
                    return false;
                }
                match bindings.iter().find(|&&(variable, _)| variable == formal) {
                    Some(&(_, bound)) if bound != ty => return false,
                    Some(_) => {}
                    None => bindings.push((formal, ty)),
                }
                continue;
            }
            let Some(left) = self.shape(types, formal) else {
                return false;
            };
            let Some(right) = self.shape(types, expected) else {
                // An open expectation accepts this part of the result.
                if self.variable_class(expected).is_some() {
                    continue;
                }
                return false;
            };
            if !self.push_expected_children(types, (formal, left), (expected, right)) {
                return false;
            }
        }
        true
    }

    fn push_expected_children(
        &mut self,
        types: &Types,
        (formal, left): (Term, Shape<Term>),
        (expected, right): (Term, Shape<Term>),
    ) -> bool {
        match (left, right) {
            (Shape::Reference(a, _, x), Shape::Reference(b, _, y))
            | (Shape::Pointer(a, x), Shape::Pointer(b, y))
                if a == b =>
            {
                self.pairs.push((x, y, 0));
            }
            (Shape::Slice(x), Shape::Slice(y)) => self.pairs.push((x, y, 0)),
            (Shape::Array(x, a), Shape::Array(y, b)) if a == b => self.pairs.push((x, y, 0)),
            (Shape::DependentArray(x, n), Shape::Array(y, len)) => {
                let length = self.find_const(ConstArgument::from_array_parameter(n));
                if !matches!(length, ConstArgument::Infer(_)) && length.array() != Some(len) {
                    return false;
                }
                // The ordinary result coercion will settle the length.
                self.pairs.push((x, y, 0));
            }
            (Shape::Tuple(a), Shape::Tuple(b)) => {
                let count = self.list_len(types, formal, a);
                if count != self.list_len(types, expected, b) {
                    return false;
                }
                for index in 0..count {
                    let x = self.list_child(types, formal, a, index);
                    let y = self.list_child(types, expected, b, index);
                    self.pairs.push((x, y, 0));
                }
            }
            (Shape::Aggregate(a, _, _, x), Shape::Aggregate(b, _, _, y)) if a == b => {
                let count = self.item_arguments(types, formal, x).len();
                if count != self.item_arguments(types, expected, y).len() {
                    return false;
                }
                for index in 0..count {
                    let left = self.item_arguments(types, formal, x)[index];
                    let right = self.item_arguments(types, expected, y)[index];
                    match (left, right) {
                        (Argument::Type(left), Argument::Type(right)) => {
                            self.pairs.push((left, right, 0));
                        }
                        (Argument::Const(left), Argument::Const(right)) => {
                            let (left, right) = (self.find_const(left), self.find_const(right));
                            if left != right
                                && !matches!(left, ConstArgument::Infer(_))
                                && !matches!(right, ConstArgument::Infer(_))
                            {
                                return false;
                            }
                        }
                        _ => return false,
                    }
                }
            }
            (Shape::Primitive(a), Shape::Primitive(b)) => return a == b,
            // Two known objects with one bound list differ at most in their
            // lifetime bound.
            (Shape::Object(_, a), Shape::Object(_, b)) => {
                return a == b && formal.concrete().is_some() && expected.concrete().is_some();
            }
            _ => return false,
        }
        true
    }

    fn find_const(&self, mut value: ConstArgument) -> ConstArgument {
        while let ConstArgument::Infer(index) = value {
            let next = self.consts[index as usize];
            if next == value {
                break;
            }
            value = next;
        }
        value
    }

    /// Whether an open variable occurs in a term.
    pub(in crate::names::types) fn mentions(
        &mut self,
        types: &Types,
        variable: Term,
        term: Term,
    ) -> Result<bool, Failure> {
        match self.occurs(types, variable, term) {
            Ok(()) => Ok(false),
            Err(Failure::Occurs) => Ok(true),
            Err(failure) => Err(failure),
        }
    }
}
