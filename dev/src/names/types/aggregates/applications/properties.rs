use super::{
    ApplicationWork, ArenaRange, Argument, Checker, HashMap, List, Missing, Result, Shape, Site,
    TypeId, complete_nominal_properties,
};
use crate::names::types::FactResult;
use crate::names::types::aggregates::AppliedField;
use crate::names::types::layout::dependency;
use crate::names::types::store::UNIT;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Active,
    Complete,
}

#[derive(Default)]
pub(in crate::names::types) struct StorageProperties {
    states: HashMap<TypeId, State>,
    pending: Vec<(TypeId, usize, bool)>,
    pub(in crate::names::types) revision: usize,
    normalizing: Option<TypeId>,
    demand_properties: bool,
    demand_open_layout: bool,
    depth: u32,
}

impl Checker<'_> {
    pub(in crate::names::types) fn with_demanded_storage<T>(
        &mut self,
        check: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let work = self.storage_properties.get_or_insert_with(Box::default);
        let previous = std::mem::replace(&mut work.demand_properties, true);
        let result = check(self);
        self.storage_properties
            .as_mut()
            .ok_or(Missing("storage properties"))?
            .demand_properties = previous;
        result
    }

    pub(in crate::names::types) fn require_invariant_storage(
        &mut self,
        site: Site,
        ty: TypeId,
    ) -> Result<TypeId> {
        self.with_demanded_storage(|checker| {
            let work = checker
                .storage_properties
                .as_mut()
                .ok_or(Missing("storage properties"))?;
            let previous = std::mem::replace(&mut work.demand_open_layout, true);
            let result = (|| {
                let ty = checker.normalize_invariant_storage(site, ty)?;
                checker.require_storage_properties(site, ty)?;
                Ok(ty)
            })();
            checker
                .storage_properties
                .as_mut()
                .ok_or(Missing("storage properties"))?
                .demand_open_layout = previous;
            result
        })
    }

    pub(in crate::names::types) fn sized_during_storage_normalization(
        &self,
        mut ty: TypeId,
    ) -> bool {
        if !self
            .storage_properties
            .as_ref()
            .is_some_and(|work| work.normalizing.is_some() || work.depth != 0)
        {
            return false;
        }
        let types = &self.typed.types;
        let aggregates = &self.typed.aggregates;
        // Selecting the storage of a pointer field can require a Sized
        // proof for its enclosing type. Only the tail can make a formed
        // record unsized, and an associated type can declare Sized before
        // its layout is available. A pointer ends this walk.
        for _ in 0..128 {
            if !types.well_formed(ty) {
                return false;
            }
            ty = match types.get(ty) {
                Shape::Aggregate(_, nominal, _, arguments) => {
                    if aggregates.uses_applied_fields(nominal, arguments)
                        && !aggregates.has_applied_fields(ty)
                    {
                        return false;
                    }
                    let Some(field) = aggregates.struct_tail(nominal) else {
                        return types.sized(ty);
                    };
                    aggregates.field_type(ty, field)
                }
                Shape::Tuple(fields) => {
                    let Some(&tail) = types.lists.get(fields).last() else {
                        return true;
                    };
                    tail
                }
                Shape::Array(element, _)
                | Shape::DependentArray(element, _)
                | Shape::Pattern(element, _) => element,
                _ => return types.sized(ty),
            };
        }
        false
    }

    pub(in crate::names::types) fn normalize_application_fields(
        &mut self,
        owner: TypeId,
        nominal: u32,
    ) -> Result<bool> {
        self.normalize_fields_guarded(owner, nominal, false)
    }

    pub(in crate::names::types) fn normalize_const_storage_fields(
        &mut self,
        owner: TypeId,
        nominal: u32,
    ) -> Result<bool> {
        self.normalize_fields_guarded(owner, nominal, true)
    }

    fn normalize_fields_guarded(
        &mut self,
        owner: TypeId,
        nominal: u32,
        demand_deferred: bool,
    ) -> Result<bool> {
        let work = self.storage_properties.get_or_insert_with(Box::default);
        if work.states.contains_key(&owner) || work.normalizing == Some(owner) {
            return Ok(false);
        }
        let previous = work.normalizing.replace(owner);
        let revision = work.revision;
        let result = self.normalize_storage_fields(owner, nominal, demand_deferred);
        let work = self
            .storage_properties
            .as_mut()
            .ok_or(Missing("storage properties"))?;
        work.normalizing = previous;
        Ok(result? || work.revision != revision)
    }

    pub(in crate::names::types) fn require_storage_properties(
        &mut self,
        site: Site,
        ty: TypeId,
    ) -> Result<bool> {
        // Storage normalization and constant selection can demand properties
        // before the enclosing phase's ordinary property pass reaches them.
        let Some(work) = &mut self.storage_properties else {
            return Ok(true);
        };
        let normalizing = work.normalizing;
        if normalizing.is_none() && !work.demand_properties {
            return Ok(true);
        }
        let shape = self.typed.types.get(ty);
        if !matches!(
            shape,
            Shape::Aggregate(..) | Shape::Tuple(_) | Shape::Array(..) | Shape::DependentArray(..)
        ) {
            return Ok(!matches!(shape, Shape::Projection(..)));
        }
        if Some(ty) == normalizing {
            return Ok(false);
        }
        if let Some(&state) = work.states.get(&ty) {
            return Ok(state == State::Complete);
        }
        if work.depth == 64 {
            return Err(self.error(site, "associated storage property work budget exhausted"));
        }
        work.depth += 1;
        let mut pending = std::mem::take(&mut work.pending);
        let result = self.walk_storage_properties(site, ty, normalizing, &mut pending);
        let work = self
            .storage_properties
            .as_mut()
            .ok_or(Missing("storage properties"))?;
        for (ty, ..) in pending.drain(..) {
            work.states.remove(&ty);
        }
        if pending.capacity() > work.pending.capacity() {
            work.pending = pending;
        }
        work.depth -= 1;
        result
    }

    fn walk_storage_properties(
        &mut self,
        site: Site,
        root: TypeId,
        normalizing: Option<TypeId>,
        stack: &mut Vec<(TypeId, usize, bool)>,
    ) -> Result<bool> {
        self.spend_trait_work(site)?;
        self.start_storage_properties(root)?;
        stack.push((root, 0, true));
        self.prepare_storage_fields(root)?;
        while let Some((ty, cursor, ready)) = stack.last_mut() {
            if let Some(child) = self.storage_property_child(*ty, *cursor) {
                *cursor += 1;
                match self.typed.types.get(child) {
                    _ if Some(child) == normalizing => *ready = false,
                    Shape::Projection(..) => *ready = false,
                    Shape::Aggregate(..)
                    | Shape::Tuple(_)
                    | Shape::Array(..)
                    | Shape::DependentArray(..) => {
                        let work = self
                            .storage_properties
                            .as_mut()
                            .ok_or(Missing("storage properties"))?;
                        if let Some(&state) = work.states.get(&child) {
                            *ready &= state == State::Complete;
                        } else {
                            self.spend_trait_work(site)?;
                            self.start_storage_properties(child)?;
                            stack.push((child, 0, true));
                            self.prepare_storage_fields(child)?;
                        }
                    }
                    _ => {}
                }
                continue;
            }
            let (ty, ready) = (*ty, *ready);
            let work = self
                .storage_properties
                .as_mut()
                .ok_or(Missing("storage properties"))?;
            if ready {
                complete_nominal_properties(
                    &mut self.typed.types,
                    &self.typed.aggregates,
                    self.graph,
                    ty,
                    false,
                )?;
                work.states.insert(ty, State::Complete);
            } else {
                work.states.remove(&ty);
            }
            stack.pop();
            if let Some((_, _, parent_ready)) = stack.last_mut() {
                *parent_ready &= ready;
            } else {
                return Ok(ready);
            }
        }
        unreachable!()
    }

    fn start_storage_properties(&mut self, ty: TypeId) -> FactResult<()> {
        let work = self
            .storage_properties
            .as_mut()
            .ok_or(Missing("storage properties"))?;
        work.states.insert(ty, State::Active);
        // Even the queried type can have been interned by an impl probe.
        work.revision += 1;
        self.typed.types.publication_revision += 1;
        Ok(())
    }

    fn storage_property_child(&self, ty: TypeId, cursor: usize) -> Option<TypeId> {
        let types = &self.typed.types;
        let aggregates = &self.typed.aggregates;
        if let Some(child) = dependency(types, aggregates, ty, cursor) {
            return Some(child);
        }
        let Shape::Aggregate(_, nominal, _, arguments) = types.get(ty) else {
            return None;
        };
        let declaration = &aggregates.nominals[nominal as usize];
        if !(declaration.derives.copy || declaration.derives.clone) || arguments == List::EMPTY {
            return None;
        }
        let variants = aggregates.variants(nominal);
        let fields = variants
            .first()
            .zip(variants.last())
            .map_or(0, |(first, last)| {
                (last.fields.end - first.fields.start) as usize
            });
        types
            .arguments
            .get(arguments)
            .get(cursor - fields)
            .map(|argument| match *argument {
                Argument::Type(ty) => ty.canonical_type(),
                Argument::Const(_) => UNIT,
            })
    }

    pub(in crate::names::types) fn prepare_storage_fields(&mut self, owner: TypeId) -> Result<()> {
        let Shape::Aggregate(def, nominal, regions, arguments) = self.typed.types.get(owner) else {
            return Ok(());
        };
        let aggregates = &self.typed.aggregates;
        if !aggregates.uses_applied_fields(nominal, arguments) {
            return Ok(());
        }
        if !aggregates.has_applied_fields(owner) {
            ApplicationWork::fields(
                &mut self.applications.terms,
                self.graph,
                &self.generics,
                &mut self.typed,
                owner,
                (def, nominal, regions, arguments),
                (self.listing.semantics, self.inspect_traits),
            )?;
        }
        let aggregates = &self.typed.aggregates;
        let open_layout = self
            .storage_properties
            .as_ref()
            .is_some_and(|work| work.demand_open_layout);
        if !aggregates.nominals[nominal as usize].projected_fields
            || !open_layout && self.typed.types.has_parameters(owner)
        {
            return Ok(());
        }
        self.normalize_storage_fields(owner, nominal, true)?;
        Ok(())
    }

    fn normalize_storage_fields(
        &mut self,
        owner: TypeId,
        nominal: u32,
        demand_deferred: bool,
    ) -> Result<bool> {
        let aggregates = &self.typed.aggregates;
        let site = aggregates.nominals[nominal as usize].source;
        let range = aggregates.application_field_ranges[&nominal].as_usize();
        let mut changed = false;
        for index in range {
            let aggregates = &self.typed.aggregates;
            let field = aggregates.application_field_ids[index];
            let raw = match aggregates.applied_field(owner, field) {
                AppliedField::Deferred
                    if demand_deferred
                        && self
                            .typed
                            .types
                            .contains_projection(aggregates.fields[field as usize].ty) =>
                {
                    // A schema suffices for the inspection sweep. An exact
                    // storage query needs the projection for this application.
                    self.resolve_applied_field(site, owner, field)?
                }
                cached => cached.resolved(),
            };
            let Some(raw) = raw else { continue };
            let result = if self
                .storage_properties
                .as_ref()
                .is_some_and(|work| work.demand_open_layout)
            {
                self.normalize_invariant_storage(site, raw)?
            } else {
                self.normalize_projected_storage(site, raw)?
            };
            if result != raw {
                changed = true;
                self.typed
                    .aggregates
                    .cache_field_type(owner, field, result)?;
            }
        }
        Ok(changed)
    }
}
