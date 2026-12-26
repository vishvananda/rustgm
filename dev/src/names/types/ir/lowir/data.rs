use crate::names::types::ir::lowir::LowerResult;
use std::collections::hash_map::Entry;
use std::num::NonZeroU32;
use std::ops::Range;

use super::Result;
use crate::names::metadata::InlineId;
use crate::names::{Error, FileId};
use crate::source::{Missing, output_index};

use crate::names::types::caller::{PortableSite, Position};
use crate::names::types::constants::{
    LocationRoot, PointerAddress, Reference, Sequence, StorageProjection, TypedValue, Value,
};

use super::super::{AggregateOp, InitializerKind, Site};
use super::model::{ConstantData, ConstantObject, DataKind, DataPart, DataWalk, Relocation};
use super::{
    Address, Body, Builder, DefId, HashMap, IntType, Lower, Memory, Operand, Primitive, Shape, Ty,
    TypeId, ValueId, array_length, primitive,
};

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum Owner {
    Name(DefId),
    MutableStatic(DefId),
    Associated(u32),
    Inline(Option<DefId>, Site),
    ImportedInline(DefId, InlineId),
    Argument(u32, TypeId),
    Promotion(Option<DefId>, Site),
    Referent(u32),
}

#[derive(Default)]
pub(super) struct DataLowering {
    indices: HashMap<Owner, u32>,
    pending: Vec<(u32, TypedValue)>,
    callers: Option<Box<CallerData>>,
    next: usize,
    paths: HashMap<NonZeroU32, (LocationRoot, u64)>,
    path_work: Vec<(NonZeroU32, StorageProjection)>,
    build: DataBuilder,
}

#[derive(Default)]
struct CallerData {
    files: crate::names::types::patterns::Text,
    strings: HashMap<u32, u32>,
    locations: HashMap<(u32, Position), u32>,
    pending: std::collections::VecDeque<(u32, PortableSite)>,
}

#[derive(Default)]
struct DataBuilder {
    tasks: Vec<Task>,
    parts: Vec<DataPart>,
    needs_fixup: bool,
    // Shared by all waves of demanded globals in one graph.
    steps: u64,
}

#[derive(Clone, Copy)]
enum DataAddress {
    Global(u32, u64),
    Absolute(u64),
}

impl DataAddress {
    fn global(address: Address) -> Self {
        let Memory::Global(index) = address.memory else {
            unreachable!()
        };
        Self::Global(index, 0)
    }

    fn offset(self, bytes: u64) -> Self {
        match self {
            Self::Global(index, base) => Self::Global(index, base.wrapping_add(bytes)),
            Self::Absolute(base) => Self::Absolute(base.wrapping_add(bytes)),
        }
    }
}

enum Task {
    Value(u64, u32, TypedValue),
    Repeat {
        offset: u64,
        stride: u64,
        length: u64,
        first_part: usize,
        before_element: u64,
    },
}

