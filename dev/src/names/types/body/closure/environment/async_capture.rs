use super::{
    Access, Body, CallTrait, DefId, Field, HashSet, List, Predicate, ReadType, RegionOrigin,
    Result, Shape, Site, Uses,
};
use crate::names::types::regions::types::Walk;

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn form_resumable_environment(
        &mut self,
        source: Site,
        def: DefId,
        mut uses: Uses,
    ) -> Result<List> {
        if let Some(blocked) = self.settle_capture_accesses(&mut uses)?
            && !uses.moving
        {
            return Err(self
                .checker
                .error(blocked, "captured place requires a known type"));
        }
        for (_, (view, read, order)) in std::mem::take(&mut uses.place_reads) {
            let path = uses.paths[view.path as usize];
            let access = if path.dereferenced || matches!(read, ReadType::Reference(false)) {
                Access::Read
            } else {
                Access::Consume
            };
            uses.require(path.capture, access, Some(order));
        }
        let edition = self
            .checker
            .graph
            .edition_at(source.file, self.checker.span(source).start);
        let selected = uses.select(edition < crate::edition::Edition::E2021)?;
        if selected.is_empty() {
            return Ok(List::EMPTY);
        }
        let mut fields = Vec::with_capacity(selected.len());
        let mut paths = Vec::new();
        let mut slots = vec![None; uses.paths.len()];
        let mut regions = Vec::new();
        let mut seen = HashSet::default();
        let mut walk = Walk::loan_use();
        let first_capture_borrow = self.regions.next;
        for (index, access) in selected {
            let selected = uses.paths[index as usize];
            let (root_ty, path) = uses.append_path(index, &mut paths, Ok)?;
            let shared_region = selected
                .shared_slot
                .map(|slot| uses.dereference_regions[slot.get() as usize - 1]);
            let owned = uses.moving || access == Access::Consume;
            let storage = if owned {
                selected.ty
            } else {
                let mutable = matches!(access, Access::Mutable | Access::Unique | Access::Transfer);
                let region = match shared_region {
                    Some(region) => region,
                    None => self.region_var(source, RegionOrigin::ExpressionBorrow),
                };
                self.scratch.terms.structure(
                    &mut self.checker.typed.types,
                    Shape::Reference(mutable, region, selected.ty),
                    &[],
                )
            };
            // Keep the borrowed storage live at every use of the future.
            // The frame planner checks this list against the final fields
            // after generic arguments and open field types have settled.
            if let Some(ty) = self
                .scratch
                .terms
                .finish_known(&mut self.checker.typed.types, storage)
                .map_err(|failure| self.checker.error(source, failure.message()))?
                && self.checker.typed.types.has_regions(ty)
            {
                for &region in &walk.summary(&self.checker.typed, ty).free {
                    if seen.insert(region) {
                        regions.push(region);
                    }
                }
            } else if let Some(Shape::Reference(_, region, _)) = self.shape(storage).1
                && seen.insert(region)
            {
                regions.push(region);
            }
            let field = Field {
                root: selected.root,
                root_ty,
                path,
                storage,
                owned,
                access: access.capture_access(owned),
                dereferenced: selected.dereferenced,
                proof_ty: selected.ty,
                proof_region: shared_region,
            };
            let slot = u32::try_from(fields.len())?;
            self.forward_capture(
                source,
                slot,
                &field,
                &paths[field.path.start as usize..field.path.end as usize],
                first_capture_borrow,
            )?;
            slots[index as usize] = Some(slot);
            fields.push(field);
        }
        // The async body and its creator share one region scope. Connect
        // every reborrow inside the block to the captured place that backs
        // it, including reborrows returned from poll or stored for cleanup.
        if let Some(borrows) = &uses.borrows {
            for (&borrow, &path) in &borrows.origins {
                if let Some(region) = uses.shared_dereference_below(&slots, path) {
                    self.require_predicate(source, Predicate::Region(region, borrow));
                    continue;
                }
                let mut ancestor = path;
                while slots[ancestor as usize].is_none() {
                    let Some((parent, _)) = uses.paths[ancestor as usize].parent else {
                        break;
                    };
                    ancestor = parent;
                }
                if let Some(slot) = slots[ancestor as usize]
                    && let field = &fields[slot as usize]
                    && !field.owned
                    && let Some(Shape::Reference(_, region, _)) = self.shape(field.storage).1
                {
                    self.require_predicate(source, Predicate::Region(region, borrow));
                }
            }
        }
        if self.checker.requests.bodies && !self.checker.listing.types {
            let environment = self.route_capture_environment(
                source,
                uses,
                (CallTrait::Once, fields, paths),
                slots,
            )?;
            self.scratch
                .pending_environments
                .get_or_insert_with(Box::default)
                .resumables
                .push((source, def, environment));
        }
        if walk.exhausted {
            return Err(self
                .checker
                .error(source, "region contract work budget exhausted"));
        }
        Ok(self.checker.typed.types.region_lists.intern(&regions))
    }
}
