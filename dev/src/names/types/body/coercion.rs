use super::{
    Adjustment, Body, Class, DefId, Missing, PendingAdjustment, Predicate, ReborrowKind,
    ReborrowTarget, Reference, ReferenceRelation, Region, RegionCoercion, RegionFact, RegionOrigin,
    Relation, Result, Shape, Site, Syntax, Term, TypeId, UNIT, UnaryOp, declarations, regions,
    store, terms,
};
use crate::names::types::FactResult;
use crate::source::output_index;

mod deref;
mod unsize;
pub(super) use unsize::UnsizingValue;

impl Body<'_, '_> {
    // A later match arm may shorten a borrow. Retain the first
    // arm as an operand until the other arms have supplied their types.
    pub(super) fn nominal_arm_can_shorten(&self, term: Term, shape: Shape<Term>) -> bool {
        use declarations::generics::Argument;
        let Shape::Aggregate(owner, _, regions, args) = shape else {
            return false;
        };
        let crate_data = &self.checker.typed;
        let Some(nominal) = crate_data.contracts.nominals.get(&owner) else {
            return false;
        };
        let types = &crate_data.types;
        let terms = &self.scratch.terms;
        let can_shorten = |region| {
            region == Region::Static
                || regions == store::List::EMPTY && matches!(region, Region::Bound { depth: 0, .. })
        };
        types.region_lists.get(regions).iter().enumerate().any(|(i, &region)| {
            region == Region::Static && nominal.covariant_lifetime(i)
        }) || terms.item_arguments(types, term, args).iter().enumerate().any(|(i, &arg)| {
            matches!(arg, Argument::Type(arg) if matches!(
                terms.shape(types, terms.find_root(arg)), Some(Shape::Reference(_, region, _)) if can_shorten(region)
            )) && nominal.covariant_argument(i)
        })
    }

    // A captured reference can name a lifetime from the enclosing
    // body. Another branch may borrow a local for less time. Give their
    // covariant arguments a common lifetime and check both against it.
    pub(super) fn fresh_nominal_join(
        &mut self,
        site: Site,
        (left, first): (Term, Option<Shape<Term>>),
        (right, second): (Term, Option<Shape<Term>>),
        hint: Option<Term>,
    ) -> Option<Term> {
        let (
            Some(Shape::Aggregate(def, index, store::List::EMPTY, args)),
            Some(Shape::Aggregate(owner, _, store::List::EMPTY, other)),
        ) = (first, second)
        else {
            return None;
        };
        if !self.checker.for_lowir
            || left == right
            || def != owner
            || hint.is_some_and(|hint| self.shape(hint).1.is_some())
        {
            return None;
        }
        self.fresh_reference_arguments(site, left, (def, index, args), Some((right, other)))
    }

    /// Join into an existing nominal type when its only differences from the
    /// first branch shorten covariant static lifetimes.
    pub(super) fn nominal_branch_accepts_static(
        &self,
        (first, from): (Term, Option<Shape<Term>>),
        (second, to): (Term, Option<Shape<Term>>),
    ) -> bool {
        use declarations::generics::Argument;
        let (
            Some(Shape::Aggregate(owner, _, long, from)),
            Some(Shape::Aggregate(target, _, short, to)),
        ) = (from, to)
        else {
            return false;
        };
        if owner != target {
            return false;
        }
        let crate_data = &self.checker.typed;
        let Some(nominal) = crate_data.contracts.nominals.get(&owner) else {
            return false;
        };
        let types = &crate_data.types;
        let terms = &self.scratch.terms;
        let from_regions = types.region_lists.get(long);
        let to_regions = types.region_lists.get(short);
        let from_args = terms.item_arguments(types, first, from);
        let to_args = terms.item_arguments(types, second, to);
        from_regions.len() == to_regions.len() && from_args.len() == to_args.len()
            && from_regions.iter().zip(to_regions).enumerate().all(|(i, (&from, &to))| {
                from == to || from == Region::Static && nominal.covariant_lifetime(i)
            })
            && from_args.iter().zip(to_args).enumerate().all(|(i, (&from, &to))| {
                if from == to {
                    return true;
                }
                let (Argument::Type(from), Argument::Type(to)) = (from, to) else { return false };
                let from = terms.find_root(from);
                let to = terms.find_root(to);
                // A constructor in the first branch can leave a sibling
                // argument open, as in Result<&'static str, _>. The
                // coercion can fill that argument from the other branch.
                if from == to || terms.is_generic_argument(from) {
                    return true;
                }
                if !nominal.covariant_argument(i) {
                    return false;
                }
                let from = terms.shape(types, from);
                let to = terms.shape(types, to);
                matches!((from, to),
                    (Some(Shape::Reference(a, Region::Static, from)), Some(Shape::Reference(b, _, to)))
                    if a == b && terms.find_root(from) == terms.find_root(to))
            })
    }

    pub(super) fn retain_mutable_family_return(
        &mut self,
        owner: DefId,
        actual: Term,
        expected: Term,
    ) {
        if !self.checker.inspect_generics {
            return;
        }
        let source = self.reborrow_source(self.regions.root);
        let types = &self.checker.typed.types;
        if self
            .checker
            .references
            .get(&source)
            .is_some_and(|&def| self.checker.graph.def(def).kind == crate::names::Kind::Parameter)
            && let Some(method) = self.checker.graph.def(owner).site
            && let Some((written, _)) = self.checker.typed.normalized_node(method)
            && let Shape::Item(_, signature, ..) = types.get(written)
            && matches!(types.get(signature), Shape::Function { result, .. }
                if self.checker.borrowed_family_projection(result))
            && self.scratch.terms.root(actual) == self.scratch.terms.root(expected)
            && let Some(reference) = Reference::from_shape(self.shape(actual).1)
            && reference.mutable
        {
            let result = self.fresh_reference_join(source, reference);
            self.record_shape_coercion(source, result, expected);
        }
    }

