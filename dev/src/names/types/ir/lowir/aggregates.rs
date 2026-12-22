use super::{Missing, Result};
use crate::names::types::ir::lowir::LowerResult;
use crate::syntax::BinaryOp;

use super::super::{AggregateOp, ProjectionId, ProjectionKind};
use super::model::{Binary, Cmp, ElementIndex};
use super::references::Demand;
use super::{
    Body, Builder, Cast, End, IntType, LocalRole, Lower, Memory, Operand, Place, Primitive,
    ScalarType, Shape, Slot, Ty, TypeId, ValueId,
};
use crate::names::types::layout::Layout;
use crate::names::types::store::array_length;

#[derive(Clone, Copy)]
pub(super) struct Address {
    pub(super) memory: Memory,
    pub(super) align: u32,
    pub(super) metadata: Option<Operand>,
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<Address>() == 16);

pub(super) enum FrameInput {
    Value(ValueId),
    TupleField(Address),
}

#[derive(Clone, Copy)]
pub(super) struct Selection {
    anchor: Place,
    offset: u64,
}

impl Address {
    pub(super) fn slot(slot: Slot, align: u32) -> Self {
        Self {
            memory: Memory::Slot(slot),
            align,
            metadata: None,
        }
    }

    pub(super) fn offset(self, build: &mut Builder, offset: u64) -> Self {
        if offset == 0 {
            return self;
        }
        let align = self.align.min(1 << offset.trailing_zeros().min(31));
        let base = build.memory_address(self.memory);
        let offset = build.int(u128::from(offset));
        Self {
            memory: Memory::Pointer(build.byte_index(base, offset)),
            align,
            metadata: self.metadata,
        }
    }

    pub(super) fn indexed(self, build: &mut Builder, index: ElementIndex) -> Self {
        let base = build.memory_address(self.memory);
        let align = self.align.min(1 << index.stride.trailing_zeros().min(31));
        Self {
            memory: Memory::Pointer(build.element_pointer(base, index, align)),
            align,
            metadata: None,
        }
    }
}

