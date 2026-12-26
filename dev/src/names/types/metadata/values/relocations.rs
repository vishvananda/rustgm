use super::{
    AggregateOp, ConstantPointer, DeclarationReader, DefId, NativeValues, PointerAddress,
    Primitive, Range32, Reference, Shape, TypeEncoder, TypeId, TypedCrate, Types, Value,
    ValueGraph, WireResult, Writer, constants, portable_reference, portable_relocated_pointer,
    store, str_reference,
};
use crate::names::metadata::wire_index;
use constants::{LocationRoot, ProductStorage, StorageProjection};
use std::num::NonZeroU32;

#[derive(Clone, Copy)]
enum Step {
    Field(u32),
    Tuple(u32),
    Element(u64),
    ByteOffset(TypeId, u64),
}

#[derive(Clone, Copy)]
pub(super) enum Root {
    Static(DefId),
    Owned(u32),
}

#[derive(Clone, Copy)]
struct Path {
    root: Root,
    steps: Range32,
}

#[derive(Default)]
pub(super) struct Relocations {
    paths: Vec<Path>,
    steps: Vec<Step>,
}

impl Relocations {
    pub(super) fn byte_offset_types(&self) -> impl Iterator<Item = TypeId> + '_ {
        self.steps.iter().filter_map(|step| match *step {
            Step::ByteOffset(ty, _) => Some(ty),
            _ => None,
        })
    }
}

impl ValueGraph {
    pub(super) fn record_referent(
        &mut self,
        typed: &TypedCrate,
        referent: u32,
        owned: Option<u32>,
    ) -> WireResult<u32> {
        let (path, target) = match typed
            .data
            .as_ref()
            .ok_or("missing constant data")?
            .reference(referent)
            .map_err(|missing| missing.0)?
        {
            Reference::Located(path, ty) => (Some(path), Some(ty)),
            Reference::Owned { .. } if owned.is_some() => (None, None),
            Reference::Owned { .. } => return Err("constant pointer has no metadata backing"),
        };
        self.record_path(typed, path, target, owned)
    }

    fn record_path(
        &mut self,
        typed: &TypedCrate,
        mut path: Option<NonZeroU32>,
        mut target: Option<TypeId>,
        owned_root: Option<u32>,
    ) -> WireResult<u32> {
        let data = typed.data.as_ref().ok_or("missing constant data")?;
        let relocations = self.relocations.get_or_insert_with(Box::default);
        let first = relocations.steps.len();
        let root = loop {
            let Some(location) = path else {
                break Root::Owned(owned_root.ok_or("missing owned relocation target")?);
            };
            let (root, edge) = data.location(location);
            let Some((parent, projection)) = edge else {
                break match root {
                    LocationRoot::Static(index) => {
                        Root::Static(data.initializer_definition(index as usize))
                    }
                    LocationRoot::ImportedStatic(def) => Root::Static(def),
                    LocationRoot::Referent(_) => {
                        Root::Owned(owned_root.ok_or("missing owned relocation target")?)
                    }
                    LocationRoot::Local(_) => {
                        return Err("constant relocation has no metadata backing");
                    }
                };
            };
            let (step, parent_ty) = match projection {
                StorageProjection::Field(owner, AggregateOp::Field(field)) => {
                    let Shape::Aggregate(_, nominal, ..) = typed.types.get(owner) else {
                        return Err("constant relocation field has no nominal owner");
                    };
                    let base = typed.aggregates.variants(nominal)[0].fields.start;
                    (Step::Field(field - base), owner)
                }
                StorageProjection::Field(owner, AggregateOp::TupleField(field)) => {
                    (Step::Tuple(field), owner)
                }
                StorageProjection::Index(owner, index) => (Step::Element(index), owner),
                StorageProjection::ByteOffset(owner, bytes) => (
                    Step::ByteOffset(target.ok_or("missing relocation type")?, bytes),
                    owner,
                ),
                StorageProjection::Field(..) => {
                    return Err("invalid constant relocation projection");
                }
            };
            relocations.steps.push(step);
            path = Some(parent);
            target = Some(parent_ty);
        };
        relocations.steps[first..].reverse();
        relocations.complete(root, first)
    }