    // An expected nominal type with rigid caller lifetimes can select the
    // shape of an unconstrained generic call result (such as `collect` or
    // `unwrap_or_default`) while leaving its regions free for the producer's
    // obligations and the enclosing coercion's variance checks.
    pub(super) fn fresh_result_hint(
        &mut self,
        site: Site,
        callable: Option<Term>,
        result: Term,
        hint: Option<Term>,
        keep_exact: bool,
    ) -> Result<Option<Term>> {
        let Some(hint) = hint else {
            return Ok(None);
        };
        if !self.checker.for_lowir
            || !self.checker.flow.regions
            || keep_exact
            || self.shape(result).1.is_some()
            || self.uses_defining_result_context(hint, callable)
        {
            return Ok(Some(hint));
        }
        let (hint_root, Some(Shape::Aggregate(..))) = self.shape(hint) else {
            return Ok(Some(hint));
        };
        let Some(ty) = hint_root.concrete() else {
            return Ok(Some(hint));
        };
        if !self.checker.typed.types.has_regions(ty)
            || self.checker.typed.types.contains_projection(ty)
        {
            return Ok(Some(hint));
        }
        let has_bound = self
            .scratch
            .region_types
            .summary(&self.checker.typed, ty)
            .free
            .iter()
            .any(|region| matches!(region, Region::Bound { depth: 0, .. }));
        if !has_bound || self.scratch.region_types.exhausted {
            return Ok(Some(hint));
        }
        Ok(Some(self.fresh_operand_regions(site, ty)?.into()))
    }

    pub(super) fn coerce_call_argument(
        &mut self,
        actual: Term,
        expected: Term,
        (callee, source): (Site, Site),
        reborrow: ReborrowTarget,
    ) -> Result<()> {
        if self.checker.inspect_generics && self.is_open_call_type_argument(expected) {
            let (actual, shape) = self.shape(actual);
            let fresh = match shape {
                Some(Shape::Opaque(id, flags, regions, arguments)) => {
                    self.fresh_opaque_local(source, actual, (id, flags, regions, arguments), false)?
                }
                Some(Shape::Reference(
                    mutable,
                    Region::Pending(_) | Region::Bound { .. },
                    referent,
                )) if reborrow == ReborrowTarget::OpaqueTypeCapture => {
                    let region = self.region_var(source, RegionOrigin::Inference);
                    Some(
                        self.scratch
                            .terms
                            .defer_structure(Shape::Reference(mutable, region, referent), &[]),
                    )
                }
                _ => None,
            };
            if let Some(fresh) = fresh {
                self.unify(expected, fresh, source)?;
                self.record_shape_coercion(source, actual, fresh);
                return Ok(());
            }
        }
        if self.scratch.trait_work.has_universal_aliases()
            && let parameter = self.scratch.terms.root(expected)
            && self.scratch.terms.is_generic_argument(parameter)
            && let Some((original, applied)) = self.scoped_projection_operand(actual)
        {
            // Both types name the same projection. The caller's alias
            // bindings already relate their regions and own the parent proof.
            // Retain the value coercion once without selecting that parent again.
            if let Some(projections) = &mut self.scratch.local_projections.pending {
                projections.record_operand(expected, source);
            }
            self.unify(parameter, applied, source)?;
            self.retain_projected_argument_capture(applied)?;
            self.record_shape_coercion(source, original, applied);
            return Ok(());
        }
        self.coerce_to(
            actual,
            expected,
            source,
            source,
            (None, Some(callee)),
            reborrow,
        )
    }

    pub(super) fn finish_region_coercions(&mut self) -> Result<()> {
        for index in 0..self.scratch.region_coercions.len() {
            let (source, actual, expected, kind) = self.scratch.region_coercions[index];
            let actual = self.finish_term(actual)?;
            let expected = self.finish_term(expected)?;
            self.checker.typed.regions.push(RegionFact::Coercion {
                body: self.regions.root,
                source,
                actual,
                expected,
                kind,
            });
        }
        self.scratch.region_coercions.clear();
        Ok(())
    }

    pub(super) fn coerce(
        &mut self,
        actual: Term,
        expected: Term,
        source: Site,
        diagnostic: Site,
    ) -> Result<()> {
        self.coerce_to(
            actual,
            expected,
            source,
            diagnostic,
            (None, None),
            ReborrowTarget::Result,
        )
    }

    fn infer_borrowed_operand(
        &mut self,
        (actual, from): (Term, Option<Shape<Term>>),
        to: Option<Shape<Term>>,
    ) -> Result<(Term, Option<Shape<Term>>)> {
        if self.checker.for_lowir
            && from.is_none()
            && matches!(
                to,
                Some(Shape::Reference(_, Region::Bound { depth: 0, .. }, _))
            )
            && self.has_open_callable_traits()
        {
            // A callback may already determine the borrowed value. Use
            // its lifetime before coercing it to a shorter result.
            self.advance_callable_traits()?;
            return Ok(self.shape(actual));
        }
        Ok((actual, from))
    }

