//! Check shared-derived writes against interior-mutable storage in each borrow view.
use super::{Constant, Failure, LocationId, Machine, Origin, Read, Reader, TypeId};
use crate::{
    sema::values::{Metadata, StoredShape, TailStorage, WordTarget, WritePermission},
    types::{ItemId, Kind, Primitive, interior_mutability},
};
use std::ops::Range;

impl Machine<'_, '_> {
    pub(in crate::const_eval) fn check_raw_write_authority(
        &mut self,
        address: Constant,
        root: LocationId,
        span: &Range<u64>,
    ) -> Result<(), Failure> {
        let location = Reader::new(self.evaluator.facts()).location(root)?;
        if matches!(location.origin, Origin::Static(_)) {
            return Err("constant execution cannot write static storage".into());
        }
        if address.write_permission() == Some(WritePermission::Writable) {
            return Ok(());
        }
        if address
            .shared_origin(Reader::new(self.evaluator.facts()))
            .is_none()
        {
            return self.shared_write_error(location.ty);
        }
        let Some(cell) = self.evaluator.unsafe_cell_item()? else {
            return self.shared_write_error(location.ty);
        };
        if self.check_shared_writes(address, root, cell, span)? {
            Ok(())
        } else {
            Err("constant shared-derived write is outside its UnsafeCell storage".into())
        }
    }

    pub(in crate::const_eval) fn check_typed_write_authority(
        &mut self,
        address: Constant,
        root: LocationId,
        offset: u64,
        ty: TypeId,
    ) -> Result<(), Failure> {
        let end = offset
            .checked_add(self.footprint(ty)?.size)
            .ok_or("constant write span overflow")?;
        self.check_raw_write_authority(address, root, &(offset..end))
    }

    fn check_shared_writes(
        &mut self,
        mut address: Constant,
        root: LocationId,
        cell: ItemId,
        span: &Range<u64>,
    ) -> Result<bool, Failure> {
        while let Some((origin, referent)) =
            address.shared_origin(Reader::new(self.evaluator.facts()))
        {
            self.charge(1)?;
            let (target, _) = self.evaluator.pointer_words(origin)?;
            let WordTarget::Value(pointer) = target else {
                return Ok(false);
            };
            let (anchor, work) = self
                .evaluator
                .word_address(pointer, self.limits.steps.saturating_sub(self.work.steps))?;
            self.charge(work)?;
            if anchor.root() != root || span.start < anchor.offset() {
                return Ok(false);
            }
            if !self.shared_view_covers(origin, referent, root, anchor.offset(), cell, span)? {
                return Ok(false);
            }
            address = origin;
        }
        Ok(address.write_permission() == Some(WritePermission::Writable))
    }

    fn shared_view_covers(
        &mut self,
        origin: Constant,
        mut ty: TypeId,
        root: LocationId,
        offset: u64,
        cell: ItemId,
        span: &Range<u64>,
    ) -> Result<bool, Failure> {
        let length = origin.length();
        if let Some(Kind::Slice(element)) = self.evaluator.facts().types.kind(ty) {
            let length = length.ok_or("shared slice lacks its original length")?;
            ty = self.evaluator.intern_shared_array(element, length)?;
        }
        if self.evaluator.facts().types.is_sized(ty) == Some(false) {
            if matches!(self.evaluator.facts().types.kind(ty), Some(Kind::Adt(item, _)) if item == cell)
            {
                let end = if let Some(length) = length {
                    self.length_product_end(ty, length, offset)?
                } else if let Some(metadata @ Metadata::Object { .. }) = origin.metadata() {
                    self.cell_object_end(ty, origin, metadata, offset)?
                } else {
                    None
                };
                return Ok(end.is_some_and(|end| span.end <= end));
            }
            if span.is_empty() {
                return Ok(false);
            }
        } else if offset
            .checked_add(self.footprint(ty)?.size)
            .is_none_or(|end| span.end > end)
        {
            return Ok(false);
        }
        let mut search = Search {
            root,
            cell,
            length,
            span: span.clone(),
            pending: vec![(ty, offset)],
            allowed: Vec::new(),
        };
        while let Some((ty, offset)) = search.pending.pop() {
            self.charge(1)?;
            if !search.inspect(self, ty, offset)? {
                return Ok(false);
            }
        }
        self.charge(
            search
                .allowed
                .len()
                .saturating_mul(search.allowed.len().checked_ilog2().unwrap_or(0) as usize + 1),
        )?;
        Ok(search.covers())
    }

