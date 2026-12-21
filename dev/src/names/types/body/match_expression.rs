use super::super::declarations::generics::Argument;
use super::super::patterns::{Arm, Edges, Match, PatternId};
use super::select::PatternBorrow;
use super::{
    Adjustment, Body, Children, DefId, Missing, NEVER, PendingAdjustment, Reference,
    RegionCoercion, Result, Shape, Site, Syntax, Term, UnaryOp, Value,
};

const GUARD_MOVE: &str = "cannot move a non-Copy value out of a guard binding";

impl Body<'_, '_> {
    pub(super) fn match_expression(
        &mut self,
        site: Site,
        subject: Site,
        arms: Children,
        hint: Option<Term>,
        reachable: bool,
    ) -> Result<Value> {
        let demand = self.begin_binding_demand(subject, |body| {
            let checker = &body.checker;
            checker.children(site, arms).any(|arm| {
                checker.graph.unwrapped(arm).is_some_and(|arm| {
                    matches!(checker.syntax(arm), Syntax::Arm(pattern, ..)
                        if checker.binds_by_mutable_reference(arm.child(pattern)))
                })
            })
        });
        let file = self.checker.graph.modules.file(site.file);
        let arms = file
            .arena
            .children(arms)
            .filter_map(|node| self.checker.graph.unwrapped(site.child(node)));
        let scrutinee = self.expression_in_context(subject, None, reachable, true)?;
        if let Some(scope) = demand {
            self.finish_place_demand(scope, true)?;
        }
        // Reserve the enclosing arm range before any nested match appends
        // its arms. Select each pattern when visiting that arm's syntax.
        let start = self.checker.typed.patterns.arms.len();
        let unselected = self.pattern_end();
        for arm in arms {
            let Syntax::Arm(_, guard, value) = self.checker.syntax(arm) else {
                unreachable!();
            };
            self.checker.typed.patterns.arms.push(Arm {
                source: arm,
                pattern: unselected,
                guard: guard.map(|guard| arm.child(guard)),
                value: arm.child(value),
                useful: true,
            });
        }
        let end = self.checker.typed.patterns.arms.len();
        let input = if start == end {
            self.capture_place_access(
                subject,
                scrutinee.term,
                super::closure::CaptureAccess::Read,
            )?;
            scrutinee.term
        } else {
            self.scrutinee_type(subject, scrutinee)?
        };
        let mut borrow = PatternBorrow::None;
        // An open input can need a later arm's shape to type an earlier
        // guard or result. Select its patterns before checking expressions.
        let mut selected_through = start;
        if start != end && self.match_input_is_open(subject, input)? {
            while selected_through < end && self.scratch.terms.root(input).concrete().is_none() {
                let (_, arm_borrow) = self.select_match_arm(selected_through, input, subject)?;
                borrow = borrow.max(arm_borrow);
                selected_through += 1;
            }
        }
        let selected_end = self.pattern_end();
        let invalid = self.possibly_invalid_place(subject);
        self.checker.typed.patterns.matches.push(Match {
            source: site,
            input: subject,
            arms: Edges::new(start, end),
            uninhabited: false,
            work: 0,
            module: self.module,
            invalid,
            checked: false,
        });
        let provisional = if self.checker.flow.regions
            && start != end
            && let Some((expected, reference)) = hint.and_then(|term| {
                let (term, shape) = self.shape(term);
                Reference::from_shape(shape).map(|r| (term, r))
            }) {
            let common = self.fresh_reference_join(site, reference);
            self.scratch
                .region_coercions
                .push((site, expected, common, RegionCoercion::SameShape));
            Some(common)
        } else {
            None
        };
        // A borrow can supply a slice hint for array element inference. Keep
        // the match (including `?`) in its own storage so the reference can
        // then be coerced to a slice.
        let hint_shape = hint.and_then(|hint| self.shape(hint).1);
        let slice_hint = matches!(hint_shape, Some(Shape::Slice(_)));
        let mut result = if slice_hint { None } else { hint };
        // No arm can coerce its value into the hinted result. Keep
        // contextual constraints, but let an otherwise open result fall
        // back just as a diverging arm would.
        if start == end
            && let Some(expected) = result
        {
            self.scratch.terms.bottom(expected);
        }
        let infer_result = slice_hint || hint_shape.is_none();
        let join_mark = self.scratch.join_operands.len();
        let mut reference_join = None;
        let mut fresh_tuple = false;
        let mut distinct_references = false;
        let mut diverges = true;
        let reachable = reachable && !scrutinee.diverges;
        for index in start..end {
            let arm = self.checker.typed.patterns.arms[index];
            let (pattern, end_pattern) = if index < selected_through {
                let end_pattern = if index + 1 < selected_through {
                    self.checker.typed.patterns.arms[index + 1].pattern
                } else {
                    selected_end
                };
                (arm.pattern, end_pattern)
            } else {
                let (pattern, arm_borrow) = self.select_match_arm(index, input, subject)?;
                borrow = borrow.max(arm_borrow);
                (pattern, self.pattern_end())
            };
            if let Some(guard) = arm.guard {
                let mark = self.mark_guard_bindings(pattern, end_pattern);
                let reads = self.scratch.guard_reads.len();
                self.condition(arm.source, guard, reachable)?;
                self.finish_guard_reads(reads)?;
                for def in self.scratch.guard_binding_stack.drain(mark..) {
                    self.scratch.guard_bindings.remove(&def);
                }
            }
            let joining = infer_result && self.scratch.join_operands.len() != join_mark;
            let arm_hint = if joining { hint } else { result.or(hint) };
            let value = self.expression(arm.value, arm_hint, reachable)?;
            if index + 1 < end && selected_through != start {
                self.infer_match_write(site, value.term)?;
            }
            if self.checker.listing.types {
                self.record(arm.source, value.term, None, None);
            }
            if let Some(common) = provisional {
                self.match_join_obligations(arm.value, value.term, common)?;
                // Complete the common-reference obligations for every arm
                // before selecting the final contextual coercions.
                self.scratch.join_operands.push((arm.value, value.term));
            } else if joining {
                let (left, lshape) = self.shape(result.ok_or(Missing("result type"))?);
                let (right, rshape) = self.shape(value.term);
                if let Some(reference) = reference_join {
                    if left != right
                        && let Some(next) = Reference::from_shape(rshape)
                    {
                        reference_join =
                            Some(match self.deref_branch_target(site, reference, next)? {
                                Some(target) => target,
                                None => self.reference_join(reference, next, site)?,
                            });
                        distinct_references = true;
                    }
                } else if self.checker.for_lowir
                    && left != right
                    && self.nominal_branch_accepts_static((left, lshape), (right, rshape))
                {
                    result = Some(right);
                } else if let Some(common) =
                    self.fresh_nominal_join(site, (left, lshape), (right, rshape), None)
                {
                    result = Some(common);
                } else if !fresh_tuple
                    && left != right
                    && self.joins_tuple_storage(left, lshape)
                    && matches!(rshape, Some(Shape::Tuple(_)))
                {
                    if let Some(common) = self.fresh_tuple_storage(site, left)? {
                        result = Some(common);
                        fresh_tuple = true;
                    }
                } else {
                    result = Some(
                        if let Some(joined) = self.function_join(left, lshape, right, rshape) {
                            joined
                        } else {
                            self.raw_pointer_join((left, lshape), (right, rshape), site)?
                                .unwrap_or(left)
                        },
                    );
                }
                self.scratch.join_operands.push((arm.value, value.term));
            } else if infer_result
                && result.is_none_or(|result| self.shape(result).1.is_none())
                && {
                    let (term, shape) = self.shape(value.term);
                    match shape {
                        Some(
                            Shape::Item(..)
                            | Shape::Function { .. }
                            | Shape::Closure(..)
                            | Shape::Reference(..),
                        ) => true,
                        Some(Shape::Pointer(..)) => self.checker.for_lowir,
                        Some(shape @ Shape::Aggregate(..)) => {
                            self.checker.for_lowir
                                && self.checker.flow.regions
                                && self.nominal_arm_can_shorten(term, shape)
                        }
                        _ => self.joins_tuple_storage(term, shape),
                    }
                }
            {
                // A later arm can widen a function item or closure,
                // or shorten a borrow in the first arm.
                // Coerce each arm once after the target type is known.
                result = Some(value.term);
                reference_join = Reference::from_shape(self.shape(value.term).1);
                self.scratch.join_operands.push((arm.value, value.term));
            } else if let Some(expected) = result {
                self.coerce(value.term, expected, arm.value, site)?;
            } else if !self.is_never(value.term) {
                result = Some(value.term);
            }
            diverges &= value.diverges;
        }
        if !reachable {
            for arm in &self.checker.typed.patterns.arms[start..end] {
                self.checker
                    .dead_places
                    .pattern(subject, arm.pattern, arm.guard.is_some());
            }
        }
        self.record_pattern_promotion(subject, borrow)?;
        if let Some(reference) = reference_join.filter(|_| distinct_references) {
            result = Some(self.fresh_branch_reference(site, reference)?);
        }
        for index in join_mark..self.scratch.join_operands.len() {
            let (arm, value) = self.scratch.join_operands[index];
            self.coerce(value, result.ok_or(Missing("result type"))?, arm, site)?;
        }
        self.scratch.join_operands.truncate(join_mark);
        Ok(Value {
            term: result.unwrap_or(NEVER.into()),
            diverges: scrutinee.diverges || diverges,
        })
    }

