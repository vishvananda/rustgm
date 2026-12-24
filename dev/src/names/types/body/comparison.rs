use super::{
    BinaryOp, Body, COMPARISON, Class, DefId, Missing, Operation, PendingOp, Primitive,
    RegionCoercion, RegionOrigin, Relation, Result, Shape, Site, Syntax, Term, Value, closure,
    declarations, store, terms,
};
use crate::names::external::{ComparisonMethod, ComparisonTrait};
use crate::names::source_bindings::Role;
use declarations::generics::Argument;
use declarations::traits::Goal;
use declarations::traits::comparison::{ComparisonForward, forwarded_comparison};

impl Body<'_, '_> {
    pub(super) fn comparison_places(&self, op: BinaryOp) -> bool {
        op.precedence() == COMPARISON
            && (self.checker.for_lowir
                || self.checker.flow.patterns && matches!(op, BinaryOp::Eq | BinaryOp::Ne))
            && (self.checker.graph.comparison.is_some()
                || ComparisonMethod::from_binary(op)
                    .is_some_and(|method| self.source_comparison_trait(method).is_some()))
    }

    fn source_comparison_trait(&self, method: ComparisonMethod) -> Option<DefId> {
        let role = match method.owner() {
            ComparisonTrait::PartialEq => Role::PartialEq,
            ComparisonTrait::PartialOrd => Role::PartialOrd,
            _ => return None,
        };
        self.checker.graph.role(role)
    }

    pub(super) fn infer_comparison_referent(
        &mut self,
        site: Site,
        definition: DefId,
        subject: Term,
        from: Term,
        to: Term,
    ) -> Result<()> {
        self.prepare_trait_assumptions()?;
        let mut input = from;
        for _ in 0..128 {
            match self.probe_operator_input(site, definition, subject, input)? {
                Some(true) if input != from => return self.unify(to, input, site),
                Some(false) => {
                    let Some(Shape::Reference(_, _, referent)) = self.shape(input).1 else {
                        return Ok(());
                    };
                    input = referent;
                }
                _ => return Ok(()),
            }
        }
        Err(self
            .checker
            .error(site, "dereference recursion limit exceeded"))
    }

    pub(super) fn comparison_constructor_context(
        &mut self,
        site: Site,
        op: BinaryOp,
        lhs: Term,
        rhs: Site,
    ) -> Result<Option<Term>> {
        let rhs = self.transparent(rhs);
        let Syntax::Call(callee, _) = self.checker.syntax(rhs) else {
            return Ok(None);
        };
        let method =
            ComparisonMethod::from_binary(op).ok_or(Missing("trait method for a comparison"))?;
        let Some(definition) = self.source_comparison_trait(method) else {
            return Ok(None);
        };
        let callee = self.transparent(rhs.child(callee));
        let Some(&(declared, _)) = self
            .checker
            .references
            .get(&callee)
            .and_then(|def| self.checker.typed.aggregates.constructors.get(def))
        else {
            return Ok(None);
        };
        let Shape::Aggregate(_, nominal, _, arguments) = self.checker.typed.types.get(declared)
        else {
            return Ok(None);
        };
        if arguments == store::List::EMPTY {
            return Ok(None);
        }
        if self.shape(lhs).1.is_none() {
            self.advance_callable_traits()?;
        }
        if self.shape(lhs).1.is_none() {
            return Ok(None);
        }
        if !self.checker.typed.traits.schemas.contains_key(&definition) {
            self.checker.demand_imported_declaration(definition, site)?;
        }
        self.checker.require_trait_environment(definition)?;
        let Some(expected) = self.infer_operator_input(site, definition, lhs)? else {
            return Ok(None);
        };
        if !matches!(self.shape(expected).1, Some(Shape::Aggregate(_, id, ..)) if id == nominal) {
            return Ok(None);
        }
        // Pass the selected RHS type into the constructor so its arguments
        // can coerce before the aggregate type is fixed. The operator borrows
        // the left operand through a supertype, so the hint takes fresh
        // regions instead of the left operand's own.
        let known = self
            .scratch
            .terms
            .finish_known(&mut self.checker.typed.types, expected)
            .map_err(|failure| self.checker.error(site, failure.message()))?;
        // An open argument would take the lifetime of the constructor's
        // payload before the comparison has borrowed it.
        let Some(ty) = known else {
            return Ok(None);
        };
        Ok(Some(self.fresh_operand_regions(site, ty)?.into()))
    }

