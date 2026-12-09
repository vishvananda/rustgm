//! Closure identity is nominal; callable contracts and stored captures are separate edges.
mod referenced_leaf;
use super::{
    GenericArgs, Store, TypeId,
    properties::{Properties, Property},
};
pub(crate) use referenced_leaf::{leaf as reference_leaf, terminal as reference_terminal};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ClosureId(pub u32);

/// One concrete receiver adapter identity, separate from its original body.
/// Identity validation alone grants no execution or source-proof permission.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Adapter {
    instance: super::instance::Instance,
    receiver: TypeId,
    requested: crate::support::call_traits::CallTrait,
}
impl Adapter {
    pub(crate) fn new(
        types: &Store,
        instance: super::instance::Instance,
        requested: crate::support::call_traits::CallTrait,
    ) -> Result<Self, &'static str> {
        Self::for_receiver(types, instance, instance.ty(), requested)
    }
    pub(crate) fn for_receiver(
        types: &Store,
        instance: super::instance::Instance,
        receiver: TypeId,
        requested: crate::support::call_traits::CallTrait,
    ) -> Result<Self, &'static str> {
        let Some(super::Kind::Closure {
            identity,
            environment,
            ..
        }) = types.kind(instance.ty())
        else {
            return Err("receiver adapter requires a complete closure instance");
        };
        let strongest = types
            .closure_declaration(identity)
            .filter(|declaration| !declaration.deferred())
            .and_then(Declaration::kind)
            .ok_or("receiver adapter requires complete ordinary call permission")?;
        let mut permission = requested;
        // A returned `impl Fn` on the path is stored as its hidden closure.
        let mut referent_ty = types.storage_head(receiver)?;
        let mut depth = 0usize;
        while referent_ty != instance.ty() {
            depth += 1;
            if depth > 1_000_000 {
                return Err("receiver adapter reference path exceeds its work budget");
            }
            let Some(super::Kind::Reference {
                referent, mutable, ..
            }) = types.kind(referent_ty)
            else {
                return Err("receiver adapter Self is not its closure or a supported reference");
            };
            permission = permission
                .referent(mutable)
                .ok_or("mutable references do not implement shared call permission")?;
            referent_ty = types.storage_head(referent)?;
        }
        let required = CallKind::from_trait(permission);
        if environment == TypeId::UNIT
            || types.contains_parameters(instance.ty()) != Some(false)
            || types.contains_parameters(receiver) != Some(false)
            || (receiver == instance.ty() && strongest == required)
            || !strongest.implements(required)
        {
            return Err("receiver adapter requires a compatible concrete captured closure");
        }
        Ok(Self {
            instance,
            receiver,
            requested,
        })
    }
    pub(crate) fn validate(self, types: &Store) -> Result<(), &'static str> {
        if Self::for_receiver(types, self.instance, self.receiver, self.requested)? != self {
            return Err("receiver adapter differs from its canonical identity");
        }
        Ok(())
    }
    #[must_use]
    pub const fn receiver(self) -> TypeId {
        self.receiver
    }
    #[must_use]
    pub const fn instance(self) -> super::instance::Instance {
        self.instance
    }
    #[must_use]
    pub const fn requested(self) -> crate::support::call_traits::CallTrait {
        self.requested
    }
}

/// Receiver permission selected from the expected callable and checked body uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CallKind {
    Shared,
    Mutable,
    Once,
}

/// A reserved source body cannot authorize a call before its capture uses finish.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Declaration {
    Pending,
    PendingDeferred,
    Shared,
    Mutable,
    Once,
    ConstShared,
    ConstMutable,
    ConstOnce,
    DeferredShared,
    DeferredMutable,
    DeferredOnce,
}
impl Declaration {
    #[must_use]
    pub const fn kind(self) -> Option<CallKind> {
        match self {
            Self::Pending | Self::PendingDeferred => None,
            Self::Shared | Self::ConstShared | Self::DeferredShared => Some(CallKind::Shared),
            Self::Mutable | Self::ConstMutable | Self::DeferredMutable => Some(CallKind::Mutable),
            Self::Once | Self::ConstOnce | Self::DeferredOnce => Some(CallKind::Once),
        }
    }

    #[must_use]
    pub const fn constant(self) -> Option<bool> {
        match self {
            Self::Pending | Self::PendingDeferred => None,
            Self::Shared
            | Self::Mutable
            | Self::Once
            | Self::DeferredShared
            | Self::DeferredMutable
            | Self::DeferredOnce => Some(false),
            Self::ConstShared | Self::ConstMutable | Self::ConstOnce => Some(true),
        }
    }

    pub(crate) const fn pending(self) -> bool {
        matches!(self, Self::Pending | Self::PendingDeferred)
    }

    pub(crate) const fn deferred(self) -> bool {
        matches!(
            self,
            Self::PendingDeferred
                | Self::DeferredShared
                | Self::DeferredMutable
                | Self::DeferredOnce
        )
    }