    pub(super) fn coerce_to(
        &mut self,
        actual: Term,
        expected: Term,
        source: Site,
        diagnostic: Site,
        (join, callee): (Option<Region>, Option<Site>),
        reborrow: ReborrowTarget,
    ) -> Result<()> {
        let mut reborrow = reborrow;
        let target = expected;
        if let Some(projections) = &mut self.scratch.local_projections.pending
            && projections.record_operand(expected, source)
            && reborrow == ReborrowTarget::Result
        {
            reborrow = ReborrowTarget::DeferredArgument;
        }
        let operand = actual;
        let (actual, dereferences) = if self.checker.flow.loans {
            self.deref_coercion(actual, expected, Some((source, diagnostic)))?
        } else {
            (actual, 0)
        };
        let (mut actual, mut from) = self.shape(actual);
        if self.coerce_callable_alias_subject((actual, from), expected, source)? {
            return Ok(());
        }
        let (mut expected, mut to) = self.shape(expected);
        (actual, from) = self.infer_borrowed_operand((actual, from), to)?;
        if actual != expected {
            self.retain_record_field_comparison(source, actual, expected)?;
            self.retain_captured_reference_result(source, (actual, from), (expected, to))?;
            if actual.concrete().is_some()
                && expected.concrete().is_some()
                && matches!(from, Some(Shape::Projection(..)))
            {
                (actual, from) = self.normalize_coercion_operand(source, operand, actual)?;
            }
            if let Some(ty) = expected.concrete()
                && matches!(to, Some(Shape::Projection(..)))
            {
                let ty = self.normalize_required_type(source, ty)?;
                (expected, to) = self.shape(ty.into());
            }
        }
        (actual, from) = self.coerce_reference_target(
            (source, diagnostic),
            (actual, from),
            (expected, to),
            (operand, dereferences),
        )?;
        if actual != expected && matches!(to, Some(Shape::Function { .. })) {
            let normalized = self.normalize_callable_type(source, expected, false)?;
            (expected, to) = self.shape(normalized);
            if matches!(from, Some(Shape::Function { .. })) {
                let normalized = self.normalize_callable_type(source, actual, false)?;
                (actual, from) = self.shape(normalized);
            }
        }
        if to.is_none()
            && let Some(fresh) = self.infer_opaque_result_member(source, target, (actual, from))
        {
            self.unify(expected, fresh, diagnostic)?;
            self.record_shape_coercion(source, actual, fresh);
            return Ok(());
        }
        if self.checker.inspect_generics
            && to.is_none()
            && matches!(from, Some(Shape::Function { .. }))
            && let Some(actual_ty) = actual.concrete()
            && let Some(fresh) = self.fresh_callable_value(source, actual_ty)?
        {
            self.unify(expected, fresh, diagnostic)?;
            self.record_shape_coercion(source, actual, fresh);
            return Ok(());
        }
        self.infer_coerced_capture_storage(source, (actual, from), (expected, to))?;
        let nominal_argument = callee.is_some()
            && matches!((from, to),
                (Some(Shape::Aggregate(from, ..)), Some(Shape::Aggregate(to, ..))) if from == to);
        let input_regions = if nominal_argument {
            regions::InputRegions::Receiver
        } else if callee.is_some()
            && match (from, to) {
                (Some(Shape::Tuple(_)), Some(Shape::Tuple(_)))
                | (Some(Shape::Array(..)), Some(Shape::Array(..))) => true,
                (Some(Shape::Reference(..)), Some(Shape::Reference(false, ..))) => {
                    self.shared_call_argument_place(source)
                }
                _ => false,
            }
        {
            regions::InputRegions::CallArgument
        } else {
            regions::InputRegions::Ordinary
        };
        self.prepare_coercion_input_regions(
            (actual, from),
            (expected, to),
            source,
            (reborrow, input_regions),
        )?;
        let reborrow_equal = actual == expected
            && matches!(to, Some(Shape::Reference(true, ..)))
            && (reborrow == ReborrowTarget::AnnotatedLocal
                || reborrow == ReborrowTarget::Result
                    && self.projected_reference_result(source, expected));
        match (from, to) {
            (Some(Shape::Never), _) => {
                self.scratch.terms.bottom(expected);
                self.adjusted(source, Adjustment::Never, expected);
            }
            (
                Some(Shape::Closure(_, signature, _, env)),
                Some(Shape::Function { abi, unsafe_, .. }),
            ) => {
                self.check_pointer_target_features(source, from, unsafe_)?;
                if abi != store::Abi::Rust {
                    return Err(self
                        .checker
                        .error(source, "incompatible callable convention or safety"));
                }
                if env != UNIT.into() {
                    return Err(self.checker.error(diagnostic, "incompatible types"));
                }
                self.demand_closure(
                    source,
                    actual,
                    !self.scratch.nonproducing.contains(&source),
                    true,
                );
                self.open_callable_alias_inputs(source, signature, expected)?;
                if self.relate(signature, expected, Relation::FunctionPointer, diagnostic)?
                    || matches!(
                        self.shape(signature).1,
                        Some(Shape::Function { binders: 1.., .. })
                    )
                {
                    self.scratch.region_coercions.push((
                        source,
                        signature,
                        expected,
                        RegionCoercion::FunctionPointer,
                    ));
                }
                self.adjusted(source, Adjustment::FunctionPointer, expected);
            }
            (
                Some(Shape::Item(def, original, arguments, lifetimes)),
                Some(Shape::Function {
                    abi,
                    unsafe_,
                    variadic,
                    ..
                }),
            ) => {
                let safe_features = self.check_pointer_target_features(source, from, unsafe_)?;
                self.require_reifiable(def, source)?;
                self.record_callable(source, actual);
                let mut signature = self.normalize_callable_type(source, original, false)?;
                if safe_features {
                    signature = self.safe_feature_signature(signature);
                }
                if let Some(Shape::Function {
                    abi: call_abi,
                    unsafe_: call_unsafe,
                    variadic: call_variadic,
                    ..
                }) = self.shape(signature).1
                    && (abi != call_abi || variadic != call_variadic || call_unsafe && !unsafe_)
                {
                    return Err(self
                        .checker
                        .error(source, "incompatible callable convention or safety"));
                }
                self.open_callable_alias_inputs(source, signature, expected)?;
                let differs =
                    self.relate(signature, expected, Relation::FunctionPointer, diagnostic)?;
                if differs
                    || matches!(
                        self.shape(signature).1,
                        Some(Shape::Function { binders: 1.., .. })
                    )
                    || self.checker.inspect_traits
                        && self.checker.has_projected_signature(def)
                        && self.has_written_callable_lifetimes(lifetimes)
                {
                    let actual = if signature == original {
                        actual
                    } else {
                        let terms = &mut self.scratch.terms;
                        let arguments = terms
                            .item_arguments(&self.checker.typed.types, actual, arguments)
                            .to_vec();
                        terms.item(def, signature, lifetimes, &arguments)
                    };
                    self.scratch.region_coercions.push((
                        source,
                        actual,
                        expected,
                        RegionCoercion::FunctionPointer,
                    ));
                }
                self.adjusted(source, Adjustment::FunctionPointer, expected);
            }
            (
                Some(Shape::Function { unsafe_: false, .. }),
                Some(Shape::Function { unsafe_: true, .. }),
            ) => {
                if self.relate(actual, expected, Relation::FunctionPointer, diagnostic)? {
                    self.scratch.region_coercions.push((
                        source,
                        actual,
                        expected,
                        RegionCoercion::FunctionPointer,
                    ));
                }
                self.adjusted(source, Adjustment::FunctionPointer, expected);
            }
            (
                Some(Shape::Reference(mutable, ar, a)),
                Some(Shape::Reference(want_mutable, br, b)),
            ) if (actual != expected
                || join.is_some()
                || reborrow_equal
                || want_mutable && dereferences != 0)
                && (!want_mutable || mutable) =>
            {
                let from = Reference {
                    mutable,
                    region: ar,
                    referent: a,
                };
                let to = Reference {
                    mutable: want_mutable,
                    region: br,
                    referent: b,
                };
                let diagnostic = self.reference_extent_site(source, diagnostic, a, b);
                let relation = self.relate_referents(from, to, diagnostic)?;
                if let Some(callee) = callee {
                    self.reopen_scoped_opaque_call(callee, false)?;
                }
                if let Some(common) = join {
                    let adjusted = self.region_var(source, RegionOrigin::Inference);
                    self.require_predicate(source, Predicate::Region(from.region, common));
                    self.require_predicate(source, Predicate::Region(adjusted, common));
                }
                if actual != expected || reborrow_equal || want_mutable && dereferences != 0 {
                    let reborrow = if reborrow == ReborrowTarget::Result
                        && self.named_alias_reference(actual, br)
                    {
                        ReborrowTarget::DeferredArgument
                    } else {
                        reborrow
                    };
                    self.record_dereferenced_reborrow(
                        source,
                        (actual, from),
                        (expected, to),
                        relation,
                        (reborrow, (operand, dereferences)),
                    )?;
                }
            }
            (Some(Shape::Reference(false, ..)), Some(Shape::Reference(true, ..)))
                if self.checker.flow.loans =>
            {
                return Err(self.checker.error(
                    diagnostic,
                    "cannot coerce a shared reference to a mutable reference",
                ));
            }
            (Some(Shape::Pointer(mutable, from)), Some(Shape::Pointer(want_mutable, to)))
                if self.checker.for_lowir =>
            {
                self.check_raw_mutability(mutable, want_mutable, diagnostic)?;
                let relation_site = if mutable == want_mutable {
                    diagnostic
                } else {
                    source
                };
                let unsize = self.relate_raw_pointees(
                    (actual, from),
                    (expected, to),
                    relation_site,
                    diagnostic,
                )?;
                if unsize {
                    self.adjusted(source, Adjustment::RawPointer, expected);
                } else if mutable != want_mutable || !self.checker.listing.types {
                    // A raw pointer returned unchanged needs no adjustment
                    // in the type listing. Lowering retains the relation.
                    self.adjusted(source, Adjustment::Equality, expected);
                }
            }
            (Some(Shape::Pointer(true, from)), Some(Shape::Pointer(false, to))) => {
                if self.checker.flow.regions {
                    self.relate_raw_pointees((actual, from), (expected, to), source, diagnostic)?;
                } else {
                    self.unify(from, to, diagnostic)?;
                }
                self.adjusted(source, Adjustment::Equality, expected);
            }
            (Some(Shape::Reference(mutable, _, from)), Some(Shape::Pointer(want_mutable, to)))
                if self.checker.for_lowir =>
            {
                self.check_raw_mutability(mutable, want_mutable, diagnostic)?;
                let source = self.reborrow_source(source);
                self.relate_raw_pointees((actual, from), (expected, to), source, diagnostic)?;
                if mutable {
                    self.reborrow_raw_pointer(source, actual, want_mutable, from)?;
                }
                self.adjusted(source, Adjustment::RawPointer, expected);
            }
            (Some(Shape::Reference(mutable, _, from)), Some(Shape::Pointer(want_mutable, to)))
                if (self.checker.for_lowir || self.checker.inspect_traits)
                    && (!want_mutable || mutable) =>
            {
                self.relate_raw_pointees((actual, from), (expected, to), source, diagnostic)?;
                self.scratch.sized.push((diagnostic, to, true));
                let source = self.reborrow_source(source);
                if mutable {
                    self.reborrow_raw_pointer(source, actual, want_mutable, from)?;
                }
                self.adjusted(source, Adjustment::RawPointer, expected);
            }
            (Some(Shape::Aggregate(_, a, ..)), Some(Shape::Aggregate(_, b, ..)))
                if a == b
                    && actual != expected
                    && self.coerce_unsizing_value((source, diagnostic), actual, expected)? => {}
            _ => {
                if self.relate_at(
                    actual,
                    expected,
                    Relation::Coerce,
                    (diagnostic, Some(source)),
                )? {
                    if self.checker.inspect_generics {
                        self.retain_forwarded_return_uses(source, actual, expected);
                    }
                    if nominal_argument {
                        self.scratch.region_coercions.push((
                            source,
                            actual,
                            expected,
                            RegionCoercion::CallInput,
                        ));
                    } else {
                        self.record_shape_coercion(source, actual, expected);
                    }
                }
            }
        }
        Ok(())
    }