    pub(super) fn comparison_call(
        &mut self,
        site: Site,
        op: BinaryOp,
        operands: [(Site, Value); 2],
        reachable: bool,
    ) -> Result<Option<Value>> {
        let [(_, lhs), (_, rhs)] = operands;
        let (mut left, mut right) = (self.shape(lhs.term), self.shape(rhs.term));
        if self.checker.graph.has_source_sysroot() && self.open_comparison_inputs([left, right]) {
            // An earlier callable's trait inputs can determine a pattern
            // binding that still appears untyped at the comparison.
            self.advance_callable_traits()?;
            (left, right) = (self.shape(lhs.term), self.shape(rhs.term));
        }
        let (left_shape, right_shape) = (left.1, right.1);
        let scalar = |shape| match shape {
            Some(Shape::Primitive(primitive)) => primitive != Primitive::Str,
            None => true,
            _ => false,
        };
        if self.is_never(lhs.term)
            || self.is_never(rhs.term)
            || scalar(left_shape)
                && scalar(right_shape)
                && !self.has_deferred_constant(operands[1].0)
                && !(self.checker.graph.has_source_sysroot()
                    && self.open_comparison_inputs([left, right]))
            || matches!(
                (left_shape, right_shape),
                (Some(Shape::Pointer(..)), Some(Shape::Pointer(..)))
            )
            || matches!((left_shape, right_shape), (Some(Shape::Tuple(a)), Some(Shape::Tuple(b))) if a == store::List::EMPTY && b == a)
        {
            return Ok(None);
        }
        let method =
            ComparisonMethod::from_binary(op).ok_or(Missing("trait method for a comparison"))?;
        let source = self.source_comparison_trait(method);
        let (definition, declaration) = if let Some(definition) = source {
            if !self.checker.typed.traits.schemas.contains_key(&definition) {
                self.checker.demand_imported_declaration(definition, site)?;
            }
            self.checker.require_trait_environment(definition)?;
            let declaration = self
                .checker
                .graph
                .names
                .find(method.name())
                .and_then(|name| {
                    self.checker
                        .typed
                        .traits
                        .method_names
                        .get(&(definition, name))
                })
                .copied()
                .ok_or_else(|| {
                    self.checker.error(
                        site,
                        "source comparison trait is missing its operator method",
                    )
                })?;
            (definition, declaration)
        } else {
            self.checker.reserve_comparison()?;
            let header = self
                .checker
                .graph
                .comparison
                .as_ref()
                .ok_or(Missing("comparison operators"))?;
            (
                header
                    .declaration(method.owner())
                    .ok_or(Missing("trait declaration"))?
                    .definition,
                header.method(method)?,
            )
        };
        if self.checker.for_lowir
            && matches!(left_shape, Some(Shape::Pointer(..)))
            && matches!(right_shape, Some(Shape::Reference(..)))
        {
            // An explicit comparison against a reference takes precedence.
            // Otherwise the builtin pointer comparison coerces its RHS.
            self.prepare_trait_assumptions()?;
            if self.probe_operator_input(site, definition, lhs.term, rhs.term)? == Some(false) {
                return Ok(None);
            }
        }
        let (subject, other) = if source.is_none() && method.owner() == ComparisonTrait::PartialOrd
        {
            match self.nominal_comparison_views(
                site,
                operands,
                Some((definition, method.owner())),
            )? {
                Some(views) => views,
                None => self.common_comparison_view(site, operands, true)?,
            }
        } else if source.is_some()
            && matches!(
                (left_shape, right_shape),
                (Some(Shape::Tuple(_)), Some(Shape::Tuple(_)))
            )
        {
            self.common_comparison_view(site, operands, false)?
        } else if source.is_some() {
            match self.nominal_comparison_views(site, operands, None)? {
                Some(views) => views,
                None => (
                    lhs.term,
                    self.coerce_comparison_rhs(site, definition, lhs.term, operands[1])?,
                ),
            }
        } else if method.owner() == ComparisonTrait::PartialEq {
            let views = self
                .nominal_comparison_views(site, operands, Some((definition, method.owner())))?
                .unwrap_or((lhs.term, rhs.term));
            let inputs = [self.shape(views.0), self.shape(views.1)];
            self.infer_derived_comparison_input(site, definition, inputs)?;
            views
        } else {
            (lhs.term, rhs.term)
        };
        if source.is_some()
            && self.scratch.closure_body
            && matches!(
                left_shape,
                None | Some(Shape::Primitive(
                    Primitive::Integer(_) | Primitive::Float(_)
                ))
            )
            && (right_shape.is_none()
                && self.scratch.terms.variable_class(right.0) == Some(Class::Any)
                || left_shape.is_none()
                    && self.scratch.terms.variable_class(left.0) == Some(Class::Any)
                    && matches!(
                        right_shape,
                        Some(Shape::Primitive(
                            Primitive::Integer(_) | Primitive::Float(_)
                        ))
                    ))
        {
            // A unique comparison header may constrain a closure input
            // before an enclosing call defaults its literal argument. Keep
            // the ordinary comparison obligation and do not guess the RHS.
            if left_shape.is_some()
                && let Some(expected) = self.infer_operator_input(site, definition, subject)?
            {
                self.unify(other, expected, site)?;
            } else {
                self.scratch
                    .deferred_numeric_operands
                    .ensure()
                    .push((site, definition, subject, other, None));
            }
        }
        self.finish_comparison_call(
            site,
            operands,
            reachable,
            (definition, declaration),
            (subject, other),
        )
    }

