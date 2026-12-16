use super::{Body, MethodSelection, Result, SelectedReceiver, Site, Term, Value};
use crate::names::source_bindings::Role;

impl Body<'_, '_> {
    pub(super) fn select_method_receiver(
        &mut self,
        site: Site,
        receiver: Site,
        name: crate::names::NameId,
        (actual, constructor, reachable): (Value, Option<Term>, bool),
        inherent_mismatch: &mut bool,
    ) -> Result<Option<(MethodSelection, SelectedReceiver)>> {
        let allow_deref = self.checker.for_lowir && self.checker.graph.role(Role::Deref).is_some();
        let selected = self.select_dot_receiver(
            site,
            actual.term,
            name,
            constructor,
            allow_deref.then_some(&mut *inherent_mismatch),
        )?;
        if selected.is_some() || !allow_deref {
            return Ok(selected);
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
                self.select_dot_receiver(site, target, name, None, Some(&mut *inherent_mismatch))?;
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
