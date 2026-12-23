use super::control::ConstantFrame;
use super::places::{Place, StorageProjection};
use super::{
    AggregateOp, BodyEvaluation, Children, ClosureId, DefId, Evaluation, Key, Missing, Operation,
    Result, Shape, Site, Syntax, Task, TypeId, Use, Value, caller, query, store,
};
use crate::names::external::CallTrait;
use crate::names::source_bindings::Role;
use crate::names::types::body::closure::CaptureProjection;
use crate::names::types::declarations::generics::Argument;
use crate::names::types::declarations::traits::Application;

#[derive(Clone, Copy)]
pub(super) struct Call {
    pub(super) source: Site,
    receiver: Site,
    subject: TypeId,
    signature: TypeId,
    kind: CallTrait,
    dereferences: u32,
}

impl Evaluation<'_, '_> {
    pub(super) fn validate_invocation(
        &mut self,
        site: Site,
        syntax: Syntax,
        (key, root): (Key, Site),
        (promotion, context): (bool, Option<BodyEvaluation>),
    ) -> Result<()> {
        let (receiver, arguments, direct) = match syntax {
            Syntax::Call(receiver, arguments) => (site.child(receiver), arguments, true),
            Syntax::MethodCall(receiver, _, arguments)
            | Syntax::GenericMethodCall(receiver, _, arguments) => {
                (site.child(receiver), arguments, false)
            }
            _ => unreachable!(),
        };
        if direct
            && (self.constructor_callee(receiver).is_some()
                || !promotion && self.library_record_call(receiver).is_some())
        {
            return self.validate_product_call(receiver, site, arguments);
        }
        let receiver_use = if let Some(call) = self.const_call(site, receiver)
            && (!promotion
                || matches!(
                    context,
                    Some(BodyEvaluation::ConstPromotion | BodyEvaluation::StaticPromotion)
                )
                || self
                    .checker
                    .graph
                    .policy_flag(call.def, crate::names::api_policy::PROMOTABLE))
        {
            self.require_const_call(call, root, key)?;
            (!direct).then_some(
                if call.method.is_some_and(|method| method.borrow.is_some()) {
                    Use::Place
                } else {
                    Use::Value
                },
            )
        } else if direct
            && !promotion
            && let Some(call) = self.const_value_call(site, receiver)
        {
            self.validate_const_value_call(call, key)?;
            Some(if call.kind == CallTrait::Once {
                Use::Value
            } else {
                Use::Place
            })
        } else {
            return Err(self.non_const_call(root, context));
        };
        if !direct {
            self.validate_projection_calls(site, root, key, promotion, context)?;
        }
        if let Key::Initializer(index) = key {
            self.initializer_calls.insert(index);
        }
        self.syntax.extend(
            self.checker
                .children(site, arguments)
                .rev()
                .filter_map(|site| self.checker.graph.unwrapped(site))
                .map(|site| (site, Use::Value)),
        );
        if let Some(usage) = receiver_use {
            self.syntax.push((receiver, usage));
        }
        Ok(())
    }

    pub(super) fn const_call_scope(&self, key: Key) -> Option<DefId> {
        let Key::Function(owner) = key else {
            return None;
        };
        self.checker.typed.const_call_scope(owner)
    }

    pub(super) fn eligible_closure_formation(&self, source: Site, promotion: bool) -> bool {
        let typed = &self.checker.typed;
        matches!(typed.types.get(self.constant_type(source)), Shape::Closure(_, _, _, env)
            if env == store::UNIT || !promotion)
    }

    pub(super) fn const_value_call(&self, source: Site, receiver: Site) -> Option<Call> {
        if !self.checker.graph.has_source_sysroot() || !self.checker.for_lowir {
            return None;
        }
        let operation = *self.operations.get(&source)?;
        if !matches!(
            operation,
            Operation::Call(_) | Operation::CallBorrow(..) | Operation::CallDeref(..)
        ) {
            return None;
        }
        let types = &self.checker.typed.types;
        let (signature, borrow, dereferences) = operation.call();
        let mut subject = self.constant_type(receiver);
        for _ in 0..dereferences {
            let Shape::Reference(_, _, next) = types.get(subject) else {
                return None;
            };
            subject = next;
        }
        if !matches!(
            types.get(subject),
            Shape::Closure(..) | Shape::Parameter(..) | Shape::Opaque(..)
        ) {
            return None;
        }
        let kind = match borrow.map(|ty| types.get(ty)) {
            Some(Shape::Reference(false, ..)) => CallTrait::Shared,
            Some(Shape::Reference(true, ..)) => CallTrait::Mutable,
            _ => CallTrait::Once,
        };
        Some(Call {
            source,
            receiver,
            subject,
            signature,
            kind,
            dereferences,
        })
    }