    fn finish_comparison_call(
        &mut self,
        site: Site,
        operands: [(Site, Value); 2],
        reachable: bool,
        (definition, declaration): (DefId, DefId),
        (subject, other): (Term, Term),
    ) -> Result<Option<Value>> {
        let goal = Goal {
            definition,
            subject,
            lifetimes: store::List::EMPTY,
            arguments: vec![Argument::Type(other)],
            assumption_only: false,
            origin: None,
        };
        for (operand, value) in operands {
            self.check_static_reference(operand, operand)?;
            self.capture_place_access(operand, value.term, closure::CaptureAccess::Read)?;
            self.record_place_promotion(operand)?;
        }
        self.prepare_trait_assumptions()?;
        if self.scratch.closure_body
            && self.checker.graph.has_source_sysroot()
            && self.scratch.terms.find_root(subject).concrete().is_some()
            && self.scratch.terms.find_root(other).concrete().is_none()
        {
            // A reference or tuple can hide an unsuffixed literal from the
            // enclosing call. Let the comparison constrain it before numeric
            // fallback. Retain the normal obligation for final selection.
            self.prove_body_trait(site, &goal)?;
        }
        let item = self
            .trait_declaration_item(site, declaration, goal, None, (false, None), None)?
            .term;
        let diverges = operands.iter().any(|(_, value)| value.diverges);
        let (item, signature, result) = self.invoke_operator(site, item, reachable && !diverges)?;
        self.scratch.operations.push((
            site,
            PendingOp::Known(Operation::ComparisonCall(item, signature)),
        ));
        Ok(Some(Value {
            term: result,
            diverges,
        }))
    }