    fn prepare_coercion_input_regions(
        &mut self,
        (actual, from): (Term, Option<Shape<Term>>),
        (expected, to): (Term, Option<Shape<Term>>),
        source: Site,
        (reborrow, input_regions): (ReborrowTarget, regions::InputRegions),
    ) -> Result<()> {
        let trait_reference = reborrow == ReborrowTarget::TraitArgument
            && to.is_none()
            && matches!(from, Some(Shape::Reference(..)));
        let trait_callable = self.checker.listing.semantics
            && reborrow == ReborrowTarget::TraitArgument
            && to.is_none()
            && matches!(from, Some(Shape::Function { .. }));
        let projected_receiver = reborrow == ReborrowTarget::ProjectedReceiver
            && matches!(from, Some(Shape::Aggregate(..)));
        if self.checker.flow.regions
            && expected.concrete().is_none()
            && (to.is_some()
                || projected_receiver
                || self.scratch.terms.is_generic_argument(expected)
                    && (matches!(from, Some(Shape::Function { .. }))
                        || trait_reference
                        || self.fresh_generic_input(source, from)))
        {
            self.prepare_region_holes(
                actual,
                expected,
                source,
                if projected_receiver {
                    regions::InputRegions::Receiver
                } else if trait_reference || trait_callable {
                    regions::InputRegions::TraitArgument
                } else {
                    input_regions
                },
            )?;
        }
        Ok(())
    }

    fn infer_coerced_capture_storage(
        &mut self,
        source: Site,
        (actual, from): (Term, Option<Shape<Term>>),
        (expected, to): (Term, Option<Shape<Term>>),
    ) -> Result<()> {
        if self.scratch.capture_uses.is_some()
            && actual.concrete().is_none()
            && let (
                Some(Shape::Reference(_, _, storage)),
                Some(Shape::Reference(mutable, _, target)),
            ) = (from, to)
            && let borrow = self.reborrow_source(source)
            && let Syntax::Unary(UnaryOp::Borrow | UnaryOp::BorrowMut, operand) =
                self.checker.syntax(borrow)
        {
            self.infer_borrowed_capture_storage(borrow.child(operand), storage, target, mutable)?;
        }
        if from.is_none()
            && to.is_some()
            && self.scratch.capture_uses.is_some()
            && expected
                .concrete()
                .is_none_or(|ty| self.checker.typed.types.has_regions(ty))
        {
            // Infer the place in its owner, not with regions local to this
            // use. Keep the original coercion as a value relation: only an
            // already known reference has a reborrow to adjust here.
            self.infer_captured_value_storage(source, actual, expected)?;
        }
        Ok(())
    }

