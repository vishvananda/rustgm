use super::{
    Checker, Goal, LocalProjections, Missing, Region, Result, Selected, Shape, Site, Term, Terms,
};
use crate::names::types::FactResult;

impl LocalProjections {
    pub(in crate::names::types) fn rebase_callable_alias_inputs(&mut self, old: usize, new: usize) {
        if let Some(inputs) = self
            .uses
            .as_mut()
            .and_then(|uses| uses.captured_inputs.as_mut())
        {
            for (_, fact) in inputs.values_mut() {
                *fact = *fact - old + new;
            }
        }
    }

    pub(in crate::names::types) fn inferred_callable_alias_input(
        &self,
        terms: &Terms,
        result: Term,
    ) -> Option<(u32, Term)> {
        let index = *self.uses.as_ref()?.results.get(&result)?;
        let request = &self.requests[index as usize];
        let subject = request.goal.subject;
        (request.nesting != 0
            && matches!(&request.selected, Some(Selected::Implemented(selected)) if selected.separate_alias_input)
            && terms.variable_class(terms.find_root(subject)).is_some()
            && terms.variable_class(terms.find_root(result)).is_some())
        .then_some((index, subject))
    }

    pub(in crate::names::types) fn alias_initializer(
        &self,
        index: u32,
    ) -> FactResult<Option<Site>> {
        Ok(self.sites(&self.requests[index as usize])?.initializer)
    }

    pub(in crate::names::types) fn retain_callable_alias_input(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        (index, subject): (u32, Term),
        (view, fact): (Term, usize),
    ) -> Result<()> {
        if checker.inspect_traits {
            if let Some(site) = self.alias_initializer(index)? {
                self.uses
                    .as_mut()
                    .ok_or(Missing("recorded uses"))?
                    .captured_initializers
                    .get_or_insert_with(Box::default)
                    .insert(site);
            }
            let request = &self.requests[index as usize];
            let goal = Goal {
                subject: view,
                ..request.goal.clone()
            };
            if let Some(application) = goal
                .resolve(&mut checker.typed.types, terms)
                .map_err(|failure| checker.error(request.site, failure.message()))?
            {
                Self::original(checker, request.declaration, application);
                let types = &mut checker.typed.types;
                if let Shape::Reference(mutable, _, referent) = types.get(application.subject) {
                    types.intern(Shape::Reference(mutable, Region::Static, referent));
                }
            }
        }
        self.uses
            .as_mut()
            .ok_or(Missing("recorded uses"))?
            .captured_inputs
            .get_or_insert_with(Box::default)
            .entry(subject)
            .or_insert((view, fact));
        Ok(())
    }

    pub(in crate::names::types) fn take_captured_initializer(&mut self, site: Site) -> bool {
        self.uses
            .as_mut()
            .and_then(|uses| uses.captured_initializers.as_mut())
            .is_some_and(|initializers| initializers.remove(&site))
    }

    pub(in crate::names::types) fn callable_alias_input(
        &self,
        subject: Term,
    ) -> Option<(Term, usize)> {
        self.uses
            .as_ref()?
            .captured_inputs
            .as_ref()?
            .get(&subject)
            .copied()
    }

    pub(in crate::names::types) fn consume_callable_alias_input(
        &mut self,
        subject: Term,
    ) -> FactResult<()> {
        self.uses
            .as_mut()
            .ok_or(Missing("projection uses"))?
            .captured_inputs
            .as_mut()
            .ok_or(Missing("captured alias inputs"))?
            .remove(&subject);
        Ok(())
    }
}
