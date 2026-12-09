//! Compiler construction origin is distinct from the one checked deferred body.
use crate::{
    body::ir::{Body, BodyOrigin, Owner},
    sema::compiler_items::FutureGuards,
    types::{Kind, Store, TypeId, arena::Identity as Arena, instance::Instance, opaque::OpaqueId},
};

pub(crate) struct Permit {
    pub(super) identity: Identity,
    pub(super) future: TypeId,
    pub(super) public: TypeId,
    pub(super) execution: TypeId,
    pub(super) source: BodyOrigin,
    pub(super) arena: Arena,
}
pub(super) enum Identity {
    Constructor {
        instance: Instance,
        frame: TypeId,
    },
    Poll {
        instance: Instance,
        pin_field: crate::sema::members::FieldId,
        ready: crate::sema::members::VariantId,
        guards: FutureGuards,
    },
    SuspendingPoll {
        instance: Instance,
        evidence: Box<super::suspending_poll::GraphEvidence>,
        guards: FutureGuards,
    },
    CompilerCleanup {
        instance: Instance,
        evidence: Box<super::suspending_poll::compiled_drop::Evidence>,
        guards: FutureGuards,
    },
    Drop {
        frame: TypeId,
        cleanup: Option<Box<super::disposal::Cancellation>>,
    },
}
impl Permit {
    pub(crate) const fn instance(&self) -> Option<Instance> {
        match self.identity {
            Identity::Constructor { instance, .. }
            | Identity::Poll { instance, .. }
            | Identity::SuspendingPoll { instance, .. }
            | Identity::CompilerCleanup { instance, .. } => Some(instance),
            Identity::Drop { .. } => None,
        }
    }
    pub(crate) const fn entry(&self) -> Option<crate::types::future::EntryKey> {
        match self.identity {
            Identity::Constructor { .. } => None,
            Identity::Poll { .. }
            | Identity::SuspendingPoll { .. }
            | Identity::CompilerCleanup { .. } => Some(crate::types::future::EntryKey {
                future: self.future,
                operation: crate::types::future::Operation::Poll,
            }),
            Identity::Drop { .. } => Some(crate::types::future::EntryKey {
                future: self.future,
                operation: crate::types::future::Operation::Drop,
            }),
        }
    }
    /// A validated poll initializes the child and its fresh saved-local slots.
    /// The pending entry never repeats these writes onto occupied storage.
    pub(crate) fn initializes_slot(
        &self,
        body: &Body,
        place: crate::body::ir::Place,
        location: crate::body::storage::Location,
    ) -> bool {
        if !matches!(body.owner, Owner::FutureEntry { key, .. } if Some(key) == self.entry())
            || body.source != self.source
        {
            return false;
        }
        match &self.identity {
            Identity::SuspendingPoll { evidence, .. } => {
                evidence.initializes_slot(body, place, location)
            }
            Identity::CompilerCleanup { evidence, .. } => {
                evidence.initializes(body, place, location)
            }
            _ => false,
        }
    }
    /// Parking the owned reference transfers its pointer slot, not the
    /// pointee currently lent to the initialized child. The compiler
    /// cleanup state graph authenticates the exact capture and return.
    pub(crate) fn parks_cleanup_capture(
        &self,
        body: &Body,
        projection: crate::body::ir::ProjectionId,
        source: crate::body::ir::LocalId,
    ) -> bool {
        matches!(&self.identity, Identity::CompilerCleanup { evidence, .. }
            if body.source == self.source
                && matches!(body.owner, Owner::FutureEntry { key, .. } if Some(key) == self.entry())
                && evidence.parks_capture(projection, source))
    }