    const fn completed(kind: CallKind, constant: bool, deferred: bool) -> Self {
        if deferred {
            return match kind {
                CallKind::Shared => Self::DeferredShared,
                CallKind::Mutable => Self::DeferredMutable,
                CallKind::Once => Self::DeferredOnce,
            };
        }
        match (kind, constant) {
            (CallKind::Shared, false) => Self::Shared,
            (CallKind::Mutable, false) => Self::Mutable,
            (CallKind::Once, false) => Self::Once,
            (CallKind::Shared, true) => Self::ConstShared,
            (CallKind::Mutable, true) => Self::ConstMutable,
            (CallKind::Once, true) => Self::ConstOnce,
        }
    }
}
#[cfg(test)]
const _: () = assert!(size_of::<Declaration>() == 1);
impl CallKind {
    pub(crate) const fn from_trait(kind: crate::support::call_traits::CallTrait) -> Self {
        match kind {
            crate::support::call_traits::CallTrait::Fn => Self::Shared,
            crate::support::call_traits::CallTrait::FnMut => Self::Mutable,
            crate::support::call_traits::CallTrait::FnOnce => Self::Once,
        }
    }
    #[must_use]
    pub const fn implements(self, required: Self) -> bool {
        self as u8 <= required as u8
    }
}

impl Store {
    /// Publish immutable body call permissions before interning its canonical type.
    /// Source identity and capture places remain owned by semantic analysis.
    /// # Errors
    /// Rejects compact identity overflow.
    pub fn declare_closure(&mut self, kind: CallKind) -> Result<ClosureId, &'static str> {
        let id = self.reserve_closure()?;
        self.complete_closure(id, kind)?;
        Ok(id)
    }

    /// Reserve identity while the body's signature and capture terms are inferred.
    /// Pending identities cannot be interned as canonical closure types.
    /// # Errors
    /// Rejects compact identity overflow.
    pub fn reserve_closure(&mut self) -> Result<ClosureId, &'static str> {
        self.reserve_closure_as(Declaration::Pending)
    }

    pub(crate) fn reserve_deferred_closure(&mut self) -> Result<ClosureId, &'static str> {
        self.reserve_closure_as(Declaration::PendingDeferred)
    }

    fn reserve_closure_as(&mut self, state: Declaration) -> Result<ClosureId, &'static str> {
        let declarations = self.closures.get_or_insert_with(Vec::new);
        let id = u32::try_from(declarations.len()).map_err(|_| "too many closure identities")?;
        declarations.push(state);
        Ok(ClosureId(id))
    }

    /// Seal one body's call permission before canonical type properties can exist.
    /// # Errors
    /// Rejects foreign identities and any attempt to revise a completed declaration.
    pub fn complete_closure(&mut self, id: ClosureId, kind: CallKind) -> Result<(), &'static str> {
        self.complete_callable(id, kind, false)
    }

    pub(crate) fn complete_const_closure(
        &mut self,
        id: ClosureId,
        kind: CallKind,
    ) -> Result<(), &'static str> {
        self.complete_callable(id, kind, true)
    }

    fn complete_callable(
        &mut self,
        id: ClosureId,
        kind: CallKind,
        constant: bool,
    ) -> Result<(), &'static str> {
        let declaration = self
            .closures
            .as_mut()
            .and_then(|declarations| declarations.get_mut(id.0 as usize))
            .ok_or("missing closure declaration")?;
        if !declaration.pending() {
            return Err("closure call permission is already complete");
        }
        let deferred = declaration.deferred();
        if deferred && constant {
            return Err("an authored deferred closure cannot be const");
        }
        *declaration = Declaration::completed(kind, constant, deferred);
        Ok(())
    }

    #[must_use]
    pub fn closure_declaration(&self, id: ClosureId) -> Option<Declaration> {
        self.closures.as_ref()?.get(id.0 as usize).copied()
    }

    #[must_use]
    pub fn closure_kind(&self, id: ClosureId) -> Option<CallKind> {
        self.closure_declaration(id)?.kind()
    }

    pub(super) fn closure_properties(
        &self,
        arguments: GenericArgs,
        signature: TypeId,
        environment: TypeId,
    ) -> Result<Properties, &'static str> {
        let mut result = *self
            .properties
            .get(environment.0 as usize)
            .ok_or("invalid closure environment")?;
        let signature = *self
            .properties
            .get(signature.0 as usize)
            .ok_or("invalid closure signature")?;
        result.include(signature);
        self.argument_properties(arguments, &mut result)?;
        // A closure always owns sized fields. Invalid captures cannot become a DST.
        result.set(
            Property::WellFormed,
            result.has(Property::WellFormed) && result.has(Property::Sized),
        );
        result.set(Property::Sized, true);
        Ok(result)
    }
}