    fn cell_object_end(
        &mut self,
        logical: TypeId,
        original: Constant,
        metadata: Metadata,
        offset: u64,
    ) -> Result<Option<u64>, Failure> {
        let Metadata::Object { concrete, target } = metadata else {
            return Ok(None);
        };
        let reader = Reader::new(self.evaluator.facts());
        let types = &self.evaluator.facts().types;
        let Some(Kind::Adt(cell, arguments)) = types.kind(logical) else {
            return Ok(None);
        };
        let mut arguments = types
            .arguments(arguments)
            .ok_or("shared cell tail has no type arguments")?;
        if arguments.next() != Some(crate::types::arguments::Argument::Type(target))
            || arguments.next().is_some()
            || !matches!(types.kind(target), Some(Kind::Dynamic { .. }))
            || types.is_sized(concrete) != Some(true)
        {
            return Ok(None);
        }
        let actual = reader
            .location(
                original
                    .location()
                    .ok_or("shared cell tail has no original storage")?,
            )?
            .ty;
        if !matches!(types.kind(actual), Some(Kind::Adt(item, _)) if item == cell)
            || types.is_sized(actual) != Some(true)
        {
            return Ok(None);
        }
        // The captured pointer need not have read its original cell yet. Prepare
        // the concrete wrapper's substituted fields before looking up its tail.
        let physical = self.footprint(actual)?;
        let tail = self.footprint(concrete)?;
        let reader = Reader::new(self.evaluator.facts());
        let selected = reader.projection_layout(actual, 0)?;
        if selected.ty != concrete
            || selected.offset != 0
            || physical.size != tail.size
            || physical.align != tail.align
            || !matches!(reader.tail_storage(logical, actual, 0, target, metadata)?, TailStorage::Field(stored) if stored == concrete)
        {
            return Ok(None);
        }
        Ok(offset.checked_add(tail.size))
    }

    pub(super) fn length_product_end(
        &mut self,
        mut ty: TypeId,
        length: u64,
        offset: u64,
    ) -> Result<Option<u64>, Failure> {
        let mut layers = Vec::new();
        let element = loop {
            match self.evaluator.facts().types.kind(ty) {
                Some(Kind::Slice(element)) => break element,
                Some(Kind::Primitive(Primitive::Str)) => {
                    // A string length describes bytes in the original cell.
                    // This controls a write range, never the validity of a
                    // later string value reconstructed from those bytes.
                    break TypeId::primitive(Primitive::U8);
                }
                _ => {}
            }
            let (tail, work) = self.evaluator.fixed_storage_tail(ty)?;
            self.charge(work)?;
            let Some(tail) = tail else {
                return Ok(None);
            };
            self.reserve_cells(layers.len().saturating_add(1).saturating_mul(2))?;
            ty = tail.ty;
            layers.push(tail);
        };
        let mut size = length
            .checked_mul(self.footprint(element)?.size)
            .filter(|&size| i64::try_from(size).is_ok())
            .ok_or("constant length exceeds its target object size")?;
        // Slice metadata is the leaf length. Each enclosing product includes
        // its own prefix and end padding, starting with the innermost layer.
        for layer in layers.into_iter().rev() {
            self.charge(1)?;
            size = layer.including_prefix(size)?;
        }
        Ok(offset.checked_add(size))
    }

    fn shared_mutation_type(&mut self, ty: TypeId) -> Result<interior_mutability::Answer, Failure> {
        let (answer, work) = {
            let facts = self.evaluator.facts();
            let mut query = interior_mutability::Query::new(&facts.types, &facts.aggregates);
            let answer = query.contains(ty)?;
            (answer, query.work().steps)
        };
        self.charge(work)?;
        Ok(answer)
    }

    fn shared_write_error(&mut self, ty: TypeId) -> Result<(), Failure> {
        // Retain the existing diagnostics for pointer views without a checked
        // cell boundary, including older shared addresses from value-only CTFE.
        Err(match self.shared_mutation_type(ty)? {
            interior_mutability::Answer::Ordinary => {
                "constant raw pointer write is derived from a shared reference"
            }
            interior_mutability::Answer::Interior => {
                "constant shared-derived interior-mutable raw writes are not implemented"
            }
            interior_mutability::Answer::Unresolved => {
                "constant raw write requires completed interior-mutability facts"
            }
        }
        .into())
    }
}

struct Search {
    root: LocationId,
    cell: ItemId,
    length: Option<u64>,
    span: Range<u64>,
    pending: Vec<(TypeId, u64)>,
    allowed: Vec<Range<u64>>,
}

impl Search {
    fn report_capacity(
        &self,
        machine: &mut Machine<'_, '_>,
        additional: usize,
    ) -> Result<(), Failure> {
        machine.reserve_cells(
            self.pending
                .len()
                .saturating_add(self.allowed.len())
                .saturating_add(additional)
                .saturating_mul(4),
        )
    }

