use std::ops::Range;

use super::control::SlotBinding;
use super::places::{Place, StorageProjection};
use super::{AggregateOp, DefId, Evaluation, Missing, Result, Shape, Site, TypeId, Value, query};
use crate::names::source_bindings::Role;
use crate::names::types::store::List;

enum Action {
    Drop(Place, TypeId),
    Fields(Place, TypeId, Range<u32>),
    Tuple(Place, TypeId, u32),
    Elements(Place, TypeId, Range<u64>),
}

impl Evaluation<'_, '_> {
    pub(in crate::names::types) fn has_const_storage_cleanup(&self) -> bool {
        self.checker.graph.has_source_sysroot()
            && !self.checker.typed.aggregates.destructors.is_empty()
    }

    pub(in crate::names::types) fn const_storage_type(
        &mut self,
        source: Site,
        ty: TypeId,
    ) -> Result<Option<TypeId>> {
        let typed = &self.checker.typed;
        if !self.has_const_storage_cleanup()
            || !matches!(
                typed.types.get(ty),
                Shape::Aggregate(..)
                    | Shape::Tuple(..)
                    | Shape::Array(..)
                    | Shape::DependentArray(..)
                    | Shape::Slice(..)
                    | Shape::Parameter(..)
                    | Shape::Opaque(..)
                    | Shape::Projection(..)
                    | Shape::Closure(..)
                    | Shape::Object(..)
            )
        {
            return Ok(None);
        }
        let ty = self.specialize_call_type(source, ty)?;
        let mut ty = self.specialize_associated_type(source, ty)?;
        if let query::Access::Complete(checker) | query::Access::Query(checker) = &mut self.checker
        {
            if let Shape::Projection(_, _, _, arguments) = checker.typed.types.get(ty)
                && checker.typed.types.arguments.family_arguments(arguments)
                    == (List::EMPTY, List::EMPTY)
                && checker.closed_trait(checker.projection_goal(ty).1)
            {
                ty = checker.normalize_closed_projection(
                    source,
                    ty,
                    "constant destruction requires a concrete associated result",
                )?;
            }
            checker.prepare_storage_use(ty)?;
        }
        Ok(self
            .checker
            .typed
            .types
            .storage_needs_drop(ty)
            .then_some(ty))
    }

    pub(super) fn finish_const_bindings(&mut self, source: Site, mark: usize) -> Result<()> {
        if !self.has_const_storage_cleanup() {
            self.restore_pattern_bindings(mark);
            return Ok(());
        }
        while let Some((slot, ty, next)) = self.control.as_ref().and_then(|control| {
            let count = control.bindings.len();
            if count <= mark {
                return None;
            }
            let (slot, ty) = match control.bindings[count - 1] {
                SlotBinding::Named(def, _) => (
                    control.locals[&def],
                    self.checker.typed.definitions[def.index()],
                ),
                SlotBinding::Parameter { slot, ty } => (slot, Some(ty)),
            };
            Some((slot, ty, count - 1))
        }) {
            if let Some(ty) = ty {
                self.drop_const_slot(source, slot, ty)?;
            }
            self.control
                .as_mut()
                .ok_or(Missing("constant evaluation control state"))?
                .restore(next);
        }
        Ok(())
    }

    pub(in crate::names::types) fn drop_const_slot(
        &mut self,
        source: Site,
        slot: u32,
        ty: TypeId,
    ) -> Result<()> {
        if !matches!(self.metadata_slot(slot)?, Value::Unfilled)
            && let Some(ty) = self.const_storage_type(source, ty)?
        {
            let place = self.local_place(slot, ty)?;
            self.const_drop_place(source, place, ty)?;
        }
        Ok(())
    }

    pub(super) fn discard_const_value(
        &mut self,
        source: Site,
        value: Value,
        ty: TypeId,
    ) -> Result<()> {
        if let Some(ty) = self.const_storage_type(source, ty)? {
            self.control.get_or_insert_with(Box::default);
            self.metadata_frame(1, |eval, slot| {
                eval.metadata_start_slot(slot, value)?;
                let place = eval.local_place(slot, ty)?;
                eval.const_drop_place(source, place, ty)
            })?;
        }
        Ok(())
    }

    pub(super) fn const_drop_target(&self, source: Site, item: TypeId) -> Result<Option<TypeId>> {
        let types = &self.checker.typed.types;
        let Shape::Item(def, signature, ..) = types.get(item) else {
            return Ok(None);
        };
        if self.checker.graph.role(Role::DropGlue) != Some(def) {
            return Ok(None);
        }
        let Shape::Function { parameters, .. } = types.get(signature) else {
            unreachable!()
        };
        let &[receiver] = types.lists.get(parameters) else {
            return Err(self
                .checker
                .error(source, "drop_glue requires one mutable reference"));
        };
        let Shape::Reference(true, _, target) = types.get(receiver) else {
            return Err(self
                .checker
                .error(source, "drop_glue requires one mutable reference"));
        };
        Ok(Some(target))
    }

    pub(super) fn const_drop_reference(
        &mut self,
        source: Site,
        receiver: Value,
        ty: TypeId,
    ) -> Result<()> {
        if let query::Access::Complete(checker) | query::Access::Query(checker) = &mut self.checker
        {
            checker.prepare_storage_use(ty)?;
        }
        if !self.checker.typed.types.storage_needs_drop(ty) {
            return Ok(());
        }
        let place = self.dereference_place(source, receiver)?;
        self.const_drop_place(source, place, ty)
    }

