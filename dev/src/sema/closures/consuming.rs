//! A consuming async call moves Self into a distinct deferred body and Future.
use super::{Bodies, Body, ClosureId, Execution};
use crate::{
    resolve::{expansion::Report, model::ScopeDeclaration, package::Error},
    sema::model::{Declarations, Function},
    support::{hash::HashMap, retained::Growth},
    types::{Kind, TypeId, closure::CallKind},
};

#[derive(Default)]
pub(super) struct Variants {
    bodies: HashMap<ClosureId, Body>,
}

impl Bodies {
    pub(crate) fn consuming_execution(&self, identity: ClosureId) -> Option<&Body> {
        self.consuming.as_deref()?.bodies.get(&identity)
    }

    pub(super) fn async_execution(&self, identity: ClosureId, by_move: bool) -> Option<&Body> {
        if by_move && let Some(body) = self.consuming_execution(identity) {
            return Some(body);
        }
        self.identity(identity)
    }

    pub(crate) fn execution_variant(
        &self,
        identity: ClosureId,
        signature: Option<TypeId>,
    ) -> Option<(&Body, bool)> {
        if let Some(body) = self.consuming_execution(identity)
            && signature == body.execution.map(|execution| execution.signature)
        {
            return Some((body, true));
        }
        self.identity(identity).map(|body| (body, false))
    }
}

impl Declarations {
    pub(crate) fn lending_family_functions(
        &self,
        function: Function,
    ) -> Option<(Function, Function)> {
        let variants = self.closures.consuming.as_deref()?;
        let primary = self.closures.get(function.node)?;
        let consuming = variants.bodies.get(&primary.identity)?;
        let lookup = |body: &Body| {
            let owner = body.deferred?;
            let actual = *self.functions.get(*self.function_indices.get(&owner)?)?;
            (actual.definition == owner
                && self.lending_constructor(&actual)?.deferred == Some(owner))
            .then_some(actual)
        };
        let (primary, consuming) = (lookup(primary)?, lookup(consuming)?);
        (function.definition == primary.definition || function.definition == consuming.definition)
            .then_some((primary, consuming))
    }

    pub(in crate::sema) fn declare_consuming_closure_future(
        &mut self,
        report: &Report,
        primary: Body,
    ) -> Result<Option<Function>, Error> {
        let (Some(deferred), Some(execution)) = (primary.deferred, primary.execution) else {
            return Ok(None);
        };
        if execution.receiver == CallKind::Once || self.source_bindings.is_none() {
            return Ok(None);
        }
        let error = |message| Self::error(report, primary.source, message);
        let definition = &report.resolution.definitions[deferred.0 as usize];
        let ScopeDeclaration::AsyncClosure {
            deferred: original,
            by_move,
        } = report.resolution.scopes[definition.scope.0 as usize].declaration
        else {
            return Err(error("consuming async call lost its reserved source owner"));
        };
        if original != deferred || definition.node != Some(primary.source) {
            return Err(error(
                "consuming async call has a different authored closure",
            ));
        }
        let execution = self
            .own_async_capture_environment(primary, execution)
            .map_err(error)?;
        let body = Body {
            deferred: Some(by_move),
            execution: Some(execution),
            ..primary
        };
        let existing = self.closures.consuming.as_deref();
        let (len, capacity) = existing.map_or((0, 0), |v| (v.bodies.len(), v.bodies.capacity()));
        let growth = Growth::map::<ClosureId, Body>(len, capacity, 1);
        self.charge_caller_inputs(
            growth.work,
            growth.bytes.saturating_add(if existing.is_none() {
                size_of::<Variants>()
            } else {
                0
            }),
        )
        .map_err(error)?;
        let function = self.declare_lending_result(report, body)?;
        if self
            .closures
            .consuming
            .get_or_insert_with(Default::default)
            .bodies
            .insert(primary.identity, body)
            .is_some()
        {
            return Err(error("consuming async execution was already published"));
        }
        Ok(function)
    }

    fn own_async_capture_environment(
        &mut self,
        body: Body,
        original: Execution,
    ) -> Result<Execution, &'static str> {
        let Some(Kind::Function {
            parameters,
            bound_regions,
            unsafe_,
            convention,
            result,
        }) = self.types.kind(original.signature)
        else {
            return Err("consuming async execution has no checked source inputs");
        };
        if original.universals != bound_regions
            || body.universals.checked_add(1) != Some(bound_regions)
        {
            return Err("consuming async execution did not isolate its receiver lifetime");
        }
        let (types, payments) = self.caller_input_store()?;
        let pay = |work, bytes| payments.charge(work, bytes);
        let (_, tail) = types
            .list(parameters)
            .and_then(|params| params.split_first())
            .ok_or("consuming async execution has no receiver to replace")?;
        let count = tail.len().saturating_add(1);
        pay(count, count.saturating_mul(size_of::<TypeId>()))?;
        let mut owned = Vec::with_capacity(count);
        owned.push(original.self_ty);
        owned.extend_from_slice(tail);
        let parameters = types.intern_list_observed::<true>(&owned, &pay)?;
        let signature = types.intern_observed::<true>(
            Kind::Function {
                parameters,
                bound_regions: body.universals,
                unsafe_,
                convention,
                result,
            },
            &pay,
        )?;
        Ok(Execution {
            self_ty: original.self_ty,
            signature,
            universals: body.universals,
            receiver: CallKind::Once,
        })
    }
}
