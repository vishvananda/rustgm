//! Multi-call publication keeps one current body effect and exact protocol rows.
use super::{
    CallContexts, Checker, Error, MAX_RETAINED, MAX_ROWS, MAX_TRANSIENT, ProtocolPlanId,
    SourceCallUse,
};
use crate::{
    resolve::unit::NodeKey,
    sema::{
        compiler_items::try_protocol,
        model::{Declarations, Operation},
        protocol_plans::{Kind, Plan},
    },
    types::{Kind as Type, infer::Solved},
};
use std::num::NonZeroU32;

impl ProtocolPlanId {
    pub(crate) fn current(
        self,
        facts: &Declarations,
        owner: NodeKey,
        node: NodeKey,
    ) -> Result<Plan, &'static str> {
        let plan = facts
            .call_contexts()
            .and_then(|contexts| contexts.plans.get((self.0.get() - 1) as usize))
            .copied()
            .ok_or("Try plan has no current source call context")?;
        if plan.node != node {
            return Err("Try plan belongs to another source node");
        }
        plan.source_use.effect_for(facts, owner)?;
        Ok(plan)
    }
}
impl CallContexts {
    fn protocol_growth(&self, count: usize) -> Result<(usize, usize), &'static str> {
        let length = self
            .plans
            .len()
            .checked_add(count)
            .ok_or("Try plan inventory overflow")?;
        if length > MAX_ROWS {
            return Err("Try plan inventory exhausted");
        }
        if length <= self.plans.capacity() {
            return Ok((0, 0));
        }
        // Grow geometrically: an exact reservation per published body copied
        // and re-charged every earlier plan, quadratic in the crate's Try sites.
        let bytes = Self::protocol_capacity(self.plans.capacity(), length)
            .checked_mul(2 * size_of::<Plan>())
            .ok_or("Try plan storage overflow")?;
        if self.bytes(self.rows.capacity())?.saturating_add(bytes) > MAX_TRANSIENT
            || self
                .rows
                .capacity()
                .saturating_mul(size_of::<super::Descriptor>())
                .saturating_add(bytes)
                .saturating_add(size_of::<Self>())
                > MAX_RETAINED
        {
            return Err("Try plan storage budget exceeded");
        }
        Ok((self.plans.len(), bytes))
    }
    /// The plan capacity after growth to `length`: at least double the old one.
    fn protocol_capacity(capacity: usize, length: usize) -> usize {
        length.max(capacity.saturating_mul(2).min(MAX_ROWS))
    }
    fn reserve_protocol(&mut self, count: usize) -> Result<(), &'static str> {
        let (_, bytes) = self.protocol_growth(count)?;
        if bytes == 0 {
            return Ok(());
        }
        let capacity = Self::protocol_capacity(self.plans.capacity(), self.plans.len() + count);
        self.plans
            .try_reserve_exact(capacity - self.plans.len())
            .map_err(|_| "Try plan allocation failed")?;
        if self.plans.capacity().saturating_mul(size_of::<Plan>()) > bytes
            || self.bytes(self.rows.capacity())? > MAX_RETAINED
        {
            return Err("Try plan allocation exceeds storage budget");
        }
        Ok(())
    }
}
impl Checker<'_> {
    pub(in crate::sema::bodies) fn is_protocol_call(
        &self,
        node: crate::syntax::ast::NodeId,
        index: usize,
    ) -> bool {
        matches!(
            self.kind(node),
            crate::syntax::ast::Kind::TryBlock { .. }
                | crate::syntax::ast::Kind::Unary {
                    op: crate::syntax::ast::Unary::Try | crate::syntax::ast::Unary::Await,
                    ..
                }
                | crate::syntax::ast::Kind::For { .. }
        ) || self.access_plan(node).is_some()
            || self.side_plan_call(self.coercion_plan(node), index)
            || self.index_step_call(node, index)
            || self.side_plan_call(self.invocation_plan(node), index)
    }
    /// Whether call row `index` is one of the node's index-operand calls,
    /// distinct from the index expression's own selected call.
    pub(in crate::sema::bodies) fn index_step_call(
        &self,
        node: crate::syntax::ast::NodeId,
        index: usize,
    ) -> bool {
        self.side_plan_call(self.index_plan(node), index)
    }
    fn side_plan_call(
        &self,
        plan: Option<super::super::access_paths::AccessPlanId>,
        index: usize,
    ) -> bool {
        plan.and_then(|id| self.state.call_types.protocol_plans.get(id.index()))
            .and_then(|plan| plan.kind.access())
            .is_some_and(|access| {
                access.calls.is_some_and(|calls| {
                    index >= calls.call as usize
                        && access
                            .steps
                            .len()
                            .is_ok_and(|n| index - (calls.call as usize) < n)
                })
            })
    }
    pub(in crate::sema::bodies) fn replayed_protocol_context(
        &self,
        key: NodeKey,
        operation: Option<Operation>,
        effect: crate::support::constness::Constness,
    ) -> Result<Option<SourceCallUse>, Error> {
        let plan = self
            .facts
            .reference_adjustments
            .get(&key)
            .and_then(|row| row.plan)
            .or(match operation {
                Some(
                    Operation::Try { plan }
                    | Operation::Await { plan }
                    | Operation::MethodReceiver { plan }
                    | Operation::Iteration { plan }
                    | Operation::Field {
                        plan: Some(plan), ..
                    },
                ) => Some(plan),
                _ => None,
            })
            .or_else(|| self.facts.methods.index_operand(key))
            .or_else(|| self.facts.methods.invocation_operand(key));
        let Some(plan) = plan else { return Ok(None) };
        let plan = plan
            .current(self.facts, self.state.body, key)
            .map_err(|e| Declarations::error(self.report, key, e))?;
        if plan
            .source_use
            .effect_for(self.facts, self.state.body)
            .map_err(|e| Declarations::error(self.report, key, e))?
            != effect
        {
            return Err(Declarations::error(
                self.report,
                key,
                "Try call publication changed its current body effect",
            ));
        }
        Ok(Some(plan.source_use))
    }
    pub(in crate::sema::bodies) fn publish_protocol_plans(
        &mut self,
        solved: &Solved,
        source_use: Option<SourceCallUse>,
        allowances: &mut crate::resolve::expansion::MacroAllowanceSession<'_>,
    ) -> Result<(), Error> {
        if self.state.call_types.protocol_plans.is_empty() {
            return Ok(());
        }
        let source_use = source_use.ok_or_else(|| {
            self.error(
                self.state.body.node,
                "Try calls lost their actual source-use effect",
            )
        })?;
        let count = self.state.call_types.protocol_plans.len();
        crate::sema::header_attributes::charge_source_contract_query(self.facts, 1)?;
        let contexts = self.facts.call_contexts().ok_or_else(|| {
            self.error(self.state.body.node, "Try calls lost their current context")
        })?;
        let (copy_work, growth) = contexts
            .protocol_growth(count)
            .map_err(|e| self.error(self.state.body.node, e))?;
        let bytes = count
            .checked_mul(2 * size_of::<Plan>())
            .and_then(|bytes| bytes.checked_add(growth))
            .ok_or_else(|| {
                self.error(
                    self.state.body.node,
                    "Try canonicalization storage overflow",
                )
            })?;
        self.pay_protocol_retention(count.saturating_add(copy_work), bytes)?;
        let mut plans = Vec::new();
        plans.try_reserve_exact(count).map_err(|_| {
            self.error(
                self.state.body.node,
                "Try canonicalization allocation failed",
            )
        })?;
        for index in 0..count {
            let open = self.state.call_types.protocol_plans[index];
            let kind = match open.kind {
                super::super::protocol_control::OpenKind::Field(field)
                | super::super::protocol_control::OpenKind::Index { access: field, .. }
                | super::super::protocol_control::OpenKind::Invocation { access: field, .. }
                | super::super::protocol_control::OpenKind::Receiver { access: field, .. }
                | super::super::protocol_control::OpenKind::Coercion { access: field, .. } => {
                    self.publish_field_plan(open, field, solved, source_use)?
                }
                kind => kind.solved(solved).map_err(|e| self.error(open.node, e))?,
            };
            if let Kind::Iteration { plan, .. } = kind {
                self.prepare_iteration_storage(open.node, plan.iterator, plan.option)?;
            }
            let plan = Plan {
                node: self.key(open.node),
                source_use,
                kind,
            };
            self.check_protocol_plan(plan, allowances)?;
            plans.push(plan);
        }
        self.commit_protocol_plans(plans)?;
        // Open ranges remain until body cleanup so conversion calls stay distinct
        // from an ordinary call at the same coerced expression node.
        Ok(())
    }
    fn reserve_operand_plans(&mut self, indexed: usize, invoked: usize) -> Result<(), Error> {
        if indexed == 0 && invoked == 0 {
            return Ok(());
        }
        // The cold table's owner is paid with its first plan.
        let (idx_len, idx_cap, inv_len, inv_cap, owner) =
            self.facts.methods.operands.as_deref().map_or(
                (0, 0, 0, 0, size_of::<crate::sema::methods::Operands>()),
                |operands| {
                    (
                        operands.indexed.len(),
                        operands.indexed.capacity(),
                        operands.invoked.len(),
                        operands.invoked.capacity(),
                        0,
                    )
                },
            );
        let mut growth = crate::support::retained::Growth::map::<NodeKey, ProtocolPlanId>(
            idx_len, idx_cap, indexed,
        );
        if invoked != 0 {
            growth.include(crate::support::retained::Growth::map::<
                NodeKey,
                ProtocolPlanId,
            >(inv_len, inv_cap, invoked));
        }
        crate::sema::header_attributes::charge_source_retention(
            self.facts,
            growth.work.saturating_add(indexed).saturating_add(invoked),
            growth.bytes.saturating_add(owner),
        )?;
        let report = self.report;
        let owner = self.state.body;
        let operands = self.facts.methods.operands.get_or_insert_with(Box::default);
        if indexed != 0 {
            operands.indexed.try_reserve(indexed).map_err(|_| {
                Declarations::error(report, owner, "index operand plan allocation failed")
            })?;
        }
        if invoked != 0 {
            operands.invoked.try_reserve(invoked).map_err(|_| {
                Declarations::error(report, owner, "call operand plan allocation failed")
            })?;
        }
        Ok(())
    }
    /// The plans a replay has not published yet, and how many of them are
    /// index-operand or call-callee plans; a published plan must be unchanged.
    fn unpublished_protocol_plans(&self, plans: &[Plan]) -> Result<(usize, usize, usize), Error> {
        let mut new_count = 0;
        let mut indexed = 0;
        let mut invoked = 0;
        for plan in plans {
            if let Some(id) = plan.kind.retained_id(self.facts, plan.node) {
                if id
                    .current(self.facts, self.state.body, plan.node)
                    .map_err(|e| self.error(plan.node.node, e))?
                    != *plan
                {
                    return Err(self.error(
                        plan.node.node,
                        "Try canonical publication changed its existing plan",
                    ));
                }
            } else {
                new_count += 1;
                indexed += usize::from(matches!(plan.kind, Kind::Index { .. }));
                invoked += usize::from(matches!(plan.kind, Kind::Invocation { .. }));
            }
        }
        Ok((new_count, indexed, invoked))
    }
    fn commit_protocol_plans(&mut self, plans: Vec<Plan>) -> Result<(), Error> {
        let (new_count, indexed, invoked) = self.unpublished_protocol_plans(&plans)?;
        self.reserve_operand_plans(indexed, invoked)?;
        let report = self.report;
        let owner = self.state.body;
        let contexts = CallContexts::slot(
            &mut self.facts.source_bindings,
            &mut self.facts.local_call_contexts,
        )
        .as_deref_mut()
        .ok_or_else(|| {
            Declarations::error(
                report,
                owner,
                "Try publication lost its current call context",
            )
        })?;
        contexts
            .reserve_protocol(new_count)
            .map_err(|e| Declarations::error(report, owner, e))?;
        for plan in plans {
            // A plan is found beside its expression's operation, or as it.
            let existing = match plan.kind {
                Kind::Coercion { .. } => self
                    .facts
                    .reference_adjustments
                    .get(&plan.node)
                    .is_some_and(|r| r.plan.is_some()),
                Kind::Index { .. } => self.facts.methods.index_operand(plan.node).is_some(),
                Kind::Invocation { .. } => {
                    self.facts.methods.invocation_operand(plan.node).is_some()
                }
                _ => matches!(
                    self.facts.nodes[plan.node.file.0 as usize][plan.node.node.get() as usize]
                        .operation,
                    Some(
                        Operation::Try { .. }
                            | Operation::Await { .. }
                            | Operation::MethodReceiver { .. }
                            | Operation::Iteration { .. }
                            | Operation::Field { plan: Some(_), .. }
                    )
                ),
            };
            if existing {
                continue;
            }
            let id = ProtocolPlanId(
                NonZeroU32::new(u32::try_from(contexts.plans.len() + 1).map_err(|_| {
                    Declarations::error(report, owner, "Try plan identity exhausted")
                })?)
                .ok_or_else(|| Declarations::error(report, owner, "Try plan identity exhausted"))?,
            );
            contexts.plans.push(plan);
            if matches!(plan.kind, Kind::Coercion { .. }) {
                let row = self
                    .facts
                    .reference_adjustments
                    .get_mut(&plan.node)
                    .ok_or_else(|| {
                        Declarations::error(
                            report,
                            plan.node,
                            "conversion lost its actual reference adjustment",
                        )
                    })?;
                row.plan = Some(id);
                continue;
            }
            if matches!(plan.kind, Kind::Index { .. }) {
                self.facts
                    .methods
                    .operands
                    .get_or_insert_with(Box::default)
                    .indexed
                    .insert(plan.node, id);
                continue;
            }
            if matches!(plan.kind, Kind::Invocation { .. }) {
                self.facts
                    .methods
                    .operands
                    .get_or_insert_with(Box::default)
                    .invoked
                    .insert(plan.node, id);
                continue;
            }
            self.facts.nodes[plan.node.file.0 as usize][plan.node.node.get() as usize].operation =
                Some(match plan.kind {
                    Kind::Field { field, .. } => Operation::Field {
                        field,
                        plan: Some(id),
                    },
                    Kind::Iteration { .. } => Operation::Iteration { plan: id },
                    Kind::Await { .. } => Operation::Await { plan: id },
                    Kind::Receiver { .. } => Operation::MethodReceiver { plan: id },
                    _ => Operation::Try { plan: id },
                });
        }
        Ok(())
    }
    fn check_protocol_plan(
        &mut self,
        plan: Plan,
        allowances: &mut crate::resolve::expansion::MacroAllowanceSession<'_>,
    ) -> Result<(), Error> {
        let checked = if plan.kind.access().is_some() {
            crate::sema::protocol_plans::access::check(
                self.report,
                self.facts,
                self.state.body,
                plan,
            )?;
            true
        } else if let Kind::Iteration {
            plan: iteration, ..
        } = plan.kind
        {
            crate::sema::compiler_items::for_roles::check_plan(
                self.report,
                self.facts,
                plan.node,
                iteration,
            )?;
            true
        } else {
            crate::sema::coroutine_methods::check_await_plan(self.report, self.facts, plan)?
        };
        if checked {
            let mut calls = plan.calls().map_err(|e| self.error(plan.node.node, e))?;
            while let Some(call) = plan
                .next_call(self.facts, self.state.body, &mut calls)
                .map_err(|e| self.error(plan.node.node, e))?
            {
                self.check_const_library_callable(plan.node.node, call.callable, allowances)?;
            }
            return Ok(());
        }
        let protocol = try_protocol::source(self.report, self.facts, plan.node)?;
        let expected = match plan.kind {
            Kind::Block { .. } => [Some(protocol.from_output), None],
            Kind::Branch {
                target,
                control_flow,
                continue_,
                break_,
                ..
            } => {
                if !matches!(self.facts.types.kind(control_flow),Some(Type::Adt(owner,_)) if owner==protocol.control_flow)
                    || continue_ != protocol.continue_
                    || break_ != protocol.break_
                {
                    return Err(self.error(
                        plan.node.node,
                        "Try plan changed its actual control-flow enum or variants",
                    ));
                }
                self.prepare_storage(plan.node.node, control_flow)?;
                [
                    Some(protocol.branch),
                    Some(if target.is_some() {
                        protocol.into_try_type
                    } else {
                        protocol.from_residual
                    }),
                ]
            }
            Kind::Iteration { .. }
            | Kind::Await { .. }
            | Kind::Field { .. }
            | Kind::Index { .. }
            | Kind::Invocation { .. }
            | Kind::Receiver { .. }
            | Kind::Coercion { .. } => {
                return Err(self.error(plan.node.node, "iteration plan lost its source branch"));
            }
        };
        let mut calls = plan.calls().map_err(|e| self.error(plan.node.node, e))?;
        let mut index = 0;
        while let Some(call) = plan
            .next_call(self.facts, self.state.body, &mut calls)
            .map_err(|e| self.error(plan.node.node, e))?
        {
            let expected = expected.get(index).copied().flatten();
            if !matches!(self.facts.types.kind(call.callable),Some(Type::FunctionItem {item,..}) if Some(crate::resolve::model::DefId(item.0))==expected)
            {
                return Err(self.error(
                    plan.node.node,
                    "Try plan changed its actual protocol callable",
                ));
            }
            self.check_const_library_callable(plan.node.node, call.callable, allowances)?;
            index += 1;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../../tests/invariants/residual_protocol.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../../tests/invariants/for_protocol_contracts.rs"]
mod iteration_tests;
