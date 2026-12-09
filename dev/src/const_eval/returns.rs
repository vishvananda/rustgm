//! Returning frames publish completed storage before their suspended parent resumes.
use super::cyclic_storage::Publication;
use super::{Failure, Frame, Machine, Owner, ValueId, code::Code};
use crate::sema::values::Constant;

impl Machine<'_, '_> {
    pub(super) fn returned(
        &mut self,
        frame: Frame,
        body: &Code,
        value: ValueId,
    ) -> Result<Option<Constant>, Failure> {
        let result_ty = body
            .values
            .get(value.0 as usize)
            .ok_or("constant return lacks a typed value")?
            .ty;
        let result = Self::value(&frame, value)?;
        self.complete_return(frame, body, result, result_ty)
    }

    pub(super) fn complete_return(
        &mut self,
        frame: Frame,
        body: &Code,
        result: Constant,
        result_ty: crate::types::TypeId,
    ) -> Result<Option<Constant>, Failure> {
        self.slots -= frame.locals.len() + frame.values.len() + frame.cleanup_slots();
        self.memory.expire(&frame.allocations);
        self.validate_extended_storage(&frame, body)?;
        if matches!(frame.return_to, super::ReturnTo::Cleanup(_)) {
            self.cleanup_returned(frame, body, result, result_ty)?;
            return Ok(None);
        }
        if matches!(frame.return_to, super::ReturnTo::ExplicitCleanup) {
            self.explicit_drop_returned(&frame, body, result, result_ty)?;
            return Ok(None);
        }
        if let Owner::Initializer { definition, .. } = body.owner {
            self.active_initializers.remove(&definition);
            self.validate_result(result, result_ty)?;
            self.publish_initializer(Publication::Definition(definition), result, result_ty)?;
        }
        if let Owner::InitializerInstance { instance, .. } = body.owner {
            if !self.active_associated.remove(&(instance, body.result)) {
                return Err("selected initializer return lost active identity".into());
            }
            self.validate_result(result, result_ty)?;
            self.publish_initializer(
                Publication::Associated {
                    instance,
                    result: body.result,
                    source: body.source_only,
                },
                result,
                result_ty,
            )?;
        }
        if self.active_inline.remove(&body.source) {
            self.validate_result(result, result_ty)?;
            self.publish_initializer(Publication::Inline(body.source), result, result_ty)?;
        }
        if let Owner::AnonymousInstance(instance) = body.owner {
            if body.source_only
                != matches!(
                    instance.enclosing(),
                    crate::sema::inline_constants::Context::SourceInitializer(_)
                )
            {
                return Err("anonymous return has a different publication context".into());
            }
            if !self.active_anonymous.remove(&(instance, body.result)) {
                return Err("anonymous return lost its active identity".into());
            }
            self.validate_result(result, result_ty)?;
            self.publish_initializer(
                Publication::Anonymous(instance, body.result),
                result,
                result_ty,
            )?;
        }
        if frame.return_to == super::ReturnTo::CycleStorage {
            return Ok(None);
        }
        if let Some(parent) = self.frames.last_mut() {
            // Storage-read preparation publishes its initializer without a value destination.
            if frame.return_to == super::ReturnTo::Root
                && matches!(body.owner, Owner::Initializer { .. })
            {
                return Ok(None);
            }
            let super::ReturnTo::Value(target) = frame.return_to else {
                return Err("constant return has no destination".into());
            };
            parent.values[target.0 as usize] = Some(result);
            parent.temporaries.remove(&target);
            return Ok(None);
        }
        self.validate_result(result, result_ty)?;
        Ok(Some(result))
    }
}
