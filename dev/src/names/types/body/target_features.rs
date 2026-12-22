use super::{Body, Result, Shape, Site, Term};
use crate::names::types::x86_features::TargetFeatures;

impl Body<'_, '_> {
    pub(super) fn enabled_target_features(&self) -> TargetFeatures {
        self.scratch
            .target_feature_owner
            .map(|def| self.checker.typed.target_features(def))
            .unwrap_or_default()
    }

    fn callable_target_features(&self, callable: Option<Shape<Term>>) -> TargetFeatures {
        let def = match callable {
            Some(Shape::Item(def, ..)) => def,
            Some(Shape::Closure(closure, ..)) => closure.symbol(),
            _ => return TargetFeatures::default(),
        };
        self.checker.typed.target_features(def)
    }

    pub(super) fn check_call_target_features(
        &mut self,
        site: Site,
        callable: Term,
        unsafe_: bool,
    ) -> Result<bool> {
        let (_, mut shape) = self.shape(callable);
        while let Some(Shape::Reference(_, _, referent)) = shape {
            shape = self.shape(referent).1;
        }
        let required = self.callable_target_features(shape);
        if required.is_empty() || unsafe_ && !required.implicit_safety() {
            return Ok(false);
        }
        if !self.enabled_target_features().includes(required) {
            self.require_unsafe(
                site,
                "call requires an unsafe context or the callee's target features",
            )?;
        }
        Ok(true)
    }

    pub(super) fn check_pointer_target_features(
        &self,
        site: Site,
        callable: Option<Shape<Term>>,
        unsafe_pointer: bool,
    ) -> Result<bool> {
        if unsafe_pointer || self.checker.typed.target_features.is_none() {
            return Ok(false);
        }
        let required = self.callable_target_features(callable);
        if !self.enabled_target_features().includes(required) {
            let message = if self.checker.listing.types {
                "incompatible callable convention or safety"
            } else {
                "safe function pointer requires the callable's target features"
            };
            return Err(self.checker.error(site, message));
        }
        Ok(matches!(callable, Some(Shape::Item(..))) && required.implicit_safety())
    }

    // A safe item with target features reifies as a safe pointer only
    // where the enclosing body already supplies all its requirements.
    pub(super) fn item_join_signature(&mut self, item: super::DefId, signature: Term) -> Term {
        let required = self.checker.typed.target_features(item);
        if required.implicit_safety() && self.enabled_target_features().includes(required) {
            self.safe_feature_signature(signature)
        } else {
            signature
        }
    }

    pub(super) fn safe_feature_signature(&mut self, signature: Term) -> Term {
        self.scratch
            .terms
            .safe_feature_signature(&mut self.checker.typed.types, signature)
    }
}