    pub(super) fn read_path(
        &mut self,
        input: &mut DeclarationReader<'_, '_>,
        typed: &mut TypedCrate,
        root: Root,
    ) -> WireResult<u32> {
        let relocations = self.relocations.get_or_insert_with(Box::default);
        let first = relocations.steps.len();
        for _ in 0..input.row.count(5)? {
            let step = match input.row.byte()? {
                0 => Step::Field(input.row.word()?),
                1 => Step::Tuple(input.row.word()?),
                2 => Step::Element(input.row.wide()?),
                3 => Step::ByteOffset(input.ty(typed)?, input.row.wide()?),
                _ => return Err("invalid metadata relocation projection"),
            };
            relocations.steps.push(step);
        }
        relocations.complete(root, first)
    }
}

impl Relocations {
    pub(super) fn is_owned(&self, index: u32) -> bool {
        matches!(self.paths[index as usize].root, Root::Owned(_))
    }

    fn complete(&mut self, root: Root, first: usize) -> WireResult<u32> {
        let ordinal = wire_index(self.paths.len())?;
        self.paths.push(Path {
            root,
            steps: Range32 {
                first: wire_index(first)?,
                end: wire_index(self.steps.len())?,
            },
        });
        Ok(ordinal)
    }

    pub(super) fn storage(&self) -> usize {
        std::mem::size_of::<Self>()
            + std::mem::size_of_val(self.paths.as_slice())
            + std::mem::size_of_val(self.steps.as_slice())
    }

    pub(super) fn write(
        &self,
        index: u32,
        out: &mut Writer,
        native: Option<&mut NativeValues<'_>>,
        (types, encoder): (&Types, &mut TypeEncoder),
    ) -> WireResult<()> {
        let path = self.paths[index as usize];
        match path.root {
            Root::Static(def) => {
                write_target(out, native.ok_or("missing static relocation context")?, def);
            }
            Root::Owned(index) => out.word(index),
        }
        out.word(path.steps.end - path.steps.first);
        for &step in &self.steps[path.steps.first as usize..path.steps.end as usize] {
            match step {
                Step::Field(field) => {
                    out.byte(0);
                    out.word(field);
                }
                Step::Tuple(field) => {
                    out.byte(1);
                    out.word(field);
                }
                Step::Element(index) => {
                    out.byte(2);
                    out.wide(index);
                }
                Step::ByteOffset(ty, bytes) => {
                    out.byte(3);
                    out.word(encoder.index(types, ty));
                    out.wide(bytes);
                }
            }
        }
        Ok(())
    }

    fn allocation(
        &self,
        typed: &TypedCrate,
        graph: &ValueGraph,
        values: &[Value],
        index: u32,
        projections: &mut Vec<StorageProjection>,
    ) -> WireResult<(LocationRoot, TypeId)> {
        projections.clear();
        let path = self.paths[index as usize];
        let (root, mut ty) = match path.root {
            Root::Static(def) => (
                LocationRoot::ImportedStatic(def),
                typed.definitions[def.index()]
                    .ok_or("metadata relocation has no static storage")?,
            ),
            Root::Owned(index) => {
                let Value::Reference(id) = values[index as usize] else {
                    return Err("metadata relocation has no owned backing");
                };
                (LocationRoot::Referent(id), graph.backing_type(index)?)
            }
        };
        for &step in &self.steps[path.steps.first as usize..path.steps.end as usize] {
            let (field_type, projection) = match (step, typed.types.get(ty)) {
                (Step::Field(ordinal), Shape::Aggregate(_, nominal, ..)) => {
                    let variants = typed.aggregates.variants(nominal);
                    let (Some(first), Some(last)) = (variants.first(), variants.last()) else {
                        return Err("invalid metadata relocation field owner");
                    };
                    let field = first
                        .fields
                        .start
                        .checked_add(ordinal)
                        .filter(|&field| field < last.fields.end)
                        .ok_or("metadata relocation field index out of bounds")?;
                    (
                        typed.aggregates.field_type(ty, field),
                        StorageProjection::Field(ty, AggregateOp::Field(field)),
                    )
                }
                (Step::Tuple(field), Shape::Tuple(fields)) => {
                    let element = *typed
                        .types
                        .lists
                        .get(fields)
                        .get(field as usize)
                        .ok_or("metadata relocation tuple index out of bounds")?;
                    (
                        element,
                        StorageProjection::Field(ty, AggregateOp::TupleField(field)),
                    )
                }
                (Step::Element(index), Shape::Array(element, length))
                    if index < store::array_length(length) =>
                {
                    (element, StorageProjection::Index(ty, index))
                }
                (Step::ByteOffset(target, bytes), _)
                    if (typed.types.sized(ty) || ty == Primitive::Str.ty())
                        && typed.types.sized(target) =>
                {
                    (target, StorageProjection::ByteOffset(ty, bytes))
                }
                _ => return Err("invalid metadata relocation projection owner or index"),
            };
            projections.push(projection);
            ty = field_type;
        }
        Ok((root, ty))
    }