    fn match_input_is_open(&mut self, subject: Site, input: Term) -> Result<bool> {
        let (root, shape) = self.shape(input);
        if root.concrete().is_some() || shape.is_none() {
            return Ok(root.concrete().is_none());
        }
        // The root can still be a structural term after all its fields
        // have resolved. Inspect its dependencies without interning a type
        // out of order or repeatedly walking the fields for each arm.
        let mut dependencies = Vec::new();
        self.scratch
            .terms
            .dependencies(
                &self.checker.typed.types,
                std::iter::once(Argument::Type(root)),
                &mut dependencies,
            )
            .map_err(|failure| self.checker.error(subject, failure.message()))?;
        Ok(!dependencies.is_empty())
    }

    fn select_match_arm(
        &mut self,
        index: usize,
        input: Term,
        subject: Site,
    ) -> Result<(PatternId, PatternBorrow)> {
        let source = self.checker.typed.patterns.arms[index].source;
        let Syntax::Arm(pattern, ..) = self.checker.syntax(source) else {
            unreachable!();
        };
        let (pattern, borrow) =
            self.select_subject_pattern(source.child(pattern), input, Some(subject))?;
        self.checker.typed.patterns.arms[index].pattern = pattern;
        Ok((pattern, borrow))
    }

    fn match_join_obligations(&mut self, source: Site, actual: Term, common: Term) -> Result<()> {
        let actual = if self.checker.flow.loans {
            self.deref_coercion(actual, common, None)?.0
        } else {
            actual
        };
        let (actual, shape) = self.shape(actual);
        let Some(reference) = Reference::from_shape(shape) else {
            return Ok(());
        };
        let target =
            Reference::from_shape(self.shape(common).1).ok_or(Missing("reference shape"))?;
        if !target.mutable || reference.mutable {
            if self.checker.for_lowir
                && self
                    .checker
                    .graph
                    .role(crate::names::source_bindings::Role::Deref)
                    .is_some()
                && self.reference_targets_conflict(reference, target, source)?
                && self.available_deref(source, reference.referent, target.mutable)?
            {
                // The contextual arm coercion owns the deref call and the
                // resulting borrow's relationship to the declared result.
                return Ok(());
            }
            self.relate_referents(reference, target, source)?;
            let adjusted = self.fresh_reference_join(source, target);
            self.scratch.region_coercions.extend([
                (source, actual, common, RegionCoercion::SameShape),
                (source, adjusted, common, RegionCoercion::SameShape),
            ]);
        }
        Ok(())
    }

