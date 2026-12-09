//! Async cleanup absence requires the exhaustive actual implementation pass.
use super::{AsyncCleanupPlan, AsyncDropSyncFallback, Catalog, async_cleanup::Operation};
use crate::{
    resolve::model::DefId,
    support::{bindings::LangItem, hash::HashMap},
    types::TypeId,
};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Registration {
    pub(super) declaration: Option<DefId>,
    helper: Option<Helper>,
}

struct Helper {
    operation: Option<Operation>,
    synchronous: Option<AsyncDropSyncFallback>,
    plans: HashMap<TypeId, Arc<AsyncCleanupPlan>>,
}

impl Catalog {
    /// Source registration completes separately from the ordinary trait header.
    pub(in crate::sema) fn complete_async_destructor_registration(
        &mut self,
    ) -> Result<(), &'static str> {
        let Some(declaration) = self.validated_role(LangItem::AsyncDrop)? else {
            return Ok(());
        };
        let registered = self
            .async_destruction_registration
            .get_or_insert_with(Box::default);
        if registered.declaration.is_some() {
            return Err("source async destructor registration was completed twice");
        }
        registered.declaration = Some(declaration.definition);
        Ok(())
    }

    /// A reserved trait never authorizes an absent asynchronous destructor.
    pub(crate) fn require_async_destructor_registration(&self) -> Result<(), &'static str> {
        let registered = self.async_destruction();
        let Some(declaration) = self.validated_role(LangItem::AsyncDrop)? else {
            return if registered.is_none() {
                Ok(())
            } else {
                Err("async destructor registration has no actual source declaration")
            };
        };
        if registered != Some(declaration.definition) {
            return Err("source async destructor registration requires exhaustive preparation");
        }
        Ok(())
    }
    pub(in crate::sema) fn async_destruction(&self) -> Option<DefId> {
        self.async_destruction_registration.as_deref()?.declaration
    }

    pub(in crate::sema) const fn async_registration_bytes() -> usize {
        size_of::<Registration>()
    }

    pub(in crate::sema) fn compiler_async_drop_contract(
        &mut self,
        operation: Option<Operation>,
        synchronous: Option<AsyncDropSyncFallback>,
    ) -> Result<(), &'static str> {
        self.require_async_destructor_registration()?;
        let registration = self
            .async_destruction_registration
            .get_or_insert_with(Box::default);
        if registration.helper.is_some() {
            return Err("compiler async cleanup helper contract has already been sealed");
        }
        registration.helper = Some(Helper {
            operation,
            synchronous,
            plans: HashMap::default(),
        });
        Ok(())
    }

    pub(super) fn async_drop_plans(
        &self,
    ) -> Result<&HashMap<TypeId, Arc<AsyncCleanupPlan>>, &'static str> {
        Ok(&self
            .async_destruction_registration
            .as_deref()
            .and_then(|state| state.helper.as_ref())
            .ok_or("async cleanup requires its actual sealed helper")?
            .plans)
    }

    pub(super) fn retain_async_drop_plan(
        &mut self,
        target: TypeId,
        plan: Arc<AsyncCleanupPlan>,
    ) -> Result<(), &'static str> {
        let helper = self
            .async_destruction_registration
            .as_deref_mut()
            .and_then(|state| state.helper.as_mut())
            .ok_or("async cleanup requires its actual sealed helper")?;
        if helper.plans.insert(target, plan).is_some() {
            return Err("async cleanup rewrote its exact sealed recipe");
        }
        Ok(())
    }

    pub(in crate::sema) fn async_drop_operation(&self) -> Option<Operation> {
        self.async_destruction_registration
            .as_deref()?
            .helper
            .as_ref()?
            .operation
    }

    pub(crate) fn async_drop_sync(&self) -> Option<AsyncDropSyncFallback> {
        self.async_destruction_registration
            .as_deref()?
            .helper
            .as_ref()?
            .synchronous
    }
}