impl Lower<'_> {
    pub(super) fn constant_points_to_imported_static(&self, def: DefId) -> LowerResult<bool> {
        let data = self.source.data.as_ref().ok_or(Missing("constant data"))?;
        let referent = match data.named(def)?.value.value {
            Value::Pointer(pointer) => data.pointer(pointer).address.referent(),
            Value::Reference(referent) => Some(referent),
            _ => None,
        };
        let Some(referent) = referent else {
            return Ok(false);
        };
        Ok(
            matches!(data.reference(referent)?, Reference::Located(place, _)
                if matches!(data.location(place).0, LocationRoot::ImportedStatic(_))),
        )
    }

    pub(super) fn static_address(&mut self, def: DefId) -> LowerResult<Address> {
        let def = self.exact_aliases.get(&def).copied().unwrap_or(def);
        if let Some(info) = self.statics.imports.get(&def) {
            return self.imported_static(def, *info);
        }
        let data = self
            .source
            .data
            .as_ref()
            .ok_or(Missing("constant data"))?
            .named(def)?;
        let owner = match data.kind {
            InitializerKind::Static => Owner::Name(def),
            InitializerKind::StaticMut => Owner::MutableStatic(def),
            InitializerKind::Const => unreachable!(),
        };
        let address = self.data_address(owner, data.value)?;
        if self.statics.exports.binary_search(&def).is_ok()
            && let Memory::Global(index) = address.memory
        {
            self.program.named_globals.insert(index, (def, false));
        }
        Ok(address)
    }

    fn imported_static(
        &mut self,
        def: DefId,
        info: super::super::super::constants::ImportedStatic,
    ) -> LowerResult<Address> {
        let ty = info.ty;
        let owner = if info.mutable {
            Owner::MutableStatic(def)
        } else {
            Owner::Name(def)
        };
        let layout = self.layouts.get(ty).ok_or(Missing("native type layout"))?;
        let align = if self.byte_array(ty) {
            8
        } else {
            layout.align()
        };
        let index = if let Some(&index) = self.data.indices.get(&owner) {
            index
        } else {
            let mutable = info.mutable || self.interior_mutable_storage(ty);
            let index = output_index(self.program.constants.len())?;
            self.program.constants.push(ConstantObject {
                size: if layout.size == 0 {
                    u64::from(align)
                } else {
                    layout.size
                },
                align,
                mutable,
                data: ConstantData::Parts(0..0),
                needs_fixup: false,
            });
            self.program.named_globals.insert(index, (def, true));
            let index = if info.weak {
                self.weak_static_cell(index)?
            } else {
                index
            };
            self.data.indices.insert(owner, index);
            index
        };
        Ok(Address {
            memory: Memory::Global(index),
            align,
            metadata: None,
        })
    }

    fn weak_static_cell(&mut self, target: u32) -> LowerResult<u32> {
        // The Rust static is a cell containing the optional ELF symbol's
        // address. Only the symbol itself has weak binding.
        self.program
            .weak_globals
            .get_or_insert_with(Box::default)
            .insert(target);
        let parts = append_parts(
            &mut self.program.data_parts,
            std::iter::once(DataPart {
                offset: 0,
                kind: DataKind::Address(Relocation::Global(target, 0), false),
            }),
        )?;
        let cell = output_index(self.program.constants.len())?;
        self.program.constants.push(ConstantObject {
            size: 8,
            align: 8,
            mutable: true,
            data: ConstantData::Parts(parts),
            needs_fixup: false,
        });
        Ok(cell)
    }

    fn interior_mutable_storage(&mut self, ty: TypeId) -> bool {
        self.source.aggregates.has_interior_mutability_marker()
            && self
                .interior_mutability
                .get_or_insert_with(Box::default)
                .contains(&self.source.types, &self.source.aggregates, ty)
    }

    pub(super) fn promoted_address(
        &mut self,
        body: &Body,
        id: ValueId,
    ) -> LowerResult<Option<Address>> {
        self.promotion(body, id)
            .map(|(owner, value)| self.data_address(owner, value))
            .transpose()
    }

    fn promotion(&self, body: &Body, id: ValueId) -> Option<(Owner, TypedValue)> {
        let backing = *self
            .source
            .model
            .promoted_temporaries
            .get(&(body.values.first() + id.index()))?;
        let data = self.source.data.as_ref()?;
        let (owner, value) = match backing {
            super::super::PromotedTemporary::Local(site) => {
                let (instance, value) = data.promoted(body.def, site)?;
                (Owner::Promotion(instance, site), value)
            }
            super::super::PromotedTemporary::Imported(id) => {
                let values = data.imported_inline.as_ref()?;
                if let Some(&value) = values.get(&(body.def, id)) {
                    (Owner::ImportedInline(body.def, id), value)
                } else {
                    let &(definition, _) = self.source.instance_names.get(&body.def)?;
                    let value = *values.get(&(definition, id))?;
                    (Owner::ImportedInline(definition, id), value)
                }
            }
        };
        Some((owner, value))
    }

    pub(super) fn constant_value(
        &mut self,
        def: DefId,
        id: ValueId,
        build: &mut Builder,
    ) -> LowerResult<Option<Operand>> {
        let value = self
            .source
            .data
            .as_ref()
            .ok_or(Missing("constant data"))?
            .named(def)?
            .value;
        self.lower_constant(Owner::Name(def), value, id, build)
    }

    pub(super) fn associated_value(
        &mut self,
        body: DefId,
        operand: crate::names::types::declarations::traits::constants::ConstantOperand,
        id: ValueId,
        build: &mut Builder,
    ) -> LowerResult<Option<Operand>> {
        let Some((key, value)) = self
            .source
            .data
            .as_ref()
            .and_then(|data| data.associated_value(body, operand))
        else {
            return Ok(None);
        };
        self.lower_constant(Owner::Associated(key), value, id, build)
    }

    pub(super) fn inline_constant(
        &mut self,
        body: DefId,
        site: Site,
        id: ValueId,
        build: &mut Builder,
    ) -> LowerResult<Option<Operand>> {
        let (instance, value) = self
            .source
            .data
            .as_ref()
            .ok_or(Missing("constant data"))?
            .inline_value(body, site)
            .ok_or(Missing("inline constant value"))?;
        self.lower_constant(Owner::Inline(instance, site), value, id, build)
    }

    pub(super) fn imported_inline_constant(
        &mut self,
        body: DefId,
        inline: InlineId,
        id: ValueId,
        build: &mut Builder,
    ) -> LowerResult<Option<Operand>> {
        let data = self.source.data.as_ref().ok_or(Missing("constant data"))?;
        if data
            .imported_empty_repeats
            .as_ref()
            .is_some_and(|skipped| skipped.contains(&(body, inline)))
        {
            return Ok(None);
        }
        let value = data
            .imported_inline
            .as_ref()
            .ok_or(Missing("imported inline constants"))?[&(body, inline)];
        self.lower_constant(Owner::ImportedInline(body, inline), value, id, build)
    }

    pub(super) fn aggregate_argument(
        &mut self,
        argument: u32,
        ty: TypeId,
        id: ValueId,
        build: &mut Builder,
    ) -> LowerResult<Option<Operand>> {
        let value = self
            .source
            .data
            .as_ref()
            .ok_or(Missing("constant data"))?
            .arguments[argument as usize];
        self.lower_constant(
            Owner::Argument(argument, ty),
            TypedValue { ty, value },
            id,
            build,
        )
    }

    fn lower_constant(
        &mut self,
        owner: Owner,
        value: TypedValue,
        id: ValueId,
        build: &mut Builder,
    ) -> LowerResult<Option<Operand>> {
        let native = self.ty(value.ty).0;
        if native == Ty::Void {
            return Ok(None);
        }
        Ok(match value.value {
            Value::Scalar(bits) => Some(build.scalar_literal(native, u128::from_ne_bytes(bits))),
            Value::Pointer(id)
                if !self.wide_pointer(value.ty)
                    && let PointerAddress::Absolute(address) = self
                        .source
                        .data
                        .as_ref()
                        .ok_or(Missing("constant data"))?
                        .pointer(id)
                        .address =>
            {
                Some(build.int(address.into()))
            }
            Value::SpecializedFunction(item) => {
                let target = self
                    .source
                    .callable(item)
                    .ok_or(Missing("constant callable"))?;
                Some(build.addr(self.addressable_callable(target)?))
            }
            Value::Function(target) | Value::Constructor(_, target) => {
                Some(build.addr(self.addressable_callable(target)?))
            }
            _ => {
                let address = self.data_address(owner, value)?;
                if let Some(layout) = self.object_layout(value.ty) {
                    let slot = build.object(layout.size, layout.align());
                    self.objects.insert(id, slot);
                    build.copy_object(
                        layout.size,
                        layout.align(),
                        address.memory,
                        Memory::Slot(slot),
                    );
                    None
                } else {
                    Some(build.load_memory(native, address.memory))
                }
            }
        })
    }

    fn data_address(&mut self, owner: Owner, value: TypedValue) -> LowerResult<Address> {
        let layout = self
            .layouts
            .get(value.ty)
            .ok_or(Missing("native type layout"))?;
        let data = self.source.data.as_ref().ok_or(Missing("constant data"))?;
        let heap_align = match owner {
            Owner::Referent(id) => data.heap_alignment(id),
            _ => None,
        };
        let align = if let Some(align) = heap_align {
            align
        } else if self.byte_array(value.ty) {
            8
        } else {
            layout.align()
        };
        let index = if let Some(&index) = self.data.indices.get(&owner) {
            index
        } else {
            let mutable =
                matches!(owner, Owner::MutableStatic(_)) || self.interior_mutable_storage(value.ty);
            let index = output_index(self.program.constants.len())?;
            let size = match value.value {
                Value::Image(id) if heap_align.is_some() => {
                    let align = u64::from(align);
                    (data.image(id).len() as u64).div_ceil(align) * align
                }
                _ => layout.size,
            };
            self.program.constants.push(ConstantObject {
                size: if size == 0 { u64::from(align) } else { size },
                align,
                data: ConstantData::Parts(0..0),
                needs_fixup: false,
                mutable,
            });
            // A promoted operand that faults at runtime still needs an
            // address in the unreachable continuation of the checked
            // operation. No initializer bytes are available or observable.
            if !matches!(
                (owner, value.value),
                (Owner::Promotion(..), Value::Unfilled)
            ) {
                self.data.pending.push((index, value));
            }
            self.data.indices.insert(owner, index);
            index
        };
        Ok(Address {
            memory: Memory::Global(index),
            align,
            metadata: None,
        })
    }

    // Charge compact byte encodings before materialization. Images with
    // relocations still need the field-by-field plan and its address fixups.
    fn constant_bytes(
        &self,
        plan: &mut DataBuilder,
        value: TypedValue,
    ) -> Result<Option<ConstantData>> {
        let data = self
            .source
            .data
            .as_ref()
            .ok_or(Missing("constant storage"))?;
        let bytes = match value.value {
            Value::Text(id) => {
                let bytes = data.bytes(id);
                plan.charge(bytes.len() as u64)?;
                debug_assert_eq!(
                    self.source.types.byte_array_length(value.ty),
                    Some(bytes.len() as u64)
                );
                ConstantData::Bytes(bytes.into())
            }
            Value::Image(id) => {
                let image = data.image(id);
                if image.relocations().next().is_some() {
                    return Ok(None);
                }
                plan.charge(image.len() as u64)?;
                ConstantData::Bytes(image.materialize_bytes(0..image.len()))
            }
            Value::Product(id) if self.byte_array(value.ty) => {
                plan.byte_array(&data.product(id).1)?
            }
            _ => return Ok(None),
        };
        Ok(Some(bytes))
    }

    pub(super) fn finish_data(&mut self) -> Result<()> {
        if self.data.next == self.data.pending.len()
            && self
                .data
                .callers
                .as_ref()
                .is_none_or(|callers| callers.pending.is_empty())
        {
            return Ok(());
        }
        let mut plan = std::mem::take(&mut self.data.build);
        loop {
            let value = self.data.pending.get(self.data.next).copied();
            if let Some(callers) = &mut self.data.callers
                && let Some(&(index, site)) = callers.pending.front()
                && value.is_none_or(|(other, _)| index < other)
            {
                callers.pending.pop_front();
                plan.charge(1)?;
                self.emit_caller(&mut plan, index, site)?;
                continue;
            }
            let Some((index, value)) = value else { break };
            self.data.next += 1;
            if let Some(bytes) = self.constant_bytes(&mut plan, value)? {
                self.program.constants[index as usize].data = bytes;
                continue;
            }
            let align = self.program.constants[index as usize].align;
            plan.needs_fixup = false;
            plan.tasks.push(Task::Value(0, align, value));
            while let Some(task) = plan.tasks.pop() {
                match task {
                    Task::Value(offset, align, value) => {
                        plan.charge(1)?;
                        self.emit_data(&mut plan, offset, align, value)?;
                    }
                    Task::Repeat {
                        offset,
                        stride,
                        length,
                        first_part,
                        before_element,
                    } => {
                        if first_part != plan.parts.len() {
                            // The first element includes its nested repeats. Zero-filled
                            // runs emit no parts and never enter the writer's repeat walk.
                            let steps = plan.steps - before_element;
                            plan.charge(steps.saturating_mul(length - 1))?;
                            let parts = append_parts(
                                &mut self.program.data_parts,
                                plan.parts.drain(first_part..),
                            )?;
                            plan.parts.push(DataPart {
                                offset,
                                kind: DataKind::Repeat {
                                    stride,
                                    length,
                                    parts,
                                },
                            });
                        }
                    }
                }
            }
            let parts = append_parts(&mut self.program.data_parts, plan.parts.drain(..))?;
            let object = &mut self.program.constants[index as usize];
            object.data = ConstantData::Parts(parts);
            object.needs_fixup = plan.needs_fixup;
        }
        self.data.build = plan;
        Ok(())
    }

    pub(super) fn reserve_caller(&mut self, path: &str, position: Position) -> LowerResult<u32> {
        let data = self.data.callers.get_or_insert_with(Box::default);
        let file = data.files.intern(path.as_bytes());
        let vacant = match data.locations.entry((file, position)) {
            Entry::Occupied(entry) => return Ok(*entry.get()),
            Entry::Vacant(entry) => entry,
        };
        let binding = self
            .source
            .caller_layout
            .as_ref()
            .ok_or(Missing("caller location layout"))?;
        let layout = self
            .layouts
            .get(binding.location)
            .ok_or(Missing("native type layout"))?;
        let index = output_index(self.program.constants.len())?;
        self.program.constants.push(ConstantObject {
            size: layout.size,
            align: layout.align(),
            mutable: false,
            data: ConstantData::Parts(0..0),
            needs_fixup: false,
        });
        data.pending
            .push_back((index, PortableSite { file, position }));
        vacant.insert(index);
        Ok(index)
    }

    fn emit_caller(
        &mut self,
        plan: &mut DataBuilder,
        index: u32,
        site: PortableSite,
    ) -> Result<()> {
        let data = self
            .data
            .callers
            .as_ref()
            .ok_or(Missing("caller locations"))?;
        let path = data.files.get(site.file);
        let length = path.len() as u128;
        let file = if let Some(&index) = data.strings.get(&site.file) {
            index
        } else {
            let mut bytes = Vec::with_capacity(path.len() + 1);
            bytes.extend_from_slice(path);
            bytes.push(0);
            let file = self.text_storage(&bytes)?;
            self.data
                .callers
                .as_mut()
                .ok_or(Missing("caller locations"))?
                .strings
                .insert(site.file, file);
            file
        };
        let layout = self
            .source
            .caller_layout
            .as_ref()
            .ok_or(Missing("caller layout"))?;
        let [filename, line, column, _] = layout
            .fields
            .map(|field| self.layouts.field_offset(layout.location, field));
        let pointer_field = self.source.aggregates.variants[layout.filename_variant as usize]
            .fields
            .start;
        let pointer = filename + self.layouts.field_offset(layout.filename, pointer_field);
        let object = &mut self.program.constants[index as usize];
        plan.needs_fixup = false;
        plan.relocate(pointer, object.align, Relocation::Global(file, 0));
        plan.scalar(pointer + 8, object.align, Ty::I64, length);
        plan.scalar(line, object.align, Ty::U32, site.position.line.into());
        plan.scalar(column, object.align, Ty::U32, site.position.column.into());
        object.data = ConstantData::Parts(append_parts(
            &mut self.program.data_parts,
            plan.parts.drain(..),
        )?);
        object.needs_fixup = plan.needs_fixup;
        Ok(())
    }

    fn emit_data(
        &mut self,
        plan: &mut DataBuilder,
        offset: u64,
        align: u32,
        value: TypedValue,
    ) -> Result<()> {
        let size = self
            .layouts
            .get(value.ty)
            .ok_or(Missing("constant layout"))?
            .size;
        self.emit_data_width(plan, offset, align, value, size)?;
        Ok(())
    }

    fn emit_data_width(
        &mut self,
        plan: &mut DataBuilder,
        offset: u64,
        align: u32,
        value: TypedValue,
        size: u64,
    ) -> Result<()> {
        let ty = value.ty;
        if size == 0 {
            return Ok(());
        }
        match value.value {
            Value::Scalar(bits) => {
                let native = self.ty(ty).0;
                plan.scalar(offset, align, data_type(native), u128::from_ne_bytes(bits));
            }
            Value::SpecializedFunction(item) => {
                let def = self
                    .source
                    .callable(item)
                    .ok_or(Missing("constant callable"))?;
                let def = self.addressable_callable(def)?;
                plan.relocate(offset, align, Relocation::Rust(def));
            }
            Value::Function(def) | Value::Constructor(_, def) => {
                let def = self.addressable_callable(def)?;
                plan.relocate(offset, align, Relocation::Rust(def));
            }
            Value::Reference(id) => {
                let (target, length) = self.reference_target(id)?;
                plan.address(offset, align, target);
                if size == 16
                    && let Some(referent) = self.source.pointer_target(ty)
                    && let Some((_, bounds)) = self.source.object_tail(referent)
                {
                    let data = self
                        .source
                        .data
                        .as_ref()
                        .ok_or(Missing("constant storage"))?;
                    let from = match data.reference(id)? {
                        Reference::Located(_, ty) | Reference::Owned { ty: Some(ty), .. } => ty,
                        Reference::Owned { .. } => {
                            return Err(Missing("concrete object referent").into());
                        }
                    };
                    let concrete = self
                        .source
                        .aggregates
                        .object_storage_source(&self.source.types, from, referent)
                        .ok_or(Missing("concrete object type"))?;
                    let table = self.reserve_vtable(concrete, bounds, true)?;
                    plan.relocate(offset + 8, align, Relocation::Vtable(table));
                } else if size == 16 && self.wide_pointer(ty) {
                    plan.scalar(
                        offset + 8,
                        align,
                        Ty::I64,
                        length.ok_or(Missing("wide reference metadata"))?.into(),
                    );
                }
            }
            Value::Pointer(id) => {
                let pointer = self
                    .source
                    .data
                    .as_ref()
                    .ok_or(Missing("constant storage"))?
                    .pointer(id);
                match pointer.address {
                    PointerAddress::Absolute(address) => {
                        plan.scalar(offset, align, Ty::I64, address.into());
                    }
                    PointerAddress::TypeIdentity { bits, .. } => {
                        plan.scalar(offset, align, Ty::I64, bits.into());
                    }
                    PointerAddress::Vtable { concrete, object } => {
                        let Shape::Object(_, bounds) = self.source.types.get(object) else {
                            unreachable!()
                        };
                        let table = self.reserve_vtable(
                            concrete,
                            self.source.types.object_runtime_key(bounds),
                            true,
                        )?;
                        plan.relocate(offset, align, Relocation::Vtable(table));
                    }
                    PointerAddress::Referent(id) => {
                        plan.address(offset, align, self.reference_target(id)?.0);
                    }
                    PointerAddress::Subslice { referent, first } => {
                        let (target, _) = self.reference_target(referent)?;
                        let displacement = if first == 0 {
                            0
                        } else {
                            let data = self
                                .source
                                .data
                                .as_ref()
                                .ok_or(Missing("constant storage"))?;
                            let pointer_element = self
                                .source
                                .pointer_target(ty)
                                .and_then(|target| {
                                    self.source
                                        .aggregates
                                        .terminal_storage(&self.source.types, target)
                                })
                                .and_then(|tail| match self.source.types.get(tail) {
                                    Shape::Slice(element) => Some(element),
                                    Shape::Primitive(Primitive::Str) => {
                                        Some(Primitive::Integer(IntType::U8).ty())
                                    }
                                    _ => None,
                                });
                            let element = match data.reference(referent)? {
                                Reference::Owned {
                                    value: Value::Text(_),
                                    ..
                                } => Primitive::Integer(IntType::U8).ty(),
                                Reference::Located(_, backing)
                                | Reference::Owned {
                                    ty: Some(backing), ..
                                } => match self.source.types.get(backing) {
                                    Shape::Array(element, _) | Shape::Slice(element) => element,
                                    Shape::Primitive(Primitive::Str) => {
                                        Primitive::Integer(IntType::U8).ty()
                                    }
                                    _ => pointer_element.unwrap_or(backing),
                                },
                                Reference::Owned { ty: None, .. } => {
                                    pointer_element.ok_or(Missing("subslice array storage"))?
                                }
                            };
                            let stride = if element == Primitive::Integer(IntType::U8).ty() {
                                1
                            } else {
                                self.layouts
                                    .get(element)
                                    .ok_or(Missing("constant layout"))?
                                    .size
                            };
                            first * stride
                        };
                        plan.address(offset, align, target.offset(displacement));
                    }
                }
                if size == 16
                    && let Some((_, bounds)) = self
                        .source
                        .pointer_target(ty)
                        .and_then(|ty| self.source.object_tail(ty))
                {
                    let table = self.reserve_vtable(
                        TypeId::new(
                            usize::try_from(pointer.metadata)
                                .map_err(|_| Missing("representable vtable type"))?,
                        ),
                        bounds,
                        true,
                    )?;
                    plan.relocate(offset + 8, align, Relocation::Vtable(table));
                } else if size == 16 && self.wide_pointer(ty) {
                    plan.scalar(offset + 8, align, Ty::I64, pointer.metadata.into());
                }
            }
            Value::Variant(variant) => self.emit_tag(plan, offset, align, ty, variant)?,
            Value::Product(product) => {
                let (variant, sequence) = self
                    .source
                    .data
                    .as_ref()
                    .ok_or(Missing("constant storage"))?
                    .product(product);
                if let Some(variant) = variant {
                    self.emit_tag(plan, offset, align, ty, variant)?;
                }
                self.emit_fields(plan, offset, align, ty, variant, &sequence)?;
            }
            Value::Image(id) => self.emit_image(plan, offset, align, id)?,
            Value::Text(id) => {
                let bytes = self
                    .source
                    .data
                    .as_ref()
                    .ok_or(Missing("constant storage"))?
                    .bytes(id);
                debug_assert_eq!(
                    self.source.types.byte_array_length(ty),
                    Some(bytes.len() as u64)
                );
                plan.parts.push(DataPart {
                    offset,
                    kind: DataKind::Bytes(bytes.into(), align),
                });
            }
            Value::Unfilled => return Err(Missing("typed initializer").into()),
        }
        Ok(())
    }

    fn emit_image(&mut self, plan: &mut DataBuilder, base: u64, align: u32, id: u32) -> Result<()> {
        let image = self
            .source
            .data
            .as_ref()
            .ok_or(Missing("constant storage"))?
            .image(id);
        let mut first = 0;
        for (offset, width, ty, value) in image.relocations() {
            plan.image_bytes(base, align, image, first..offset);
            let available = align.min(1 << offset.trailing_zeros().min(31));
            self.emit_data_width(
                plan,
                base + offset as u64,
                available,
                TypedValue { ty, value },
                width as u64,
            )?;
            first = offset + width;
        }
        plan.image_bytes(base, align, image, first..image.len());
        Ok(())
    }

    fn emit_tag(
        &self,
        plan: &mut DataBuilder,
        offset: u64,
        align: u32,
        ty: TypeId,
        variant: u32,
    ) -> Result<()> {
        let ty = self
            .source
            .types
            .storage_base(self.source.types.revealed(ty).unwrap_or(ty));
        if let Some(niche) = self.layouts.nullable.get(&ty) {
            let native = self.carrier_type(niche.carrier.base);
            let owner = self.source.aggregates.variants[variant as usize].owner;
            let first = self.source.aggregates.nominals[owner as usize]
                .variants
                .start;
            if let Some(bits) = niche.encoded(first, variant, native.width())
                && bits != 0
            {
                let tag = niche.carrier.offset;
                plan.scalar(
                    offset + tag,
                    align.min(1 << tag.trailing_zeros().min(31)),
                    data_type(native),
                    bits,
                );
            }
        } else if let Some(tag) = self.layouts.get(ty).ok_or(Missing("constant layout"))?.tag {
            let native = primitive(Primitive::Integer(tag))
                .ok_or(Missing("integer tag type"))?
                .0;
            plan.scalar(
                offset,
                align,
                data_type(native),
                self.tag_bits(tag, variant),
            );
        }
        Ok(())
    }

    fn emit_fields(
        &self,
        plan: &mut DataBuilder,
        offset: u64,
        align: u32,
        ty: TypeId,
        variant: Option<u32>,
        sequence: &Sequence<'_>,
    ) -> Result<()> {
        let ty = self
            .source
            .types
            .storage_base(self.source.types.revealed(ty).unwrap_or(ty));
        let ty = match self.source.types.get(ty) {
            Shape::Closure(_, _, _, env) => env,
            _ => ty,
        };
        if let Sequence::Union(field, value) = *sequence {
            let child = self.source.aggregates.field_type(ty, field);
            plan.tasks
                .push(Task::Value(offset, align, TypedValue { ty: child, value }));
            return Ok(());
        }
        let Sequence::Fields(fields) = *sequence else {
            let Sequence::Repeat(value, length) = *sequence else {
                unreachable!()
            };
            let Shape::Array(element, _) = self.source.types.get(ty) else {
                unreachable!()
            };
            let layout = self
                .layouts
                .get(element)
                .ok_or(Missing("constant layout"))?;
            if length != 0 && layout.size != 0 {
                plan.tasks.push(Task::Repeat {
                    offset,
                    stride: layout.size,
                    length,
                    first_part: plan.parts.len(),
                    before_element: plan.steps,
                });
                plan.tasks.push(Task::Value(
                    0,
                    align.min(layout.align()),
                    TypedValue { ty: element, value },
                ));
            }
            return Ok(());
        };
        for (index, &value) in fields.iter().enumerate().rev() {
            let (child, displacement) = match self.source.types.get(ty) {
                Shape::Tuple(list) => (
                    self.source.types.lists.get(list)[index],
                    self.layouts.tuple_offset(ty, output_index(index)?),
                ),
                Shape::Array(element, _) => (
                    element,
                    self.layouts
                        .get(element)
                        .ok_or(Missing("constant layout"))?
                        .size
                        * index as u64,
                ),
                Shape::Aggregate(..) => {
                    let field = self.source.aggregates.variants
                        [variant.ok_or(Missing("aggregate variant"))? as usize]
                        .fields
                        .start
                        .checked_add(output_index(index)?)
                        .ok_or(Missing("representable field index"))?;
                    (
                        self.source.aggregates.field_type(ty, field),
                        self.layouts.field_offset(ty, field),
                    )
                }
                _ => unreachable!(),
            };
            let available = align.min(1 << displacement.trailing_zeros().min(31));
            plan.tasks.push(Task::Value(
                offset + displacement,
                available,
                TypedValue { ty: child, value },
            ));
        }
        Ok(())
    }

    fn reference_target(&mut self, id: u32) -> Result<(DataAddress, Option<u64>)> {
        let data = self
            .source
            .data
            .as_ref()
            .ok_or(Missing("constant storage"))?;
        let (target, ty) = match data.reference(id)? {
            Reference::Located(path, ty) => {
                let (root, offset) = self.location_offset(path)?;
                let target = match root {
                    LocationRoot::Static(index) => {
                        let def = data.initializer_definition(index as usize);
                        DataAddress::global(self.static_address(def)?)
                    }
                    LocationRoot::ImportedStatic(def) => {
                        DataAddress::global(self.static_address(def)?)
                    }
                    LocationRoot::Local(_) => unreachable!("constant local escaped evaluation"),
                    LocationRoot::Referent(root) => self.reference_target(root)?.0,
                };
                (target.offset(offset), ty)
            }
            Reference::Owned {
                value: Value::Text(text),
                ..
            } => {
                let bytes = data.bytes(text);
                let index = self.text_storage(bytes)?;
                return Ok((DataAddress::Global(index, 0), Some(bytes.len() as u64)));
            }
            Reference::Owned { ty, value } => {
                let ty = ty.ok_or(Missing("constant referent type"))?;
                // An anonymous [] has no bytes. Its alignment is a nonnull
                // dangling address. Decide at the root so empty views into a
                // real allocation still carry its address and displacement.
                if self.program.hosted()
                    && matches!(value, Value::Product(_))
                    && matches!(self.source.types.get(ty), Shape::Array(_, [0, 0]))
                    && data.heap_alignment(id).is_none()
                {
                    let layout = self.layouts.get(ty).ok_or(Missing("constant layout"))?;
                    return Ok((DataAddress::Absolute(layout.align().into()), Some(0)));
                }
                let address = self.data_address(Owner::Referent(id), TypedValue { ty, value })?;
                (DataAddress::global(address), ty)
            }
        };
        let length = self
            .source
            .aggregates
            .tail_array_length(&self.source.types, ty);
        Ok((target, length))
    }

    fn byte_array(&self, ty: TypeId) -> bool {
        matches!(self.source.types.get(ty), Shape::Array(element, length)
            if element == Primitive::Integer(IntType::U8).ty() && array_length(length) >= super::text::WORD_DATA_MIN)
    }

    fn location_offset(&mut self, mut path: NonZeroU32) -> Result<(LocationRoot, u64)> {
        let data = self
            .source
            .data
            .as_ref()
            .ok_or(Missing("constant storage"))?;
        let (def, mut offset) = loop {
            if let Some(&cached) = self.data.paths.get(&path) {
                break cached;
            }
            let (def, projection) = data.location(path);
            let Some((parent, projection)) = projection else {
                break (def, 0);
            };
            self.data.path_work.push((path, projection));
            path = parent;
        };
        while let Some((path, projection)) = self.data.path_work.pop() {
            offset = offset.wrapping_add(match projection {
                StorageProjection::Field(owner, AggregateOp::Field(field)) => {
                    self.layouts.field_offset(owner, field)
                }
                StorageProjection::Field(owner, AggregateOp::TupleField(field)) => {
                    self.layouts.tuple_offset(owner, field)
                }
                StorageProjection::Index(owner, index) => {
                    let Shape::Array(element, _) = self.source.types.get(owner) else {
                        unreachable!()
                    };
                    self.layouts
                        .get(element)
                        .ok_or(Missing("constant layout"))?
                        .size
                        * index
                }
                StorageProjection::ByteOffset(_, offset) => offset,
                StorageProjection::Field(..) => unreachable!(),
            });
            self.data.paths.insert(path, (def, offset));
        }
        Ok((def, offset))
    }

    pub(super) fn initialize_fixups(&self, build: &mut Builder) -> LowerResult<()> {
        let mut walk = DataWalk::default();
        for (index, object) in self.program.constants.iter().enumerate() {
            if !object.needs_fixup {
                continue;
            }
            let ConstantData::Parts(parts) = &object.data else {
                unreachable!()
            };
            walk.start(parts.clone());
            while let Some((offset, kind)) = walk.next(&self.program.data_parts) {
                let DataKind::Address(relocation, true) = *kind else {
                    continue;
                };
                let value = match relocation {
                    Relocation::Rust(def) => build.addr(def),
                    Relocation::Vtable(index) => build.vtable_address(index),
                    Relocation::Global(index, offset) => {
                        let address = global_offset(build, index, offset);
                        build.memory_address(address)
                    }
                };
                let target = global_offset(build, output_index(index)?, offset);
                build.store_memory(Ty::Ptr, value, target);
            }
        }
        Ok(())
    }
}