    fn inspect(
        &mut self,
        machine: &mut Machine<'_, '_>,
        ty: TypeId,
        offset: u64,
    ) -> Result<bool, Failure> {
        let mut ty = Reader::new(machine.evaluator.facts()).storage_type(ty)?;
        if offset >= self.span.end {
            return Ok(true);
        }
        if let Some(Kind::Slice(element)) = machine.evaluator.facts().types.kind(ty) {
            let length = self
                .length
                .ok_or("shared slice lacks its original length")?;
            ty = machine.evaluator.intern_shared_array(element, length)?;
        } else if machine.evaluator.facts().types.is_sized(ty) == Some(false) {
            return self.inspect_unsized(machine, ty, offset);
        }
        let end = offset
            .checked_add(machine.footprint(ty)?.size)
            .ok_or("shared reference footprint overflow")?;
        if end <= self.span.start || offset >= self.span.end {
            return Ok(true);
        }
        if matches!(machine.evaluator.facts().types.kind(ty), Some(Kind::Adt(item, _)) if item == self.cell)
        {
            self.allow(machine, offset, end)?;
            return Ok(true);
        }
        let reader = Reader::new(machine.evaluator.facts());
        match reader.storage_shape(ty)? {
            StoredShape::Array {
                element,
                length,
                stride,
            } if stride != 0 => {
                let start = self.span.start.saturating_sub(offset) / stride;
                let end = self
                    .span
                    .end
                    .saturating_sub(offset)
                    .div_ceil(stride)
                    .min(length);
                let count = usize::try_from(end.saturating_sub(start))
                    .map_err(|_| "shared array overlap exceeds host index")?;
                self.report_capacity(machine, count)?;
                machine.charge(count)?;
                self.pending
                    .extend((start..end).map(|index| (element, offset + index * stride)));
            }
            StoredShape::Product {
                fields,
                union: false,
                ..
            } => {
                let count = fields.len();
                self.report_capacity(machine, count)?;
                machine.charge(count)?;
                let reader = Reader::new(machine.evaluator.facts());
                for index in 0..count {
                    let field = reader.projection_layout(ty, index as u64)?;
                    let address = offset
                        .checked_add(field.offset)
                        .ok_or("shared field offset overflow")?;
                    self.pending.push((field.ty, address));
                }
            }
            StoredShape::Product { union: true, .. } => {
                // A union has no active-field tag. A shared view of a union
                // containing an UnsafeCell does not freeze overlapping bytes.
                // Any narrower shared views are still checked separately.
                if machine.shared_mutation_type(ty)? == interior_mutability::Answer::Interior {
                    self.allow(machine, offset, end)?;
                }
            }
            StoredShape::Enumeration { .. } | StoredShape::Niche => {
                let Read::Value(variant) =
                    machine.read_byte_variant_access(self.root, offset, ty)?
                else {
                    return Ok(false);
                };
                let reader = Reader::new(machine.evaluator.facts());
                let count = reader.enum_variant_fields(ty, variant)?.0.len();
                self.report_capacity(machine, count)?;
                machine.charge(count)?;
                let reader = Reader::new(machine.evaluator.facts());
                let (fields, offsets) = reader.enum_variant_fields(ty, variant)?;
                for (&field, &displacement) in fields.iter().zip(offsets) {
                    let address = offset
                        .checked_add(displacement)
                        .ok_or("shared variant field offset overflow")?;
                    self.pending.push((field, address));
                }
            }
            _ => {}
        }
        Ok(true)
    }

    fn inspect_unsized(
        &mut self,
        machine: &mut Machine<'_, '_>,
        ty: TypeId,
        offset: u64,
    ) -> Result<bool, Failure> {
        let Some(length) = self.length else {
            return Ok(false);
        };
        if matches!(machine.evaluator.facts().types.kind(ty), Some(Kind::Adt(item, _)) if item == self.cell)
        {
            let Some(end) = machine.length_product_end(ty, length, offset)? else {
                return Ok(false);
            };
            self.allow(machine, offset, end)?;
            return Ok(true);
        }
        let (fields, work) = machine.evaluator.unsized_product_fields(ty)?;
        machine.charge(work)?;
        let Some(fields) = fields else {
            return Ok(true);
        };
        let count = machine
            .evaluator
            .facts()
            .types
            .list(fields)
            .ok_or("shared unsized product lacks field types")?
            .len();
        self.report_capacity(machine, count)?;
        machine.charge(count)?;
        let reader = Reader::new(machine.evaluator.facts());
        for index in 0..u32::try_from(count).map_err(|_| "too many shared unsized fields")? {
            let Some((field, displacement)) = reader.fixed_unsized_field(ty, index)? else {
                return Ok(false);
            };
            let address = offset
                .checked_add(displacement)
                .ok_or("shared field offset overflow")?;
            self.pending.push((field, address));
        }
        Ok(true)
    }

    fn allow(
        &mut self,
        machine: &mut Machine<'_, '_>,
        offset: u64,
        end: u64,
    ) -> Result<(), Failure> {
        if end > self.span.start && offset < self.span.end {
            self.report_capacity(machine, 1)?;
            self.allowed
                .push(offset.max(self.span.start)..end.min(self.span.end));
        }
        Ok(())
    }

    fn covers(&mut self) -> bool {
        self.allowed.sort_unstable_by_key(|part| part.start);
        let mut covered = self.span.start;
        for part in &self.allowed {
            if part.start > covered {
                return false;
            }
            covered = covered.max(part.end);
        }
        covered >= self.span.end
    }
}
