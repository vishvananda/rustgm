use super::super::declarations::generics::Argument;
use super::super::store::{List, ObjectBound, Types};
use super::{Body, DefId, HashSet, Primitive, Result, Shape, Site, TypeId};

impl Body<'_, '_> {
    pub(super) fn finish_transmute_calls(&mut self) -> Result<()> {
        for index in 0..self.scratch.transmute_calls.len() {
            let (site, signature) = self.scratch.transmute_calls[index];
            let signature = self.finish_term(signature)?;
            let types = &self.checker.typed.types;
            let Shape::Function {
                parameters, result, ..
            } = types.get(signature)
            else {
                unreachable!();
            };
            let input = types.lists.get(parameters)[0];
            if (self.execution.const_function || self.associated_initializer())
                && matches!(types.get(input), Shape::Pointer(..))
                && matches!(types.get(result), Shape::Primitive(Primitive::Integer(_)))
                && let Some(attributes) = &mut self.checker.attributes
            {
                attributes.ptr_to_integer_transmute(self.checker.graph, site)?;
            }
            if !self.const_query && input != result {
                let normalized_input = self.normalize_required_type(site, input)?;
                let normalized_result = self.normalize_required_type(site, result)?;
                if !same_erased_type(
                    &self.checker.typed.types,
                    normalized_input,
                    normalized_result,
                ) {
                    self.checker
                        .transmute_uses
                        .get_or_insert_with(Box::default)
                        .record(site, normalized_input, normalized_result);
                }
            }
        }
        self.scratch.transmute_calls.clear();
        Ok(())
    }

    pub(super) fn require_reifiable(&self, def: DefId, site: Site) -> Result<()> {
        if self
            .checker
            .graph
            .source_intrinsic(def)
            .is_some_and(crate::names::source_bindings::SourceIntrinsic::direct)
            // The standalone pointer methods have an ordinary Rust ABI.
            // Their backing intrinsic itself remains direct-call only.
            && !self.checker.graph.pointer_add.is_some_and(|methods| {
                methods.iter().any(|entry| entry.method == def)
            })
        {
            return Err(self.checker.error(
                site,
                "source intrinsic cannot be coerced or cast to a function pointer",
            ));
        }
        if let Some(crate::names::types::instances::IntrinsicOp::X86(operation)) =
            self.checker.native_target_intrinsic(def)
            && operation.instruction().has_immediate()
        {
            return Err(self.checker.error(
                site,
                "x86 intrinsic with immediate operands requires a direct call",
            ));
        }
        Ok(())
    }
}

