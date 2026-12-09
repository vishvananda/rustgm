//! An actual cleanup event demands normal const method Code without inventing a Call.
use super::{Declarations, Engine, Error, Report, const_eval};
impl Engine {
    pub(super) fn prepare_explicit_drop(
        &mut self,
        report: &Report,
        facts: &mut Declarations,
        selected: crate::sema::compiler_items::DropGlueSelection,
    ) -> Result<bool, Error> {
        let error = |message| report.body_error(selected.source, message);
        let index = *self
            .catalog
            .functions
            .get(&selected.instance)
            .ok_or_else(|| error("explicit cleanup helper Code is missing"))?;
        let plan = self
            .catalog
            .explicit_drops
            .as_deref()
            .and_then(|plans| plans.get(&index))
            .cloned();
        let plan = if let Some(plan) = plan {
            plan
        } else {
            let budget = (64 * 1024 * 1024usize).saturating_sub(self.catalog.bytes);
            let plan =
                const_eval::explicit_drop::Plan::prepare(facts, selected, budget).map_err(error)?;
            plan.check_code(
                facts,
                self.catalog
                    .code(index)
                    .ok_or_else(|| error("explicit cleanup Code disappeared"))?,
            )
            .map_err(error)?;
            let extra = plan.retained_bytes().saturating_add(6 * size_of::<usize>());
            self.catalog.bytes = self
                .catalog
                .bytes
                .checked_add(extra)
                .filter(|total| *total <= 64 * 1024 * 1024)
                .ok_or_else(|| error("explicit cleanup exceeds the Code catalog storage budget"))?;
            let plan = std::rc::Rc::new(plan);
            self.catalog
                .explicit_drops
                .get_or_insert_with(Default::default)
                .insert(index, plan.clone());
            plan
        };
        for method in plan.methods() {
            if !self.function_body(report, facts, method, None)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn prepare_cleanup_body(
        &mut self,
        report: &Report,
        facts: &mut Declarations,
        instance: crate::types::instance::Instance,
        state: Option<&mut const_eval::State>,
    ) -> Result<bool, Error> {
        let error = |message| Error::at(crate::resolve::unit::FileId(0), 0, message);
        let state =
            state.ok_or_else(|| error("cleanup body requires its actual reached caller"))?;
        let mut work = crate::body::defining_cleanups::Work::new(self.available_limits()?.steps);
        let reached = state.reached_cleanup(facts, &self.catalog, instance, &mut work);
        facts.body_work.canonical_steps =
            facts.body_work.canonical_steps.saturating_add(work.steps);
        let reached = reached.map_err(error)?;
        if !self.function_body(report, facts, instance, None)? {
            return Ok(false);
        }
        let mut work = crate::body::defining_cleanups::Work::new(self.available_limits()?.steps);
        let checked = state.require_cleanup(facts, &self.catalog, &reached, &mut work);
        facts.body_work.canonical_steps =
            facts.body_work.canonical_steps.saturating_add(work.steps);
        checked.map_err(error)?;
        Ok(true)
    }
}
