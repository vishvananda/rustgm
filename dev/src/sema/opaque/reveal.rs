//! Storage heads share complete capture substitution without rewriting callable identity.
use super::{StorageFailure, applications::Preparation};
use crate::support::hash::{HashMap, HashSet};
use crate::{
    sema::{
        compiler_items::{AsyncCleanupKind, classify_async_cleanup},
        model::Declarations,
    },
    types::{Kind, RegionId, TypeId, arguments::Argument},
};

/// Pending hidden types by application, the roots in order, and the first
/// failure bring-up set aside.
type Applications = (HashMap<TypeId, TypeId>, Vec<TypeId>, Option<StorageFailure>);

#[cfg(test)]
#[path = "../../../tests/invariants/undeclared_opaque_storage.rs"]
mod undeclared_tests;

impl Declarations {
    /// Prepare storage for ready canonical applications, independently of caller proofs.
    /// Bodies still pass ordinary region and ownership verification before execution.
    pub(crate) fn prepare_opaque_storage(&mut self) -> Result<(), &'static str> {
        self.prepare_opaque_storage_located()
            .map_err(|failure| failure.message)
    }
    /// Retain only the exact operation's diagnostic owner; never infer proof authority.
    pub(crate) fn prepare_opaque_storage_located(&mut self) -> Result<(), StorageFailure> {
        if self.opaques.declarations.is_empty() {
            return Ok(());
        }
        let mut preparation = self.opaques.storage_preparation.take().unwrap_or_default();
        let result = match preparation.failed {
            Some(error) => Err(error),
            None => self.prepare_opaque_heads(&mut preparation),
        };
        preparation.failed = result.as_ref().err().copied();
        self.opaques.storage_preparation = Some(preparation);
        result
    }
    fn prepare_opaque_heads(
        &mut self,
        preparation: &mut Preparation,
    ) -> Result<(), StorageFailure> {
        // Bring-up reports every root whose storage fails, then still fails.
        let (mut pending, roots, mut deferred) = self.collect_opaque_applications(preparation)?;
        let mut path = Vec::new();
        let mut active = HashSet::default();
        for &root in &roots {
            if !pending.contains_key(&root) {
                continue;
            }
            let result = (|| {
                let mut current = root;
                while let Some(&hidden) = pending.get(&current) {
                    preparation.charge(1)?;
                    if !active.insert(current) {
                        return Err("recursive opaque hidden type");
                    }
                    path.push(current);
                    current = hidden;
                }
                if let Some(blocker) = preparation
                    .blocker(current)
                    .or_else(|| self.types.pending_future_frame(current))
                {
                    // Every forwarding application depends on the same
                    // unpublished definition, including those found in later batches.
                    for ty in path.drain(..) {
                        preparation.wait(blocker, ty)?;
                        pending.remove(&ty);
                    }
                } else {
                    let head = self.types.storage_head(current)?;
                    for ty in path.drain(..) {
                        self.types.publish_storage_head(ty, head)?;
                        pending.remove(&ty);
                    }
                }
                active.clear();
                Ok(())
            })();
            if let Err(message) = result {
                let failure = self.opaque_storage_failure(root, message);
                if !self.defer_storage_failure(failure) {
                    return Err(failure);
                }
                path.clear();
                active.clear();
                deferred.get_or_insert(failure);
            }
        }
        for root in roots {
            if preparation.blocker(root).is_some() {
                continue;
            }
            let result = (|| {
                let steps = preparation.layouts.steps;
                let result = preparation
                    .layouts
                    .demand(
                        &mut self.types,
                        &mut self.aggregates,
                        &mut self.layouts,
                        root,
                    )
                    .map_err(|e| e.message);
                preparation.charge(preparation.layouts.steps.saturating_sub(steps))?;
                result?;
                Ok(())
            })();
            if let Err(message) = result {
                let failure = self.opaque_storage_failure(root, message);
                if !self.defer_storage_failure(failure) {
                    return Err(failure);
                }
                deferred.get_or_insert(failure);
            }
        }
        deferred.map_or(Ok(()), Err)
    }
    /// Set a failed root aside at the function that defines its hidden type.
    /// Refused outside the bring-up profile and for a root without one.
    fn defer_storage_failure(&self, failure: StorageFailure) -> bool {
        let Some(function) = failure
            .owner
            .and_then(|owner| self.function_indices.get(&owner))
            .and_then(|&index| self.functions.get(index))
        else {
            return false;
        };
        crate::support::bringup::defer(
            crate::support::bringup::Stage::Opaques,
            function.node.file.0,
            crate::support::bringup::Position::Node(function.node.node.get()),
            failure.message,
        )
    }
    fn collect_opaque_applications(
        &mut self,
        preparation: &mut Preparation,
    ) -> Result<Applications, StorageFailure> {
        let mut pending = HashMap::default();
        let mut roots = Vec::new();
        let mut deferred = None;
        let replay = std::mem::take(&mut preparation.ready);
        let replay_capacity = replay.capacity();
        let mut replay = replay.into_iter();
        loop {
            let ty = if let Some(ty) = replay.next() {
                ty
            } else if let Some(ty) = self.types.opaque_application(self.opaques.storage_cursor) {
                self.opaques.storage_cursor += 1;
                ty
            } else {
                break;
            };
            preparation.charge(1)?;
            let Some(Kind::Opaque(id, arguments)) = self.types.kind(ty) else {
                return Err("opaque storage index has a different canonical type".into());
            };
            let result = (|| {
                // An application is interned before its declaration is published, and
                // that declaration may wait for its clauses or fail. Either way it has
                // no hidden type yet: it waits for its own identity, like a declared
                // opaque whose defining body is unchecked, and never blames this caller.
                let Some(declaration) = self.opaques.declarations.get(&id) else {
                    preparation.wait(id, ty)?;
                    return Ok(None);
                };
                let Some(hidden) = declaration.hidden.or_else(|| {
                    let family = self.generated_resumable(ty)?;
                    self.types.storage_head(family.result).ok()
                }) else {
                    preparation.wait(id, ty)?;
                    return Ok(None);
                };
                preparation.scratch(roots.len().saturating_add(1), replay_capacity)?;
                let mut substitution = declaration.substitution(&self.types, arguments)?;
                let hidden = substitution.apply(&mut self.types, hidden)?;
                preparation.charge(substitution.steps)?;
                let hidden = self.normalized_hidden(preparation, hidden)?;
                let hidden = self.selected_hidden(preparation, hidden)?;
                self.require_compiler_future_frame(hidden)?;
                self.normalize_future_frame(preparation, hidden)?;
                self.aggregates.prepare(&mut self.types, hidden)?;
                self.hidden_storage(preparation, hidden)?;
                Ok(Some(hidden))
            })();
            let hidden = match result {
                Ok(Some(hidden)) => hidden,
                Ok(None) => continue,
                Err(message) => {
                    let failure = self.opaque_storage_failure(ty, message);
                    if !self.defer_storage_failure(failure) {
                        return Err(failure);
                    }
                    deferred.get_or_insert(failure);
                    continue;
                }
            };
            pending.insert(ty, hidden);
            roots.push(ty);
        }
        Ok((pending, roots, deferred))
    }
    /// The generated helper is selected by its actual owner and exact closed
    /// capture application, never by an ordinary async function's shape.
    pub(crate) fn compiler_drop_application(
        &self,
        future: TypeId,
    ) -> Result<Option<(RegionId, TypeId)>, &'static str> {
        let Some(Kind::Future {
            identity,
            arguments,
        }) = self.types.kind(future)
        else {
            return Ok(None);
        };
        let owner = self
            .opaques
            .declarations
            .get(&identity)
            .ok_or("future storage lost its actual opaque owner")?
            .owner;
        if !self.compiler_async_drop_owner(owner)
            || self.types.contains_parameters(future) != Some(false)
        {
            return Ok(None);
        }
        let mut inputs = self
            .types
            .arguments(arguments)
            .ok_or("compiler async drop lost its captures")?;
        let (Some(Argument::Lifetime(region)), Some(Argument::Type(target)), None) =
            (inputs.next(), inputs.next(), inputs.next())
        else {
            return Err("compiler async drop requires its borrow and exact dropee type");
        };
        Ok(Some((region, target)))
    }

    pub(crate) fn require_compiler_future_frame(
        &mut self,
        future: TypeId,
    ) -> Result<(), &'static str> {
        let Some((region, target)) = self.compiler_drop_application(future)? else {
            return Ok(());
        };
        if self.types.pending_future_frame(future).is_some()
            || self.types.compiler_cleanup_frame(future).is_some()
        {
            return Ok(());
        }
        let catalog = self
            .source_bindings
            .as_deref()
            .ok_or("compiler async cleanup lost its actual catalog")?;
        let sync = catalog.async_drop_sync();
        let children = match classify_async_cleanup(self, target)? {
            AsyncCleanupKind::None => Vec::new(),
            AsyncCleanupKind::Synchronous if sync.is_some() => Vec::new(),
            AsyncCleanupKind::Synchronous => {
                return Err("async_drop_in_place is missing actual synchronous drop glue");
            }
            AsyncCleanupKind::Asynchronous => {
                let plan = crate::sema::compiler_items::compiler_cleanup_plan(self, target)
                    .map_err(
                        |_| "async_drop_in_place requires a checked recursive cleanup product",
                    )?;
                let children = plan.child_storage(self, region)?;
                for &child in &children {
                    self.prepare_future_frame_fields(child)?;
                }
                children
            }
        };
        self.types
            .seal_compiler_cleanup_application(future, &children)
    }

    /// The symbolic field identities come from the checked family. Executable
    /// storage repeats only normalization for the complete concrete captures.
    pub(crate) fn prepare_future_frame_fields(
        &mut self,
        future: TypeId,
    ) -> Result<(), &'static str> {
        self.require_compiler_future_frame(future)?;
        if self.types.future_projected_storage(future)?.is_none() {
            return Ok(());
        }
        let mut preparation = self.opaques.storage_preparation.take().unwrap_or_default();
        let result = self.normalize_future_frame(&mut preparation, future);
        self.opaques.storage_preparation = Some(preparation);
        result
    }

    fn normalize_future_frame(
        &mut self,
        preparation: &mut Preparation,
        future: TypeId,
    ) -> Result<(), &'static str> {
        if self.types.contains_parameters(future) != Some(false) {
            return Ok(());
        }
        let Some(symbolic) = self.types.future_projected_storage(future)? else {
            return Ok(());
        };
        let fields = self
            .types
            .list(symbolic)
            .ok_or("missing checked symbolic frame")?;
        self.charge_caller_inputs(fields.len(), 2 * fields.len() * size_of::<TypeId>())?;
        let mut fields = fields.to_vec();
        for field in &mut fields {
            *field = self.normalized_hidden(preparation, *field)?;
        }
        let concrete = self.types.intern_list(&fields)?;
        self.types
            .publish_future_projected_storage(future, symbolic, concrete)
    }

    /// A concrete hidden type is stored as rustc reveals it, normalized: a
    /// returned closure capturing `&mut Option<T::IntoIter>` stores
    /// `&mut Option<I>`, the type its caller's checked execution also has.
    /// Users still prove that normalization; storage grants no permission.
    /// The disposable proof is numbered past the hidden type's own lifetimes,
    /// which an instance's caller opened.
    fn normalized_hidden(
        &mut self,
        preparation: &mut Preparation,
        hidden: TypeId,
    ) -> Result<TypeId, &'static str> {
        use crate::types::lifetime_proof::{Obligations, ScopeId};
        if self.types.contains_projections(hidden) != Some(true)
            || self.types.contains_parameters(hidden) != Some(false)
        {
            return Ok(hidden);
        }
        let first = self.probe_first(preparation, hidden)?;
        let mut proof = Obligations::new(first);
        let mut session = crate::sema::projections::concrete(&mut proof, ScopeId::ROOT)?;
        let (normalized, steps) = session.normalize(self, hidden)?;
        preparation.charge(steps)?;
        Ok(normalized)
    }
    /// A hidden type names a trait's method as its defining body typed it:
    /// `.map(Input::from)` stores `Map<_, <Input as From<&P>>::from>`.
    /// Dispatch selects the implementation's method among that body's own
    /// values, so the value it returns names the implementation; once the
    /// method's inputs are concrete, at the defining body or at a caller's
    /// instance, storage selects it the same way, and a caller executes and
    /// stores what its callee returns. An application in a signature names
    /// the signature's own lifetimes: they open as fresh probe lifetimes for
    /// the selection and close again. As for normalization, the probe's
    /// facts are dropped: the defining body proved the method's bounds when
    /// it typed the path.
    fn selected_hidden(
        &mut self,
        preparation: &mut Preparation,
        hidden: TypeId,
    ) -> Result<TypeId, &'static str> {
        use crate::types::substitute::Bound;
        if self.types.contains_function_items(hidden) != Some(true) {
            return Ok(hidden);
        }
        let first = self.probe_first(preparation, hidden)?;
        if self.types.escaping_binders(hidden) == Some(0) {
            return self.select_trait_methods(preparation, hidden, first);
        }
        let mut open = Bound::open_regions(first)?;
        let opened = open.apply(&mut self.types, hidden);
        preparation.charge(open.steps)?;
        let opened = opened?;
        let next = open
            .next_region()
            .ok_or("opened hidden storage has no lifetime frontier")?;
        let selected = self.select_trait_methods(preparation, opened, next)?;
        if selected == opened {
            return Ok(hidden);
        }
        let mut close = Bound::restore_regions(
            open.opened_regions()
                .map(|(original, alias)| (alias, original))
                .collect(),
        );
        let closed = close.apply(&mut self.types, selected);
        preparation.charge(close.steps)?;
        closed
    }
    /// Select the trait methods of a hidden type without escaping lifetimes.
    /// The dispatch probe is numbered from `first`, past the type's own.
    fn select_trait_methods(
        &mut self,
        preparation: &mut Preparation,
        hidden: TypeId,
        first: u32,
    ) -> Result<TypeId, &'static str> {
        let steps = std::cell::Cell::new(0_usize);
        let pay = |work: usize, _| {
            steps.set(steps.get().saturating_add(work));
            Ok(())
        };
        let methods = super::definitions::trait_methods(
            &self.types,
            &self.associated,
            &[hidden],
            |_| false,
            &pay,
        );
        preparation.charge(steps.get())?;
        let methods = methods?;
        if methods.is_empty() {
            return Ok(hidden);
        }
        let mut dispatch = crate::sema::dispatch::Dispatcher::new(0, first)?;
        let mut selected = Vec::with_capacity(methods.len());
        for method in methods {
            let target = dispatch
                .select(self, method)
                .map_err(|_| "hidden trait method has no selected implementation")?;
            selected.push((method, target));
        }
        let mut restore = dispatch.finish().body_restoration()?;
        let mut replacements = HashMap::default();
        for (method, target) in selected {
            let target = restore.apply(&mut self.types, target)?;
            if target != method {
                replacements.insert(method, target);
            }
        }
        preparation.charge(restore.steps)?;
        if replacements.is_empty() {
            return Ok(hidden);
        }
        let mut fold = crate::types::substitute::Bound::selected_items(&self.types, replacements)?;
        let result = fold.apply(&mut self.types, hidden);
        preparation.charge(fold.steps)?;
        result
    }
    /// A caller stores an opaque value as its hidden type. Instantiated at
    /// the caller's lifetimes, a concrete hidden type is a different type
    /// from the one its defining body prepared, so its projected fields, as
    /// `Option<U::IntoIter>` in a returned `FlatMap`, need their normal
    /// storage here. The probe's lifetime facts are dropped: the defining
    /// body proves its hidden type, and field readiness grants nothing.
    fn hidden_storage(
        &mut self,
        preparation: &mut Preparation,
        hidden: TypeId,
    ) -> Result<(), &'static str> {
        use crate::types::lifetime_proof::{Obligations, ScopeId};
        if !self.aggregates.has_projected_templates()
            || self.types.contains_parameters(hidden) != Some(false)
            || self.types.contains_projections(hidden) != Some(false)
        {
            return Ok(());
        }
        if self
            .stored_fields
            .as_ref()
            .and_then(|registry| registry.contains_projection(hidden))
            .is_some()
        {
            preparation.charge(1)?;
            return Ok(());
        }
        let first = self.probe_first(preparation, hidden)?;
        let before = self.stored_field_work().steps;
        let mut proof = Obligations::new(first);
        let mut session = crate::sema::projections::concrete(&mut proof, ScopeId::ROOT)?;
        let result = crate::sema::stored_fields::populate_concrete(self, hidden, &mut session);
        preparation.charge(
            self.stored_field_work()
                .steps
                .saturating_sub(before)
                .saturating_add(session.nested_work()),
        )?;
        result
    }
    /// A probe's first lifetime identity. Disposable probes start beyond every
    /// numbered unit, but a caller instance's opened lifetimes, which its
    /// opaque applications carry, can lie beyond that frontier too.
    fn probe_first(
        &mut self,
        preparation: &mut Preparation,
        ty: TypeId,
    ) -> Result<u32, &'static str> {
        let frontier = self.body_regions.probe_frontier()?;
        if let Some((cached, floor)) = preparation.probe_floor
            && cached == ty
        {
            preparation.charge(1)?;
            return Ok(frontier.max(floor));
        }
        let mut observe = crate::types::substitute::Bound::observe_regions();
        let observed = observe.apply(&mut self.types, ty);
        preparation.charge(observe.steps)?;
        observed?;
        let floor = observe
            .observed_regions()
            .filter(|region| region.bound_parts().is_none())
            .try_fold(0, |first: u32, region| {
                region
                    .0
                    .checked_add(1)
                    .map(|next| first.max(next))
                    .ok_or("opaque storage probe lifetime identity space exhausted")
            })?;
        preparation.probe_floor = Some((ty, floor));
        Ok(frontier.max(floor))
    }
    fn opaque_storage_failure(&self, ty: TypeId, message: &'static str) -> StorageFailure {
        let owner = match self.types.kind(ty) {
            Some(Kind::Opaque(id, _)) => self.opaque_defining_owner(id),
            _ => None,
        };
        StorageFailure { owner, message }
    }
}
