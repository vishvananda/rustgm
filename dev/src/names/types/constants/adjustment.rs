use super::{
    Adjustment, BodyEvaluation, Evaluation, Key, ReborrowKind, Result, Shape, Site, Task, TypeId,
    Value, places, pop_value, store,
};
use crate::names::types::FactResult;
use crate::source::Missing;

#[derive(Clone, Copy)]
pub(super) struct AdjustmentRange {
    pub(super) start: u32,
    pub(super) end: u32,
    pub(super) early: bool,
}

impl Evaluation<'_, '_> {
    pub(super) fn reborrows_mutable_reference(
        &self,
        site: Site,
        adjustment: Adjustment<TypeId>,
    ) -> bool {
        matches!(
            adjustment,
            Adjustment::Reborrow(_, ReborrowKind::Shorten | ReborrowKind::Unsize)
        ) && self.mutable_reference_operand(site)
    }

    pub(super) fn initial_reborrow(&self, site: Site) -> Result<Option<(bool, Option<TypeId>)>> {
        let Some(range) = self.value_adjustment_range(site) else {
            return Ok(None);
        };
        let (adjustment, target) = self.value_adjustment(range.start, range.early)?;
        if let Adjustment::Reborrow(borrow, kind) = adjustment
            && self.reborrows_mutable_reference(site, adjustment)
        {
            let mutable = matches!(
                self.checker.typed.types.get(borrow),
                Shape::Reference(true, ..)
            );
            return Ok(Some((
                mutable,
                (kind == ReborrowKind::Unsize).then_some(target),
            )));
        }
        Ok(None)
    }

    fn value_adjustment_range(&self, site: Site) -> Option<AdjustmentRange> {
        self.value_adjustments.as_deref()?.get(&site).copied()
    }

    fn value_adjustment(
        &self,
        index: u32,
        early: bool,
    ) -> FactResult<(Adjustment<TypeId>, TypeId)> {
        let adjustments = if early {
            &self
                .checker
                .const_queries
                .as_ref()
                .ok_or(Missing("early constant adjustments"))?
                .facts
                .adjustments
        } else {
            &self.checker.typed.adjustments
        };
        let (_, adjustment, target) = adjustments[index as usize];
        Ok((adjustment, target))
    }

    pub(super) fn queue_value_adjustments(&mut self, site: Site) -> FactResult<()> {
        let Some(range) = self.value_adjustment_range(site) else {
            return Ok(());
        };
        for index in (range.start..range.end).rev() {
            let (adjustment, target) = self.value_adjustment(index, range.early)?;
            match adjustment {
                Adjustment::Dereference => {
                    self.tasks.push(Task::Place(places::Task::Read(site)));
                }
                Adjustment::DerefCall(step) => {
                    self.queue_deref_call(site, step);
                }
                Adjustment::Unsize(path) => {
                    self.tasks.push(Task::UnsizeValue(site, target, path));
                    continue;
                }
                _ => continue,
            }
            self.tasks
                .push(Task::Place(places::Task::DereferenceReference(site)));
        }
        Ok(())
    }

    pub(super) fn validate_deref_coercion_calls(
        &mut self,
        site: Site,
        root: Site,
        key: Key,
        promotion: bool,
        context: Option<BodyEvaluation>,
    ) -> Result<()> {
        let Some(range) = self.value_adjustment_range(site) else {
            return Ok(());
        };
        for index in range.start..range.end {
            if let (Adjustment::DerefCall(step), _) = self.value_adjustment(index, range.early)? {
                self.require_deref_call(site, root, key, step, promotion, context)?;
            }
        }
        Ok(())
    }

    pub(super) fn unsize_wrapper_value(
        &mut self,
        site: Site,
        target: TypeId,
        path: store::List,
    ) -> Result<()> {
        let from = self.specialized_constant_type(site)?;
        let target = self.specialize_call_type(site, target)?;
        let value = pop_value(&mut self.values)?;
        let value = self.convert_wrapper_value(value, (from, target), (path, 0))?;
        self.values.push(value);
        Ok(())
    }

    fn convert_wrapper_value(
        &mut self,
        input: Value,
        (from, to): (TypeId, TypeId),
        (path, depth): (store::List, usize),
    ) -> FactResult<Value> {
        let typed = &self.checker.typed;
        let Some(&selected) = typed
            .unsize_paths
            .as_deref()
            .ok_or(Missing("unsizing path table"))?
            .get(path)
            .get(depth)
        else {
            return self.convert_pointer_value(from, to, input);
        };
        let Shape::Aggregate(_, nominal, ..) = typed.types.get(from) else {
            unreachable!()
        };
        let variant = typed.aggregates.nominals[nominal as usize].variants.start;
        let fields = typed.aggregates.variants[variant as usize].fields.clone();
        let stored = self.values.len();
        for (index, field) in fields.enumerate() {
            let input = self
                .products
                .element(input, index as u64)
                .ok_or(Missing("constant field"))?;
            let value = if field == selected {
                let aggregates = &self.checker.typed.aggregates;
                self.convert_wrapper_value(
                    input,
                    (
                        aggregates.field_type(from, field),
                        aggregates.field_type(to, field),
                    ),
                    (path, depth + 1),
                )?
            } else {
                self.products.share(input);
                input
            };
            self.values.push(value);
        }
        let promotion = self.active.is_empty() && !self.retaining_promotion;
        Ok(self
            .products
            .storage(promotion)
            .pack(Some(variant), self.values.drain(stored..)))
    }
}