    fn validate_const_value_call(&mut self, call: Call, key: Key) -> Result<()> {
        let crate_data = &self.checker.typed;
        if let Shape::Closure(id, ..) = crate_data.types.get(call.subject) {
            if crate_data.is_const_closure(id.symbol())
                || crate_data.imported_const_functions.contains(&id.symbol())
            {
                return Ok(());
            }
            return Err(self.checker.error(
                call.source,
                "cannot call a non-const closure during constant evaluation",
            ));
        }
        let role = match call.kind {
            CallTrait::Shared => Role::Fn,
            CallTrait::Mutable => Role::FnMut,
            CallTrait::Once => Role::FnOnce,
        };
        let definition = self.checker.graph.role(role).ok_or_else(|| {
            self.checker.error(
                call.source,
                "constant invocation requires a const callable bound",
            )
        })?;
        let scope = self.const_call_scope(key);
        let (query::Access::Query(checker) | query::Access::Complete(checker)) = &mut self.checker
        else {
            return Err(self.checker.error(
                call.source,
                "constant invocation requires a const callable bound",
            ));
        };
        let retained = checker
            .const_facts
            .callable_premises
            .as_ref()
            .and_then(|premises| premises.get(&call.source));
        let application = if let Some(&application) = retained {
            application
        } else {
            let types = &mut checker.typed.types;
            let Shape::Function { parameters, .. } = types.get(call.signature) else {
                unreachable!()
            };
            let tuple = types.intern(Shape::Tuple(parameters));
            let arguments = types.arguments.intern(&[Argument::Type(tuple.into())]);
            Application {
                definition,
                subject: call.subject,
                lifetimes: store::List::EMPTY,
                arguments,
            }
        };
        let calls = self
            .control
            .get_or_insert_with(Box::default)
            .trait_calls
            .get_or_insert_with(Box::default);
        checker.check_const_trait_call(
            call.source,
            scope,
            application,
            (&mut calls.proof, &mut calls.terms),
        )
    }

    pub(super) fn queue_const_value_call(&mut self, call: Call, arguments: Children) {
        use super::places::Task as PlaceTask;
        self.tasks.push(Task::InvokeConstValue(call));
        self.tasks.extend(
            self.checker
                .children(call.source, arguments)
                .rev()
                .filter_map(|site| self.checker.graph.unwrapped(site))
                .map(Task::Eval),
        );
        if call.dereferences != 0 {
            self.tasks.push(Task::Place(PlaceTask::Autoderef(
                call.receiver,
                call.dereferences,
            )));
        }
        self.tasks.push(Task::Place(PlaceTask::Eval(call.receiver)));
    }

    pub(super) fn invoke_const_value(&mut self, call: Call) -> Result<()> {
        let receiver = self.pop_place()?;
        let subject = self.specialize_call_type(call.source, call.subject)?;
        let subject = self.specialize_associated_type(call.source, subject)?;
        let subject = self.reveal_const_storage(call.source, subject)?;
        match self.checker.typed.types.get(subject) {
            Shape::Closure(id, _, _, env) => {
                let mut receiver = receiver;
                receiver.ty = Some(env);
                if self
                    .checker
                    .typed
                    .imported_const_functions
                    .contains(&id.symbol())
                {
                    let Shape::Function { parameters, .. } =
                        self.checker.typed.types.get(call.signature)
                    else {
                        unreachable!()
                    };
                    let first =
                        self.values.len() - self.checker.typed.types.lists.get(parameters).len();
                    let arguments = self.values.split_off(first);
                    let value = self.execute_const_closure(
                        call.source,
                        caller::CallSite::Local(call.source),
                        subject,
                        receiver,
                        &arguments,
                        &mut 16_000_000,
                    )?;
                    self.values.push(value);
                    return Ok(());
                }
                self.enter_const_function(
                    call.source,
                    id.symbol(),
                    subject,
                    (env != store::UNIT).then_some(receiver),
                )
            }
            Shape::Item(..) => {
                let call = self
                    .const_item_call(call.source, subject, None)
                    .ok_or_else(|| {
                        self.checker
                            .error(call.source, "constant invocation requires a const callable")
                    })?;
                self.invoke_const(call, call.source)
            }
            _ => Err(self.checker.error(
                call.source,
                "constant invocation requires a concrete callable",
            )),
        }
    }

