use super::super::aggregates::Aggregates;
use super::super::declarations::generics::Argument;
use super::super::store::{List, ObjectBound, Types, UNIT};
use super::{Body, DefId, HashSet, Primitive, Result, Shape, Site, TypeId};
use crate::names::source_bindings::Role;

#[derive(Clone, Copy)]
enum PointerTail {
    Thin,
    Wide,
    Symbolic(TypeId),
}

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
                ) && !self.same_generic_pointer_transmute(
                    site,
                    normalized_input,
                    normalized_result,
                )? {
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

    /// Generic pointers/references (or transparent wrappers around them, such as
    /// `NonNull<T>`, `Pin<&mut T>`, or `Option<&mut T>`) have identical size in
    /// every instantiation when their pointees share the same unsized tail
    /// metadata (for example `&mut T` and `&mut Strategy<T, E>` where `T` is the
    /// unsized tail of `Strategy`).
    fn same_generic_pointer_transmute(
        &mut self,
        site: Site,
        from: TypeId,
        to: TypeId,
    ) -> Result<bool> {
        let types = &self.checker.typed.types;
        if ![from, to]
            .into_iter()
            .any(|ty| types.has_parameters(ty) || types.contains_projection(ty))
        {
            return Ok(false);
        }
        let (Some(from_pointee), Some(to_pointee)) = (
            self.transparent_pointer_pointee(site, from)?,
            self.transparent_pointer_pointee(site, to)?,
        ) else {
            return Ok(false);
        };
        let (Some(left), Some(right)) = (
            self.pointer_metadata_tail(site, from_pointee)?,
            self.pointer_metadata_tail(site, to_pointee)?,
        ) else {
            return Ok(false);
        };
        Ok(match (left, right) {
            (PointerTail::Thin, PointerTail::Thin) | (PointerTail::Wide, PointerTail::Wide) => true,
            (PointerTail::Symbolic(a), PointerTail::Symbolic(b)) => {
                same_erased_type(&self.checker.typed.types, a, b)
            }
            _ => false,
        })
    }

    fn transparent_pointer_pointee(&mut self, site: Site, ty: TypeId) -> Result<Option<TypeId>> {
        let ty = self.normalize_required_type(site, ty)?;
        let ty = self.checker.typed.types.storage_base(ty);
        if let Shape::Aggregate(def, _, _, args) = self.checker.typed.types.get(ty)
            && self.checker.graph.role(Role::Option) == Some(def)
            && let &[Argument::Type(inner)] = self.checker.typed.types.arguments.get(args)
        {
            return self.pointer_pointee(site, inner.canonical_type(), true);
        }
        self.pointer_pointee(site, ty, false)
    }

    fn pointer_pointee(
        &mut self,
        site: Site,
        mut ty: TypeId,
        require_non_null: bool,
    ) -> Result<Option<TypeId>> {
        let mut non_null = !require_non_null;
        for _ in 0..128 {
            ty = self.normalize_required_type(site, ty)?;
            ty = self.checker.typed.types.storage_base(ty);
            match self.checker.typed.types.get(ty) {
                Shape::Reference(_, _, pointee) => return Ok(Some(pointee)),
                Shape::Pointer(_, pointee) => return Ok(non_null.then_some(pointee)),
                Shape::Opaque(..) => {
                    let Some(hidden) = self.checker.typed.types.revealed(ty) else {
                        return Ok(None);
                    };
                    if hidden == ty {
                        return Ok(None);
                    }
                    ty = hidden;
                }
                Shape::Aggregate(_, nominal, ..) => {
                    let Some(field) = self.transparent_payload_field(site, ty, nominal)? else {
                        return Ok(None);
                    };
                    if field == ty {
                        return Ok(None);
                    }
                    non_null |= self
                        .checker
                        .typed
                        .aggregates
                        .restrictions
                        .get(&nominal)
                        .is_some_and(|restriction| restriction.non_null);
                    ty = field;
                }
                _ => return Ok(None),
            }
        }
        Ok(None)
    }

    fn transparent_payload_field(
        &mut self,
        site: Site,
        owner: TypeId,
        nominal: u32,
    ) -> Result<Option<TypeId>> {
        let record = &self.checker.typed.aggregates.nominals[nominal as usize];
        if !record.repr.transparent
            || record.is_enum
            || record.is_union
            || record.repr.align != 0
            || record.repr.packed != 0
        {
            return Ok(None);
        }
        let [variant] = self.checker.typed.aggregates.variants(nominal) else {
            return Ok(None);
        };
        let fields = variant.fields.clone();
        if fields.is_empty() {
            return Ok(None);
        }
        if fields.len() == 1 {
            return self
                .resolved_field_type(site, owner, fields.start)
                .map(Some);
        }
        let mut payload = None;
        for field in fields {
            let field_ty = self.resolved_field_type(site, owner, field)?;
            if is_trivial_zst(
                &self.checker.typed.types,
                &self.checker.typed.aggregates,
                field_ty,
            ) {
                continue;
            }
            if payload.is_some() {
                return Ok(None);
            }
            payload = Some(field_ty);
        }
        Ok(payload)
    }

    fn pointer_metadata_tail(&mut self, site: Site, mut ty: TypeId) -> Result<Option<PointerTail>> {
        for _ in 0..128 {
            ty = self.normalize_required_type(site, ty)?;
            ty = self.checker.typed.types.storage_base(ty);
            match self.checker.typed.types.get(ty) {
                Shape::Slice(_) | Shape::Primitive(Primitive::Str) | Shape::Object(..) => {
                    return Ok(Some(PointerTail::Wide));
                }
                Shape::Tuple(fields) => {
                    let Some(&last) = self.checker.typed.types.lists.get(fields).last() else {
                        return Ok(Some(PointerTail::Thin));
                    };
                    ty = last;
                }
                Shape::Aggregate(_, nominal, ..) => {
                    let Some(field) = self.checker.typed.aggregates.struct_tail(nominal) else {
                        return Ok(Some(PointerTail::Thin));
                    };
                    let next = self.resolved_field_type(site, ty, field)?;
                    if next == ty {
                        return Ok(None);
                    }
                    ty = next;
                }
                Shape::Opaque(..) => {
                    if let Some(hidden) = self.checker.typed.types.revealed(ty) {
                        if hidden == ty {
                            return Ok(None);
                        }
                        ty = hidden;
                    } else if self.checker.typed.types.sized(ty) {
                        return Ok(Some(PointerTail::Thin));
                    } else {
                        return Ok(Some(PointerTail::Symbolic(ty)));
                    }
                }
                Shape::Parameter(..) | Shape::Projection(..) => {
                    return Ok(Some(if self.checker.typed.types.sized(ty) {
                        PointerTail::Thin
                    } else {
                        PointerTail::Symbolic(ty)
                    }));
                }
                // Foreign types and all remaining sized shapes have thin pointers.
                _ => return Ok(Some(PointerTail::Thin)),
            }
        }
        Ok(None)
    }

    fn resolved_field_type(&mut self, site: Site, owner: TypeId, field: u32) -> Result<TypeId> {
        self.checker.prepare_const_application(owner)?;
        let ty = self
            .checker
            .resolve_applied_field(site, owner, field)?
            .unwrap_or_else(|| self.checker.typed.aggregates.field_type(owner, field));
        self.normalize_required_type(site, ty)
    }
}

fn is_trivial_zst(types: &Types, aggregates: &Aggregates, ty: TypeId) -> bool {
    let mut work = vec![ty];
    for _ in 0..128 {
        let Some(current) = work.pop() else {
            return true;
        };
        let current = types.storage_base(current);
        if current == UNIT {
            continue;
        }
        match types.get(current) {
            Shape::Aggregate(def, ..) if aggregates.phantom_data == Some(def) => {}
            Shape::Tuple(fields) => work.extend(types.lists.get(fields).iter().copied()),
            _ => return false,
        }
    }
    false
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