    pub(super) fn place_definition(&self, mut site: Site) -> Option<DefId> {
        loop {
            site = self.transparent(site);
            match self.checker.syntax(site) {
                Syntax::Field(base, _) | Syntax::Index(base, _) => site = site.child(base),
                _ => return self.checker.references.get(&site).copied(),
            }
        }
    }

    pub(super) fn write_place_definition(&self, mut site: Site) -> Option<DefId> {
        if self.checker.flow.loans {
            loop {
                site = self.transparent(site);
                match self.checker.syntax(site) {
                    Syntax::Unary(crate::syntax::UnaryOp::Deref, base)
                    | Syntax::Field(base, _)
                    | Syntax::Index(base, _) => site = site.child(base),
                    _ => break,
                }
            }
        }
        self.place_definition(site)
    }

    pub(super) fn require_guard_copy(&mut self, site: Site, def: DefId, term: Term) -> Result<()> {
        if self.scratch.guard_bindings.contains(&def)
            && let Some(ty) = self.scratch.terms.root(term).concrete()
            && !self.checker.typed.types.is_copy(ty)
        {
            if matches!(self.checker.typed.types.get(ty), Shape::Reference(true, ..)) {
                // A guard reads its bindings through shared references. A
                // reference coercion reborrows through this one (`&*id`)
                // instead of moving it; the guard decides once it is checked.
                let adjustments = self.scratch.adjustments.len();
                self.scratch.guard_reads.push((site, adjustments));
                return Ok(());
            }
            return Err(self.checker.error(site, GUARD_MOVE));
        }
        Ok(())
    }

