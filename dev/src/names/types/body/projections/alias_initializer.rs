use super::{Body, Missing, Region, RegionFact, RegionOrigin, Result, Shape, Site, Term};

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn callable_alias_initializer(
        &mut self,
        expected: Term,
    ) -> Result<Option<Site>> {
        let (expected, Some(Shape::Function { parameters, .. })) = self.shape(expected) else {
            return Ok(None);
        };
        let Some(work) = self.scratch.local_projections.pending.as_deref() else {
            return Ok(None);
        };
        let types = &self.checker.typed.types;
        let terms = &mut self.scratch.terms;
        for index in 0..terms.list_len(types, expected, parameters) {
            let input = terms.list_child(types, expected, parameters, index);
            if let Some((index, _)) = work.inferred_callable_alias_input(terms, input)
                && let Some(site) = work.alias_initializer(index)?
            {
                return Ok(Some(site));
            }
        }
        Ok(None)
    }

    pub(in crate::names::types::body) fn open_callable_alias_inputs(
        &mut self,
        source: Site,
        signature: Term,
        expected: Term,
    ) -> Result<()> {
        if !(self.checker.inspect_traits || self.checker.for_lowir)
            || self.scratch.local_projections.pending.is_none()
            || expected.concrete().is_some()
        {
            return Ok(());
        }
        let (
            signature,
            Some(Shape::Function {
                parameters: from, ..
            }),
        ) = self.shape(signature)
        else {
            return Ok(());
        };
        let (expected, Some(Shape::Function { parameters: to, .. })) = self.shape(expected) else {
            return Ok(());
        };
        let types = &self.checker.typed.types;
        let terms = &self.scratch.terms;
        let count = terms
            .list_len(types, expected, to)
            .min(terms.list_len(types, signature, from));
        for input in 0..count {
            let types = &self.checker.typed.types;
            let terms = &mut self.scratch.terms;
            let actual = terms.list_child(types, signature, from, input);
            let result = terms.list_child(types, expected, to, input);
            let Some((index, subject)) = self
                .scratch
                .local_projections
                .pending
                .as_ref()
                .ok_or(Missing("pending work"))?
                .inferred_callable_alias_input(terms, result)
            else {
                continue;
            };
            let Some(Shape::Reference(false, capture, referent)) = self.shape(actual).1 else {
                continue;
            };
            let has_capture = if self.checker.inspect_traits {
                self.scratch.trait_work.is_universal_alias(capture)
            } else {
                matches!(capture, Region::Bound { depth: 1, .. })
            };
            if !has_capture || referent.concrete().is_none() {
                continue;
            }
            if let Some((view, _)) = self
                .scratch
                .local_projections
                .pending
                .as_ref()
                .and_then(|work| work.callable_alias_input(subject))
            {
                self.unify(result, view, source)?;
                continue;
            }
            // Reserve a region for the contravariant comparison. Only an
            // independently typed value can use this slot to settle Self.
            let fact = self.checker.typed.regions.len();
            let region = self.region_var(source, RegionOrigin::Inference);
            let fresh = self.scratch.terms.structure(
                &mut self.checker.typed.types,
                Shape::Reference(false, region, referent),
                &[],
            );
            self.unify(result, fresh, source)?;
            self.scratch
                .local_projections
                .pending
                .as_mut()
                .ok_or(Missing("pending work"))?
                .retain_callable_alias_input(
                    self.checker,
                    &mut self.scratch.terms,
                    (index, subject),
                    (fresh, fact),
                )?;
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn coerce_callable_alias_subject(
        &mut self,
        (actual, from): (Term, Option<Shape<Term>>),
        subject: Term,
        source: Site,
    ) -> Result<bool> {
        let Some(Shape::Reference(false, _, referent)) = from else {
            return Ok(false);
        };
        let Some((expected, index)) = self
            .scratch
            .local_projections
            .pending
            .as_ref()
            .and_then(|work| work.callable_alias_input(subject))
        else {
            return Ok(false);
        };
        let Some(Shape::Reference(false, _, target)) = self.shape(expected).1 else {
            unreachable!();
        };
        if self.shape(subject).1.is_some() || referent != target {
            return Ok(false);
        }
        self.unify(subject, expected, source)?;
        self.scratch
            .local_projections
            .pending
            .as_mut()
            .ok_or(Missing("pending work"))?
            .consume_callable_alias_input(subject)?;
        let RegionFact::Variable { source: origin, .. } = &mut self.checker.typed.regions[index]
        else {
            unreachable!();
        };
        // The value chooses this slot's source. It already has a shared
        // reference, so the ordinary conversion supplies its region edge.
        *origin = source;
        self.record_shape_coercion(source, actual, expected);
        Ok(true)
    }
}