impl DataBuilder {
    fn charge(&mut self, steps: u64) -> Result<()> {
        const LIMIT: u64 = 67_108_864;
        if steps > LIMIT - self.steps {
            return Err(Error::new(
                FileId::new(0),
                0,
                "persistent data work exceeds its whole-graph runaway limit",
            )
            .into());
        }
        self.steps += steps;
        Ok(())
    }

    fn byte_array(&mut self, sequence: &Sequence<'_>) -> Result<ConstantData> {
        match sequence {
            Sequence::Fields(fields) => {
                self.charge(fields.len() as u64)?;
                let bytes = fields
                    .iter()
                    .map(|value| u8::try_from(value.bits()))
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                Ok(ConstantData::Bytes(bytes.into_boxed_slice()))
            }
            Sequence::Repeat(value, length) => {
                let byte = u8::try_from(value.bits())?;
                if byte != 0 {
                    self.charge(*length)?;
                }
                Ok(ConstantData::RepeatedByte(byte))
            }
            Sequence::Union(..) => Err(Missing("array elements").into()),
        }
    }

    fn image_bytes(
        &mut self,
        base: u64,
        align: u32,
        image: &crate::names::types::constants::image::Image,
        range: Range<usize>,
    ) {
        if !range.is_empty() {
            let offset = range.start as u64;
            let width = align.min(1 << offset.trailing_zeros().min(31));
            self.parts.push(DataPart {
                offset: base + offset,
                kind: DataKind::Bytes(image.materialize_bytes(range), width),
            });
        }
    }

