use super::control::Call;
use super::places::StorageProjection;
use super::{
    AggregateOp, Evaluation, Missing, Result, Shape, Site, Task, TypeId, Value, products, query,
};
use crate::names::source_bindings::Role;

#[derive(Clone, Copy)]
pub(super) struct TupleClone {
    source: Site,
    tuple: TypeId,
    index: u32,
    receiver: Value,
}

impl Evaluation<'_, '_> {
    pub(super) fn const_tuple_clone_result(&self, item: TypeId) -> Option<TypeId> {
        let types = &self.checker.typed.types;
        let Shape::Item(method, signature, ..) = types.get(item) else {
            return None;
        };
        if self.checker.graph.role(Role::CloneFn) != Some(method) {
            return None;
        }
        let Shape::Function { result, .. } = types.get(signature) else {
            unreachable!()
        };
        types.tuple_storage(result).map(|(storage, _)| storage)
    }

    pub(super) fn queue_tuple_clone(&mut self, source: Site, tuple: TypeId, receiver: Value) {
        self.tasks.push(Task::Product(products::Task::Pack {
            start: self.values.len(),
            call: false,
        }));
        self.tasks.push(Task::TupleClone(TupleClone {
            source,
            tuple,
            index: 0,
            receiver,
        }));
    }

    pub(super) fn clone_tuple_field(&mut self, task: TupleClone) -> Result<()> {
        let TupleClone {
            source,
            tuple,
            index,
            receiver,
        } = task;
        let Some(field) = self
            .checker
            .typed
            .constant_element_type(tuple, None, index as usize)
        else {
            return Ok(());
        };
        let place = self.dereference_place(source, receiver)?;
        let place = self
            .project_pattern_place(
                place,
                field,
                StorageProjection::Field(tuple, AggregateOp::TupleField(index)),
            )
            .ok_or_else(|| {
                self.checker
                    .error(source, "tuple clone requires addressable fields")
            })?;
        let borrowed = self.borrow_const_place(source, place, false)?;
        let (query::Access::Complete(checker) | query::Access::Query(checker)) = &mut self.checker
        else {
            return Err(self
                .checker
                .error(source, "tuple clone requires a const trait proof"));
        };
        let control = self.control.get_or_insert_with(Box::default);
        let calls = control.trait_calls.get_or_insert_with(Box::default);
        let item = checker.source_clone_item(source, field, &mut calls.terms)?;
        let method = checker
            .graph
            .role(Role::CloneFn)
            .ok_or(Missing("language item"))?;
        self.values.push(borrowed);
        self.tasks.push(Task::TupleClone(TupleClone {
            index: index + 1,
            ..task
        }));
        self.tasks
            .push(Task::InvokeConst(Call::direct(method, item, source)));
        Ok(())
    }

    pub(super) fn execute_portable_tuple_clone(
        &mut self,
        source: Site,
        tuple: TypeId,
        receiver: Value,
        steps: &mut usize,
    ) -> Result<Value> {
        let types = &self.checker.typed.types;
        let Shape::Tuple(fields) = types.get(tuple) else {
            unreachable!()
        };
        *steps = steps
            .checked_sub(types.lists.get(fields).len())
            .ok_or_else(|| {
                self.checker
                    .error(source, "constant execution step limit exceeded")
            })?;
        let tasks = self.tasks.len();
        let values = self.values.len();
        self.queue_tuple_clone(source, tuple, receiver);
        let result = self.evaluate_tasks_above(source, false, tasks);
        self.tasks.truncate(tasks);
        self.values.truncate(values);
        result
    }
}
