use super::{Cast, Evaluation, HashMap, HashSet, Key, Operation, Site, Syntax, Task};
use crate::names::types::FactResult;
use crate::source::Missing;

#[derive(Default)]
pub(super) struct Requirements {
    direct_casts: HashMap<Key, Vec<u32>>,
    completed: HashSet<Key>,
}

impl Evaluation<'_, '_> {
    pub(super) fn record_enum_cast(&mut self, key: Key, cast: Site, mut operand: Site) {
        if !matches!(
            self.operations.get(&cast),
            Some(Operation::Cast(Cast::EnumToInteger, ..))
        ) {
            return;
        }
        while let Syntax::Group(inner) | Syntax::Attributed(_, _, inner) =
            self.checker.syntax(operand)
        {
            operand = operand.child(inner);
        }
        let Some(&def) = self.checker.references.get(&operand) else {
            return;
        };
        let typed = &self.checker.typed;
        if let Some(&(_, variant)) = typed.aggregates.constructors.get(&def)
            && typed.aggregates.nominals[typed.aggregates.variants[variant as usize].owner as usize]
                .discriminants
                .explicit
        {
            self.enum_requirements
                .get_or_insert_with(Box::default)
                .direct_casts
                .entry(key)
                .or_default()
                .push(variant);
        }
    }

    pub(super) fn queue_enum_requirements(&mut self, key: Key) {
        if self.active_discriminants == 0 {
            return;
        }
        let Some(work) = &self.enum_requirements else {
            return;
        };
        if let Some(variants) = work.direct_casts.get(&key)
            && !work.completed.contains(&key)
        {
            self.tasks.push(Task::CompleteEnumRequirements(key));
            for &variant in variants.iter().rev() {
                self.tasks
                    .extend([Task::Discard, Task::Need(Key::Variant(variant))]);
            }
        }
    }

    pub(super) fn finish_enum_requirements(&mut self, key: Key) -> FactResult<()> {
        self.enum_requirements
            .as_mut()
            .ok_or(Missing("enum requirements"))?
            .completed
            .insert(key);
        Ok(())
    }
}