    fn projected_reference_result(&self, source: Site, expected: Term) -> bool {
        if !self.checker.for_lowir
            || self
                .return_type
                .is_none_or(|result| self.scratch.terms.find_root(result) != expected)
        {
            return false;
        }
        let mut place = self.reborrow_source(source);
        loop {
            match self.checker.syntax(place) {
                Syntax::Index(..) | Syntax::Unary(UnaryOp::Deref, _) => return true,
                Syntax::Field(base, _) => {
                    if self.checker.typed.autoderefs.contains_key(&place)
                        || self
                            .scratch
                            .union_destructor_fields
                            .as_ref()
                            .is_some_and(|fields| fields.contains(&place))
                    {
                        return true;
                    }
                    place = self.transparent(place.child(base));
                }
                _ => return false,
            }
        }
    }

    pub(super) fn branch_component_failure(
        &mut self,
        actual: Term,
        expected: Term,
        join: Site,
        origin: Site,
    ) -> Option<Site> {
        if !matches!(self.checker.syntax(join), Syntax::If(_, _, Some(branch)) if join.child(branch) == origin)
        {
            return None;
        }
        // The join has already failed. Walk source components in comparison
        // order, keeping any diagnostic probes inside one inference checkpoint.
        let mark = self.scratch.terms.checkpoint();
        let result = self.first_incompatible_component(origin, actual, expected);
        self.scratch.terms.resolve_checkpoint(mark, false);
        result
    }

    fn first_incompatible_component(
        &mut self,
        origin: Site,
        actual: Term,
        expected: Term,
    ) -> Option<Site> {
        let mut pending = vec![(origin, actual, expected)];
        while let Some((source, actual, expected)) = pending.pop() {
            let site = self.reborrow_source(source);
            let (actual, from) = self.shape(actual);
            let (expected, to) = self.shape(expected);
            if actual == expected {
                continue;
            }
            let types = &self.checker.typed.types;
            let terms = &mut self.scratch.terms;
            match (self.checker.syntax(site), from, to) {
                (Syntax::Tuple(elements), Some(Shape::Tuple(a)), Some(Shape::Tuple(b)))
                    if terms.list_len(types, actual, a) == terms.list_len(types, expected, b) =>
                {
                    let first = pending.len();
                    for (index, child) in self.checker.children(site, elements).enumerate() {
                        pending.push((
                            child,
                            terms.list_child(types, actual, a, index),
                            terms.list_child(types, expected, b, index),
                        ));
                    }
                    pending[first..].reverse();
                }
                (
                    Syntax::Array(elements),
                    Some(Shape::Array(left, a)),
                    Some(Shape::Array(right, b)),
                ) if a == b => {
                    if let Some(child) = self.checker.children(site, elements).next() {
                        pending.push((child, left, right));
                    }
                }
                _ if source == origin => return None,
                _ => match terms.relate(types, actual, expected, Relation::Coerce, true) {
                    Ok(()) => {}
                    Err(terms::Failure::Mismatch) => return Some(source),
                    Err(_) => return None,
                },
            }
        }
        None
    }

    pub(super) fn record_shape_coercion(&mut self, source: Site, actual: Term, expected: Term) {
        self.scratch
            .region_coercions
            .push((source, actual, expected, RegionCoercion::SameShape));
        if self.checker.requests.bodies {
            self.adjusted(source, Adjustment::Equality, expected);
        }
    }

    pub(super) fn reborrow_raw_pointer(
        &mut self,
        source: Site,
        actual: Term,
        mutable: bool,
        referent: Term,
    ) -> FactResult<()> {
        let region = self.region_var(source, RegionOrigin::Inference);
        let borrow = self.scratch.terms.structure(
            &mut self.checker.typed.types,
            Shape::Reference(mutable, region, referent),
            &[],
        );
        self.scratch
            .region_coercions
            .push((source, actual, borrow, RegionCoercion::Reborrow));
        self.capture_reborrow(source, (actual, 0), mutable)?;
        self.adjusted(
            source,
            Adjustment::Reborrow(borrow, ReborrowKind::Shorten),
            borrow,
        );
        Ok(())
    }

    pub(super) fn relate_raw_pointees(
        &mut self,
        (actual, from): (Term, Term),
        (expected, to): (Term, Term),
        source: Site,
        diagnostic: Site,
    ) -> Result<bool> {
        self.complete_object_referents(from, to, diagnostic)?;
        let open_any = self
            .scratch
            .terms
            .variable_class(self.scratch.terms.find_root(from))
            == Some(Class::Any);
        let unsize = self.checker.for_lowir
            && !open_any
            && self.relate_storage_unsizing(from, to, diagnostic)?;
        if unsize || self.relate(from, to, Relation::Coerce, diagnostic)? {
            self.scratch.region_coercions.push((
                source,
                actual,
                expected,
                RegionCoercion::RawPointer,
            ));
        }
        Ok(unsize)
    }