    /// Rejects each `&mut` guard binding value read since `mark` that no
    /// coercion reborrowed: the read moves the binding.
    fn finish_guard_reads(&mut self, mark: usize) -> Result<()> {
        for index in mark..self.scratch.guard_reads.len() {
            let (site, first) = self.scratch.guard_reads[index];
            let reborrowed =
                self.scratch
                    .adjustments
                    .iter()
                    .skip(first)
                    .any(|(source, adjustment, _)| {
                        matches!(
                            adjustment,
                            PendingAdjustment::Value(Adjustment::Reborrow(..))
                                | PendingAdjustment::RegionReborrow(_)
                        ) && self.reborrow_source(*source) == site
                    });
            if !reborrowed {
                return Err(self.checker.error(site, GUARD_MOVE));
            }
        }
        self.scratch.guard_reads.truncate(mark);
        Ok(())
    }

    pub(super) fn check_guard_projection(
        &mut self,
        site: Site,
        term: Term,
        place: bool,
    ) -> Result<()> {
        if !place
            && !self.scratch.guard_bindings.is_empty()
            && let Some(def) = self.place_definition(site)
        {
            self.require_guard_copy(site, def, term)?;
        }
        Ok(())
    }

    pub(super) fn possibly_invalid_place(&self, mut site: Site) -> bool {
        loop {
            site = self.transparent(site);
            match self.checker.syntax(site) {
                Syntax::Unary(UnaryOp::Deref, _) => return true,
                Syntax::Index(..)
                    if self
                        .scratch
                        .indexed_references
                        .as_ref()
                        .is_some_and(|indices| indices.contains(&site)) =>
                {
                    return true;
                }
                Syntax::Field(base, _) | Syntax::Index(base, _) => {
                    if self.checker.typed.autoderefs.contains_key(&site) {
                        return true;
                    }
                    site = site.child(base);
                }
                _ => return false,
            }
        }
    }
}
