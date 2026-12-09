//! Actual function entry shares const gates without treating Invoke as an intrinsic call.
use super::{Constant, Failure, Frame, Machine, Requirement, code::Code};
use crate::{
    resolve::model::DefId,
    types::{Kind, instance::Instance},
};
#[cfg(test)]
#[path = "../../tests/invariants/invoked_signatures.rs"]
mod tests;
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Form {
    Direct,
    Invoke,
    Selected { selector: Instance },
}
pub(super) enum Outcome {
    Constant(Constant),
    Enter(usize),
    Pending,
}
impl Machine<'_, '_> {
    pub(super) fn function_call(
        &mut self,
        body: &Code,
        frame: &Frame,
        target: Instance,
        form: Form,
    ) -> Result<Outcome, Failure> {
        self.evaluator.check_source_call_policy()?;
        let Some(Kind::FunctionItem { item, .. }) = self.evaluator.facts().types.kind(target.ty())
        else {
            return Err("constant callable lost its item identity".into());
        };
        let definition = DefId(item.0);
        let default = self.check_default_call(body, frame, target, form)?;
        if !default && !self.evaluator.facts().is_const_function(definition) {
            return Err("non-const calls are not allowed during constant execution".into());
        }
        crate::sema::compiler_items::check_const_async_glue(self.evaluator.facts(), target)?;
        if !matches!(form, Form::Direct) {
            crate::sema::compiler_items::check_const_drop_glue(self.evaluator.facts(), target)?;
        }
        if !default && let Some(catalog) = self.evaluator.facts().source_bindings.as_deref() {
            // Direct calls already passed the reached intrinsic dispatch lookup.
            let intrinsic = if matches!(form, Form::Direct) {
                None
            } else {
                catalog.intrinsic_kind(definition)?
            };
            if matches!(
                intrinsic,
                Some(crate::support::bindings::SourceIntrinsic::Declaration(_))
            ) {
                return Err("source intrinsic constant execution is not implemented".into());
            }
            if matches!(form, Form::Selected { .. }) && intrinsic.is_some() {
                return Err(
                    "source intrinsic selected callback execution is not implemented".into(),
                );
            }
            if catalog.requires_const_payment(definition)? {
                if let Some(index) = self.consume_const_call(body, frame, target, form)? {
                    if matches!(form, Form::Selected { .. } | Form::Invoke) {
                        self.validate_invoked_entry(index, target)?;
                    }
                    if matches!(form, Form::Selected { .. }) {
                        self.validate_selected_entry(index, target)?;
                    }
                    return Ok(Outcome::Enter(index));
                }
                self.waiting = Some(Requirement::FunctionBody(target));
                return Ok(Outcome::Pending);
            }
            if self.paid_call.is_some() {
                return Err("source const payment changed its declaration effect".into());
            }
            catalog.check_const_call(definition)?;
            if matches!(form, Form::Invoke) && intrinsic.is_some() {
                return Err("source intrinsic Invoke execution is not implemented".into());
            }
        }
        if matches!(form, Form::Direct) {
            if let Some(outcome) = self.source_format_panic(body, frame, target)? {
                return Ok(outcome);
            }
            self.source_panic_call(body, frame, target)?;
            match self.source_intrinsic_call(body, frame, target)? {
                super::executed_calls::Answer::Ready(value) => return Ok(Outcome::Constant(value)),
                super::executed_calls::Answer::Pending => return Ok(Outcome::Pending),
                super::executed_calls::Answer::Ordinary => {}
            }
        }
        let selected = self.bodies.functions.get(&target).copied().or_else(|| {
            if !default && matches!(form, Form::Direct) {
                self.bodies.definitions.get(&definition).copied()
            } else {
                None
            }
        });
        let Some(index) = selected else {
            self.waiting = Some(Requirement::FunctionBody(target));
            return Ok(Outcome::Pending);
        };
        if default || !matches!(form, Form::Direct) {
            self.validate_invoked_entry(index, target)?;
        }
        if default || matches!(form, Form::Selected { .. }) {
            self.validate_selected_entry(index, target)?;
        }
        Ok(Outcome::Enter(index))
    }
    fn validate_selected_entry(&self, index: usize, target: Instance) -> Result<(), &'static str> {
        let facts = self.evaluator.facts();
        let code = self
            .bodies
            .code(index)
            .ok_or("selected const callback code disappeared")?;
        let Some(Kind::FunctionItem {
            item, signature, ..
        }) = facts.types.kind(target.ty())
        else {
            return Err("selected const callback lost its complete function item");
        };
        let definition = DefId(item.0);
        let header = facts
            .declaration_header(definition)?
            .ok_or("selected const callback has no actual declaration")?;
        let source = if let Some(local) = header.declaration.source() {
            header
                .body
                .unwrap_or(crate::resolve::body_origin::BodyOrigin::Source(local))
        } else if facts.is_const_function(definition) || facts.imported_const_default(definition)? {
            header
                .body
                .ok_or("selected const default lost its actual imported body")?
        } else {
            return Err("selected const callback has no actual declaration");
        };
        let Some((public, owned)) = code.owner.signatures() else {
            return Err("selected const callback has no paired callable signatures");
        };
        let Some(Kind::Function {
            bound_regions: owned_regions,
            parameters: owned_inputs,
            result,
            ..
        }) = facts.types.kind(owned)
        else {
            return Err("selected const callback has no exact opened execution signature");
        };
        let Some(Kind::Function {
            bound_regions: public_regions,
            parameters: public_inputs,
            result: public_result,
            ..
        }) = facts.types.kind(public)
        else {
            return Err("selected const callback lost its public function signature");
        };
        // A scoped generic argument can introduce private body slots without
        // changing any value that this call transfers across the interface.
        let private_only = public_regions == 0
            && owned_regions != 0
            && code.instance == Some(target)
            && facts.types.needs_region_context(target.ty()) == Some(true)
            && facts.types.needs_region_context(public) == Some(false)
            && public_inputs == owned_inputs;
        if (!private_only && public_regions != owned_regions)
            || (public_regions == 0 && public_result != result)
        {
            return Err("selected const callback changed its paired public/owned binders");
        }
        if self.bodies.functions.get(&target) != Some(&index)
            || code.source != source
            || public != signature
            || result != code.result
            || code.owner.key(code.source) != crate::body::ir::BodyKey::Declaration(definition)
        {
            return Err("selected const callback changed source/owner/instance/signature/index");
        }
        Ok(())
    }
    pub(super) fn validate_invoked_entry(
        &self,
        index: usize,
        target: Instance,
    ) -> Result<(), &'static str> {
        self.bodies.validate_entry(index)?;
        let code = self
            .bodies
            .code(index)
            .ok_or("Invoke callee code disappeared")?;
        let Some(Kind::FunctionItem {
            item,
            signature,
            arguments,
        }) = self.evaluator.facts().types.kind(target.ty())
        else {
            return Err("Invoke target lost its full instance");
        };
        let crate::body::ir::Owner::Function { definition, .. } = code.owner else {
            return Err("Invoke selected a non-function body");
        };
        let Some(Kind::Function {
            bound_regions: public_regions,
            result: public_result,
            ..
        }) = self.evaluator.facts().types.kind(signature)
        else {
            return Err("Invoke target lost its signature");
        };
        let Some((public, owned)) = code.owner.signatures() else {
            return Err("Invoke target lost its paired signatures");
        };
        let Some(Kind::Function { result, .. }) = self.evaluator.facts().types.kind(owned) else {
            return Err("Invoke target lost its owned signature");
        };
        if !code.const_context
            || definition != DefId(item.0)
            || code.result != result
            || public != signature
            || (public_regions == 0 && public_result != result)
            || code.instance.is_some_and(|instance| instance != target)
            || (code.instance.is_none()
                && self
                    .evaluator
                    .facts()
                    .types
                    .arguments(arguments)
                    .is_none_or(|args| args.len() != 0))
        {
            return Err("Invoke selected another callable body or complete instance");
        }
        Ok(())
    }
}