    pub(super) fn deref_coercion(
        &mut self,
        actual: Term,
        expected: Term,
        context: Option<(Site, Site)>,
    ) -> Result<(Term, u32)> {
        let mut target = self.shape(expected).1;
        let Some(Shape::Reference(mutable_target, ..)) = target else {
            return Ok((actual, 0));
        };
        if mutable_target && !self.checker.for_lowir {
            return Ok((actual, 0));
        }
        let mut expected = expected;
        let mut depth = 0;
        while let Some(Shape::Reference(mutable, _, referent)) = target {
            if mutable && !mutable_target {
                return Ok((actual, 0));
            }
            depth += 1;
            expected = referent;
            target = self.shape(expected).1;
        }
        // An inferred referent can accept the source's existing reference
        // depth. Only peel layers for a known target.
        if target.is_none() {
            return Ok((actual, 0));
        }
        let mut tail = actual;
        let mut source = self.shape(tail).1;
        let mut source_depth = 0;
        let mut first_shared = None;
        while let Some(Shape::Reference(mutable, _, referent)) = source {
            if mutable_target && !mutable && first_shared.is_none() {
                first_shared = Some(source_depth);
            }
            source_depth += 1;
            tail = referent;
            source = self.shape(tail).1;
        }
        // A deref coercion can reach an existing slice, while array unsizing
        // operates on the reference supplied at the coercion site.
        if source_depth <= depth {
            return Ok((actual, 0));
        }
        if self.checker.for_lowir && matches!(target, Some(Shape::Object(..))) {
            // Unsizing erases the supplied referent, which may itself be a
            // reference with its own trait implementation and stored lifetime.
            return Ok((actual, 0));
        }
        let array = matches!(
            (source, target),
            (
                Some(Shape::Array(..) | Shape::DependentArray(..)),
                Some(Shape::Slice(_))
            )
        );
        if self.checker.for_lowir
            && let Some((site, diagnostic)) = context
        {
            use super::raw_pointer::Metadata;
            let nominal = matches!((source, target), (Some(Shape::Aggregate(_, a, ..)), Some(Shape::Aggregate(_, b, ..))) if a == b)
                && self.pointer_metadata(tail, site)? == Metadata::Thin
                && self.pointer_metadata(expected, site)? == Metadata::Length;
            if array || nominal {
                return Err(self.checker.error(
                    diagnostic,
                    "unsizing cannot follow implicit reference dereferences",
                ));
            }
        }
        if array {
            return Ok((actual, 0));
        }
        let dereferences = source_depth - depth;
        if first_shared.is_some_and(|index| index <= dereferences) {
            if let Some((_, diagnostic)) = context {
                return Err(self.checker.error(
                    diagnostic,
                    "cannot coerce a shared reference to a mutable reference",
                ));
            }
            return Ok((actual, 0));
        }
        let site = context.map(|(source, _)| self.reborrow_source(source));
        let mut result = actual;
        for _ in depth..source_depth {
            let Some(Shape::Reference(_, _, inner)) = self.shape(result).1 else {
                unreachable!()
            };
            if let Some(site) = site {
                self.adjusted(site, Adjustment::Dereference, inner);
            }
            result = inner;
        }
        Ok((result, dereferences))
    }

    fn reference_extent_site(
        &mut self,
        source: Site,
        diagnostic: Site,
        actual: Term,
        expected: Term,
    ) -> Site {
        if source == diagnostic
            && self.checker.graph.source_client()
            && let (Some(Shape::Array(_, from)), Some(Shape::Array(_, to))) =
                (self.shape(actual).1, self.shape(expected).1)
            && from != to
        {
            let borrow = self.transparent(source);
            if let Syntax::Unary(UnaryOp::Borrow | UnaryOp::BorrowMut, operand) =
                self.checker.syntax(borrow)
            {
                return self.transparent(borrow.child(operand));
            }
        }
        diagnostic
    }

    pub(super) fn relate_referents(
        &mut self,
        from: Reference,
        to: Reference,
        diagnostic: Site,
    ) -> Result<ReferenceRelation> {
        let relation = if to.mutable && !self.checker.flow.regions {
            Relation::Equal
        } else {
            Relation::Coerce
        };
        self.complete_object_referents(from.referent, to.referent, diagnostic)?;
        let (mut a, mut source) = self.shape(from.referent);
        let (mut b, mut target) = self.shape(to.referent);
        if a != b
            && self.checker.for_lowir
            && self.checker.graph.has_source_sysroot()
            && let (Some(left), Some(right)) = (a.concrete(), b.concrete())
            && let (Some(Shape::Projection(member, ls, ..)), Some(Shape::Projection(other, rs, ..))) =
                (source, target)
            && member == other
            && ls != rs
        {
            // A projected referent can be written through an impl's Self
            // even when the resulting reference uses the underlying type.
            let normalized = self.normalize_required_type(diagnostic, left)?;
            (a, source) = self.shape(normalized.into());
            if a != b {
                let normalized = self.normalize_required_type(diagnostic, right)?;
                (b, target) = self.shape(normalized.into());
            }
        }
        // A unique implementation can give a method returning &T a
        // concrete referent that must widen. If several inputs remain
        // possible, the expected object can determine T itself.
        if self.checker.for_lowir
            && matches!(target, Some(Shape::Object(..)))
            && self.scratch.terms.variable_class(a) == Some(Class::Any)
        {
            self.advance_dispatch_input(a)?;
            (a, source) = self.shape(a);
            if source.is_none()
                && let Some(Shape::Object(Region::Pending(_), bounds)) = target
                && b.concrete().is_some()
                && self.pending_dispatch_input(a)
            {
                // The impl determines how long the object lives. The
                // caller can borrow it for a shorter time, so infer the
                // method's object bound separately from the reborrow.
                let lifetime = self.region_var(diagnostic, RegionOrigin::Inference);
                let object = self
                    .checker
                    .typed
                    .types
                    .intern(Shape::Object(lifetime, bounds));
                self.unify(a, object.into(), diagnostic)?;
                (a, source) = self.shape(a);
            }
        }
        let (left, right, unsize) = match (source, target) {
            shapes if self.relate_abstract_storage(diagnostic, (a, b), shapes)? => {
                return Ok(ReferenceRelation {
                    nested_regions: true,
                    unsize: true,
                });
            }
            (Some(Shape::Array(a, _) | Shape::DependentArray(a, _)), Some(Shape::Slice(b))) => {
                (a, b, true)
            }
            (_, None) if a != b && self.scratch.terms.is_deferred_object(b) && source.is_some() => {
                self.defer_object_conversion(diagnostic, a, b, !to.mutable);
                return Ok(ReferenceRelation {
                    nested_regions: true,
                    unsize: true,
                });
            }
            (_, Some(Shape::Object(..)))
                if a != b
                    && self.checker.for_lowir
                    && self.scratch.terms.variable_class(a) != Some(Class::Any) =>
            {
                self.relate_object_storage(diagnostic, a, b.resolved_type()?, !to.mutable)?;
                return Ok(ReferenceRelation {
                    nested_regions: true,
                    unsize: true,
                });
            }
            (Some(Shape::Aggregate(_, nominal, _, args)), Some(Shape::Aggregate(_, want, ..)))
                if args != store::List::EMPTY
                    && self.checker.flow.loans
                    && nominal == want
                    && self.relate_storage_unsizing(a, b, diagnostic)? =>
            {
                return Ok(ReferenceRelation {
                    nested_regions: true,
                    unsize: true,
                });
            }
            _ => (a, b, false),
        };
        let nested_regions = left != right && self.relate(left, right, relation, diagnostic)?;
        Ok(ReferenceRelation {
            nested_regions,
            unsize,
        })
    }