impl Lower<'_> {
    pub(super) fn object_layout(&self, ty: TypeId) -> Option<Layout> {
        let ty = self.source.types.revealed(ty).unwrap_or(ty);
        if self.wide_pointer(ty)
            || matches!(
                self.source.types.get(ty),
                Shape::Aggregate(..)
                    | Shape::Tuple(_)
                    | Shape::Array(..)
                    | Shape::Closure(..)
                    | Shape::Generator(..)
                    | Shape::Coroutine(..)
                    | Shape::Future(..)
            )
        {
            self.layouts.get(ty).filter(|layout| layout.size != 0)
        } else {
            None
        }
    }

    pub(super) fn carrier_type(&self, ty: TypeId) -> Ty {
        // A function pointer's null niche needs only its storage. Its
        // argument and result layouts can remain undemanded until a call.
        if matches!(
            self.source.types.get(ty),
            Shape::Reference(..) | Shape::Function { .. }
        ) {
            Ty::Ptr
        } else {
            self.ty(ty).0
        }
    }

    pub(super) fn require_nonzero(&self, build: &mut Builder, field: u32, value: Operand) {
        if let Some(&carrier) = self.layouts.required_nonzero.get(&field) {
            let zero = build.int(0);
            let invalid = build.cmp(Cmp::Eq, self.carrier_type(carrier), value, zero);
            build.guard(invalid);
        }
    }

    pub(super) fn indirect(&self, ty: TypeId) -> bool {
        self.object_layout(ty).is_some() && self.abi_tag(ty).is_none()
    }

    pub(super) fn abi_type(&self, ty: TypeId) -> Ty {
        self.abi_tag(ty).unwrap_or_else(|| self.ty(ty).0)
    }

    pub(super) fn store_parameter(
        &self,
        build: &mut Builder,
        slot: Slot,
        ty: TypeId,
        layout: Option<Layout>,
        parameter: u32,
        tag: Option<Ty>,
    ) {
        let input = Operand::parameter(parameter);
        if let Some(layout) = layout
            && tag.is_none()
        {
            build.copy_object(
                layout.size,
                layout.align(),
                Memory::Pointer(input),
                Memory::Slot(slot),
            );
        } else {
            self.abi_store_slot(
                build,
                ty,
                tag.unwrap_or_else(|| self.abi_type(ty)),
                input,
                slot,
            );
        }
    }

    pub(super) fn slot_alignment(&self, ty: TypeId) -> u32 {
        if matches!(self.source.types.get(ty), Shape::Object(..)) {
            return 1;
        }
        self.layouts.get(ty).map_or_else(
            || {
                self.layouts
                    .unsized_alignment(ty)
                    .unwrap_or_else(|| (self.ty(ty).0.width() / 8).max(1))
            },
            crate::names::types::layout::Layout::align,
        )
    }

    pub(super) fn address(
        &mut self,
        body: &Body,
        mut place: Place,
        build: &mut Builder,
    ) -> LowerResult<Option<Address>> {
        let model = &self.source.model;
        let mut result = loop {
            match place {
                Place::Local(local) => {
                    if let Some(address) = self.frame_local(local, build) {
                        break Some(address);
                    }
                    let local_data = &model.locals(body)[local.index()];
                    let ty = local_data.ty;
                    if !self.source.types.sized(ty)
                        && let Some(address) = self.unsized_parameter_address(local, ty)
                    {
                        break Some(address);
                    }
                    if let LocalRole::Temporary(Some(value)) = local_data.role
                        && self.slots[local.index()].is_none()
                    {
                        place = Place::Temporary(value);
                        continue;
                    }
                    if matches!(local_data.role, LocalRole::GuardView(_)) {
                        break self.slots[local.index()].map(|slot| Address {
                            memory: Memory::Pointer(build.load(Ty::Ptr, slot)),
                            align: self.slot_alignment(ty),
                            metadata: None,
                        });
                    }
                    break self.slots[local.index()]
                        .map(|slot| Address::slot(slot, self.slot_alignment(ty)));
                }
                Place::Temporary(id) => {
                    if let Some(address) = self.promoted_address(body, id)? {
                        break Some(address);
                    }
                    if let Some(address) = self.pinned_value(id, build) {
                        break Some(address);
                    }
                    let ty = model.value(body, id).ty;
                    if !self.source.types.sized(ty)
                        && let Some(address) = self.moved_unsized_address(id)
                    {
                        break Some(address);
                    }
                    break self
                        .objects
                        .get(&id)
                        .copied()
                        .or_else(|| self.spills.get(&id).copied().flatten())
                        .map(|slot| Address::slot(slot, self.slot_alignment(ty)));
                }
                Place::Projection(id) => {
                    if let Some(selection) = self.selections.get(&id) {
                        // A resumed decision can be reached without executing
                        // the block that last used this projection.
                        self.projection_work.push(id);
                        place = selection.anchor;
                        continue;
                    }
                    let projection = model.projection(body, id);
                    if self.resume_capture_projection(id)
                        || self.saved_array_index(projection.kind).is_some()
                    {
                        self.projection_work.push(id);
                        place = projection.base;
                        continue;
                    }
                    if let Some(address) = self.projections[id.index()] {
                        break Some(address);
                    }
                    match projection.kind {
                        ProjectionKind::Field { .. }
                        | ProjectionKind::Elements { .. }
                        | ProjectionKind::Subarray { .. }
                        | ProjectionKind::Slice(_) => {
                            self.projection_work.push(id);
                            place = projection.base;
                        }
                        ProjectionKind::Index { array, .. }
                            if matches!(self.source.types.get(array), Shape::Array(element, _)
                                if self.layouts.get(element).is_some_and(|layout| layout.size == 0)) =>
                        {
                            place = projection.base;
                        }
                        ProjectionKind::Index { .. }
                        | ProjectionKind::Dereference { .. }
                        | ProjectionKind::OwnedDeref { .. } => {
                            break None;
                        }
                    }
                }
                Place::Static(def) => break Some(self.static_address(def)?),
            }
        };
        let mut reload = false;
        while let Some(id) = self.projection_work.pop() {
            if let Some(selection) = self.selections.get(&id) {
                result = result.map(|address| address.offset(build, selection.offset));
            } else {
                let projection = model.projection(body, id);
                reload |= self.resume_capture_projection(id);
                if let Some(address) = result {
                    result = Some(match projection.kind {
                        ProjectionKind::Dereference { .. } => {
                            self.load_pointee(address, projection.ty, build)
                        }
                        ProjectionKind::Slice(selection) => {
                            let ty = self.place_type(body, projection.base)?;
                            self.slice_projection(address, ty, selection, build)?
                        }
                        ProjectionKind::Index { .. } => {
                            // The authored check already validated this coordinate.
                            // Derive its address from the current frame after a move.
                            let (index, stride) = self
                                .saved_array_index(projection.kind)
                                .ok_or(Missing("saved array index"))?;
                            let index =
                                self.values[index.index()].ok_or(Missing("array index operand"))?;
                            let offset = build.element_index(index, stride);
                            address.indexed(build, offset)
                        }
                        _ => {
                            let offset = self
                                .projection_offset(projection.kind)
                                .ok_or(Missing("projection offset"))?;
                            let mut projected = if self.source.object_tail(projection.ty).is_some()
                            {
                                let owner = self.place_type(body, projection.base)?;
                                let prefix = self.layouts.object_prefix_size(owner, offset);
                                self.dynamic_tail_address(address, projection.ty, prefix, build)?
                            } else {
                                address.offset(build, offset)
                            };
                            if self.source.types.sized(projection.ty) {
                                projected.metadata = None;
                            }
                            projected
                        }
                    });
                }
                if !reload {
                    self.projections[id.index()] = result;
                }
            }
        }
        Ok(result)
    }

    pub(super) fn prepare_selections(&mut self, body: &Body) -> Result<()> {
        self.selections.clear();
        let model = &self.source.model;
        let Some(facts) = model.guard_body(body) else {
            return Ok(());
        };
        for &id in &model.selections[facts.selections.indices()] {
            let mut anchor = Place::Projection(id);
            let mut offset = 0;
            while let Place::Projection(base) = anchor {
                if let Some(recipe) = self.selections.get(&base) {
                    anchor = recipe.anchor;
                    offset = recipe.offset;
                    break;
                }
                let projection = model.projection(body, base);
                if self.source.object_tail(projection.ty).is_some()
                    || self.projection_offset(projection.kind).is_none()
                {
                    break;
                }
                self.projection_work.push(base);
                anchor = projection.base;
            }
            while let Some(base) = self.projection_work.pop() {
                offset += self
                    .projection_offset(model.projection(body, base).kind)
                    .ok_or(Missing("selection field offset"))?;
                self.selections.insert(base, Selection { anchor, offset });
            }
        }

        Ok(())
    }

    pub(super) fn projection_offset(&self, kind: ProjectionKind) -> Option<u64> {
        match kind {
            ProjectionKind::Field { owner, selection } => Some(match selection {
                AggregateOp::Field(field)
                    if self.layouts.get(owner).is_some()
                        || self.layouts.unsized_alignment(owner).is_some() =>
                {
                    self.layouts.field_offset(owner, field)
                }
                AggregateOp::TupleField(field)
                    if self.layouts.get(owner).is_some()
                        || self.layouts.unsized_alignment(owner).is_some() =>
                {
                    self.layouts.tuple_offset(owner, field)
                }
                AggregateOp::Field(_) | AggregateOp::TupleField(_) => return None,
                AggregateOp::Constructor(_) => unreachable!(),
            }),
            ProjectionKind::Elements { array, first }
            | ProjectionKind::Subarray { array, first } => {
                let Shape::Array(element, _) = self.source.types.get(array) else {
                    unreachable!()
                };
                Some(self.layouts.get(element)?.size * array_length(first))
            }
            _ => None,
        }
    }

    pub(super) fn checked_projection(
        &mut self,
        body: &Body,
        source: super::super::NodeId,
        id: ProjectionId,
        build: &mut Builder,
    ) -> Result<()> {
        if self.resume_capture_projection(id) {
            return Ok(());
        }
        let projection = self.source.model.projection(body, id);
        if matches!(
            projection.kind,
            ProjectionKind::Dereference { .. } | ProjectionKind::OwnedDeref { .. }
        ) {
            if let Demand::SliceBorrow(value) = self.addressed[id.index()] {
                let base = self.require_address(body, projection.base, build)?;
                let snapshot = build.object(16, 8);
                build.copy_object(16, base.align.min(8), base.memory, Memory::Slot(snapshot));
                self.objects.insert(value, snapshot);
            } else if self.addressed[id.index()] == Demand::Address {
                let address = if let ProjectionKind::OwnedDeref { owner } = projection.kind {
                    let (field, payload) = self
                        .source
                        .aggregates
                        .box_storage(&self.source.types, owner)
                        .ok_or(Missing("box storage"))?;
                    let base = self.require_address(body, projection.base, build)?;
                    self.box_payload(base, owner, field, payload, build)
                } else {
                    self.dereference(body, projection, build)?
                };
                self.projections[id.index()] = Some(address);
            }
            return Ok(());
        }
        if let ProjectionKind::Slice(selection) = projection.kind {
            let base = self.require_address(body, projection.base, build)?;
            let ty = self.place_type(body, projection.base)?;
            self.projections[id.index()] = Some(self.slice_projection(base, ty, selection, build)?);
            return Ok(());
        }
        // The hidden receiver's field addresses dominate the source uses,
        // including reads and cleanup after a partial move.
        if self.capture_field(body, projection) {
            self.address(body, Place::Projection(id), build)?;
            return Ok(());
        }
        self.checked_index(body, source, id, build)
    }

    fn checked_index(
        &mut self,
        body: &Body,
        source: super::super::NodeId,
        id: ProjectionId,
        build: &mut Builder,
    ) -> Result<()> {
        let projection = self.source.model.projection(body, id);
        let ProjectionKind::Index { array, index } = projection.kind else {
            return Ok(());
        };
        let index = self.operand(index)?;
        let (element, length, slice, empty) = match self.source.types.get(array) {
            Shape::Array(element, length) => (
                element,
                build.int(array_length(length).into()),
                None,
                length == [0, 0]
                    && matches!(projection.base, Place::Projection(id)
                        if matches!(self.source.model.projection(body, id).kind,
                            ProjectionKind::Field { owner, .. }
                                if matches!(self.source.types.get(owner),
                                    Shape::Aggregate(_, _, _, arguments)
                                        if arguments != crate::names::types::store::List::EMPTY))),
            ),
            Shape::Slice(element) => {
                let base = self
                    .address(body, projection.base, build)?
                    .ok_or(Missing("indexed slice address"))?;
                (
                    element,
                    base.metadata.ok_or(Missing("indexed slice length"))?,
                    Some(base),
                    false,
                )
            }
            Shape::Primitive(Primitive::Str) => {
                let base = self
                    .address(body, projection.base, build)?
                    .ok_or(Missing("indexed slice address"))?;
                let byte = Primitive::Integer(crate::numeric::IntType::U8).ty();
                (
                    byte,
                    base.metadata.ok_or(Missing("indexed slice length"))?,
                    Some(base),
                    false,
                )
            }
            _ => return Err(Missing("indexable array or slice").into()),
        };
        let layout = self
            .layouts
            .get(element)
            .ok_or(Missing("indexed element layout"))?;
        let stride = layout.size;
        let address_used = self
            .addressed
            .get(id.index())
            .is_some_and(|demand| *demand != Demand::Unused);
        let borrowed_base = matches!(projection.base, Place::Projection(id)
            if matches!(self.source.model.projection(body, id).kind, ProjectionKind::Dereference { .. }));
        // A guard view supplies the base pointer for the indexed place. Take
        // that pointer before branching, including through static fields.
        let projected_base = match projection.base {
            Place::Projection(id) => self
                .projection_offset(self.source.model.projection(body, id).kind)
                .is_some_and(|offset| offset != 0),
            _ => false,
        };
        let early_address = (slice.is_none()
            && !empty
            && stride != 0
            && (projected_base
                || body.guard_index.is_some() && self.unformed_guard_view(body, projection.base)))
        .then(|| self.address(body, projection.base, build))
        .transpose()?
        .flatten();
        let out_of_bounds = build.cmp(Cmp::UGe, Ty::I64, index, length);
        self.guard_index_bounds(build, (body, source), out_of_bounds, [index, length])?;
        if self.saved_array_index(projection.kind).is_some() {
            return Ok(());
        }
        if stride == 0 && !(address_used && (slice.is_some() || borrowed_base)) {
            if let Some(Place::Static(def)) = self.source.model.place_root(body, projection.base) {
                self.static_address(def)?;
            }
            return Ok(());
        }
        let offset = build.element_index(index, stride);
        // When the whole allocation is zero-sized, the success edge can never
        // run. Give its typed continuation a fresh, nonaliasing backing slot.
        let address = match slice.or(early_address) {
            Some(address) => Some(address),
            None if empty => None,
            None => self.address(body, projection.base, build)?,
        }
        .unwrap_or_else(|| {
            Address::slot(build.object(layout.size, layout.align()), layout.align())
        });
        self.projections[id.index()] = Some(address.indexed(build, offset));

        Ok(())
    }

    fn resume_capture_projection(&self, id: ProjectionId) -> bool {
        self.frame_saved
            .is_some_and(|frame| id.index() < frame.capture_projections as usize)
    }

    fn capture_field(&self, body: &Body, projection: &super::super::Projection) -> bool {
        if !body.has(Body::CAPTURE_RECEIVER)
            || !matches!(
                projection.kind,
                ProjectionKind::Field {
                    selection: AggregateOp::TupleField(_),
                    ..
                }
            )
        {
            return false;
        }
        let receiver = match projection.base {
            Place::Projection(id) => {
                let receiver = self.source.model.projection(body, id);
                if !matches!(receiver.kind, ProjectionKind::Dereference { .. }) {
                    return false;
                }
                receiver.base
            }
            receiver => receiver,
        };
        matches!(receiver, Place::Local(local) if local.index() == 0)
    }

    fn unformed_guard_view(&self, body: &Body, mut place: Place) -> bool {
        let model = &self.source.model;
        loop {
            match place {
                Place::Local(local) => {
                    return matches!(
                        model.locals(body)[local.index()].role,
                        LocalRole::GuardView(_)
                    );
                }
                Place::Projection(id) => {
                    if let Some(selection) = self.selections.get(&id) {
                        place = selection.anchor;
                    } else if self.projections[id.index()].is_none() {
                        place = model.projection(body, id).base;
                    } else {
                        return false;
                    }
                }
                Place::Temporary(_) | Place::Static(_) => return false,
            }
        }
    }

    fn already_written(&self, value: ValueId) -> bool {
        matches!(
            self.result_places.get(value.index()),
            Some(super::result_places::Destination::Written)
        )
    }

    pub(super) fn store_value(
        &self,
        build: &mut Builder,
        ty: TypeId,
        value: ValueId,
        target: Address,
    ) {
        if let Some(layout) = self.object_layout(ty) {
            if self.already_written(value) {
                return;
            }
            let source = Memory::Slot(self.objects[&value]);
            build.copy_object(
                layout.size,
                target.align.min(layout.align()),
                source,
                target.memory,
            );
        } else if let Some(value) = self.values[value.index()] {
            build.store_memory(self.ty(ty).0, value, target.memory);
        }
    }

    pub(super) fn aggregate_value(
        &mut self,
        body: &Body,
        id: ValueId,
        index: u32,
        build: &mut Builder,
    ) -> Result<()> {
        let model = &self.source.model;
        let ty = model.value(body, id).ty;
        let Some(layout) = self.object_layout(ty) else {
            return Ok(());
        };
        let aggregate = &model.aggregates[index as usize];
        let fields = &model.fields[aggregate.fields.start as usize..aggregate.fields.end as usize];
        let wide_fields = if matches!(self.source.types.get(ty), Shape::Tuple(_)) {
            self.wide_float_fields(body, fields, build)?
        } else {
            Vec::new()
        };
        let mut wide_fields = wide_fields.into_iter().peekable();
        let slot = self.object_slot(body, id, layout, build);
        let target = Address::slot(slot, layout.align());
        if let Some(storage) = self.source.types.frame_storage(ty) {
            let captures = fields
                .iter()
                .map(|&(field, value)| (field, FrameInput::Value(value)));
            self.initialize_dormant_frame(storage, captures, target, build)?;
            return Ok(());
        }
        if self.source.aggregates.is_union(&self.source.types, ty) {
            let &[(field, value)] = fields else {
                return Err(Missing("union initializer").into());
            };
            let field_ty = self.source.aggregates.field_type(ty, field);
            self.store_value(build, field_ty, value, target);
            return Ok(());
        }
        let Some(variant) = aggregate.variant else {
            if self.needs_abi_zero(ty) {
                Self::zero_abi_slot(build, slot, layout, None);
            }
            let stride = match self.source.types.get(ty) {
                Shape::Array(element, _) => Some(
                    self.layouts
                        .get(element)
                        .ok_or(Missing("array element layout"))?
                        .size,
                ),
                _ => None,
            };
            for &(field, value) in fields {
                if self.already_written(value) {
                    continue;
                }
                let field_ty = model.value(body, value).ty;
                let offset = stride.map_or_else(
                    || self.layouts.tuple_offset(ty, field),
                    |stride| stride * u64::from(field),
                );
                // Selected zero-sized fields still have an address in the
                // product. store_value emits no write for their values.
                let address = target.offset(build, offset);
                if wide_fields.peek().is_some_and(|&(index, _)| index == field) {
                    let (_, source) = wide_fields.next().ok_or(Missing("wide field storage"))?;
                    let layout = self
                        .layouts
                        .get(field_ty)
                        .ok_or(Missing("wide field layout"))?;
                    build.copy_object(
                        layout.size,
                        address.align.min(layout.align()),
                        Memory::Slot(source),
                        address.memory,
                    );
                } else {
                    self.store_value(build, field_ty, value, address);
                }
            }
            return Ok(());
        };
        let range = self.source.aggregates.variants[variant as usize]
            .fields
            .clone();
        self.field_values.clear();
        self.field_values.resize(range.len(), None);
        for &(field, value) in fields {
            self.field_values[(field - range.start) as usize] = Some(value);
        }
        self.write_variant(ty, variant, slot, layout, build)
    }

    /// A tuple constructor's arguments are already evaluated in field order.
    /// Use the same layout, tag and niche rules as a named aggregate.
    pub(super) fn construct_variant(
        &mut self,
        body: &Body,
        id: ValueId,
        variant: u32,
        arguments: &[ValueId],
        build: &mut Builder,
    ) -> Result<()> {
        let ty = self.source.model.value(body, id).ty;
        let Some(layout) = self.object_layout(ty) else {
            return Ok(());
        };
        let slot = self.object_slot(body, id, layout, build);
        self.field_values.clear();
        self.field_values
            .extend(arguments.iter().copied().map(Some));
        self.write_variant(ty, variant, slot, layout, build)
    }

    fn write_variant(
        &mut self,
        ty: TypeId,
        variant: u32,
        slot: Slot,
        layout: Layout,
        build: &mut Builder,
    ) -> Result<()> {
        let target = Address::slot(slot, layout.align());
        let _carrier = self.store_tag(build, slot, ty, layout, variant);
        let nonnull_at = self
            .layouts
            .nullable
            .get(&ty)
            .filter(|niche| {
                variant == niche.primary
                    && niche.carrier.invalid() == 0
                    && self.carrier_type(niche.carrier.base) == Ty::Ptr
            })
            .map(|niche| niche.carrier.offset);
        let range = self.source.aggregates.variants[variant as usize]
            .fields
            .clone();
        for (ordinal, field) in range.enumerate() {
            let offset = self.layouts.field_offset(ty, field);
            let ty = self.source.aggregates.field_type(ty, field);
            let native = self.ty(ty).0;
            let written = self.field_values[ordinal].is_some_and(|v| self.already_written(v));
            if written && nonnull_at != Some(offset) {
                continue;
            }
            let target = target.offset(build, offset);
            if native == Ty::Void {
                continue;
            }
            let value = self.field_values[ordinal].ok_or(Missing("aggregate field operand"))?;
            if let Some(operand) = self.values[value.index()] {
                self.require_nonzero(build, field, operand);
                // Preserve the non-null fact only on the active data arm.
                // The same storage can hold a null discriminator on other arms.
                if nonnull_at == Some(offset) && native == Ty::Ptr {
                    let reference = build.nonnull(operand);
                    build.store_memory(native, reference, target.memory);
                    continue;
                }
            }
            if nonnull_at == Some(offset)
                && self.values[value.index()].is_none()
                && let Some(field_layout) = self.object_layout(ty)
            {
                if !written && self.wide_pointer(ty) {
                    let source = self.objects[&value];
                    let ptr = build.load(Ty::Ptr, source);
                    let ptr = build.nonnull(ptr);
                    build.store_memory(Ty::Ptr, ptr, target.memory);
                    let meta_src = Address::slot(source, 8).offset(build, 8);
                    let meta = build.load_memory(Ty::I64, meta_src.memory);
                    let meta_dst = target.offset(build, 8);
                    build.store_memory(Ty::I64, meta, meta_dst.memory);
                    continue;
                }
                if !written && field_layout.size == 8 {
                    let source = self.objects[&value];
                    let ptr = build.load(Ty::Ptr, source);
                    let ptr = build.nonnull(ptr);
                    build.store_memory(Ty::Ptr, ptr, target.memory);
                    continue;
                }
                if field_layout.size >= 8 {
                    self.store_value(build, ty, value, target);
                    let ptr = build.load_memory(Ty::Ptr, target.memory);
                    let ptr = build.nonnull(ptr);
                    build.store_memory(Ty::Ptr, ptr, target.memory);
                    continue;
                }
            }
            self.store_value(build, ty, value, target);
        }

        Ok(())
    }

    pub(super) fn initialize_dormant_frame(
        &self,
        storage: TypeId,
        captures: impl Iterator<Item = (u32, FrameInput)>,
        target: Address,
        build: &mut Builder,
    ) -> Result<()> {
        let Shape::Tuple(fields) = self.source.types.get(storage) else {
            return Err(Missing("frame field storage").into());
        };
        let mut captures = captures.peekable();
        for (index, &field) in self.source.types.lists.get(fields).iter().enumerate() {
            let index = u32::try_from(index).map_err(|_| Missing("frame field index"))?;
            if let Some((_, capture)) = captures.next_if(|&(slot, _)| slot == index) {
                let offset = self.layouts.tuple_offset(storage, index);
                let address = target.offset(build, offset);
                match capture {
                    FrameInput::Value(value) => self.store_value(build, field, value, address),
                    FrameInput::TupleField(input) => {
                        if let Some(layout) = self.object_layout(field) {
                            build.copy_object(
                                layout.size,
                                input.align.min(address.align),
                                input.memory,
                                address.memory,
                            );
                        } else {
                            let ty = self.ty(field).0;
                            let value = build.load_memory(ty, input.memory);
                            build.store_memory(ty, value, address.memory);
                        }
                    }
                }
            } else if matches!(self.source.types.get(field), Shape::Primitive(_)) {
                // The initial tag is zero. Scalar spills get deterministic
                // bytes while their storage remains logically uninitialized.
                let native = self.ty(field).0;
                let offset = self.layouts.tuple_offset(storage, index);
                let address = target.offset(build, offset);
                let zero = build.zero(native);
                build.store_memory(native, zero, address.memory);
            }
        }

        Ok(())
    }

    fn wide_float_fields(
        &self,
        body: &Body,
        fields: &[(u32, ValueId)],
        build: &mut Builder,
    ) -> Result<Vec<(u32, Slot)>> {
        let mut slots = Vec::new();
        for &(field, value) in fields {
            let ty = self.source.model.value(body, value).ty;
            let native = self.ty(ty).0;
            if native.wide_float() {
                let layout = self.layouts.get(ty).ok_or(Missing("value layout"))?;
                let slot = build.object(layout.size, layout.align());
                build.store(native, self.operand(value)?, slot);
                slots.push((field, slot));
            }
        }
        Ok(slots)
    }

    pub(super) fn test_range(
        &mut self,
        body: &Body,
        place: Place,
        range: u32,
        build: &mut Builder,
    ) -> Result<Operand> {
        use crate::names::types::patterns::ranks;

        let input = self.place_type(body, place)?;
        let bounds = self.source.pattern_ranges[range as usize];
        if self.source.types.address_pattern(input) {
            // A raw-pointer constant matches by address.
            let address = if let Place::Temporary(value) = place {
                let value = self.operand(value)?;
                build.copy(Ty::I64, value)
            } else {
                let address = self
                    .address(body, place, build)?
                    .ok_or(Missing("pattern input address"))?;
                build.load_memory(Ty::I64, address.memory)
            };
            let expected = build.scalar_literal(Ty::I64, bounds.low);
            return Ok(build.scalar_binary(
                BinaryOp::Eq,
                (Ty::I64, false),
                Ty::I64,
                address,
                expected,
            ));
        }
        let (storage, primitive) = self
            .source
            .types
            .scalar_pattern_storage(input)
            .ok_or(Missing("scalar pattern storage"))?;
        let ty = self.ty(storage);
        let value = if let Place::Temporary(value) = place {
            self.operand(value)?
        } else {
            let address = self
                .address(body, place, build)?
                .ok_or(Missing("pattern input address"))?;
            build.load_memory(ty.0, address.memory)
        };
        let low = ranks::bits(primitive, bounds.low);
        let high = ranks::bits(primitive, bounds.high);
        if low == high {
            let expected = build.scalar_literal(ty.0, low);
            return Ok(build.scalar_binary(BinaryOp::Eq, ty, ty.0, value, expected));
        }
        let low = build.scalar_literal(ty.0, low);
        let lower = build.scalar_binary(BinaryOp::Ge, ty, ty.0, value, low);
        let high = build.scalar_literal(ty.0, high);
        let upper = build.scalar_binary(BinaryOp::Le, ty, ty.0, value, high);
        Ok(build.binary(Binary::And, Ty::I1, lower, upper))
    }

    pub(super) fn test_variant(
        &mut self,
        body: &Body,
        place: Place,
        variant: u32,
        build: &mut Builder,
    ) -> Result<Operand> {
        let ty = self.place_type(body, place)?;
        let layout = self.layouts.get(ty).ok_or(Missing("value layout"))?;
        if let Some(nullable) = self.layouts.nullable.get(&ty) {
            let address = self
                .address(body, place, build)?
                .ok_or(Missing("pattern input address"))?;
            let native = self.carrier_type(nullable.carrier.base);
            let address = address.offset(build, nullable.carrier.offset);
            let value = build.load_memory(native, address.memory);
            return Ok(self.test_niche(build, *nullable, native, value, variant));
        }
        let Some(tag) = layout.tag else {
            let matches = self
                .layouts
                .sole_variant(ty)
                .is_none_or(|only| only == variant);
            return Ok(build.int(u128::from(matches)));
        };
        let address = self
            .address(body, place, build)?
            .ok_or(Missing("pattern input address"))?;
        let native = super::integer(tag).0;
        let value = build.load_memory(native, address.memory);
        let bits = self.tag_bits(tag, variant);
        let expected = build.int(bits);
        Ok(build.cmp(Cmp::Eq, native, value, expected))
    }

    pub(super) fn tag_bits(&self, tag: IntType, variant: u32) -> u128 {
        let bits = self.source.aggregates.discriminant(variant);
        bits & (u128::MAX >> (128 - tag.width()))
    }

    pub(super) fn test_niche(
        &self,
        build: &mut Builder,
        niche: crate::names::types::layout::Nullable,
        native: Ty,
        value: Operand,
        variant: u32,
    ) -> Operand {
        let owner = self.source.aggregates.variants[variant as usize].owner;
        let variants = &self.source.aggregates.nominals[owner as usize].variants;
        if let Some(expected) = niche.encoded(variants.start, variant, native.width()) {
            let expected = build.niche_value(native, expected);
            return build.cmp(Cmp::Eq, native, value, expected);
        }
        let invalid = build.niche_value(native, niche.carrier.invalid());
        if variants.len() == 2 {
            return build.cmp(Cmp::Ne, native, value, invalid);
        }
        let rank = build.binary(Binary::Sub, native, value, invalid);
        let count = build.int((variants.len() - 1) as u128);
        build.cmp(Cmp::UGe, native, rank, count)
    }

    pub(super) fn repeat(
        &mut self,
        body: &Body,
        id: ValueId,
        input: ValueId,
        build: &mut Builder,
    ) -> Result<()> {
        let ty = self.source.model.value(body, id).ty;
        let Some(layout) = self.object_layout(ty) else {
            return Ok(());
        };
        let Shape::Array(element, length) = self.source.types.get(ty) else {
            return Err(Missing("repeated array type").into());
        };
        let length = array_length(length);
        let slot = build.object(layout.size, layout.align());
        self.objects.insert(id, slot);
        if self.needs_abi_zero(ty) {
            Self::zero_abi_slot(build, slot, layout, None);
        }
        let target = Address::slot(slot, layout.align());
        if length == 1 {
            self.store_value(build, element, input, target);
            return Ok(());
        }

        let length = build.int(length.into());
        let stride = self
            .layouts
            .get(element)
            .ok_or(Missing("array element layout"))?
            .size;
        let counter = build.slot(Ty::I64);
        let zero = build.int(0);
        let one = build.int(1);
        let header = build.allocate_block();
        let each = build.allocate_block();
        let exit = build.allocate_block();
        build.store(Ty::I64, zero, counter);
        build.end(End::Jump(header));
        build.current = header;
        let index = build.load(Ty::I64, counter);
        let more = build.cmp(Cmp::ULt, Ty::I64, index, length);
        build.end(End::Branch(more, each, exit));
        build.current = each;
        let offset = build.element_index(index, stride);
        let target = target.indexed(build, offset);
        self.store_value(build, element, input, target);
        let next = build.binary(Binary::Add, Ty::I64, index, one);
        build.store(Ty::I64, next, counter);
        build.end(End::Jump(header));
        build.current = exit;

        Ok(())
    }

    // Return the carrier type when the active payload supplies the tag.
    pub(super) fn store_tag(
        &self,
        build: &mut Builder,
        slot: Slot,
        ty: TypeId,
        layout: Layout,
        variant: u32,
    ) -> Option<TypeId> {
        let zeroed = self.needs_abi_zero(ty);
        let head = zeroed
            .then(|| {
                layout
                    .tag
                    .map(|tag| (tag.width(), self.tag_bits(tag, variant)))
            })
            .flatten();
        let tag_written = if zeroed {
            Self::zero_abi_slot(build, slot, layout, head) && head.is_some()
        } else {
            false
        };
        let mut carrier = None;
        if let Some(nullable) = self.layouts.nullable.get(&ty) {
            let native = self.carrier_type(nullable.carrier.base);
            let owner = self.source.aggregates.variants[variant as usize].owner;
            let first = self.source.aggregates.nominals[owner as usize]
                .variants
                .start;
            if let Some(bits) = nullable.encoded(first, variant, native.width()) {
                let invalid = build.niche_value(native, bits);
                if !zeroed
                    && self.program.hosted()
                    && layout.size == 16
                    && self.abi_tag(ty) == Some(Ty::I128)
                {
                    let zero = build.int(0);
                    if native.width() < 64 || nullable.carrier.offset != 0 {
                        build.store(Ty::I64, zero, slot);
                    }
                    let tail = Address::slot(slot, layout.align()).offset(build, 8);
                    build.store_memory(Ty::I64, zero, tail.memory);
                }
                let tag =
                    Address::slot(slot, layout.align()).offset(build, nullable.carrier.offset);
                build.store_memory(native, invalid, tag.memory);
            } else {
                carrier = Some(nullable.carrier.base);
            }
        }
        if !tag_written && let Some(tag) = layout.tag {
            let bits = self.tag_bits(tag, variant);
            let discriminant = build.int(bits);
            build.store(super::integer(tag).0, discriminant, slot);
        }
        carrier
    }

    pub(super) fn enum_cast(
        &self,
        build: &mut Builder,
        to: ScalarType,
        source: TypeId,
        input: ValueId,
    ) -> LowerResult<Operand> {
        self.discriminant_at(build, to, source, || Memory::Slot(self.objects[&input]))
    }

    pub(super) fn discriminant_at(
        &self,
        build: &mut Builder,
        to: ScalarType,
        source: TypeId,
        address: impl FnOnce() -> Memory,
    ) -> LowerResult<Operand> {
        let Shape::Aggregate(_, nominal, _, _) = self.source.types.get(source) else {
            return Ok(build.int(0));
        };
        let nominal = &self.source.aggregates.nominals[nominal as usize];
        if !nominal.is_enum || nominal.variants.is_empty() {
            return Ok(build.int(0));
        }
        if let Some(nullable) = self.layouts.nullable.get(&source) {
            let native = self.carrier_type(nullable.carrier.base);
            let address = Address {
                memory: address(),
                align: 1,
                metadata: None,
            }
            .offset(build, nullable.carrier.offset);
            let value = build.load_memory(native, address.memory);
            let invalid = build.niche_value(native, nullable.carrier.invalid());
            let range = &nominal.variants;
            let primary = nullable.primary - range.start;
            if range.len() > 2 {
                let rank = build.binary(Binary::Sub, native, value, invalid);
                let count = build.int((range.len() - 1) as u128);
                let alternate = build.cmp(Cmp::ULt, native, rank, count);
                let primary = build.int(u128::from(primary));
                let skip = build.cmp(Cmp::UGe, native, rank, primary);
                let widen = |build: &mut Builder, from, value| {
                    build.scalar_cast(Cast::IntegerToInteger, (to.0, false), (from, false), value)
                };
                let skip = widen(build, Ty::I64, skip);
                let alternate = widen(build, Ty::I64, alternate);
                let rank = widen(build, native, rank);
                let ordinal = build.binary(Binary::Add, to.0, rank, skip);
                let change = build.binary(Binary::Sub, to.0, ordinal, primary);
                let change = build.binary(Binary::Mul, to.0, change, alternate);
                return Ok(build.binary(Binary::Add, to.0, primary, change));
            }
            let alternate = build.cmp(Cmp::Eq, native, value, invalid);
            let alternate = build.scalar_cast(
                Cast::IntegerToInteger,
                (to.0, false),
                (Ty::I64, false),
                alternate,
            );
            let data_tag = self.source.aggregates.discriminant(nullable.primary);
            let alternate_tag = self
                .source
                .aggregates
                .discriminant(range.start + (1 - primary));
            let tag = build.int(data_tag);
            let delta = build
                .int(alternate_tag.wrapping_sub(data_tag) & (u128::MAX >> (128 - to.0.width())));
            let offset = build.binary(Binary::Mul, to.0, alternate, delta);
            return Ok(build.binary(Binary::Add, to.0, tag, offset));
        }
        let layout = self
            .layouts
            .get(source)
            .ok_or(Missing("native type layout"))?;
        let (from, value) = if let Some(tag) = layout.tag {
            let from = super::integer(tag);
            let value = build.load_memory(from.0, address());
            (from, value)
        } else {
            let kind = nominal.repr.integer.unwrap_or(IntType::Isize);
            let only = self
                .layouts
                .sole_variant(source)
                .unwrap_or(nominal.variants.start);
            let bits = self.source.aggregates.discriminant(only);
            (super::integer(kind), build.int(bits))
        };
        Ok(build.scalar_cast(Cast::IntegerToInteger, to, from, value))
    }
}