    pub(in crate::names::types) fn execute_const_closure(
        &mut self,
        source: Site,
        origin: caller::CallSite,
        closure: TypeId,
        mut receiver: Place,
        arguments: &[Value],
        steps: &mut usize,
    ) -> Result<Value> {
        let Shape::Closure(id, _, _, env) = self.checker.typed.types.get(closure) else {
            unreachable!()
        };
        receiver.ty = Some(env);
        if env == store::UNIT
            && id.0 & ClosureId::IMPORTED != 0
            && !self.checker.graph.has_source_sysroot()
        {
            return self.execute_imported_const(source, origin, closure, arguments, steps);
        }
        if self
            .checker
            .typed
            .imported_const_functions
            .contains(&id.symbol())
        {
            if env == store::UNIT {
                return self.execute_imported_const(source, origin, closure, arguments, steps);
            }
            let environment = match self.checker.typed.closure_kind(id)? {
                CallTrait::Once => self.pattern_place_value(receiver, source)?,
                borrow => {
                    self.borrow_const_place(source, receiver, borrow == CallTrait::Mutable)?
                }
            };
            let mut with_environment = Vec::with_capacity(arguments.len() + 1);
            with_environment.push(environment);
            with_environment.extend_from_slice(arguments);
            return self.execute_imported_const(source, origin, closure, &with_environment, steps);
        }
        let floor = self.tasks.len();
        let values = self.values.len();
        self.values.extend_from_slice(arguments);
        let result = self
            .enter_const_function(
                source,
                id.symbol(),
                closure,
                (env != store::UNIT).then_some(receiver),
            )
            .and_then(|()| self.evaluate_tasks_above(source, false, floor));
        self.values.truncate(values);
        result
    }

    pub(in crate::names::types) fn reveal_const_storage(
        &mut self,
        source: Site,
        subject: TypeId,
    ) -> Result<TypeId> {
        if !matches!(self.checker.typed.types.get(subject), Shape::Opaque(..)) {
            return Ok(subject);
        }
        let (query::Access::Query(checker) | query::Access::Complete(checker)) = &mut self.checker
        else {
            return Err(self
                .checker
                .error(source, "constant invocation requires a concrete callable"));
        };
        let calls = self
            .control
            .get_or_insert_with(Box::default)
            .trait_calls
            .get_or_insert_with(Box::default);
        calls.opaque.get_or_insert_with(Box::default).reveal(
            checker,
            &mut calls.terms,
            &mut calls.proof,
            source,
            subject,
        )
    }

    fn active_capture(&self) -> Option<(ClosureId, Place)> {
        let control = self.control.as_ref()?;
        let &(depth, receiver) = control.closure_receivers.last()?;
        if depth != control.calls.len() {
            return None;
        }
        let &(_, ConstantFrame::Callable(item)) = control.calls.last()? else {
            return None;
        };
        let Shape::Closure(id, ..) = self.checker.typed.types.get(item) else {
            return None;
        };
        Some((id, receiver))
    }

    pub(super) fn push_const_capture_place(&mut self, site: Site) -> Result<bool> {
        let Some((id, receiver)) = self.active_capture() else {
            return Ok(false);
        };
        let Some(slot) = self
            .checker
            .typed
            .environment(id)
            .and_then(|env| env.access(site))
        else {
            return Ok(false);
        };
        let place = self.capture_place(site, id, receiver, slot)?;
        self.place_stack.push(place);
        Ok(true)
    }

    fn capture_place(
        &mut self,
        site: Site,
        id: ClosureId,
        receiver: Place,
        slot: u32,
    ) -> Result<Place> {
        let typed = &self.checker.typed;
        let Shape::Tuple(fields) = typed
            .types
            .get(receiver.ty.ok_or(Missing("type of a constant place"))?)
        else {
            unreachable!()
        };
        let ty = typed.types.lists.get(fields)[slot as usize];
        let place = self.capture_field(site, receiver, ty, AggregateOp::TupleField(slot))?;
        if self
            .checker
            .typed
            .environment(id)
            .ok_or(Missing("parameter environment"))?
            .fields[slot as usize]
            .owned
        {
            Ok(place)
        } else {
            let value = self.pattern_place_value(place, site)?;
            self.dereference_place(site, value)
        }
    }