    pub(super) fn complete_object_referents(
        &mut self,
        left: Term,
        right: Term,
        site: Site,
    ) -> Result<()> {
        let terms = &mut self.scratch.terms;
        if !terms.has_deferred_objects() {
            return Ok(());
        }
        let types = &mut self.checker.typed.types;
        terms
            .infer_object_match(types, left, right)
            .map_err(|failure| self.checker.error(site, failure.message()))?;
        self.infer_object_results(site, left, right)?;
        if !self.scratch.terms.is_deferred_object(right)
            && let Some((subject, target)) = self.deferred_object_pair(left, right)
        {
            self.scratch
                .terms
                .infer_object_match(&self.checker.typed.types, subject, target)
                .map_err(|failure| self.checker.error(site, failure.message()))?;
            self.infer_object_results(site, subject, target)?;
            if self.scratch.terms.is_deferred_object(target) {
                self.scratch
                    .terms
                    .finish_known(&mut self.checker.typed.types, target)
                    .map_err(|failure| self.checker.error(site, failure.message()))?;
            }
        }
        for term in [left, right] {
            if self.scratch.terms.is_deferred_object(term) {
                self.scratch
                    .terms
                    .finish_known(&mut self.checker.typed.types, term)
                    .map_err(|failure| self.checker.error(site, failure.message()))?;
            }
        }
        Ok(())
    }

    /// The least upper bound of two callables: distinct function items,
    /// function pointers and closures that capture nothing join at a function
    /// pointer.
    pub(super) fn function_join(
        &mut self,
        left: Term,
        lshape: Option<Shape<Term>>,
        right: Term,
        rshape: Option<Shape<Term>>,
    ) -> Option<Term> {
        match (lshape, rshape) {
            (Some(Shape::Item(ldef, l, la, ..)), Some(Shape::Item(rdef, r, ra, ..)))
                if ldef != rdef || la != ra =>
            {
                let r = self.item_join_signature(rdef, r);
                let signature =
                    if matches!(self.shape(r).1, Some(Shape::Function { unsafe_: true, .. })) {
                        r
                    } else {
                        self.item_join_signature(ldef, l)
                    };
                Some(signature)
            }
            (Some(Shape::Item(..)), Some(Shape::Function { .. }))
            | (
                Some(Shape::Function { unsafe_: false, .. }),
                Some(Shape::Function { unsafe_: true, .. }),
            ) => Some(right),
            (Some(Shape::Function { .. }), Some(Shape::Item(..))) => Some(left),
            // Distinct closures that capture nothing join at the function
            // pointer of their signature, as a closure and a function item
            // or pointer do. A capturing closure has no such pointer.
            (Some(Shape::Closure(l, signature, _, lenv)), Some(Shape::Closure(r, _, _, renv)))
                if l != r && lenv == UNIT.into() && renv == UNIT.into() =>
            {
                Some(signature)
            }
            (Some(Shape::Closure(.., env)), Some(Shape::Item(item, signature, ..)))
            | (Some(Shape::Item(item, signature, ..)), Some(Shape::Closure(.., env)))
                if env == UNIT.into() =>
            {
                Some(self.item_join_signature(item, signature))
            }
            (Some(Shape::Closure(.., env)), Some(Shape::Function { .. })) if env == UNIT.into() => {
                Some(right)
            }
            (Some(Shape::Function { .. }), Some(Shape::Closure(.., env))) if env == UNIT.into() => {
                Some(left)
            }
            _ => None,
        }
    }

    pub(super) fn reference_join(
        &mut self,
        left: Reference,
        right: Reference,
        site: Site,
    ) -> Result<Reference> {
        let referent = match (self.shape(left.referent).1, self.shape(right.referent).1) {
            (Some(Shape::Array(_, a)), Some(Shape::Array(_, b))) if a != b => {
                return Err(self.checker.error(site, "incompatible types"));
            }
            (Some(Shape::Array(..)), Some(Shape::Slice(_))) if left.mutable || !right.mutable => {
                right.referent
            }
            (Some(Shape::Array(..)), Some(Shape::Slice(_))) => {
                return Err(self.checker.error(site, "incompatible types"));
            }
            (Some(Shape::Slice(_)), Some(Shape::Array(..))) if left.mutable && !right.mutable => {
                return Err(self.checker.error(site, "incompatible types"));
            }
            _ if self.checker.for_lowir
                && self.prefers_wide_storage(left.referent, right.referent, site)? =>
            {
                if !left.mutable && right.mutable {
                    return Err(self.checker.error(site, "incompatible types"));
                }
                right.referent
            }
            _ if self.checker.for_lowir
                && left.mutable
                && !right.mutable
                && self.prefers_wide_storage(right.referent, left.referent, site)? =>
            {
                return Err(self.checker.error(site, "incompatible types"));
            }
            _ => left.referent,
        };
        Ok(Reference {
            mutable: left.mutable && right.mutable,
            referent,
            ..left
        })
    }

    // Two slices can borrow for different lengths of time, and so
    // can their elements. Let each arm constrain the shared element
    // type through normal variance and dereference coercions.
    pub(super) fn fresh_branch_reference(
        &mut self,
        site: Site,
        mut reference: Reference,
    ) -> Result<Term> {
        if !reference.mutable
            && self.checker.flow.regions
            && let Some(ty) = self.scratch.terms.find_root(reference.referent).concrete()
            && self.checker.typed.types.has_regions(ty)
            && matches!(self.checker.typed.types.get(ty), Shape::Slice(_))
        {
            reference.referent = self.fresh_operand_regions(site, ty)?.into();
        }
        Ok(self.fresh_reference_join(site, reference))
    }

    pub(super) fn fresh_reference_join(&mut self, site: Site, reference: Reference) -> Term {
        let region = self.region_var(site, RegionOrigin::Inference);
        let shape = Shape::Reference(reference.mutable, region, reference.referent);
        if self.defers_inline_reference() {
            self.scratch.terms.defer_structure(shape, &[])
        } else {
            self.scratch
                .terms
                .structure(&mut self.checker.typed.types, shape, &[])
        }
    }