    pub(super) fn materialize(
        &self,
        typed: &TypedCrate,
        storage: &mut ProductStorage,
        (graph, values): (&ValueGraph, &[Value]),
        (index, ty): (u32, TypeId),
        pointer: Option<(Option<u64>, u64)>,
        projections: &mut Vec<StorageProjection>,
    ) -> WireResult<Value> {
        let (root, backing) = self.allocation(typed, graph, values, index, projections)?;
        let make_reference = |storage: &mut ProductStorage| match root {
            LocationRoot::Referent(id) if projections.is_empty() => Value::Reference(id),
            _ => storage.projected_reference(root, backing, projections.iter().copied()),
        };
        let Some((first, metadata)) = pointer else {
            if !portable_reference(typed, ty, backing)
                && !self
                    .owned_child(graph, index)
                    .is_some_and(|child| graph.valid_str_view(&typed.types, ty, child))
            {
                return Err("metadata relocation disagrees with its reference type");
            }
            return Ok(make_reference(storage));
        };
        if let Some(first) = first {
            self.check_subslice(
                typed,
                graph,
                (index, projections.last().copied()),
                (ty, backing),
                (first, metadata),
            )?;
        } else if !portable_relocated_pointer(typed, ty, metadata)
            || str_reference(&typed.types, ty)
                && !self.valid_str_subslice(graph, &typed.types, index, 0, metadata)
        {
            return Err("invalid metadata relocated pointer type");
        }
        let Value::Reference(referent) = make_reference(storage) else {
            unreachable!()
        };
        let address = match first {
            Some(first) => PointerAddress::Subslice { referent, first },
            None => PointerAddress::Referent(referent),
        };
        Ok(storage.pointer(ConstantPointer { address, metadata }))
    }

    fn check_subslice(
        &self,
        typed: &TypedCrate,
        graph: &ValueGraph,
        (index, last_projection): (u32, Option<StorageProjection>),
        (ty, backing): (TypeId, TypeId),
        (first, metadata): (u64, u64),
    ) -> WireResult<()> {
        let base = typed.types.storage_base(ty);
        let (Shape::Reference(false, _, target) | Shape::Pointer(_, target)) =
            typed.types.get(base)
        else {
            return Err("metadata subslice has no pointer type");
        };
        if matches!(typed.types.get(base), Shape::Pointer(..)) && typed.types.thin_pointee(target) {
            if metadata != 0
                || !self.valid_subslice_start(
                    typed,
                    graph,
                    (index, last_projection),
                    backing,
                    first,
                )
            {
                return Err("metadata subslice spans invalid storage");
            }
            return Ok(());
        }
        if let Shape::Array(wanted, target_len) = typed.types.get(target) {
            let Shape::Array(element, length) = typed.types.get(backing) else {
                return Err("metadata subslice requires array backing");
            };
            let matches_element = typed.types.same_constant_storage(element, wanted)
                || typed.types.is_byte(element) && typed.types.is_byte(wanted);
            if !matches_element
                || metadata != store::array_length(target_len)
                || store::array_length(length)
                    .checked_sub(first)
                    .is_none_or(|remaining| metadata > remaining)
            {
                return Err("metadata subslice spans invalid storage");
            }
            return Ok(());
        }
        if str_reference(&typed.types, base) {
            if !self.valid_str_subslice(graph, &typed.types, index, first, metadata) {
                return Err("metadata subslice spans invalid storage");
            }
            return Ok(());
        }
        let Some(Shape::Slice(_) | Shape::Primitive(Primitive::Str)) =
            typed.aggregates.storage_tail(&typed.types, target)
        else {
            return Err("metadata subslice spans invalid storage");
        };
        if !self.valid_subslice_start(typed, graph, (index, last_projection), backing, first) {
            return Err("metadata subslice spans invalid storage");
        }
        Ok(())
    }

