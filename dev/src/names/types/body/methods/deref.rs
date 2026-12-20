use super::{Body, MethodSelection, ProbeMisses, Result, SelectedReceiver, Site, Term, Value};
use crate::names::source_bindings::Role;

impl Body<'_, '_> {
    pub(super) fn select_method_receiver(
        &mut self,
        site: Site,
        receiver: Site,
        name: crate::names::NameId,
        (actual, constructor, reachable): (Value, Option<Term>, bool),
        misses: &mut ProbeMisses,
    ) -> Result<Option<(MethodSelection, SelectedReceiver)>> {
        let allow_deref = self.checker.for_lowir && self.checker.graph.role(Role::Deref).is_some();
        let selected = self.select_dot_receiver(
            site,
            actual.term,
            name,
            constructor,
            allow_deref.then_some(&mut *misses),
        )?;
        if selected.is_some() {
            return Ok(selected);
        }
        // An associated result can be an alias with a projected default.
        // A method on the resulting value takes precedence over one found
        // after dereferencing it. Retry the original lookup with the
        // normalized arguments before considering a Deref target.
        if self.checker.for_lowir
            && let (root, Some(super::Shape::Aggregate(..))) = self.shape(actual.term)
            && let Some(ty) = root.concrete()
            && self.checker.typed.types.contains_projection(ty)
            && self.visible_trait_receiver(site, name)?
        {
            let normalized = self.normalize_required_type(site, ty)?;
            if normalized != ty
                && let Some(direct) = self.select_dot_receiver(
                    site,
                    normalized.into(),
                    name,
                    constructor,
                    allow_deref.then_some(&mut *misses),
                )?
            {
                return Ok(Some(direct));
            }
        }
        if !allow_deref {
            return Ok(None);
        }
        let mut subject = actual.term;
        for depth in 0..128 {
            let (owner, shape, references) = self.project_references(subject)?;
            if shape.is_none() {
                return Ok(None);
            }
            // Lookup uses Deref to find the target. The selected receiver
            // decides whether these place steps need DerefMut.
            let Some(target) = self.overloaded_deref(
                site,
                owner,
                (depth == 0).then_some((receiver, actual.term)),
                references,
                Some(super::call::PlaceDemand::Deferred),
                reachable && !actual.diverges,
            )?
            else {
                return Ok(None);
            };
            let selected =
                self.select_dot_receiver(site, target, name, None, Some(&mut *misses))?;
            if selected.is_some() {
                return Ok(selected);
            }
            subject = target;
        }
        Err(self
            .checker
            .error(site, "dereference recursion limit exceeded"))
    }
}