    /// The validated immutable family lends only its actual compiler state read.
    pub(crate) fn state_read(
        &self,
        types: &Store,
        body: &Body,
        place: crate::body::ir::Place,
    ) -> Result<bool, &'static str> {
        use crate::body::ir::{Place, ProjectionId, ProjectionKind};
        let coordinate = match self.identity {
            Identity::Constructor { .. } => return Ok(false),
            Identity::Poll { .. }
            | Identity::SuspendingPoll { .. }
            | Identity::CompilerCleanup { .. } => 2,
            Identity::Drop { .. } => 1,
        };
        if place != Place::Projection(ProjectionId(coordinate)) {
            return Ok(false);
        }
        self.family(types)?;
        if body.source != self.source
            || !matches!(body.owner, Owner::FutureEntry { key, signature, execution } if Some(key)==self.entry() && signature==self.public && execution==self.execution)
        {
            return Err("compiler state read changed its actual generated family");
        }
        let Some(state) = body.projections.get(coordinate as usize) else {
            return Err("compiler state read lost its actual place");
        };
        if state.base != Place::Projection(ProjectionId(coordinate - 1))
            || state.ty != types.future_state_type(self.future)?
            || !matches!(state.kind, ProjectionKind::FutureField(0))
        {
            return Err("compiler state read differs from its actual typed state coordinate");
        }
        Ok(true)
    }
    pub(crate) const fn future(&self) -> TypeId {
        self.future
    }
    pub(crate) const fn source(&self) -> BodyOrigin {
        self.source
    }
    pub(crate) fn pinned_locals(&self) -> &[super::PinnedLocal] {
        match &self.identity {
            Identity::SuspendingPoll { evidence, .. } => &evidence.pinned,
            _ => &[],
        }
    }
    pub(crate) fn require_original(
        &self,
        original: &Body,
        body: &Body,
    ) -> Result<(), &'static str> {
        match self.identity {
            Identity::Poll { guards, .. } => {
                super::resumption::require_original(original, body, guards)?;
            }
            Identity::SuspendingPoll { ref evidence, .. } => {
                super::suspending_poll::require_original(evidence, original, body)?;
            }
            _ => {}
        }
        Ok(())
    }
    pub(crate) fn family(&self, types: &Store) -> Result<OpaqueId, &'static str> {
        if !types.has_identity(&self.arena) {
            return Err("future constructor permit belongs to another actual arena");
        }
        let Some(Kind::Future { identity, .. }) = types.kind(self.future) else {
            return Err("future constructor permit lost its actual complete future");
        };
        Ok(identity)
    }
    pub(crate) fn require_current(&self, types: &Store, body: &Body) -> Result<(), &'static str> {
        self.family(types)?;
        if body.promotions.is_some()
            || body.closure_calls.is_some()
            || body.has_resolved_callables()
        {
            return Err("generated future entry has unrelated lexical or callable payloads");
        }
        if matches!(self.identity, Identity::Poll { .. }) {
            return super::resumption::validate(types, body, self);
        }
        if let Identity::SuspendingPoll {
            ref evidence,
            guards,
            ..
        } = self.identity
        {
            return super::suspending_poll::validate(types, body, self, evidence, guards);
        }
        if let Identity::CompilerCleanup {
            ref evidence,
            guards,
            ..
        } = self.identity
        {
            return super::suspending_poll::compiled_drop::validate(
                types, body, self, evidence, guards,
            );
        }
        if body.static_types.is_some() || body.static_permissions.is_some() {
            return Err("non-CFG future entry has unrelated static storage facts");
        }
        let Some(instance) = self.instance() else {
            if body.instance.is_some()
                || body.source != self.source
                || body.result != TypeId::UNIT
                || body.const_context
                || !matches!(body.owner, Owner::FutureEntry { key, signature, execution } if Some(key)==self.entry() && signature==self.public && execution==self.execution)
            {
                return Err("future Drop changed its actual family, origin or signature worlds");
            }
            return super::disposal::validate(types, body, self);
        };
        let Some(Kind::FunctionItem {
            item, signature, ..
        }) = types.kind(instance.ty())
        else {
            return Err("future constructor permit lost its real public function item");
        };
        let Identity::Constructor { frame, .. } = self.identity else {
            return Err("future constructor permit lost its actual execution frame");
        };
        if signature != self.public
            || body.instance != Some(instance)
            || body.source != self.source
            || body.result != frame
            || body.const_context
            || !matches!(body.owner, Owner::Function {definition, signature, execution:Some(execution)}
                if definition.0 == item.0 && signature == self.public && execution == self.execution)
        {
            return Err(
                "future constructor changed its checked origin, full instance or signature worlds",
            );
        }
        super::creation::require_body(types, body, self)
    }
}

#[cfg(test)]
const _: () = assert!(size_of::<Permit>() <= 104);