    fn infer_derived_comparison_input(
        &mut self,
        site: Site,
        definition: DefId,
        [left, right]: [(Term, Option<Shape<Term>>); 2],
    ) -> Result<()> {
        let (Some(Shape::Aggregate(def, a, ..)), Some(Shape::Aggregate(_, b, ..))) =
            (left.1, right.1)
        else {
            return Ok(());
        };
        if a != b
            || self.checker.typed.aggregates.nominals[a as usize]
                .derives
                .equality
                & super::super::equality::PARTIAL_EQ
                == 0
                && !self.checker.library_equality_product(def)
        {
            return Ok(());
        }
        let mut known = [left.0.concrete(), right.0.concrete()];
        if known == [None, None] {
            for (ty, term) in known.iter_mut().zip([left.0, right.0]) {
                *ty = self
                    .scratch
                    .terms
                    .finish_known(&mut self.checker.typed.types, term)
                    .map_err(|failure| self.checker.error(site, failure.message()))?;
            }
        }
        let (known, open) = match known {
            [Some(known), None] => (known, right.0),
            [None, Some(known)] => (known, left.0),
            _ => return Ok(()),
        };
        if !self
            .checker
            .has_comparison_source_candidates(definition, known)
        {
            self.unify(open, known.into(), site)?;
        }
        Ok(())
    }

    fn open_comparison_inputs(&self, operands: [(Term, Option<Shape<Term>>); 2]) -> bool {
        operands.into_iter().any(|(root, shape)| {
            shape.is_none() && self.scratch.terms.variable_class(root) == Some(Class::Any)
        })
    }

    fn coerce_comparison_rhs(
        &mut self,
        site: Site,
        definition: DefId,
        left: Term,
        (source, right): (Site, Value),
    ) -> Result<Term> {
        let (left_shape, right_shape) = (self.shape(left).1, self.shape(right.term).1);
        let Some(Shape::Reference(right_mutable, _, pointee)) = right_shape else {
            return Ok(right.term);
        };
        if left_shape.is_none() {
            return Ok(right.term);
        }
        self.prepare_trait_assumptions()?;
        if self.probe_operator_input(site, definition, left, right.term)? != Some(false) {
            return Ok(right.term);
        }
        if matches!(left_shape, Some(Shape::Reference(false, ..))) && right_mutable {
            let region = self.region_var(source, RegionOrigin::Inference);
            let shared = self.scratch.terms.structure(
                &mut self.checker.typed.types,
                Shape::Reference(false, region, pointee),
                &[],
            );
            if self.probe_operator_input(site, definition, left, shared)? == Some(true) {
                self.coerce(right.term, shared, source, site)?;
                return Ok(shared);
            }
        }
        if let Some(expected) = self.infer_operator_input(site, definition, left)? {
            self.coerce(right.term, expected, source, site)?;
            return Ok(expected);
        }
        Ok(right.term)
    }

