use super::{Body, DefId, Reference, Relation, Result, Shape, Site, Term, TypeId, terms};
use crate::names::source_bindings::Role;

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn deref_branch_join(
        &mut self,
        site: Site,
        operands: [(Site, Term, Option<Shape<Term>>); 2],
    ) -> Result<Option<Term>> {
        let [Some(left), Some(right)] = operands.map(|(_, _, shape)| Reference::from_shape(shape))
        else {
            return Ok(None);
        };
        let Some(target) = self.deref_branch_target(site, left, right)? else {
            return Ok(None);
        };
        let common = self.fresh_branch_reference(site, target)?;
        for (source, operand, _) in operands {
            self.coerce(operand, common, source, site)?;
        }
        Ok(Some(common))
    }

    // The lookup only picks a target. Each arm still needs the normal
    // coercion, which publishes selected methods and proves the borrows.
    pub(in crate::names::types::body) fn deref_branch_target(
        &mut self,
        site: Site,
        left: Reference,
        right: Reference,
    ) -> Result<Option<Reference>> {
        if left.referent == right.referent
            || !self.checker.for_lowir
            || self.checker.graph.role(Role::Deref).is_none()
        {
            return Ok(None);
        }
        let mutable = left.mutable && right.mutable;
        let left = Reference { mutable, ..left };
        let right = Reference { mutable, ..right };
        if !self.reference_targets_conflict(left, right, site)?
            || !self.reference_targets_conflict(right, left, site)?
        {
            return Ok(None);
        }
        let marker = if mutable {
            let Some(marker) = self.checker.graph.role(Role::DerefMut) else {
                return Ok(None);
            };
            Some(marker)
        } else {
            None
        };
        // A slice can constrain unresolved arguments of a nominal
        // source, for example the element type of a borrowed Vec. Use
        // the slice as a candidate and let coercion check Deref::Target.
        if self.checker.graph.has_source_sysroot() {
            for (from, to) in [(left, right), (right, left)] {
                if let (subject, Some(Shape::Aggregate(..))) = self.shape(from.referent)
                    && subject.concrete().is_none()
                    && matches!(self.shape(to.referent).1, Some(Shape::Slice(..)))
                    && self.available_deref(site, subject, mutable)?
                {
                    return Ok(Some(to));
                }
            }
        }
        // The branches can already fix every argument of a nominal
        // referent that is still represented as a local inference term.
        let Some(left_ty) = self.deref_join_subject(site, left.referent)? else {
            return Ok(None);
        };
        let Some(right_ty) = self.deref_join_subject(site, right.referent)? else {
            return Ok(None);
        };
        for (subject, to) in [(right_ty, left), (left_ty, right)] {
            if self.reaches_deref_target(site, subject, to, marker)? {
                return Ok(Some(to));
            }
        }
        Ok(None)
    }

    fn deref_join_subject(&mut self, site: Site, referent: Term) -> Result<Option<TypeId>> {
        match self.scratch.terms.root(referent).concrete() {
            Some(ty) => Ok(Some(ty)),
            None => self.known_method_subject(site, referent),
        }
    }

    fn reaches_deref_target(
        &mut self,
        site: Site,
        mut subject: TypeId,
        to: Reference,
        marker: Option<DefId>,
    ) -> Result<bool> {
        self.prepare_trait_assumptions()?;
        for _ in 0..128 {
            let lookup = self.scratch.deref_targets.get_or_insert_with(Box::default);
            let Some(target) = lookup.target(
                self.checker,
                site,
                &self.scratch.trait_work.assumptions,
                marker,
                subject,
            )?
            else {
                return Ok(false);
            };
            if !self.reference_targets_conflict(
                Reference {
                    referent: target.into(),
                    ..to
                },
                to,
                site,
            )? {
                return Ok(true);
            }
            subject = target;
        }
        Ok(false)
    }

    pub(in crate::names::types::body) fn coerce_reference_target(
        &mut self,
        (source, diagnostic): (Site, Site),
        (mut actual, mut shape): (Term, Option<Shape<Term>>),
        (expected, target): (Term, Option<Shape<Term>>),
        original: (Term, u32),
    ) -> Result<(Term, Option<Shape<Term>>)> {
        let Some(to) = Reference::from_shape(target) else {
            return Ok((actual, shape));
        };
        if !self.checker.for_lowir || self.checker.graph.role(Role::Deref).is_none() {
            return Ok((actual, shape));
        }
        let source = self.reborrow_source(source);
        for step in 0..128 {
            let Some(from) = Reference::from_shape(shape) else {
                return Ok((actual, shape));
            };
            if to.mutable && !from.mutable
                || !self.reference_targets_conflict(from, to, diagnostic)?
            {
                return Ok((actual, shape));
            }
            let Some(result) = self.coerce_deref_reference(
                source,
                from,
                to.mutable,
                (step == 0).then_some(original),
            )?
            else {
                return Ok((actual, shape));
            };
            let (result, _) = self.deref_coercion(result, expected, Some((source, diagnostic)))?;
            (actual, shape) = self.shape(result);
        }
        Err(self
            .checker
            .error(diagnostic, "dereference recursion limit exceeded"))
    }

    pub(in crate::names::types::body) fn reference_targets_conflict(
        &mut self,
        from: Reference,
        to: Reference,
        site: Site,
    ) -> Result<bool> {
        let (left, left_shape) = self.shape(from.referent);
        let (right, right_shape) = self.shape(to.referent);
        if left == right
            || left_shape.is_none()
            || matches!(right_shape, None | Some(Shape::Object(..)))
            || self.prefers_wide_storage(left, right, site)?
        {
            return Ok(false);
        }
        self.coercion_shapes_conflict(left, right, site)
    }

    pub(in crate::names::types::body) fn coercion_shapes_conflict(
        &mut self,
        left: Term,
        right: Term,
        site: Site,
    ) -> Result<bool> {
        let terms = &mut self.scratch.terms;
        let checkpoint = terms.checkpoint();
        let related = terms.relate(
            &self.checker.typed.types,
            left,
            right,
            Relation::Coerce,
            self.checker.flow.regions,
        );
        terms.resolve_checkpoint(checkpoint, false);
        match related {
            Err(terms::Failure::Budget) => {
                Err(self.checker.error(site, terms::Failure::Budget.message()))
            }
            Err(terms::Failure::Mismatch) => Ok(true),
            _ => Ok(false),
        }
    }
}