    fn capture_field(
        &mut self,
        site: Site,
        place: Place,
        ty: TypeId,
        field: AggregateOp,
    ) -> Result<Place> {
        let projection =
            StorageProjection::Field(place.ty.ok_or(Missing("type of a constant place"))?, field);
        if let Some(place) = self.project_pattern_place(place, ty, projection) {
            Ok(place)
        } else {
            let value = self
                .project_const_value(place.value, projection, site)?
                .ok_or_else(|| {
                    self.checker
                        .error(site, "constant capture has no initialized storage")
                })?;
            let mut place = Place::owned(value);
            place.ty = Some(ty);
            Ok(place)
        }
    }

    pub(super) fn evaluate_closure_formation(&mut self, source: Site, ty: TypeId) -> Result<()> {
        let typed = &self.checker.typed;
        let Shape::Closure(id, _, _, env) = typed.types.get(ty) else {
            unreachable!()
        };
        if env == store::UNIT {
            self.values.push(
                if !self.checker.constants.inspect && !typed.templates.contains_key(&id.symbol()) {
                    Value::Function(id.symbol())
                } else {
                    Value::SpecializedFunction(ty)
                },
            );
            return Ok(());
        }
        let count = typed
            .environment(id)
            .ok_or(Missing("parameter environment"))?
            .fields
            .len();
        let mut fields = Vec::with_capacity(count);
        for index in 0..count {
            fields.push(self.form_const_capture(source, id, index)?);
        }
        let temporary = self.active.is_empty() && !self.retaining_promotion;
        let value = self
            .products
            .storage(temporary)
            .pack(None, fields.into_iter());
        self.values.push(value);
        Ok(())
    }

    fn form_const_capture(&mut self, site: Site, id: ClosureId, index: usize) -> Result<Value> {
        let active = self.active_capture();
        let typed = &self.checker.typed;
        let env = typed
            .environment(id)
            .ok_or(Missing("parameter environment"))?;
        let field = &env.fields[index];
        let (root, root_ty, owned, storage) =
            (field.root, field.root_ty, field.owned, field.storage);
        let full_path = env.path(field).len();
        let (mut place, suffix) = if let Some((parent, receiver)) = active
            && let Some(&(slot, suffix)) = typed
                .environment(parent)
                .ok_or(Missing("parameter environment"))?
                .formations
                .get(&(site, u32::try_from(index)?))
        {
            (self.capture_place(site, parent, receiver, slot)?, suffix)
        } else {
            let slot = self
                .control
                .as_ref()
                .and_then(|control| control.locals.get(&root).copied())
                .ok_or_else(|| {
                    self.checker
                        .error(site, "constant closure capture is outside its body")
                })?;
            let ty = self
                .instance
                .map_or(root_ty, |instance| instance.ty(root_ty));
            let ty = self.specialize_call_type(site, ty)?;
            (self.local_place(slot, ty)?, full_path)
        };
        for step in full_path - suffix..full_path {
            let env = self
                .checker
                .typed
                .environment(id)
                .ok_or(Missing("parameter environment"))?;
            let (projection, ty) = env.path(&env.fields[index])[step];
            place = match projection {
                CaptureProjection::Field(selection) => {
                    let ty = self.specialize_call_type(site, ty)?;
                    self.capture_field(site, place, ty, selection)?
                }
                CaptureProjection::Dereference => {
                    let value = self.pattern_place_value(place, site)?;
                    self.dereference_place(site, value)?
                }
                CaptureProjection::OwnedBox => {
                    return Err(self
                        .checker
                        .error(site, "constant execution cannot dereference an owned box"));
                }
            };
        }
        if owned {
            let value = self.pattern_place_value(place, site)?;
            if place
                .ty
                .is_some_and(|ty| !self.checker.typed.types.is_copy(ty))
            {
                self.move_const_place(site, place)?;
            }
            Ok(self.metadata_share(value))
        } else {
            let mutable = matches!(
                self.checker.typed.types.get(storage),
                Shape::Reference(true, ..)
            );
            self.borrow_const_place(site, place, mutable)
        }
    }
}