    fn common_comparison_view(
        &mut self,
        site: Site,
        operands: [(Site, Value); 2],
        sequence: bool,
    ) -> Result<(Term, Term)> {
        let originals = (operands[0].1.term, operands[1].1.term);
        let terms = &mut self.scratch.terms;
        let mut known = [None; 2];
        for (slot, input) in known.iter_mut().zip([originals.0, originals.1]) {
            *slot = terms.root(input).concrete();
            if !sequence && slot.is_none() {
                // Constructors inside a tuple can still be represented
                // by deferred nodes after all their inputs are known.
                *slot = terms
                    .finish_known(&mut self.checker.typed.types, input)
                    .map_err(|failure| self.checker.error(site, failure.message()))?;
            }
        }
        let [Some(left), Some(right)] = known else {
            if sequence {
                return Ok(originals);
            }
            // A tuple can still have an unsuffixed literal when the
            // comparison chooses the lifetime of another field. Borrow
            // both tuples through fresh views. Preserve the open fields
            // for PartialEq or PartialOrd to relate before fallback.
            let mut views = [originals.0, originals.1];
            for (view, (operand, value)) in views.iter_mut().zip(operands) {
                if let Some(fresh) = self.fresh_tuple_storage(site, value.term)? {
                    self.scratch.region_coercions.push((
                        operand,
                        value.term,
                        fresh,
                        RegionCoercion::SameShape,
                    ));
                    *view = fresh;
                }
            }
            return Ok((views[0], views[1]));
        };
        let types = &self.checker.typed.types;
        if left == right
            || !types.has_regions(left)
            || !types.has_regions(right)
            || sequence
                && !forwarded_comparison(
                    ComparisonTrait::PartialOrd,
                    types.get(left),
                    Some(types.get(right)),
                    |ty| Some(types.get(ty)),
                )
                .is_some_and(|(kind, ..)| kind == ComparisonForward::Sequence)
        {
            return Ok(originals);
        }
        match terms.relate(types, left.into(), right.into(), Relation::Coerce, true) {
            Ok(()) => {}
            Err(terms::Failure::Budget) => {
                return Err(self.checker.error(site, terms::Failure::Budget.message()));
            }
            Err(_) => return Ok(originals),
        }
        // Compare both places through one short-lived view. The usual
        // variance check constrains invariant element positions in both
        // directions while leaving the operands' own types intact.
        // Tuple fields can themselves carry borrows, as in
        // (Option<&str>, Option<&str>). Freshen their nested regions.
        let common = self.fresh_operand_regions(site, left)?;
        for (operand, value) in operands {
            self.scratch.region_coercions.push((
                operand,
                value.term,
                common.into(),
                RegionCoercion::SameShape,
            ));
        }
        Ok((common.into(), common.into()))
    }

    fn nominal_comparison_views(
        &mut self,
        site: Site,
        operands: [(Site, Value); 2],
        builtin: Option<(DefId, ComparisonTrait)>,
    ) -> Result<Option<(Term, Term)>> {
        let roots = operands.map(|(_, value)| self.scratch.terms.root(value.term));
        let mut originals = roots.map(Term::concrete);
        // A library collection can compare with a borrowed array of
        // elements. The impl relates their element types even though the
        // two containers have different heads.
        let array_rhs = builtin.is_none()
            && matches!(self.shape(roots[1]).1, Some(Shape::Array(..)))
            && matches!(self.shape(roots[0]).1, Some(Shape::Aggregate(..)));
        if roots[0] != roots[1] && originals.contains(&None) {
            // An inferred constructor can have a known nominal head before
            // its arguments are interned. Complete same-owner operands before
            // trait selection relates their regions.
            let (mut left, mut right) = (roots[0], roots[1]);
            loop {
                match (self.shape(left).1, self.shape(right).1) {
                    (Some(Shape::Reference(lm, _, lp)), Some(Shape::Reference(rm, _, rp)))
                        if lm == rm =>
                    {
                        (left, right) = (lp, rp);
                    }
                    (Some(Shape::Aggregate(_, a, ..)), Some(Shape::Aggregate(_, b, ..)))
                        if a == b =>
                    {
                        break;
                    }
                    _ if array_rhs => break,
                    _ => return Ok(None),
                }
            }
            for (original, root) in originals.iter_mut().zip(roots) {
                if original.is_none() {
                    *original = self
                        .scratch
                        .terms
                        .finish_known(&mut self.checker.typed.types, root)
                        .map_err(|failure| self.checker.error(site, failure.message()))?;
                }
            }
        }
        let [Some(left), Some(right)] = originals else {
            // A comparison can infer an open element from a borrowed
            // operand, as in `let mut prev = None; prev == Some("x")`.
            // Infer from the borrow, so storing a shorter-lived reference
            // in prev later does not require it to be static.
            let index = usize::from(originals[0].is_none());
            if !array_rhs
                && let Some(known) = originals[index]
                && self.checker.typed.types.has_regions(known)
            {
                let (operand, value) = operands[index];
                let mut views = roots;
                views[index] = self.fresh_operand_regions(site, known)?.into();
                self.scratch.region_coercions.push((
                    operand,
                    value.term,
                    views[index],
                    RegionCoercion::SameShape,
                ));
                let open = 1 - index;
                if let Some(view) = self.open_comparison_view(site, roots[open], roots[index]) {
                    let (operand, value) = operands[open];
                    self.scratch.region_coercions.push((
                        operand,
                        value.term,
                        view,
                        RegionCoercion::SameShape,
                    ));
                    views[open] = view;
                }
                return Ok(Some((views[0], views[1])));
            }
            return Ok(None);
        };
        let types = &self.checker.typed.types;
        if left == right || !types.has_regions(left) || !types.has_regions(right) {
            return Ok(None);
        }
        if array_rhs {
            return self
                .borrow_comparison_views(site, operands, [left, right], true)
                .map(Some);
        }
        let (mut a, mut b) = (left, right);
        loop {
            match (types.get(a), types.get(b)) {
                (Shape::Reference(am, _, ap), Shape::Reference(bm, _, bp)) if am == bm => {
                    (a, b) = (ap, bp);
                }
                (Shape::Aggregate(_, an, ..), Shape::Aggregate(_, bn, ..))
                    if an == bn && a != b =>
                {
                    break;
                }
                _ => return Ok(None),
            }
        }
        // A derived or library product compares two values of one type, so
        // both operands share one view. An authored implementation chooses
        // its own right-hand type, as a source trait does.
        let authored = builtin.is_none_or(|(definition, _)| {
            [left, a].into_iter().any(|ty| {
                self.checker
                    .has_comparison_source_candidates(definition, ty)
            })
        });
        if !authored {
            let derived = self
                .checker
                .derived_equality(ComparisonTrait::PartialEq, a, Some(a))
                .is_some();
            let library = matches!(types.get(a), Shape::Aggregate(def, ..) if self.checker.library_equality_product(def));
            let equality = builtin.is_some_and(|(_, owner)| owner == ComparisonTrait::PartialEq);
            if !(equality && (derived || library)) {
                return Ok(None);
            }
        }
        match self
            .scratch
            .terms
            .relate(types, left.into(), right.into(), Relation::Coerce, true)
        {
            Ok(()) => {}
            Err(terms::Failure::Budget) => {
                return Err(self.checker.error(site, terms::Failure::Budget.message()));
            }
            Err(_) => return Ok(None),
        }
        self.borrow_comparison_views(site, operands, [left, right], authored)
            .map(Some)
    }

