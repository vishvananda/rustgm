//! Projection queries wait for the exact local authored closure when needed.
use super::{Checker, ClosureId, Error, Query, Task, WatchId};
use crate::{
    support::retained::Growth,
    types::infer::{Constructor, Error as Inference},
};

impl Checker<'_> {
    pub(super) fn pending_lending_projection(
        &mut self,
        query: &Query,
    ) -> Result<Option<ClosureId>, Error> {
        let Some(scheduler) = &self.state.closures else {
            return Ok(None);
        };
        if scheduler.lending_children.is_empty() {
            return Ok(None);
        }
        let input = match query.task {
            Task::Normalize { input, .. } | Task::Symbolic { input, .. } => input,
            Task::Contract(_) => return Ok(None),
        };
        if !self
            .state
            .infer
            .is_projection_root(&self.facts.types, input)
            .map_err(|e| self.error(query.node, e))?
        {
            return Ok(None);
        }
        let application = self
            .state
            .infer
            .projection_application(&self.facts.types, input)
            .map_err(|e| self.error(query.node, e))?;
        let identity = match self
            .state
            .infer
            .head(&self.facts.types, application.predicate.subject())
        {
            Ok(Some(Constructor::Closure(identity, _))) => identity,
            Ok(_) | Err(Inference::Unresolved | Inference::Normalization) => return Ok(None),
            Err(error) => return Err(self.error(query.node, error)),
        };
        if !scheduler
            .lending_children
            .get(&identity)
            .is_some_and(|(parent, _)| *parent == scheduler.active)
        {
            return Ok(None);
        }
        let Some((trait_, _)) = application.predicate.trait_arguments() else {
            return Ok(None);
        };
        Ok(
            crate::sema::traits::callables::asynchronous::kind(self.facts, trait_)
                .map_err(|reason| self.error(query.node, reason))?
                .map(|_| identity),
        )
    }

    pub(super) fn park_lending_projection(
        &mut self,
        watch: WatchId,
        query: Query,
        child: ClosureId,
    ) -> Result<(), Error> {
        let node = query.node;
        self.state
            .notifications
            .clear_projection_hints(&mut self.state.infer, watch)
            .map_err(|reason| self.error(node, reason))?;
        self.state
            .infer
            .cancel_watch(watch)
            .map_err(|e| self.error(node, e))?;
        let waits = &self
            .state
            .projections
            .data
            .get_or_insert_with(Default::default)
            .lending_waits;
        let map = Growth::map::<ClosureId, Vec<Query>>(waits.len(), waits.capacity(), 1);
        let rows = waits.get(&child);
        let (len, capacity) = rows.map_or((0, 0), |rows| (rows.len(), rows.capacity()));
        let queue = Growth::vector::<Query>(len, capacity, 1);
        self.facts
            .charge_caller_inputs(
                map.work.saturating_add(queue.work),
                map.bytes.saturating_add(queue.bytes),
            )
            .map_err(|reason| self.error(node, reason))?;
        self.state
            .projections
            .data
            .get_or_insert_with(Default::default)
            .lending_waits
            .entry(child)
            .or_default()
            .push(query);
        Ok(())
    }

    pub(in crate::sema::bodies) fn wake_lending_projections(
        &mut self,
        child: ClosureId,
    ) -> Result<(), Error> {
        let Some(waiting) = self
            .state
            .projections
            .data
            .as_mut()
            .and_then(|data| data.lending_waits.remove(&child))
        else {
            return Ok(());
        };
        if self.facts.declared_lending_result(child).is_none() {
            return Err(self.error(
                self.state.body.node,
                "lending source did not publish its Future",
            ));
        }
        for query in waiting {
            let node = query.node;
            let (Task::Normalize { input, .. } | Task::Symbolic { input, .. }) = query.task else {
                return Err(self.error(node, "lending source retained a non-projection query"));
            };
            let watch = self
                .state
                .infer
                .watch_normalization(input)
                .map_err(|e| self.error(node, e))?;
            self.state.projections.insert(watch, query);
        }
        Ok(())
    }
}