    pub(in crate::names::types) fn const_drop_place(
        &mut self,
        source: Site,
        place: Place,
        ty: TypeId,
    ) -> Result<()> {
        let mut actions = vec![Action::Drop(place, ty)];
        while let Some(action) = actions.pop() {
            self.const_drop_steps = self
                .const_drop_steps
                .checked_add(1)
                .filter(|&steps| steps <= 1_000_000)
                .ok_or_else(|| {
                    self.checker
                        .error(source, "constant execution step limit exceeded")
                })?;
            match action {
                Action::Drop(place, ty) => {
                    self.const_drop_storage(source, place, ty, &mut actions)?;
                }
                Action::Fields(place, owner, mut fields) => {
                    let Some(field) = fields.next() else { continue };
                    actions.push(Action::Fields(place, owner, fields));
                    let ty = self.checker.typed.aggregates.field_type(owner, field);
                    let projection = StorageProjection::Field(owner, AggregateOp::Field(field));
                    self.queue_const_field_drop(source, place, ty, projection, &mut actions)?;
                }
                Action::Tuple(place, owner, index) => {
                    let types = &self.checker.typed.types;
                    let Shape::Tuple(fields) = types.get(owner) else {
                        unreachable!()
                    };
                    let Some(&ty) = types.lists.get(fields).get(index as usize) else {
                        continue;
                    };
                    actions.push(Action::Tuple(place, owner, index + 1));
                    let projection =
                        StorageProjection::Field(owner, AggregateOp::TupleField(index));
                    self.queue_const_field_drop(source, place, ty, projection, &mut actions)?;
                }
                Action::Elements(place, ty, mut elements) => {
                    let Some(index) = elements.next() else {
                        continue;
                    };
                    actions.push(Action::Elements(place, ty, elements));
                    let element = if self.element_backed_slice(place) {
                        self.slice_element(place, index, ty, source)?
                    } else {
                        self.index_const_place(place, index, source)?
                    };
                    actions.push(Action::Drop(element, ty));
                }
            }
        }
        Ok(())
    }

    fn queue_const_field_drop(
        &mut self,
        source: Site,
        place: Place,
        ty: TypeId,
        projection: StorageProjection,
        actions: &mut Vec<Action>,
    ) -> Result<()> {
        if self.checker.typed.types.storage_needs_drop(ty) {
            let field = self
                .project_pattern_place(place, ty, projection)
                .ok_or_else(|| {
                    self.checker
                        .error(source, "constant destruction requires addressable storage")
                })?;
            actions.push(Action::Drop(field, ty));
        }
        Ok(())
    }

    fn const_drop_storage(
        &mut self,
        source: Site,
        place: Place,
        ty: TypeId,
        actions: &mut Vec<Action>,
    ) -> Result<()> {
        let typed = &self.checker.typed;
        let ty = typed.types.revealed(ty).unwrap_or(ty);
        if !typed.types.storage_needs_drop(ty) {
            return Ok(());
        }
        let method = typed.custom_drop(ty);
        // A slice's data pointer can be one past the allocation for an
        // empty view. Check initialization on each selected element only.
        if !matches!(typed.types.get(ty), Shape::Slice(_))
            && !self.const_drop_initialized(source, place)?
        {
            return Ok(());
        }
        if let Some(method) = method {
            self.invoke_const_drop(source, place, ty, method)?;
        }
        let typed = &self.checker.typed;
        match typed.types.get(ty) {
            Shape::Tuple(_) => actions.push(Action::Tuple(place, ty, 0)),
            Shape::Array(element, _) | Shape::Slice(element) => {
                if typed.types.storage_needs_drop(element) {
                    let length = self.constant_length(place, source)?;
                    actions.push(Action::Elements(place, element, 0..length));
                }
            }
            Shape::Aggregate(_, nominal, _, _) => {
                let declaration = &typed.aggregates.nominals[nominal as usize];
                if declaration.is_union {
                    return Ok(());
                }
                let variant = if declaration.is_enum {
                    match self.pattern_place_value(place, source)? {
                        Value::Variant(variant) => variant,
                        value => self.products.variant(value).ok_or_else(|| {
                            self.checker.error(
                                source,
                                "constant destruction requires concrete owned storage",
                            )
                        })?,
                    }
                } else {
                    declaration.variants.start
                };
                actions.push(Action::Fields(
                    place,
                    ty,
                    self.checker.typed.aggregates.variants[variant as usize]
                        .fields
                        .clone(),
                ));
            }
            _ => {
                return Err(self.checker.error(
                    source,
                    "constant destruction requires concrete owned storage",
                ));
            }
        }
        Ok(())
    }

    fn invoke_const_drop(
        &mut self,
        source: Site,
        place: Place,
        ty: TypeId,
        method: DefId,
    ) -> Result<()> {
        let (query::Access::Complete(checker) | query::Access::Query(checker)) = &mut self.checker
        else {
            return Err(self
                .checker
                .error(source, "constant evaluation cannot run destructors"));
        };
        if checker.graph.has_source_sysroot() && !checker.graph.permits_const_destruct(None, source)
        {
            return Err(checker.error(source, "constant evaluation cannot run destructors"));
        }
        let Some(item) = checker.typed.const_drop_item(ty, method) else {
            return Err(checker.error(source, "constant evaluation cannot run destructors"));
        };
        self.validate_const_callable_bounds(source, item, None)?;
        let receiver = self.borrow_const_place(source, place, true)?;
        if self
            .checker
            .typed
            .imported_const_functions
            .contains(&method)
        {
            self.execute_imported_const(
                source,
                super::super::caller::CallSite::Local(source),
                item,
                &[receiver],
                &mut 16_000_000,
            )?;
        } else {
            let floor = self.tasks.len();
            self.values.push(receiver);
            self.enter_const_function(source, method, item, None)?;
            self.evaluate_tasks_above(source, false, floor)?;
        }
        Ok(())
    }
}