    fn valid_subslice_start(
        &self,
        typed: &TypedCrate,
        graph: &ValueGraph,
        (index, last_projection): (u32, Option<StorageProjection>),
        backing: TypeId,
        first: u64,
    ) -> bool {
        if first == 0 {
            return true;
        }
        if let Shape::Array(_, length) = typed.types.get(backing) {
            return first <= store::array_length(length);
        }
        let byte_stride = typed.types.is_byte(backing)
            || backing == Primitive::Str.ty()
            || typed.types.byte_array_length(backing).is_some();
        if byte_stride
            && let Some((root, offset)) = self.owned_byte_offset(graph, &typed.types, index)
        {
            let limit = graph
                .allocation_text(root)
                .map(|bytes| bytes.len() as u64)
                .or_else(|| {
                    graph
                        .backing_type(root)
                        .ok()
                        .and_then(|ty| typed.types.byte_array_length(ty))
                });
            if let Some(limit) = limit {
                return offset
                    .checked_add(first)
                    .is_some_and(|start| start <= limit);
            }
        }
        match last_projection {
            Some(StorageProjection::Index(owner, elem)) => {
                let Shape::Array(_, length) = typed.types.get(owner) else {
                    return false;
                };
                elem.checked_add(first)
                    .is_some_and(|end| end <= store::array_length(length))
            }
            Some(StorageProjection::ByteOffset(owner, bytes)) => {
                typed.types.is_byte(backing)
                    && typed.types.byte_array_length(owner).is_some_and(|length| {
                        bytes.checked_add(first).is_some_and(|end| end <= length)
                    })
            }
            _ => false,
        }
    }

    fn owned_child(&self, graph: &ValueGraph, index: u32) -> Option<u32> {
        let path = self.paths[index as usize];
        let Root::Owned(index) = path.root else {
            return None;
        };
        if path.steps.first != path.steps.end {
            return None;
        }
        graph.allocation_child(index)
    }

    fn owned_byte_offset(
        &self,
        graph: &ValueGraph,
        types: &Types,
        index: u32,
    ) -> Option<(u32, u64)> {
        let path = self.paths[index as usize];
        let Root::Owned(root) = path.root else {
            return None;
        };
        let mut ty = graph.backing_type(root).ok()?;
        let mut offset = 0u64;
        for &step in &self.steps[path.steps.first as usize..path.steps.end as usize] {
            match step {
                Step::Element(elem) => {
                    let length = types.byte_array_length(ty)?;
                    if elem >= length {
                        return None;
                    }
                    offset = offset.checked_add(elem)?;
                    ty = Primitive::Integer(crate::literal::number::IntType::U8).ty();
                }
                Step::ByteOffset(target, bytes) => {
                    if !types.is_byte(target) && types.byte_array_length(target).is_none() {
                        return None;
                    }
                    offset = offset.checked_add(bytes)?;
                    ty = target;
                }
                Step::Field(_) | Step::Tuple(_) => return None,
            }
        }
        Some((root, offset))
    }

    pub(super) fn valid_str_subslice(
        &self,
        graph: &ValueGraph,
        types: &Types,
        index: u32,
        first: u64,
        length: u64,
    ) -> bool {
        let Some((root, offset)) = self.owned_byte_offset(graph, types, index) else {
            return false;
        };
        let Some(start) = offset.checked_add(first) else {
            return false;
        };
        if let Some(bytes) = graph.allocation_text(root) {
            let Some(end) = start.checked_add(length) else {
                return false;
            };
            let (Ok(start), Ok(end)) = (usize::try_from(start), usize::try_from(end)) else {
                return false;
            };
            return bytes
                .get(start..end)
                .is_some_and(|s| std::str::from_utf8(s).is_ok());
        }
        graph
            .allocation_child(root)
            .is_some_and(|child| graph.valid_utf8_view(types, child, Some((start, length))))
    }
}

pub(super) fn write_target(
    out: &mut Writer,
    (graph, exports, native, _): &mut NativeValues<'_>,
    def: DefId,
) {
    let item = exports.reference(graph, def);
    if item.krate == 0 {
        native.push(def);
    }
    item.write(out);
}