/// Structural equality modulo erased lifetimes and late-bound region binders.
/// Matches rustc's `erase_and_anonymize_regions` fast path for `transmute`:
/// generic types differing only in regions always have identical layout for
/// every instantiation, whereas differing type/const parameters still fall
/// through to concrete size validation.
fn same_erased_type(types: &Types, from: TypeId, to: TypeId) -> bool {
    if from == to {
        return true;
    }
    let mut seen = HashSet::default();
    let mut work = vec![(from, to)];
    while let Some((left, right)) = work.pop() {
        if left == right || !seen.insert((left, right)) {
            continue;
        }
        match (types.get(left), types.get(right)) {
            (Shape::Never, Shape::Never) => {}
            (Shape::Primitive(a), Shape::Primitive(b)) if a == b => {}
            (Shape::Foreign(a), Shape::Foreign(b)) if a == b => {}
            (Shape::Parameter(a, fa), Shape::Parameter(b, fb)) if a == b && fa == fb => {}
            (Shape::Tuple(a), Shape::Tuple(b)) => {
                if !push_type_lists(types, &mut work, a, b) {
                    return false;
                }
            }
            (Shape::Array(a, na), Shape::Array(b, nb)) if na == nb => work.push((a, b)),
            (Shape::DependentArray(a, pa), Shape::DependentArray(b, pb)) if pa == pb => {
                work.push((a, b));
            }
            (Shape::Slice(a), Shape::Slice(b)) => work.push((a, b)),
            (Shape::Pointer(ma, a), Shape::Pointer(mb, b))
            | (Shape::Reference(ma, _, a), Shape::Reference(mb, _, b))
                if ma == mb =>
            {
                work.push((a, b));
            }
            (Shape::Pattern(a, pa), Shape::Pattern(b, pb)) if pa == pb => work.push((a, b)),
            (
                Shape::Function {
                    parameters: pa,
                    result: ra,
                    unsafe_: ua,
                    abi: aa,
                    variadic: va,
                    ..
                },
                Shape::Function {
                    parameters: pb,
                    result: rb,
                    unsafe_: ub,
                    abi: ab,
                    variadic: vb,
                    ..
                },
            ) if ua == ub && aa == ab && va == vb => {
                work.push((ra, rb));
                if !push_type_lists(types, &mut work, pa, pb) {
                    return false;
                }
            }
            (Shape::Aggregate(da, na, _, aa), Shape::Aggregate(db, nb, _, ab))
                if da == db && na == nb =>
            {
                if !push_argument_lists(types, &mut work, aa, ab) {
                    return false;
                }
            }
            (Shape::Projection(ma, sa, _, aa), Shape::Projection(mb, sb, _, ab)) if ma == mb => {
                work.push((sa, sb));
                if !push_argument_lists(types, &mut work, aa, ab) {
                    return false;
                }
            }
            (Shape::Opaque(ia, fa, _, aa), Shape::Opaque(ib, fb, _, ab))
                if ia == ib && fa == fb =>
            {
                if !push_argument_lists(types, &mut work, aa, ab) {
                    return false;
                }
            }
            (Shape::Future(ia, _, aa), Shape::Future(ib, _, ab)) if ia == ib => {
                if !push_argument_lists(types, &mut work, aa, ab) {
                    return false;
                }
            }
            (Shape::Generator(da, ia, aa), Shape::Generator(db, ib, ab)) if da == db => {
                work.push((ia, ib));
                if !push_argument_lists(types, &mut work, aa, ab) {
                    return false;
                }
            }
            (Shape::Coroutine(da, aa), Shape::Coroutine(db, ab)) if da == db => {
                if !push_argument_lists(types, &mut work, aa, ab) {
                    return false;
                }
            }
            (Shape::Item(da, sa, aa, _), Shape::Item(db, sb, ab, _)) if da == db => {
                work.push((sa, sb));
                if !push_argument_lists(types, &mut work, aa, ab) {
                    return false;
                }
            }
            (Shape::Closure(ia, sa, aa, ea), Shape::Closure(ib, sb, ab, eb)) if ia == ib => {
                work.push((sa, sb));
                work.push((ea, eb));
                if !push_argument_lists(types, &mut work, aa, ab) {
                    return false;
                }
            }
            (Shape::Object(_, ba), Shape::Object(_, bb)) => {
                if !push_object_bounds(types, &mut work, ba, bb) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

fn push_type_lists(types: &Types, work: &mut Vec<(TypeId, TypeId)>, a: List, b: List) -> bool {
    let (a, b) = (types.lists.get(a), types.lists.get(b));
    if a.len() != b.len() {
        return false;
    }
    work.extend(a.iter().copied().zip(b.iter().copied()));
    true
}

fn push_argument_slice(work: &mut Vec<(TypeId, TypeId)>, a: &[Argument], b: &[Argument]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    for (&left, &right) in a.iter().zip(b) {
        match (left, right) {
            (Argument::Type(ta), Argument::Type(tb)) => {
                work.push((ta.canonical_type(), tb.canonical_type()));
            }
            (Argument::Const(ca), Argument::Const(cb)) if ca == cb => {}
            _ => return false,
        }
    }
    true
}

fn push_argument_lists(types: &Types, work: &mut Vec<(TypeId, TypeId)>, a: List, b: List) -> bool {
    if !push_argument_slice(work, types.arguments.get(a), types.arguments.get(b)) {
        return false;
    }
    let (_, fa) = types.arguments.family_arguments(a);
    let (_, fb) = types.arguments.family_arguments(b);
    push_argument_slice(work, types.arguments.get(fa), types.arguments.get(fb))
}

fn push_object_bounds(types: &Types, work: &mut Vec<(TypeId, TypeId)>, a: List, b: List) -> bool {
    let mut left = types
        .object_bound_list(a)
        .iter()
        .copied()
        .filter(|bound| !matches!(bound, ObjectBound::SelfOutlives(_)));
    let mut right = types
        .object_bound_list(b)
        .iter()
        .copied()
        .filter(|bound| !matches!(bound, ObjectBound::SelfOutlives(_)));
    loop {
        match (left.next(), right.next()) {
            (None, None) => return true,
            (Some(ObjectBound::Principal(da, ia)), Some(ObjectBound::Principal(db, ib)))
            | (Some(ObjectBound::Supertrait(da, ia)), Some(ObjectBound::Supertrait(db, ib)))
                if da == db =>
            {
                if !push_argument_lists(types, work, ia.arguments, ib.arguments) {
                    return false;
                }
            }
            (Some(ObjectBound::Marker(da)), Some(ObjectBound::Marker(db)))
            | (Some(ObjectBound::InheritedMarker(da)), Some(ObjectBound::InheritedMarker(db)))
                if da == db => {}
            (Some(ObjectBound::Equality(ma, ia, ra)), Some(ObjectBound::Equality(mb, ib, rb)))
                if ma == mb =>
            {
                work.push((ra, rb));
                if !push_argument_lists(types, work, ia.arguments, ib.arguments) {
                    return false;
                }
            }
            _ => return false,
        }
    }
}
