//! Offset plans share the actual source-use owner and publish after all checks.
use super::{
    CallContexts, Checker, Error, MAX_RETAINED, MAX_ROWS, MAX_TRANSIENT, OffsetPlanId,
    SourceCallUse,
};
use crate::{
    resolve::unit::NodeKey,
    sema::{
        displacement_plans::{self, Plan, Step},
        model::{Declarations, Operation},
    },
    support::{constness::Constness, retained},
    types::infer::Solved,
};
use std::{num::NonZeroU32, sync::Arc};

#[derive(Default)]
pub(super) struct Rows {
    pub rows: Vec<Plan>,
    pub step_bytes: usize,
}
impl OffsetPlanId {
    pub(crate) fn current(
        self,
        facts: &Declarations,
        owner: NodeKey,
        node: NodeKey,
    ) -> Result<&Plan, &'static str> {
        let plan = facts
            .call_contexts()
            .and_then(|contexts| contexts.offsets.as_deref())
            .and_then(|rows| rows.rows.get(self.index() as usize))
            .ok_or("offset plan has no current source call context")?;
        if plan.node != node {
            return Err("offset plan belongs to another source node");
        }
        plan.source_use.effect_for(facts, owner)?;
        Ok(plan)
    }
}
impl CallContexts {
    fn offset_growth(
        &self,
        count: usize,
        step_bytes: usize,
    ) -> Result<retained::Growth, &'static str> {
        let (length, capacity) = self
            .offsets
            .as_deref()
            .map_or((0, 0), |rows| (rows.rows.len(), rows.rows.capacity()));
        if length.saturating_add(count) > MAX_ROWS {
            return Err("offset plan inventory exhausted");
        }
        let mut growth = retained::Growth::vector::<Plan>(length, capacity, count);
        growth.bytes = growth
            .bytes
            .saturating_add(usize::from(self.offsets.is_none()) * size_of::<Rows>())
            .saturating_add(step_bytes);
        let current = self.bytes(self.rows.capacity())?;
        if current.saturating_add(growth.bytes) > MAX_RETAINED.min(MAX_TRANSIENT) {
            return Err("offset plan storage budget exceeded");
        }
        Ok(growth)
    }
    fn reserve_offsets(&mut self, count: usize, step_bytes: usize) -> Result<(), &'static str> {
        let growth = self.offset_growth(count, step_bytes)?;
        let old = self.bytes(self.rows.capacity())?;
        let rows = self.offsets.get_or_insert_with(Default::default);
        let length = rows.rows.len();
        let capacity = rows.rows.capacity();
        let additional = if length.saturating_add(count) > capacity {
            length
                .saturating_add(count)
                .max(capacity.saturating_mul(2))
                .max(4)
                - length
        } else {
            0
        };
        rows.rows
            .try_reserve_exact(additional)
            .map_err(|_| "offset plan allocation failed")?;
        if self.bytes(self.rows.capacity())? > old.saturating_add(growth.bytes) {
            return Err("offset plan allocation exceeds prepaid storage");
        }
        Ok(())
    }
}
impl Checker<'_> {
    pub(in crate::sema::bodies) fn replayed_offset_context(
        &self,
        key: NodeKey,
        operation: Option<Operation>,
        effect: Constness,
    ) -> Result<Option<SourceCallUse>, Error> {
        let Some(Operation::OffsetOf { plan }) = operation else {
            return Ok(None);
        };
        let plan =
            displacement_plans::checked(self.report, self.facts, self.state.body, key, plan)?;
        if plan
            .source_use
            .effect_for(self.facts, self.state.body)
            .map_err(|e| self.error(key.node, e))?
            != effect
        {
            return Err(self.error(
                key.node,
                "offset publication changed its current body effect",
            ));
        }
        Ok(Some(plan.source_use))
    }
    fn check_offset_field(
        &mut self,
        node: crate::syntax::ast::NodeId,
        field: crate::types::TypeId,
    ) -> Result<(), Error> {
        if self.body_is_sized(node, field).map_err(|error| {
            self.error(node, format!("offset selected-field sizedness: {error}"))
        })? {
            return Ok(());
        }
        if !matches!(
            self.facts.types.kind(field),
            Some(crate::types::Kind::Slice(_))
        ) {
            return Err(self.error(node, "offset field requires a statically known alignment"));
        }
        if !self
            .report
            .package
            .requested_offset_of_slice()
            .map_err(|error| self.error(node, error))?
        {
            return Err(self.error(
                node,
                "offset of a slice field requires the crate's offset_of_slice feature",
            ));
        }
        Ok(())
    }

    pub(in crate::sema::bodies) fn publish_displacement_plans(
        &mut self,
        solved: &Solved,
        source_use: Option<SourceCallUse>,
        allowances: &mut crate::resolve::expansion::MacroAllowanceSession<'_>,
    ) -> Result<(), Error> {
        let Some(pending) = self.state.call_types.offsets.take() else {
            return Ok(());
        };
        let count = pending.rows.len();
        let steps = pending
            .rows
            .iter()
            .map(|open| open.steps.len())
            .sum::<usize>();
        let step_bytes = steps
            .saturating_mul(2 * size_of::<Step>())
            .saturating_add(count.saturating_mul(2 * size_of::<usize>()));
        let source_use = source_use.ok_or_else(|| {
            self.error(
                self.state.body.node,
                "offset calls lost their source-use context",
            )
        })?;
        let contexts = self.facts.call_contexts().ok_or_else(|| {
            self.error(
                self.state.body.node,
                "offset calls lost their current context",
            )
        })?;
        let growth = contexts
            .offset_growth(count, step_bytes)
            .map_err(|e| self.error(self.state.body.node, e))?;
        crate::sema::header_attributes::charge_source_retention(
            self.facts,
            growth.work.saturating_add(count).saturating_add(steps),
            growth
                .bytes
                .saturating_add(count.saturating_mul(2 * size_of::<Plan>())),
        )?;
        let mut plans = Vec::new();
        plans.try_reserve_exact(count).map_err(|_| {
            self.error(
                self.state.body.node,
                "offset canonicalization allocation failed",
            )
        })?;
        for open in pending.rows {
            let mut steps = Vec::new();
            steps
                .try_reserve_exact(open.steps.len())
                .map_err(|_| self.error(open.node, "offset step allocation failed"))?;
            for step in open.steps {
                let container = solved.types[step.container.0 as usize];
                let field_ty = solved.types[step.field_ty.0 as usize];
                self.check_offset_field(open.node, field_ty)?;
                let call = step
                    .call
                    .solved(solved)
                    .map_err(|e| self.error(open.node, e))?;
                self.check_const_library_callable(open.node, call.callable, allowances)?;
                steps.push(Step {
                    container,
                    field_ty,
                    selected: step.selected,
                    call,
                });
            }
            let plan = Plan {
                node: self.key(open.node),
                source_use,
                steps: Arc::from(steps),
                module: self.state.module,
            };
            displacement_plans::validate(self.report, self.facts, &plan)?;
            plans.push(plan);
        }
        self.commit_offsets(plans)
    }

    fn commit_offsets(&mut self, plans: Vec<Plan>) -> Result<(), Error> {
        let mut count = 0;
        let mut step_bytes = 0usize;
        for plan in &plans {
            if let Some(Operation::OffsetOf { plan: id }) =
                self.facts.node(plan.node).and_then(|node| node.operation)
            {
                if id
                    .current(self.facts, self.state.body, plan.node)
                    .map_err(|e| self.error(plan.node.node, e))?
                    != plan
                {
                    return Err(self.error(
                        plan.node.node,
                        "offset publication changed its existing plan",
                    ));
                }
            } else {
                count += 1;
                step_bytes = step_bytes
                    .saturating_add(size_of_val(plan.steps.as_ref()) + 2 * size_of::<usize>());
            }
        }
        let report = self.report;
        let owner = self.state.body;
        let contexts = CallContexts::slot(
            &mut self.facts.source_bindings,
            &mut self.facts.local_call_contexts,
        )
        .as_deref_mut()
        .ok_or_else(|| {
            Declarations::error(report, owner, "offset publication lost its current context")
        })?;
        contexts
            .reserve_offsets(count, step_bytes)
            .map_err(|e| Declarations::error(report, owner, e))?;
        let offsets = contexts.offsets.as_deref_mut().ok_or_else(|| {
            Declarations::error(report, owner, "offset publication lost its rows")
        })?;
        offsets.step_bytes += step_bytes;
        let rows = &mut offsets.rows;
        for plan in plans {
            let node =
                &mut self.facts.nodes[plan.node.file.0 as usize][plan.node.node.get() as usize];
            if matches!(node.operation, Some(Operation::OffsetOf { .. })) {
                continue;
            }
            let id = OffsetPlanId(
                NonZeroU32::new(u32::try_from(rows.len() + 1).map_err(|_| {
                    Declarations::error(report, owner, "offset plan identity exhausted")
                })?)
                .ok_or_else(|| {
                    Declarations::error(report, owner, "offset plan identity exhausted")
                })?,
            );
            rows.push(plan);
            node.operation = Some(Operation::OffsetOf { plan: id });
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../../tests/invariants/displacement_members.rs"]
mod tests;