    fn scalar(&mut self, offset: u64, align: u32, ty: Ty, bits: u128) {
        if bits == 0 {
            return;
        }
        let bytes = bits.to_le_bytes();
        let width = ty.width() / 8;
        if align >= width {
            self.parts.push(DataPart {
                offset,
                kind: DataKind::Scalar(ty, bytes),
            });
        } else {
            for (index, &byte) in bytes[..width as usize].iter().enumerate() {
                if byte != 0 {
                    self.parts.push(DataPart {
                        offset: offset + index as u64,
                        kind: DataKind::Scalar(Ty::U8, u128::from(byte).to_le_bytes()),
                    });
                }
            }
        }
    }

    fn address(&mut self, offset: u64, align: u32, target: DataAddress) {
        match target {
            DataAddress::Global(index, addend) => {
                self.relocate(offset, align, Relocation::Global(index, addend));
            }
            DataAddress::Absolute(bits) => self.scalar(offset, align, Ty::I64, bits.into()),
        }
    }

    fn relocate(&mut self, offset: u64, align: u32, address: Relocation) {
        let fixup = align < 8;
        self.needs_fixup |= fixup;
        self.parts.push(DataPart {
            offset,
            kind: DataKind::Address(address, fixup),
        });
    }
}

fn append_parts(
    parts: &mut Vec<DataPart>,
    values: impl Iterator<Item = DataPart>,
) -> LowerResult<Range<u32>> {
    let first = output_index(parts.len())?;
    parts.extend(values);
    // The writer emits each run in address order, even when field IDs
    // follow declaration order. Keep already ordered runs on the fast path.
    let run = &mut parts[first as usize..];
    if run.windows(2).any(|pair| pair[0].offset > pair[1].offset) {
        run.sort_unstable_by_key(|part| part.offset);
    }
    Ok(first..output_index(parts.len())?)
}

fn global_offset(build: &mut Builder, index: u32, offset: u64) -> Memory {
    if offset == 0 {
        Memory::Global(index)
    } else {
        let base = build.global_address(index);
        let offset = build.int(offset.into());
        Memory::Pointer(build.byte_index(base, offset))
    }
}

fn data_type(ty: Ty) -> Ty {
    match ty {
        Ty::I1 | Ty::I8 | Ty::U8 => Ty::U8,
        Ty::I16 | Ty::U16 | Ty::F16 => Ty::U16,
        Ty::I32 | Ty::U32 | Ty::F32 => Ty::U32,
        Ty::I64 | Ty::F64 => Ty::I64,
        Ty::I128 | Ty::F128 => Ty::I128,
        _ => unreachable!("constant scalar has a data width"),
    }
}
