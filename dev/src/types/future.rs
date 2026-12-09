//! Authenticated future storage data stays under its actual opaque owner.
use super::{GenericArgs, Kind, ListId, Properties, Property, Store, TypeId, opaque::OpaqueId};
use crate::support::{hash::HashMap, retained::Growth};
use std::{cell::Cell, rc::Rc};

pub(crate) const PENDING_FRAME: &str = "future layout requires its checked suspension frame";

/// Generated operations have no invented function declaration or closure identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Operation {
    Poll,
    Drop,
}

/// Full semantic application; lifetime erasure is a separate ABI operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EntryKey {
    pub future: TypeId,
    pub operation: Operation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Application {
    pub captures: ListId,
    storage: ListId,
    project_storage: bool,
    compiler_cleanup: Option<bool>,
    pub output: TypeId,
}
#[derive(Clone, Copy)]
enum Cached {
    Active,
    Ready(Application),
    Failed(&'static str),
}

#[derive(Default)]
struct Budget {
    steps: Cell<usize>,
    bytes: Cell<usize>,
    failed: Cell<Option<&'static str>>,
}
impl Budget {
    fn charge(&self, steps: usize, bytes: usize) -> Result<(), &'static str> {
        if let Some(error) = self.failed.get() {
            return Err(error);
        }
        self.steps.set(self.steps.get().saturating_add(steps));
        self.bytes.set(self.bytes.get().saturating_add(bytes));
        if self.steps.get() > 32_000_000 || self.bytes.get() > 64 * 1024 * 1024 {
            let error = "future application work/storage budget exceeded";
            self.failed.set(Some(error));
            return Err(error);
        }
        Ok(())
    }
}
pub(super) struct Shape {
    application: TypeId,
    signature: TypeId,
    body_signature: TypeId,
    output: TypeId,
    authored_await: bool,
    frame: Frame,
    state_cleanup: bool,
    applications: HashMap<GenericArgs, Cached>,
    budget: Rc<Budget>,
}
#[derive(Clone, Copy)]
enum Frame {
    Pending,
    Captures {
        checked: bool,
    },
    Suspension(ListId),
    /// State field followed by the spills in the defining capture frame.
    GenericSuspension(ListId),
    CompilerCleanup,
}
impl Store {
    pub(crate) fn future_state_type(&self, future: TypeId) -> Result<TypeId, &'static str> {
        let Some(Kind::Future {
            identity,
            arguments,
        }) = self.kind(future)
        else {
            return Err("future state requires its actual complete application");
        };
        self.list(self.future_storage(identity, arguments)?)
            .and_then(|fields| fields.first().copied())
            .ok_or("future frame lost its actual state field")
    }

    pub(crate) fn authored_future_template(
        &self,
        identity: OpaqueId,
    ) -> Result<Option<(TypeId, TypeId, TypeId, TypeId)>, &'static str> {
        let Some(shape) = self
            .opaques
            .as_ref()
            .and_then(|rows| rows.get(identity.0 as usize))
            .and_then(|entry| entry.future.as_deref())
        else {
            return Ok(None);
        };
        self.require_future_shape(identity, shape)?;
        Ok(Some((
            shape.application,
            shape.signature,
            shape.body_signature,
            shape.output,
        )))
    }
    /// Provenance for a real verifier; the handle supplies no body or runtime readiness.
    pub(crate) fn future_proof_arena(
        &self,
        future: TypeId,
    ) -> Result<super::arena::Identity, &'static str> {
        let Some(Kind::Future {
            identity,
            arguments,
        }) = self.kind(future)
        else {
            return Err("future proof requires its actual complete type application");
        };
        self.future_application(identity, arguments)?;
        let shape = self
            .opaques
            .as_ref()
            .and_then(|rows| rows.get(identity.0 as usize))
            .and_then(|entry| entry.future.as_deref())
            .ok_or("future proof lost its actual source shape")?;
        shape
            .budget
            .charge(1, size_of::<Option<super::arena::Identity>>())?;
        self.existing_arena_identity()
            .cloned()
            .ok_or("future proof requires its prepaid source type arena")
    }
    pub(crate) const fn future_shape_allocation() -> usize {
        size_of::<Shape>() + size_of::<Budget>() + 2 * size_of::<usize>()
    }
    /// This is typed storage data only. The actual checked body remains in Prepared.
    pub(crate) fn declare_future_shape(
        &mut self,
        identity: OpaqueId,
        application: TypeId,
        signature: TypeId,
        output: TypeId,
        body_output: TypeId,
        authored_await: bool,
    ) -> Result<(), &'static str> {
        let budget = Budget::default();
        let arena = if self.existing_arena_identity().is_none() {
            super::arena::Identity::allocation_bytes()
        } else {
            0
        };
        budget.charge(1, Self::future_shape_allocation().saturating_add(arena))?;
        self.arena_identity();
        let Some(Kind::Function {
            bound_regions,
            parameters,
            unsafe_,
            convention,
            ..
        }) = self.kind(signature)
        else {
            return Err("future shape lost its actual constructor signature");
        };
        let body_signature = self.intern_observed::<true>(
            Kind::Function {
                bound_regions,
                parameters,
                result: body_output,
                unsafe_,
                convention,
            },
            &|steps, bytes| budget.charge(steps, bytes),
        )?;
        let captures = self
            .list(parameters)
            .ok_or("future shape lost its actual constructor parameters")?;
        let pending = authored_await || self.requires_checked_capture_layout(captures);
        let shape = Shape {
            application,
            signature,
            body_signature,
            output,
            authored_await,
            state_cleanup: false,
            frame: if pending {
                Frame::Pending
            } else {
                Frame::Captures { checked: false }
            },
            applications: HashMap::default(),
            budget: Rc::new(budget),
        };
        self.require_future_shape(identity, &shape)?;
        let entry = self
            .opaques
            .as_mut()
            .and_then(|rows| rows.get_mut(identity.0 as usize))
            .ok_or("future shape lost its actual opaque entry")?;
        if let Some(previous) = &entry.future {
            if (
                previous.application,
                previous.signature,
                previous.body_signature,
                previous.output,
                previous.authored_await,
            ) != (
                application,
                signature,
                body_signature,
                output,
                authored_await,
            ) {
                return Err("future shape changed its actual defining contract");
            }
            return Ok(());
        }
        entry.future = Some(Box::new(shape));
        Ok(())
    }
    fn require_future_shape(
        &self,
        identity: OpaqueId,
        shape: &Shape,
    ) -> Result<(GenericArgs, ListId), &'static str> {
        let contract = self
            .opaque_declaration(identity)
            .ok_or("future shape has no actual opaque declaration")?;
        let Some(Kind::Opaque(actual, captures)) = self.kind(shape.application) else {
            return Err("future shape lost its canonical formal application");
        };
        let Some(Kind::Function {
            bound_regions,
            parameters,
            result,
            unsafe_,
            convention,
        }) = self.kind(shape.signature)
        else {
            return Err("future shape lost its actual input signature");
        };
        let Some(Kind::Function {
            result: body_output,
            ..
        }) = self.kind(shape.body_signature)
        else {
            return Err("future shape lost its actual authored signature");
        };
        if self.kind(shape.body_signature)
            != Some(Kind::Function {
                bound_regions,
                parameters,
                result: body_output,
                unsafe_,
                convention,
            })
        {
            return Err("future shape changed its authored input or qualifier contract");
        }
        if actual != identity
            || result != shape.application
            || !contract.sized
            || contract.copies != super::copy::Properties::default()
            || self.arguments(captures).is_none()
            || self.list(parameters).is_none()
            || self.kind(shape.output).is_none()
        {
            return Err("future shape changed its actual formals, output or declared schema");
        }
        shape.budget.charge(1, 0)?;
        Ok((captures, parameters))
    }
    pub(crate) fn future_application(
        &self,
        identity: OpaqueId,
        arguments: GenericArgs,
    ) -> Result<Application, &'static str> {
        let shape = self
            .opaques
            .as_ref()
            .and_then(|rows| rows.get(identity.0 as usize))
            .and_then(|entry| entry.future.as_deref())
            .ok_or("future application requires its genuine authored shape")?;
        self.require_future_shape(identity, shape)?;
        match shape.applications.get(&arguments) {
            Some(Cached::Ready(value)) => Ok(*value),
            Some(Cached::Failed(error)) => Err(error),
            Some(Cached::Active) => Err("recursive future application preparation"),
            None => Err("future application requires its prepared complete captures"),
        }
    }
    fn frame_shape(&self, ty: TypeId) -> Option<(OpaqueId, GenericArgs, &Shape)> {
        let (Kind::Opaque(identity, arguments)
        | Kind::Future {
            identity,
            arguments,
        }) = self.kind(ty)?
        else {
            return None;
        };
        let shape = self
            .opaques
            .as_ref()?
            .get(identity.0 as usize)?
            .future
            .as_deref()?;
        Some((identity, arguments, shape))
    }

    /// A closed suspension layout has proved all started states cleanup-free.
    /// Dormant captures still need an exact destruction query.
    pub(crate) fn cleanup_free_frame_captures(&self, ty: TypeId) -> Option<&[TypeId]> {
        let (_, arguments, shape) = self.frame_shape(ty)?;
        if shape.state_cleanup
            || matches!(shape.frame, Frame::Pending)
            || matches!(shape.frame, Frame::Captures { checked: false }) && shape.authored_await
        {
            return None;
        }
        let Cached::Ready(application) = shape.applications.get(&arguments)? else {
            return None;
        };
        // Cancelling the compiler helper synchronously never runs the
        // asynchronous destruction program or its suspended child.
        if matches!(shape.frame, Frame::CompilerCleanup) && application.compiler_cleanup.is_none() {
            return None;
        }
        self.list(application.captures)
    }

    pub(crate) fn pending_future_frame(&self, future: TypeId) -> Option<OpaqueId> {
        if !matches!(self.kind(future), Some(Kind::Future { .. })) {
            return None;
        }
        self.pending_child_frame(future)
    }

    pub(crate) fn requires_checked_capture_layout(&self, captures: &[TypeId]) -> bool {
        captures.iter().any(|&ty| {
            matches!(
                self.kind(ty),
                Some(
                    Kind::Adt(..)
                        | Kind::Tuple(_)
                        | Kind::Array { .. }
                        | Kind::Reference { .. }
                        | Kind::Closure { .. }
                )
            )
        }) && captures.iter().all(|&ty| {
            // A formal borrow is a checked physical input, including one
            // inside Pin. Its lifetime is proved by the authored body and
            // opened per entry, not erased to enter the scalar fast path.
            self.is_sized(ty) == Some(true)
                && self.contains_projections(ty) == Some(false)
                && self.contains_parameters(ty) == Some(false)
        })
    }

    pub(crate) fn pending_child_frame(&self, future: TypeId) -> Option<OpaqueId> {
        let (identity, _, shape) = self.frame_shape(future)?;
        matches!(shape.frame, Frame::Pending).then_some(identity)
    }

    pub(crate) fn has_suspension_frame(&self, future: TypeId) -> bool {
        matches!(self.kind(future), Some(Kind::Future { identity, .. }) if self.opaques
            .as_ref()
            .and_then(|rows| rows.get(identity.0 as usize))
            .and_then(|entry| entry.future.as_deref())
            .is_some_and(|shape| matches!(shape.frame, Frame::Suspension(_) | Frame::GenericSuspension(_))))
    }

    pub(crate) fn has_checked_capture_frame(&self, future: TypeId) -> bool {
        self.frame_shape(future)
            .is_some_and(|(_, arguments, shape)| {
                matches!(shape.frame, Frame::Captures { checked: true })
                    || (matches!(shape.frame, Frame::CompilerCleanup)
                        && matches!(shape.applications.get(&arguments), Some(Cached::Ready(app))
                            if app.compiler_cleanup.is_some()))
            })
    }

    pub(crate) fn has_state_cleanup(&self, future: TypeId) -> bool {
        self.frame_shape(future)
            .is_some_and(|(_, _, shape)| shape.state_cleanup)
    }

    pub(crate) fn compiler_cleanup_frame(&self, future: TypeId) -> Option<bool> {
        let (_, arguments, shape) = self.frame_shape(future)?;
        if !matches!(shape.frame, Frame::CompilerCleanup) {
            return None;
        }
        let Cached::Ready(application) = shape.applications.get(&arguments)? else {
            return None;
        };
        application.compiler_cleanup
    }

    pub(crate) fn compiler_cleanup_children(
        &self,
        future: TypeId,
    ) -> Result<&[TypeId], &'static str> {
        if self.compiler_cleanup_frame(future) != Some(true) {
            return Err("compiler cleanup has no sealed child state");
        }
        let (identity, arguments, _) = self
            .frame_shape(future)
            .ok_or("compiler cleanup lost its exact frame")?;
        let application = self.future_application(identity, arguments)?;
        let prefix = self
            .list(application.captures)
            .ok_or("compiler cleanup lost its captured prefix")?
            .len()
            + 1;
        self.list(application.storage)
            .and_then(|fields| fields.get(prefix..))
            .ok_or("compiler cleanup lost its exact child coordinates")
    }

    /// Source-frame proof or a nonsuspending frame of intrinsically drop-free values.
    pub(crate) fn admits_stack_cleanup(&self, future: TypeId) -> bool {
        self.has_suspension_frame(future)
            || self.has_checked_capture_frame(future)
            || self
                .cleanup_free_frame_captures(future)
                .is_some_and(|captures| {
                    captures
                        .iter()
                        .all(|&ty| matches!(self.kind(ty), Some(Kind::Primitive(_))))
                })
    }

    pub(crate) fn future_storage(
        &self,
        identity: OpaqueId,
        arguments: GenericArgs,
    ) -> Result<ListId, &'static str> {
        let shape = self
            .opaques
            .as_ref()
            .and_then(|rows| rows.get(identity.0 as usize))
            .and_then(|entry| entry.future.as_deref())
            .ok_or("future storage requires its genuine authored shape")?;
        match shape.frame {
            Frame::Pending => Err(PENDING_FRAME),
            Frame::Captures { .. } | Frame::GenericSuspension(_) => {
                let application = self.future_application(identity, arguments)?;
                if application.project_storage {
                    Err(PENDING_FRAME)
                } else {
                    Ok(application.storage)
                }
            }
            Frame::CompilerCleanup => {
                let application = self.future_application(identity, arguments)?;
                application.compiler_cleanup.ok_or(PENDING_FRAME)?;
                Ok(application.storage)
            }
            Frame::Suspension(fields) => match shape.applications.get(&arguments) {
                Some(Cached::Ready(_)) => Ok(fields),
                _ => Err("sealed suspension frame requires a prepared future application"),
            },
        }
    }

    /// A generic future can expose its checked family without giving a
    /// concrete ABI to a recursive program whose fields depend on its dropee.
    pub(crate) fn symbolic_future_storage(&self, future: TypeId) -> Result<bool, &'static str> {
        if self.contains_parameters(future) != Some(true) {
            return Ok(false);
        }
        let Some((_, _, shape)) = self.frame_shape(future) else {
            return Ok(false);
        };
        Ok(matches!(shape.frame, Frame::CompilerCleanup)
            || self.future_projected_storage(future)?.is_some())
    }

    pub(crate) fn future_projected_storage(
        &self,
        future: TypeId,
    ) -> Result<Option<ListId>, &'static str> {
        let Some(Kind::Future {
            identity,
            arguments,
        }) = self.kind(future)
        else {
            return Ok(None);
        };
        let application = self.future_application(identity, arguments)?;
        Ok(application.project_storage.then_some(application.storage))
    }

    /// Keep semantic family identity separate from the concrete storage selected
    /// for this exact application. Independent callers may share the sealed row.
    pub(crate) fn publish_future_projected_storage(
        &mut self,
        future: TypeId,
        symbolic: ListId,
        concrete: ListId,
    ) -> Result<(), &'static str> {
        let Some(Kind::Future {
            identity,
            arguments,
        }) = self.kind(future)
        else {
            return Err("projected frame requires its actual future identity");
        };
        let mut application = self.future_application(identity, arguments)?;
        let count = self
            .list(application.captures)
            .ok_or("projected frame lost its captures")?
            .len()
            + 1;
        let original = self
            .list(symbolic)
            .ok_or("missing projected frame fields")?;
        let fields = self
            .list(concrete)
            .ok_or("missing normalized frame fields")?;
        if !application.project_storage
            || application.storage != symbolic
            || fields.len() != original.len()
            || fields.get(..count) != original.get(..count)
            || fields
                .iter()
                .any(|&ty| self.contains_projections(ty) != Some(false))
        {
            return Err("normalized frame changed its checked fields or capture coordinate");
        }
        application.storage = concrete;
        application.project_storage = false;
        self.future_cache(identity)?
            .insert(arguments, Cached::Ready(application));
        Ok(())
    }

    /// A compiler operation requests its own checked frame before the
    /// provisional capture coordinates may be used for any native layout.
    pub(crate) fn defer_compiler_capture_frame(
        &mut self,
        identity: OpaqueId,
    ) -> Result<(), &'static str> {
        let shape = self
            .opaques
            .as_mut()
            .and_then(|rows| rows.get_mut(identity.0 as usize))
            .and_then(|entry| entry.future.as_deref_mut())
            .ok_or("compiler frame requires its genuine registered shape")?;
        match shape.frame {
            Frame::Captures { checked: false } => shape.frame = Frame::Pending,
            Frame::Pending | Frame::Captures { checked: true } => {}
            _ => return Err("compiler capture frame unexpectedly has authored suspension slots"),
        }
        Ok(())
    }

    pub(crate) fn seal_compiler_cleanup_family(
        &mut self,
        identity: OpaqueId,
        arena: &super::arena::Identity,
    ) -> Result<(), &'static str> {
        self.seal_frame(identity, arena, Frame::CompilerCleanup, false)
    }

    /// Install one checked compiler application's extra storage. A generic
    /// helper family has no single shared physical suspension layout.
    pub(crate) fn seal_compiler_cleanup_application(
        &mut self,
        future: TypeId,
        children: &[TypeId],
    ) -> Result<(), &'static str> {
        let (identity, arguments, shape) = self
            .frame_shape(future)
            .ok_or("compiler cleanup lost its actual frame family")?;
        if !matches!(shape.frame, Frame::CompilerCleanup) {
            return Err("compiler cleanup application requires its checked family");
        }
        let mut application = self.future_application(identity, arguments)?;
        if application.compiler_cleanup.is_some() {
            return Err("compiler cleanup application has already been sealed");
        }
        if children.iter().any(|&child| {
            !matches!(self.kind(child), Some(Kind::Future { .. }))
                || self.contains_parameters(child) != Some(false)
                || self.contains_projections(child) != Some(false)
        }) {
            return Err("compiler cleanup requires each actual closed child future");
        }
        let budget = Rc::clone(&shape.budget);
        if !children.is_empty() {
            let captures = self
                .list(application.captures)
                .ok_or("compiler cleanup lost its actual capture storage")?;
            let count = 1 + captures.len() + children.len();
            budget.charge(count, count.saturating_mul(size_of::<TypeId>()))?;
            let mut storage = Vec::with_capacity(count);
            let states = children
                .len()
                .checked_add(2)
                .ok_or("too many cleanup states")?;
            let state = if u8::try_from(states).is_ok() {
                super::Primitive::U8
            } else if u16::try_from(states).is_ok() {
                super::Primitive::U16
            } else {
                u32::try_from(states).map_err(|_| "too many cleanup states")?;
                super::Primitive::U32
            };
            storage.push(TypeId::primitive(state));
            storage.extend_from_slice(captures);
            storage.extend_from_slice(children);
            application.storage = self
                .intern_list_observed::<true>(&storage, &|steps, bytes| {
                    budget.charge(steps, bytes)
                })?;
        }
        application.compiler_cleanup = Some(!children.is_empty());
        self.future_cache(identity)?
            .insert(arguments, Cached::Ready(application));
        Ok(())
    }

    pub(crate) fn seal_capture_frame(
        &mut self,
        identity: OpaqueId,
        arena: &super::arena::Identity,
        checked: bool,
        cleanup: bool,
    ) -> Result<(), &'static str> {
        if cleanup && !checked {
            return Err("owned capture cleanup requires its actual proved body");
        }
        self.seal_frame(identity, arena, Frame::Captures { checked }, cleanup)
    }

    pub(crate) fn seal_suspension_frame(
        &mut self,
        future: TypeId,
        arena: &super::arena::Identity,
        suspension: &[TypeId],
        sites: usize,
        state_cleanup: bool,
    ) -> Result<(), &'static str> {
        let Some(Kind::Future {
            identity,
            arguments,
        }) = self.kind(future)
        else {
            return Err("suspension frame requires its authored future application");
        };
        let capture_storage = self.future_application(identity, arguments)?.storage;
        let shape = self
            .opaques
            .as_ref()
            .and_then(|rows| rows.get(identity.0 as usize))
            .and_then(|entry| entry.future.as_deref())
            .ok_or("suspension frame lost its genuine authored shape")?;
        if self.kind(shape.application) != Some(Kind::Opaque(identity, arguments)) {
            return Err("suspension frame must be sealed with its defining captures");
        }
        let budget = Rc::clone(&shape.budget);
        let (_, captures) = self
            .list(capture_storage)
            .and_then(<[_]>::split_first)
            .ok_or("suspension frame lost its capture storage")?;
        let last_state = sites.checked_add(2).ok_or("too many suspension states")?;
        let state = TypeId::primitive(if u8::try_from(last_state).is_ok() {
            super::Primitive::U8
        } else if u16::try_from(last_state).is_ok() {
            super::Primitive::U16
        } else {
            u32::try_from(last_state).map_err(|_| "too many suspension states")?;
            super::Primitive::U32
        });
        if captures
            .iter()
            .any(|&ty| self.contains_projections(ty) != Some(false))
        {
            return Err("suspension frame requires normalized capture fields");
        }
        if captures.iter().chain(suspension).any(|&ty| {
            self.contains_parameters(ty) != Some(false)
                || self.has_scoped_regions(ty, 0) != Some(false)
                || self.contains_projections(ty) != Some(false)
        }) {
            let count = suspension.len().saturating_add(1);
            budget.charge(count, count.saturating_mul(size_of::<TypeId>()))?;
            let mut fields = Vec::with_capacity(count);
            fields.push(state);
            fields.extend_from_slice(suspension);
            let spills = self.intern_list_observed::<true>(&fields, &|steps, bytes| {
                budget.charge(steps, bytes)
            })?;
            return self.seal_generic_suspension(
                identity,
                arena,
                (arguments, spills),
                &budget,
                state_cleanup,
            );
        }
        let count = captures
            .len()
            .saturating_add(suspension.len())
            .saturating_add(1);
        budget.charge(count, count.saturating_mul(size_of::<TypeId>()))?;
        let mut fields = Vec::with_capacity(count);
        fields.push(state);
        fields.extend_from_slice(captures);
        fields.extend_from_slice(suspension);
        let fields = self
            .intern_list_observed::<true>(&fields, &|steps, bytes| budget.charge(steps, bytes))?;
        self.seal_frame(identity, arena, Frame::Suspension(fields), state_cleanup)
    }

    fn seal_generic_suspension(
        &mut self,
        identity: OpaqueId,
        arena: &super::arena::Identity,
        (formal, spills): (GenericArgs, ListId),
        budget: &Budget,
        state_cleanup: bool,
    ) -> Result<(), &'static str> {
        let cache = self.future_cache(identity)?;
        let count = cache.len();
        let charge = |steps, bytes| budget.charge(steps, bytes);
        charge(
            count,
            count.saturating_mul(size_of::<(GenericArgs, Application)>()),
        )?;
        let mut storage: Vec<_> = cache
            .iter()
            .filter_map(|(&arguments, cached)| match cached {
                Cached::Ready(value) => Some((arguments, *value)),
                _ => None,
            })
            .collect();
        // Build every already interned application before making the shape visible.
        for (arguments, application) in &mut storage {
            (application.storage, application.project_storage) =
                self.map_suspension(formal, *arguments, application.storage, spills, &charge)?;
        }
        self.seal_frame(
            identity,
            arena,
            Frame::GenericSuspension(spills),
            state_cleanup,
        )?;
        let cache = self.future_cache(identity)?;
        for (arguments, application) in storage {
            cache.insert(arguments, Cached::Ready(application));
        }
        Ok(())
    }

    fn map_suspension(
        &mut self,
        formal: GenericArgs,
        arguments: GenericArgs,
        captures: ListId,
        spills: ListId,
        charge: &impl Fn(usize, usize) -> Result<(), &'static str>,
    ) -> Result<(ListId, bool), &'static str> {
        let (_, captures) = self
            .list(captures)
            .and_then(<[_]>::split_first)
            .ok_or("future lost its capture storage")?;
        let (&state, spills) = self
            .list(spills)
            .and_then(<[_]>::split_first)
            .ok_or("future lost its symbolic suspension storage")?;
        let count = captures
            .len()
            .saturating_add(spills.len())
            .saturating_add(1);
        charge(count, count.saturating_mul(size_of::<TypeId>()))?;
        let mut fields = Vec::with_capacity(count);
        fields.push(state);
        fields.extend_from_slice(captures);
        let first_spill = fields.len();
        fields.extend_from_slice(spills);
        let mut fold =
            super::substitute::Bound::captured_arguments_charged(self, formal, arguments, charge)?;
        for field in &mut fields[first_spill..] {
            *field = fold.apply_inside_observed::<true>(self, *field, 0, charge)?;
        }
        let projected = fields[first_spill..]
            .iter()
            .any(|&field| self.contains_projections(field) != Some(false));
        Ok((
            self.intern_list_observed::<true>(&fields, charge)?,
            projected,
        ))
    }

    fn seal_frame(
        &mut self,
        identity: OpaqueId,
        arena: &super::arena::Identity,
        frame: Frame,
        state_cleanup: bool,
    ) -> Result<(), &'static str> {
        if !self.has_identity(arena) {
            return Err("future frame belongs to another actual type store");
        }
        let shape = self
            .opaques
            .as_mut()
            .and_then(|rows| rows.get_mut(identity.0 as usize))
            .and_then(|entry| entry.future.as_deref_mut())
            .ok_or("checked frame requires its genuine authored shape")?;
        if !matches!(shape.frame, Frame::Pending) {
            return Err("future frame storage has already been sealed");
        }
        shape.frame = frame;
        shape.state_cleanup = state_cleanup;
        Ok(())
    }
    pub(super) fn prepare_future<const CHARGED: bool>(
        &mut self,
        identity: OpaqueId,
        arguments: GenericArgs,
        external: &dyn Fn(usize, usize) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        let shape = self
            .opaques
            .as_ref()
            .and_then(|rows| rows.get(identity.0 as usize))
            .and_then(|entry| entry.future.as_deref())
            .ok_or("future type requires its genuine authored shape")?;
        let (formal, parameters) = self.require_future_shape(identity, shape)?;
        if shape.applications.contains_key(&arguments) {
            return self.future_application(identity, arguments).map(|_| ());
        }
        if shape.applications.len() >= 100_000 {
            return Err("future application count exceeds100000");
        }
        let (output, frame, budget) = (shape.output, shape.frame, Rc::clone(&shape.budget));
        let charge = |steps, bytes| {
            budget.charge(steps, bytes)?;
            if CHARGED {
                external(steps, bytes)?;
            }
            Ok(())
        };
        let growth = Growth::map::<GenericArgs, Cached>(
            shape.applications.len(),
            shape.applications.capacity(),
            1,
        );
        charge(growth.work, growth.bytes)?;
        self.future_cache(identity)?
            .insert(arguments, Cached::Active);
        let result = self
            .map_future(formal, arguments, parameters, output, &charge)
            .and_then(|mut application| {
                if let Frame::GenericSuspension(spills) = frame {
                    (application.storage, application.project_storage) = self.map_suspension(
                        formal,
                        arguments,
                        application.storage,
                        spills,
                        &charge,
                    )?;
                }
                Ok(application)
            });
        self.future_cache(identity)?.insert(
            arguments,
            match result {
                Ok(value) => Cached::Ready(value),
                Err(error) => Cached::Failed(error),
            },
        );
        result.map(|_| ())
    }
    fn future_cache(
        &mut self,
        identity: OpaqueId,
    ) -> Result<&mut HashMap<GenericArgs, Cached>, &'static str> {
        self.opaques
            .as_mut()
            .and_then(|rows| rows.get_mut(identity.0 as usize))
            .and_then(|entry| entry.future.as_deref_mut())
            .map(|shape| &mut shape.applications)
            .ok_or("future preparation lost its actual entry cache")
    }
    fn map_future(
        &mut self,
        formal: GenericArgs,
        arguments: GenericArgs,
        parameters: ListId,
        output: TypeId,
        charge: &impl Fn(usize, usize) -> Result<(), &'static str>,
    ) -> Result<Application, &'static str> {
        let inputs = self
            .list(parameters)
            .ok_or("future lost its actual parameter types")?;
        charge(
            inputs.len().saturating_mul(2),
            inputs.len().saturating_mul(8 * size_of::<TypeId>()),
        )?;
        let inputs = inputs.to_vec();
        let mut fields = Vec::with_capacity(inputs.len());
        let mut fold =
            super::substitute::Bound::captured_arguments_charged(self, formal, arguments, charge)?;
        for input in inputs {
            fields.push(fold.apply_inside_observed::<true>(self, input, 0, charge)?);
        }
        let output = fold.apply_inside_observed::<true>(self, output, 0, charge)?;
        let captures = self.intern_list_observed::<true>(&fields, charge)?;
        // A real anonymous sequence, not a canonical tuple or nominal identity.
        charge(
            fields.len().saturating_add(1),
            fields
                .len()
                .saturating_add(1)
                .saturating_mul(size_of::<TypeId>()),
        )?;
        let mut storage = Vec::with_capacity(fields.len().saturating_add(1));
        storage.push(TypeId::primitive(super::Primitive::U8));
        storage.extend(fields);
        let storage = self.intern_list_observed::<true>(&storage, charge)?;
        Ok(Application {
            captures,
            storage,
            project_storage: false,
            compiler_cleanup: None,
            output,
        })
    }
    pub(super) fn future_properties(
        &self,
        identity: OpaqueId,
        arguments: GenericArgs,
    ) -> Result<Properties, &'static str> {
        let application = self.future_application(identity, arguments)?;
        let mut result = Properties::default();
        for &field in self
            .list(application.captures)
            .ok_or("future captures disappeared")?
        {
            result.include(
                *self
                    .properties
                    .get(field.0 as usize)
                    .ok_or("future capture type is unknown")?,
            );
        }
        self.argument_properties(arguments, &mut result)?;
        result.set(Property::FutureStorage, true);
        result.set(Property::Sized, true);
        Ok(result)
    }
}
