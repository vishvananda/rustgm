use super::regions::quantified;
use super::{
    Annotation, Children, DefId, LifetimeMode, Missing, NodeId, Predicate, Region, Result, Shape,
    Site, TypeId, generics, regions,
};

impl super::Checker<'_> {
    pub(super) fn check_quantified_lifetime(&self, generic: Site, bounds: Children) -> Result<()> {
        if self.children(generic, bounds).len() != 0 {
            return Err(self.error(
                generic,
                "bounds on a higher-ranked lifetime are not allowed",
            ));
        }
        Ok(())
    }
}

impl Annotation<'_, '_> {
    pub(super) fn advanced_bounds(&self) -> bool {
        self.checker.inspect_generics || self.checker.for_lowir
    }

    pub(super) fn with_quantifier(
        &mut self,
        source: Site,
        binders: Children,
        lower: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        let mut binder = self.checker.nominal_binder(source, binders)?;
        binder.mode = LifetimeMode::Predicate;
        let outer = self.frames.len();
        self.frames.push(binder);
        let previous = std::mem::replace(&mut self.quantifier_frame, self.frames.len());
        let start = self.predicates.len();
        let result = lower(self);
        self.quantifier_frame = previous;
        if result.is_err() {
            self.frames.truncate(outer);
            return result;
        }
        let binder = self.frames.pop().ok_or(Missing("active frame"))?;
        for (_, predicate) in &mut self.predicates[start..] {
            if matches!(predicate, Predicate::ForAll(_)) {
                return Err(self
                    .checker
                    .error(source, "nested lifetime quantification is not allowed"));
            }
            if let Predicate::ProjectionEq(left, right) = *predicate {
                let mut walk = regions::types::Walk::signature_export();
                let typed = &self.checker.typed;
                let inputs = walk.summary(typed, left).free.clone();
                if walk.any_free_region(typed, right, |region| {
                    matches!(region, Region::Bound { depth: 0, .. }) && !inputs.contains(&region)
                }) {
                    return Err(self.checker.error(
                        source,
                        "bound lifetime in an associated type equality must appear in a trait input",
                    ));
                }
            }
            let clause = quantified::Clause {
                regions: binder.next,
                predicate: *predicate,
            };
            if self.checker.for_lowir
                && let Predicate::Trait(goal) = clause.predicate
                && self.checker.graph.call_trait(goal.definition).is_some()
                && let [generics::Argument::Type(input)] =
                    self.checker.typed.types.arguments.get(goal.arguments)
                && input.concrete().is_some_and(|ty| {
                    matches!(self.checker.typed.types.get(ty), Shape::Function { .. })
                })
                && let Some(independent) =
                    clause.independent(&mut self.checker.typed.types, &mut self.substitutions)
            {
                // The signature owns its bound slots if the receiver and
                // trait application have no use of the outer binder.
                *predicate = independent;
            } else {
                *predicate = self.checker.typed.intern_quantified(clause);
            }
        }
        Ok(())
    }

    pub(super) fn lower_quantified_bound(
        &mut self,
        site: Site,
        (bound, name): (Site, NodeId),
        binders: Children,
        subject: Predicate,
        written: (bool, bool),
        template: Option<(DefId, TypeId)>,
    ) -> Result<()> {
        self.with_quantifier(bound, binders, |lower| {
            if lower.checker.inspect_generics
                && let Predicate::Type(ty, _) = subject
                && lower.checker.typed.types.has_regions(ty)
                && matches!(lower.checker.typed.types.get(ty), Shape::Projection(..))
                && lower.lower_captured_result_equations(
                    bound,
                    bound.child(name),
                    ty,
                    written,
                    template,
                )?
            {
                return Ok(());
            }
            let subject = quantified::rewrite(
                &mut lower.checker.typed.types,
                &mut lower.substitutions,
                subject,
                &shift_trait_subject,
            );
            lower.lower_single_bound(site, (bound, name), false, subject, written, template)
        })
    }
}

pub(super) fn shift_trait_subject(region: Region, nesting: u32) -> Region {
    match region {
        Region::Bound { depth, .. } if depth >= nesting => regions::substitute::shift(region, 1),
        _ => region,
    }
}