    pub(super) fn record_reborrow(
        &mut self,
        source: Site,
        actual: (Term, Reference),
        expected: (Term, Reference),
        relation: ReferenceRelation,
        target: ReborrowTarget,
    ) -> FactResult<()> {
        self.record_dereferenced_reborrow(
            source,
            actual,
            expected,
            relation,
            (target, (actual.0, 0)),
        )?;
        Ok(())
    }

    pub(super) fn record_dereferenced_reborrow(
        &mut self,
        source: Site,
        (actual, from): (Term, Reference),
        (expected, to): (Term, Reference),
        relation: ReferenceRelation,
        (target, original): (ReborrowTarget, (Term, u32)),
    ) -> FactResult<()> {
        let same_region = from.region == to.region
            || self.deferred.field_borrow
                && self.scratch.trait_work.universal_alias(from.region)
                    == self.scratch.trait_work.universal_alias(to.region);
        if same_region
            && from.mutable == to.mutable
            && !(to.mutable && original.1 != 0)
            && !relation.nested_regions
            && !relation.unsize
            && target != ReborrowTarget::ReturnedCast
            && !(matches!(
                target,
                ReborrowTarget::ExplicitCast | ReborrowTarget::AnnotatedLocal
            ) && to.mutable)
            && !(target == ReborrowTarget::Result
                && to.mutable
                && self.projected_reference_result(source, expected))
            && !(self.checker.flow.regions && to.referent.concrete().is_none() && !target.joins())
        {
            return Ok(());
        }
        let arm = source;
        let source = if self.checker.requests.bodies && target != ReborrowTarget::OpaqueJoin {
            self.reborrow_source(source)
        } else {
            source
        };
        let moved_capture =
            (target == ReborrowTarget::Result && to.mutable && original.1 == 0 && !relation.unsize)
                .then(|| self.moved_capture_result(source, to.region))
                .flatten();
        if moved_capture == Some(true) {
            // The result takes the exclusive reference stored in the
            // closure. Keep the outlives edge from that reference and let
            // the ordinary value use consume the environment field.
            self.record_shape_coercion(source, actual, expected);
            return Ok(());
        }
        if self.checker.flow.regions && !self.checker.flow.loans && target.joins() {
            self.scratch.region_coercions.push((
                source,
                actual,
                expected,
                RegionCoercion::SameShape,
            ));
            return Ok(());
        }
        let region = self.region_var(source, RegionOrigin::Inference);
        let referent = self.scratch.terms.root(to.referent);
        let shape = Shape::Reference(to.mutable, region, referent);
        // The outer lifetime adjustment preserves the source referent
        // until its nested lifetime obligations apply.
        let nested = relation.nested_regions && !relation.unsize && !to.mutable;
        if nested {
            let captured_input = self.retain_captured_reference_input(source, from, to)?;
            let outer = Shape::Reference(to.mutable, to.region, from.referent);
            if captured_input
                || matches!(to.region, Region::Bound { depth: 0, .. })
                    && self.scratch.trait_work.universal_alias(to.region) == from.region
                    && self.scoped_reference_capture(from)?
            {
                // Keep the shortened outer reference and original referent
                // together before completing the nested reborrow.
                self.scratch
                    .terms
                    .structure(&mut self.checker.typed.types, outer, &[]);
            } else {
                let outer = self.scratch.terms.defer_structure(outer, &[]);
                self.scratch
                    .outer_reborrows
                    .push((output_index(self.scratch.adjustments.len())?, outer));
            }
        }
        let assumed_result = (target == ReborrowTarget::Result && !nested)
            .then(|| self.assumed_call_result_borrow(source, shape))
            .flatten();
        let borrow = if let Some(borrow) = assumed_result {
            borrow
        } else if !(nested
            || matches!(
                target,
                ReborrowTarget::DeferredArgument
                    | ReborrowTarget::InferredReceiverArgument
                    | ReborrowTarget::OpaqueResultArgument
            )
            || target == ReborrowTarget::Result && self.captured_signature_result(source).is_some())
            && actual.concrete().is_some()
            && expected.concrete().is_some()
        {
            self.scratch
                .terms
                .structure(&mut self.checker.typed.types, shape, &[])
        } else {
            self.scratch.terms.defer_structure(shape, &[])
        };
        if target == ReborrowTarget::InferredReceiverArgument {
            self.scratch
                .deferred_call_borrows
                .push(output_index(self.scratch.region_coercions.len())?);
        }
        if target == ReborrowTarget::OpaqueResultArgument {
            self.scratch
                .opaque_result_borrows
                .ensure()
                .push(output_index(self.scratch.region_coercions.len())?);
        }
        let proof_source = if self.checker.for_lowir && target == ReborrowTarget::InferredJoin {
            // An inferred mutable join compares the branch's referent
            // invariantly. Keep the arm while the adjustment uses its tail.
            arm
        } else {
            source
        };
        self.scratch.region_coercions.extend([
            (proof_source, actual, expected, RegionCoercion::Reborrow),
            (source, borrow, expected, RegionCoercion::SameShape),
        ]);
        if target.joins() {
            // The provisional join contributes region constraints. Branch
            // values flow directly to the declared result type.
            self.scratch.adjustments.push((
                source,
                PendingAdjustment::RegionReborrow(borrow),
                expected,
            ));
            return Ok(());
        }
        let kind = if target == ReborrowTarget::ReturnedCast {
            ReborrowKind::ReturnedCast
        } else if target == ReborrowTarget::ExplicitCast {
            ReborrowKind::Cast
        } else if relation.unsize {
            ReborrowKind::Unsize
        } else {
            ReborrowKind::Shorten
        };
        // Indexing still reborrows the element, even when FnOnce takes the
        // owned array. Keep the consuming capture and check the element loan.
        if moved_capture.is_none() {
            self.capture_reborrow(source, original, to.mutable)?;
        }
        self.adjusted(source, Adjustment::Reborrow(borrow, kind), expected);
        if relation.nested_regions && to.mutable {
            self.adjusted(source, Adjustment::Equality, expected);
        }
        Ok(())
    }

    pub(super) fn captured_signature_result(&self, source: Site) -> Option<Site> {
        let calls = self
            .scratch
            .local_projections
            .captured_signature_calls
            .as_ref()?;
        let source = self.reborrow_source(source);
        let Syntax::Call(callee, _) = self.checker.syntax(source) else {
            return None;
        };
        let callee = self.transparent(source.child(callee));
        calls.sites.contains_key(&callee).then_some(callee)
    }
}