    // In `&result.as_ref() == &Ok(item)` the error type is still open,
    // but the success field already borrows from the iterator. Compare
    // that field through a fresh covariant view too. Equating its region
    // with the iterator's would keep the local borrow across iterations.
    fn open_comparison_view(
        &mut self,
        site: Site,
        mut open: Term,
        mut known: Term,
    ) -> Option<Term> {
        let mut shared = Vec::new();
        loop {
            let left = self.shape(open);
            let right = self.shape(known);
            if let (Some(Shape::Reference(false, region, a)), Some(Shape::Reference(false, _, b))) =
                (left.1, right.1)
            {
                shared.push(region);
                (open, known) = (a, b);
                continue;
            }
            let mut view = self.fresh_nominal_join(site, left, right, None)?;
            for region in shared.into_iter().rev() {
                view = self
                    .scratch
                    .terms
                    .defer_structure(Shape::Reference(false, region, view), &[]);
            }
            return Some(view);
        }
    }

    fn borrow_comparison_views(
        &mut self,
        site: Site,
        operands: [(Site, Value); 2],
        [left, right]: [super::TypeId; 2],
        authored: bool,
    ) -> Result<(Term, Term)> {
        // Operators borrow both places. Give their referents independent
        // views so the selected impl can choose which lifetimes to equate.
        let view = self.fresh_operand_regions(site, left)?;
        let right = if authored {
            self.fresh_operand_regions(site, right)?
        } else {
            view
        };
        let views = [view, right];
        for ((operand, value), view) in operands.into_iter().zip(views) {
            self.scratch.region_coercions.push((
                operand,
                value.term,
                view.into(),
                RegionCoercion::SameShape,
            ));
        }
        Ok((views[0].into(), views[1].into()))
    }
}
