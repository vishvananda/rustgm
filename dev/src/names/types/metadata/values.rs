use super::{
    AggregateOp, DeclarationReader, DefId, Exports, Graph, HashMap, Kind, Reader, Shape,
    TypeEncoder, TypeId, TypedCrate, Types, WireResult, Writer, constants, is_scalar_value, store,
};
use crate::names::metadata::wire_index;
use crate::on_demand::OnDemand;
use constants::{ConstantPointer, PointerAddress, Reference, Sequence, TypedValue, Value};
use store::Primitive;

mod heap;
mod relocations;
use heap::HeapImage;
use relocations::{Relocations, Root};

#[derive(Clone, Copy)]
enum ValueNode {
    Scalar([u8; 16]),
    Variant(u32),
    Fields {
        variant: Option<u32>,
        first: u32,
        end: u32,
    },
    Repeat {
        child: u32,
        length: u64,
    },
    Union {
        variant: u32,
        field: u32,
        child: u32,
    },
    Reference(u32),
    Text(Range32),
    ByteArray(Range32),
    Absolute(ConstantPointer),
    TypeIdentity {
        reflected: TypeId,
        bits: u64,
    },
    Vtable {
        concrete: TypeId,
        object: TypeId,
    },
    RelocatedReference(u32),
    RelocatedPointer(u32, u64),
    RelocatedSubslice(u32, u64, u64),
    Function(DefId),
    Allocation(u32),
    AllocationText(Range32),
    Callable(TypeId),
    Heap(u32),
}

impl ValueNode {
    fn is_allocation(self) -> bool {
        matches!(
            self,
            Self::Allocation(_) | Self::AllocationText(_) | Self::Heap(_)
        )
    }
}

#[derive(Clone, Copy)]
enum PendingValue {
    Value(TypedValue),
    Allocation(u32),
    HeapRelocations(u32, u32),
}

#[derive(Clone, Copy)]
struct Range32 {
    first: u32,
    end: u32,
}

pub(in crate::names::types) struct ValueGraph {
    pub(in crate::names::types) ty: TypeId,
    has_template_callables: bool,
    nodes: Vec<(TypeId, ValueNode)>,
    fields: Vec<u32>,
    text: Vec<u8>,
    relocations: Option<Box<Relocations>>,
    heap: OnDemand<Vec<HeapImage>>,
}

#[derive(Default)]
pub(super) struct NamedValues {
    rows: HashMap<DefId, Range32>,
    bytes: Writer,
    pub(super) callable_closures: Vec<DefId>,
}

impl NamedValues {
    pub(super) fn get(&self, def: DefId) -> Option<&[u8]> {
        let range = self.rows.get(&def)?;
        Some(&self.bytes.0[range.first as usize..range.end as usize])
    }
}

pub(super) type NativeValues<'a> = (
    &'a Graph,
    &'a mut Exports,
    &'a mut Vec<DefId>,
    &'a mut Vec<DefId>,
);

impl TypedCrate {
    pub(super) fn plan_named_value(
        &self,
        graph: &Graph,
        def: DefId,
        types: &mut TypeEncoder,
        (exports, native, values): (&mut Exports, &mut Vec<DefId>, &mut NamedValues),
    ) -> WireResult<()> {
        let kind = graph.def(def).kind;
        if !matches!(kind, Kind::Const | Kind::Static)
            || kind == Kind::Static
                && (graph.mutable_static(def) || self.imported_statics.contains_key(&def))
            || kind == Kind::Const && self.traits.constant_owner(def).is_some()
        {
            return Ok(());
        }
        let ty = self.definitions[def.index()].ok_or("export has no checked type")?;
        if is_scalar_value(&self.types, ty) || kind == Kind::Const && ty == store::UNIT {
            return Ok(());
        }
        let data = self
            .data
            .as_ref()
            .ok_or("export has no evaluated constant")?
            .named(def)
            .map_err(|missing| missing.0)?;
        let first = wire_index(values.bytes.0.len())?;
        match self.write_value_graph(
            data.value,
            types,
            &mut values.bytes,
            Some((graph, exports, native, &mut values.callable_closures)),
        ) {
            Ok(()) => {
                values.rows.insert(
                    def,
                    Range32 {
                        first,
                        end: wire_index(values.bytes.0.len())?,
                    },
                );
            }
            Err(message) if kind == Kind::Const => return Err(message),
            Err(_) => {}
        }
        Ok(())
    }

    pub(super) fn write_value_graph(
        &self,
        root: TypedValue,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
        native: Option<NativeValues<'_>>,
    ) -> WireResult<()> {
        let mut graph = ValueGraph {
            ty: root.ty,
            has_template_callables: false,
            nodes: Vec::new(),
            fields: Vec::new(),
            text: Vec::new(),
            relocations: None,
            heap: OnDemand::default(),
        };
        let mut ids = HashMap::<(TypeId, Value), u32>::default();
        let mut allocations = HashMap::<u32, u32>::default();
        let data = self.data.as_ref().ok_or("missing constant data")?;
        // Publish children before their parents so a reader can reconstruct
        // shared values with one forward pass. Repeats have one child edge.
        let mut work = vec![(PendingValue::Value(root), false)];
        while let Some((pending, ready)) = work.pop() {
            let value = match pending {
                PendingValue::Value(value) => value,
                PendingValue::HeapRelocations(image, heap) => {
                    graph.heap.get_mut().ok_or("missing allocation graph")?[heap as usize]
                        .record_edges(data.image(image), &ids)?;
                    continue;
                }
                PendingValue::Allocation(id) => {
                    if allocations.contains_key(&id) {
                        continue;
                    }
                    let Reference::Owned { ty, value } =
                        data.reference(id).map_err(|missing| missing.0)?
                    else {
                        return Err("metadata relocation requires typed backing");
                    };
                    let ty = ty
                        .or_else(|| matches!(value, Value::Text(_)).then_some(Primitive::Str.ty()))
                        .ok_or("metadata relocation requires typed backing")?;
                    if let Value::Image(image) = value
                        && let Some(align) = data.heap_alignment(id)
                    {
                        let images = graph.heap.ensure();
                        let heap = wire_index(images.len())?;
                        let payload = data.image(image);
                        allocations.insert(id, wire_index(graph.nodes.len())?);
                        graph.nodes.push((ty, ValueNode::Heap(heap)));
                        images.push(HeapImage::from_image(align, payload));
                        work.push((PendingValue::HeapRelocations(image, heap), false));
                        work.extend(payload.relocations().map(|(_, _, ty, value)| {
                            (PendingValue::Value(TypedValue { ty, value }), false)
                        }));
                        continue;
                    }
                    let node = if let Value::Text(text) = value
                        && ty == Primitive::Str.ty()
                    {
                        ValueNode::AllocationText(graph.add_text(data.bytes(text))?)
                    } else if ready {
                        ValueNode::Allocation(ids[&(ty, value)])
                    } else {
                        work.push((pending, true));
                        work.push((PendingValue::Value(TypedValue { ty, value }), false));
                        continue;
                    };
                    allocations.insert(id, wire_index(graph.nodes.len())?);
                    graph.nodes.push((ty, node));
                    continue;
                }
            };
            if ids.contains_key(&(value.ty, value.value)) {
                continue;
            }
            let backing = match value.value {
                Value::Reference(id) => match data.reference(id).map_err(|missing| missing.0)? {
                    Reference::Located(path, _) => located_backing(data, path),
                    Reference::Owned { .. } => Some(id).filter(|id| allocations.contains_key(id)),
                },
                Value::Pointer(id) => match data.pointer(id).address.referent() {
                    Some(id) => match data.reference(id).map_err(|missing| missing.0)? {
                        Reference::Located(path, _) => located_backing(data, path),
                        Reference::Owned { .. } => Some(id),
                    },
                    None => None,
                },
                _ => None,
            };
            if let Some(id) = backing
                && !allocations.contains_key(&id)
            {
                work.push((pending, ready));
                work.push((PendingValue::Allocation(id), false));
                continue;
            }
            if let Value::Reference(id) = value.value
                && !ready
                && backing.is_none()
                && let Reference::Owned {
                    ty: Some(ty),
                    value: child,
                } = data.reference(id).map_err(|missing| missing.0)?
                && (ty != Primitive::Str.ty() || !matches!(child, Value::Text(_)))
            {
                work.push((pending, true));
                work.push((PendingValue::Value(TypedValue { ty, value: child }), false));
                continue;
            }
            if let Value::Product(id) = value.value
                && !ready
            {
                work.push((pending, true));
                let (variant, sequence) = data.product(id);
                match sequence {
                    Sequence::Fields(fields) => {
                        for (index, &value_) in fields.iter().enumerate().rev() {
                            let ty = self
                                .constant_element_type(value.ty, variant, index)
                                .ok_or("metadata constant has an invalid element type")?;
                            work.push((
                                PendingValue::Value(TypedValue { ty, value: value_ }),
                                false,
                            ));
                        }
                    }
                    Sequence::Repeat(element, length) if length != 0 => {
                        let ty = self
                            .constant_element_type(value.ty, None, 0)
                            .ok_or("metadata constant repeat has no element type")?;
                        work.push((
                            PendingValue::Value(TypedValue { ty, value: element }),
                            false,
                        ));
                    }
                    Sequence::Repeat(..) => {}
                    Sequence::Union(field, value_) => {
                        let ty = self.aggregates.field_type(value.ty, field);
                        work.push((PendingValue::Value(TypedValue { ty, value: value_ }), false));
                    }
                }
                continue;
            }
            let owned = backing.map(|id| allocations[&id]);
            let node = self.encode_value_node(
                value,
                &ids,
                &mut graph,
                native.as_ref().map(|(graph, ..)| *graph),
                owned,
            )?;
            let index = wire_index(graph.nodes.len())?;
            if let Value::Reference(id) = value.value
                && matches!(node, ValueNode::Reference(_) | ValueNode::Text(_))
            {
                allocations.insert(id, index);
            }
            ids.insert((value.ty, value.value), index);
            graph.nodes.push((value.ty, node));
        }
        graph.write(&self.types, encoder, out, native)?;
        Ok(())
    }

    fn encode_value_node(
        &self,
        value: TypedValue,
        ids: &HashMap<(TypeId, Value), u32>,
        graph: &mut ValueGraph,
        native: Option<&Graph>,
        owned: Option<u32>,
    ) -> WireResult<ValueNode> {
        use ValueNode::{
            Absolute, ByteArray, Callable, Fields, Function, Reference, RelocatedPointer,
            RelocatedReference, RelocatedSubslice, Repeat, Scalar, Text, TypeIdentity, Union,
            Variant, Vtable,
        };
        let fields = &mut graph.fields;
        let node = match value.value {
            Value::Scalar(bits) => Scalar(bits),
            Value::Variant(id) => Variant(self.variant_ordinal(id)),
            Value::Reference(id) => {
                let data = self.data.as_ref().ok_or("missing constant data")?;
                match data.reference(id).map_err(|missing| missing.0)? {
                    constants::Reference::Located(path, backing)
                        if (native.is_some() || owned.is_some())
                            && (portable_reference(self, value.ty, backing)
                                || data.location(path).1.is_none()
                                    && owned
                                        .and_then(|row| graph.allocation_child(row))
                                        .is_some_and(|child| {
                                            graph.valid_str_view(&self.types, value.ty, child)
                                        })) =>
                    {
                        RelocatedReference(graph.record_referent(self, id, owned)?)
                    }
                    constants::Reference::Owned { ty, value: child }
                        if owned.is_some()
                            && ty
                                .or_else(|| {
                                    matches!(child, Value::Text(_)).then_some(Primitive::Str.ty())
                                })
                                .is_some_and(|ty| {
                                    portable_reference(self, value.ty, ty)
                                        || owned
                                            .and_then(|row| graph.allocation_child(row))
                                            .is_some_and(|child| {
                                                graph.valid_str_view(&self.types, value.ty, child)
                                            })
                                }) =>
                    {
                        RelocatedReference(graph.record_referent(self, id, owned)?)
                    }
                    constants::Reference::Owned {
                        ty,
                        value: Value::Text(text),
                        ..
                    } if ty.is_none_or(|ty| ty == Primitive::Str.ty())
                        && portable_reference(self, value.ty, Primitive::Str.ty()) =>
                    {
                        Text(graph.add_text(data.bytes(text))?)
                    }
                    constants::Reference::Owned {
                        ty: Some(ty),
                        value: child,
                    } if let Some(&row) = ids.get(&(ty, child))
                        && (portable_reference(self, value.ty, ty)
                            || graph.valid_str_view(&self.types, value.ty, row)) =>
                    {
                        Reference(row)
                    }
                    _ => return Err("constant reference is outside the metadata profile"),
                }
            }
            Value::Pointer(id) => {
                let pointer = self
                    .data
                    .as_ref()
                    .ok_or("missing constant data")?
                    .pointer(id);
                match pointer.address {
                    PointerAddress::Absolute(_)
                        if portable_absolute(self, value.ty)
                            || matches!(
                                self.types.get(self.types.storage_base(value.ty)),
                                Shape::Reference(..)
                            ) =>
                    {
                        Absolute(pointer)
                    }
                    PointerAddress::TypeIdentity { reflected, bits }
                        if pointer.metadata == 0 && identity_pointer(&self.types, value.ty) =>
                    {
                        TypeIdentity { reflected, bits }
                    }
                    PointerAddress::Vtable { concrete, object }
                        if pointer.metadata == 0 && identity_pointer(&self.types, value.ty) =>
                    {
                        Vtable { concrete, object }
                    }
                    PointerAddress::Referent(referent)
                        if (native.is_some() || owned.is_some())
                            && portable_relocated_pointer(self, value.ty, pointer.metadata) =>
                    {
                        let path = graph.record_referent(self, referent, owned)?;
                        graph.check_str_relocation(
                            &self.types,
                            value.ty,
                            path,
                            0,
                            pointer.metadata,
                        )?;
                        RelocatedPointer(path, pointer.metadata)
                    }
                    PointerAddress::Subslice { referent, first }
                        if (native.is_some() || owned.is_some())
                            && portable_subslice(self, value.ty) =>
                    {
                        let path = graph.record_referent(self, referent, owned)?;
                        graph.check_str_relocation(
                            &self.types,
                            value.ty,
                            path,
                            first,
                            pointer.metadata,
                        )?;
                        RelocatedSubslice(path, first, pointer.metadata)
                    }
                    _ => return Err("constant pointer is outside the metadata profile"),
                }
            }
            Value::Function(def)
                if callable_address(&self.types, value.ty)
                    && native.is_some_and(|graph| {
                        graph
                            .definitions
                            .get(def.index())
                            .is_some_and(|def| def.kind == Kind::Function)
                    })
                    && self.templates.get(&def).is_none_or(|frame| {
                        self.imported_symbols.contains_key(&def) && !frame.has_parameters()
                    }) =>
            {
                Function(def)
            }
            // Constructor thunks are generated in the consuming crate from the
            // checked item signature, even when there are no type arguments.
            Value::Constructor(_, def)
                if native.is_some() && callable_address(&self.types, value.ty) =>
            {
                Callable(self.definitions[def.index()].ok_or("constructor has no checked type")?)
            }
            Value::Function(def)
                if callable_address(&self.types, value.ty)
                    && native.is_some_and(|graph| graph.atomic_constructor(def).is_some()) =>
            {
                Callable(
                    self.definitions[def.index()]
                        .ok_or("atomic constructor has no checked type")?,
                )
            }
            Value::Function(def)
                if native.is_some()
                    && callable_address(&self.types, value.ty)
                    && let Some(body) = self.closure_body(def)
                    && let Some(item) =
                        self.facts[body.source.file.index()][body.source.node.index()]
                    && matches!(self.types.get(item), Shape::Closure(_, _, _, store::UNIT)) =>
            {
                Callable(item)
            }
            Value::SpecializedFunction(item)
                if callable_address(&self.types, value.ty)
                    && native.is_some_and(|graph| portable_callable(graph, &self.types, item)) =>
            {
                Callable(item)
            }
            Value::Text(id) => {
                let bytes = self.data.as_ref().ok_or("missing constant data")?.bytes(id);
                if self.types.byte_array_length(value.ty) != Some(bytes.len() as u64) {
                    return Err("constant byte array disagrees with its storage type");
                }
                ByteArray(graph.add_text(bytes)?)
            }
            Value::Product(id) => {
                let (variant, sequence) = self
                    .data
                    .as_ref()
                    .ok_or("missing constant data")?
                    .product(id);
                match sequence {
                    Sequence::Fields(values) => {
                        let first = wire_index(fields.len())?;
                        for (index, &field) in values.iter().enumerate() {
                            let ty = self
                                .constant_element_type(value.ty, variant, index)
                                .ok_or("missing constant element type")?;
                            fields.push(ids[&(ty, field)]);
                        }
                        Fields {
                            variant: variant.map(|variant| self.variant_ordinal(variant)),
                            first,
                            end: wire_index(fields.len())?,
                        }
                    }
                    Sequence::Repeat(_, 0) => Fields {
                        variant: None,
                        first: wire_index(fields.len())?,
                        end: wire_index(fields.len())?,
                    },
                    Sequence::Repeat(element, length) => {
                        let ty = self
                            .constant_element_type(value.ty, None, 0)
                            .ok_or("missing constant element type")?;
                        Repeat {
                            child: ids[&(ty, element)],
                            length,
                        }
                    }
                    Sequence::Union(field, value_) => {
                        let variant = variant.ok_or("missing metadata variant")?;
                        let first = self.aggregates.variants[variant as usize].fields.start;
                        let ty = self.aggregates.field_type(value.ty, field);
                        Union {
                            variant: self.variant_ordinal(variant),
                            field: field - first,
                            child: ids[&(ty, value_)],
                        }
                    }
                }
            }
            _ => return Err("constant storage is outside the metadata profile"),
        };
        Ok(node)
    }

    fn variant_ordinal(&self, variant: u32) -> u32 {
        let owner = self.aggregates.variants[variant as usize].owner;
        variant - self.aggregates.nominals[owner as usize].variants.start
    }
}

impl ValueGraph {
    pub(super) fn product_types(&self) -> impl Iterator<Item = TypeId> + '_ {
        self.nodes.iter().filter_map(|&(ty, node)| {
            matches!(node, ValueNode::Fields { .. } | ValueNode::Union { .. }).then_some(ty)
        })
    }

    pub(in crate::names::types) fn storage_types(&self) -> impl Iterator<Item = TypeId> + '_ {
        self.nodes
            .iter()
            .map(|&(ty, _)| ty)
            .chain(self.nodes.iter().filter_map(|&(_, node)| match node {
                ValueNode::Vtable { concrete, .. } => Some(concrete),
                _ => None,
            }))
            .chain(
                self.relocations
                    .as_deref()
                    .into_iter()
                    .flat_map(Relocations::byte_offset_types),
            )
    }

    pub(in crate::names::types) fn has_template_callables(&self) -> bool {
        self.has_template_callables
    }

    /// The (concrete storage, object) virtual tables of this value's object
    /// references. A client that copies the value emits them beside it.
    pub(in crate::names::types) fn object_tables<'a>(
        &'a self,
        crate_data: &'a TypedCrate,
    ) -> impl Iterator<Item = (TypeId, TypeId)> + 'a {
        let types = &crate_data.types;
        self.nodes.iter().filter_map(move |&(ty, node)| match node {
            ValueNode::Reference(child) => {
                let (Shape::Reference(_, _, target) | Shape::Pointer(_, target)) = types.get(ty)
                else {
                    return None;
                };
                let object = crate_data
                    .aggregates
                    .terminal_storage(types, target)
                    .filter(|&tail| {
                        !types.sized(target) && matches!(types.get(tail), Shape::Object(..))
                    })?;
                let allocation = self.nodes[child as usize].0;
                let concrete = crate_data
                    .aggregates
                    .object_storage_source(types, allocation, target)?;
                Some((concrete, object))
            }
            ValueNode::Vtable { concrete, object } => Some((concrete, object)),
            _ => None,
        })
    }

    pub(in crate::names::types) fn template_callables(&self) -> impl Iterator<Item = TypeId> + '_ {
        self.nodes.iter().filter_map(|&(_, node)| match node {
            ValueNode::Callable(item) => Some(item),
            _ => None,
        })
    }

    fn add_text(&mut self, bytes: &[u8]) -> WireResult<Range32> {
        let first = wire_index(self.text.len())?;
        self.text.extend_from_slice(bytes);
        Ok(Range32 {
            first,
            end: wire_index(self.text.len())?,
        })
    }

    fn backing_type(&self, index: u32) -> WireResult<TypeId> {
        let (ty, node) = self.nodes[index as usize];
        match node {
            ValueNode::Reference(child) => Ok(self.nodes[child as usize].0),
            ValueNode::Text(_) => Ok(Primitive::Str.ty()),
            ValueNode::Allocation(_) | ValueNode::AllocationText(_) | ValueNode::Heap(_) => Ok(ty),
            _ => Err("metadata relocation edge has no backing storage"),
        }
    }

    fn allocation_child(&self, index: u32) -> Option<u32> {
        match self.nodes[index as usize].1 {
            ValueNode::Reference(child) | ValueNode::Allocation(child) => Some(child),
            _ => None,
        }
    }

    fn allocation_text(&self, index: u32) -> Option<&[u8]> {
        match self.nodes[index as usize].1 {
            ValueNode::Text(range) | ValueNode::AllocationText(range) => {
                Some(&self.text[range.first as usize..range.end as usize])
            }
            _ => None,
        }
    }

    fn check_str_relocation(
        &self,
        types: &Types,
        ty: TypeId,
        path: u32,
        first: u64,
        length: u64,
    ) -> WireResult<()> {
        if str_reference(types, ty)
            && !self
                .relocations
                .as_ref()
                .ok_or("missing relocation table")?
                .valid_str_subslice(self, types, path, first, length)
        {
            return Err("constant string subslice requires valid UTF-8 backing");
        }
        Ok(())
    }

    fn valid_str_view(&self, types: &Types, reference: TypeId, child: u32) -> bool {
        str_reference(types, reference) && self.valid_utf8_view(types, child, None)
    }

    fn valid_utf8_view(&self, types: &Types, child: u32, range: Option<(u64, u64)>) -> bool {
        let (backing, node) = self.nodes[child as usize];
        let Some(length) = types.byte_array_length(backing) else {
            return false;
        };
        let (start, size) = range.unwrap_or((0, length));
        let Some(end) = start.checked_add(size).filter(|&end| end <= length) else {
            return false;
        };
        let view = || Some(usize::try_from(start).ok()?..usize::try_from(end).ok()?);
        let byte = |index: u32| match self.nodes[index as usize].1 {
            ValueNode::Scalar(bits) => u8::try_from(u128::from_ne_bytes(bits)).ok(),
            _ => None,
        };
        match node {
            ValueNode::ByteArray(range) => {
                let bytes = &self.text[range.first as usize..range.end as usize];
                view()
                    .and_then(|range| bytes.get(range))
                    .is_some_and(|s| std::str::from_utf8(s).is_ok())
            }
            ValueNode::Repeat { child, length } => {
                end <= length && (size == 0 || byte(child).is_some_and(|byte| byte.is_ascii()))
            }
            ValueNode::Fields {
                variant: None,
                first,
                end,
            } if u64::from(end - first) == length => {
                let mut scalar = [0; 4];
                let mut pending = 0;
                let fields = &self.fields[first as usize..end as usize];
                let Some(selected) = view().and_then(|range| fields.get(range)) else {
                    return false;
                };
                for &child in selected {
                    let Some(byte) = byte(child) else {
                        return false;
                    };
                    if pending == 0 && byte.is_ascii() {
                        continue;
                    }
                    scalar[pending] = byte;
                    pending += 1;
                    match std::str::from_utf8(&scalar[..pending]) {
                        Ok(_) => pending = 0,
                        Err(error) if error.error_len().is_none() => {}
                        Err(_) => return false,
                    }
                }
                pending == 0
            }
            _ => false,
        }
    }

    pub(in crate::names::types) fn graph_size(&self) -> (usize, usize) {
        (self.nodes.len(), self.fields.len())
    }

    pub(super) fn storage(&self) -> usize {
        std::mem::size_of_val(self.nodes.as_slice())
            + std::mem::size_of_val(self.fields.as_slice())
            + self.text.len()
            + self
                .relocations
                .as_ref()
                .map_or(0, |values| values.storage())
            + self
                .heap
                .get()
                .map_or(0, |heap| heap.iter().map(HeapImage::storage).sum::<usize>())
    }

    fn write(
        self,
        types: &Types,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
        mut native: Option<NativeValues<'_>>,
    ) -> WireResult<()> {
        out.count(self.nodes.len())?;
        for (ty, node) in self.nodes {
            out.word(encoder.index(types, ty));
            match node {
                ValueNode::Scalar(bits) => {
                    out.byte(0);
                    out.bits(u128::from_ne_bytes(bits));
                }
                ValueNode::Variant(variant) => {
                    out.byte(1);
                    out.word(variant);
                }
                ValueNode::Fields {
                    variant,
                    first,
                    end,
                } => {
                    out.byte(2);
                    out.word(variant.map_or(0, |id| id + 1));
                    out.word(end - first);
                    for &index in &self.fields[first as usize..end as usize] {
                        out.word(index);
                    }
                }
                ValueNode::Repeat { child, length } => {
                    out.byte(3);
                    out.word(child);
                    out.wide(length);
                }
                ValueNode::Union {
                    variant,
                    field,
                    child,
                } => {
                    out.byte(4);
                    out.word(variant);
                    out.word(field);
                    out.word(child);
                }
                ValueNode::Reference(child) => {
                    out.byte(5);
                    out.word(child);
                }
                ValueNode::Text(range) => {
                    out.byte(6);
                    out.bytes(&self.text[range.first as usize..range.end as usize])?;
                }
                ValueNode::ByteArray(range) => {
                    out.byte(21);
                    out.bytes(&self.text[range.first as usize..range.end as usize])?;
                }
                ValueNode::Absolute(pointer) => {
                    let PointerAddress::Absolute(address) = pointer.address else {
                        unreachable!()
                    };
                    out.byte(7);
                    out.bits(u128::from(address) | u128::from(pointer.metadata) << 64);
                }
                ValueNode::TypeIdentity { reflected, bits } => {
                    out.byte(19);
                    out.word(encoder.index(types, reflected));
                    out.wide(bits);
                }
                ValueNode::Vtable { concrete, object } => {
                    out.byte(20);
                    out.word(encoder.index(types, concrete));
                    out.word(encoder.index(types, object));
                }
                ValueNode::RelocatedReference(path) => {
                    let relocations = self
                        .relocations
                        .as_ref()
                        .ok_or("missing value relocation table")?;
                    out.byte(if relocations.is_owned(path) { 12 } else { 8 });
                    relocations.write(path, out, native.as_mut(), (types, encoder))?;
                }
                ValueNode::RelocatedPointer(path, metadata) => {
                    let relocations = self
                        .relocations
                        .as_ref()
                        .ok_or("missing value relocation table")?;
                    out.byte(if relocations.is_owned(path) { 13 } else { 9 });
                    relocations.write(path, out, native.as_mut(), (types, encoder))?;
                    out.wide(metadata);
                }
                ValueNode::RelocatedSubslice(path, first, length) => {
                    let relocations = self
                        .relocations
                        .as_ref()
                        .ok_or("missing value relocation table")?;
                    out.byte(if relocations.is_owned(path) { 14 } else { 10 });
                    relocations.write(path, out, native.as_mut(), (types, encoder))?;
                    out.wide(first);
                    out.wide(length);
                }
                ValueNode::Function(def) => {
                    out.byte(11);
                    relocations::write_target(
                        out,
                        native.as_mut().ok_or("missing native value context")?,
                        def,
                    );
                }
                ValueNode::Allocation(child) => {
                    out.byte(15);
                    out.word(child);
                }
                ValueNode::AllocationText(range) => {
                    out.byte(16);
                    out.bytes(&self.text[range.first as usize..range.end as usize])?;
                }
                ValueNode::Callable(item) => {
                    let (graph, exports, _, closures) =
                        native.as_mut().ok_or("missing native value context")?;
                    match types.get(item) {
                        Shape::Item(def, ..) => {
                            exports.reference(graph, def);
                        }
                        Shape::Closure(id, ..) => {
                            let def = id.symbol();
                            if graph
                                .metadata
                                .as_ref()
                                .is_none_or(|inputs| inputs.locate(def).is_none())
                            {
                                closures.push(def);
                            }
                        }
                        _ => unreachable!(),
                    }
                    out.byte(17);
                    out.word(encoder.index(types, item));
                }
                ValueNode::Heap(index) => {
                    out.byte(18);
                    self.heap
                        .get()
                        .and_then(|images| images.get(index as usize))
                        .ok_or("missing constant allocation image")?
                        .write(out)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn read(
        ty: TypeId,
        input: &mut DeclarationReader<'_, '_>,
        typed: &mut TypedCrate,
    ) -> WireResult<Self> {
        let count = input.row.count(5)?;
        let mut graph = Self {
            ty,
            has_template_callables: false,
            nodes: Vec::with_capacity(count),
            fields: Vec::new(),
            text: Vec::new(),
            relocations: None,
            heap: OnDemand::default(),
        };
        for index in 0..count {
            let ty = input.ty(typed)?;
            let tag = input.row.byte()?;
            let child_index = |nodes: &[(TypeId, ValueNode)], word: u32| {
                if (word as usize) < index && !nodes[word as usize].1.is_allocation() {
                    Ok(word)
                } else {
                    Err("metadata constant edge index out of bounds")
                }
            };
            let node = match tag {
                0 if is_scalar_value(
                    &typed.types,
                    match typed.types.get(ty) {
                        Shape::Pattern(base, _) => base,
                        _ => ty,
                    },
                ) =>
                {
                    ValueNode::Scalar(input.row.bits()?.to_ne_bytes())
                }
                1 => ValueNode::Variant(input.row.word()?),
                2 => {
                    let variant = input.row.word()?.checked_sub(1);
                    let first = wire_index(graph.fields.len())?;
                    for word in input.row.indices()? {
                        graph.fields.push(child_index(&graph.nodes, word)?);
                    }
                    ValueNode::Fields {
                        variant,
                        first,
                        end: wire_index(graph.fields.len())?,
                    }
                }
                3 => {
                    let child = child_index(&graph.nodes, input.row.word()?)?;
                    let length = store::array_length([input.row.word()?, input.row.word()?]);
                    ValueNode::Repeat { child, length }
                }
                4 => ValueNode::Union {
                    variant: input.row.word()?,
                    field: input.row.word()?,
                    child: child_index(&graph.nodes, input.row.word()?)?,
                },
                5 => ValueNode::Reference(child_index(&graph.nodes, input.row.word()?)?),
                6 | 16 => {
                    let text = input.row.bytes()?;
                    std::str::from_utf8(text)
                        .map_err(|_| "invalid UTF-8 in metadata text value")?;
                    let range = graph.add_text(text)?;
                    if tag == 6 {
                        ValueNode::Text(range)
                    } else {
                        ValueNode::AllocationText(range)
                    }
                }
                7 => ValueNode::Absolute(read_absolute(ty, input, typed)?),
                8..=10 | 12..=14 => {
                    let (root, tag) = if tag < 12 {
                        (Root::Static(input.next_item(Kind::Static)?), tag)
                    } else {
                        let backed = input.row.word()?;
                        if backed as usize >= index {
                            return Err("metadata relocation edge index out of bounds");
                        }
                        graph.backing_type(backed)?;
                        (Root::Owned(backed), tag - 4)
                    };
                    let path = graph.read_path(input, typed, root)?;
                    match tag {
                        8 => ValueNode::RelocatedReference(path),
                        9 => ValueNode::RelocatedPointer(path, input.row.wide()?),
                        _ => {
                            ValueNode::RelocatedSubslice(path, input.row.wide()?, input.row.wide()?)
                        }
                    }
                }
                11 if callable_address(&typed.types, ty) => {
                    ValueNode::Function(input.next_native_function()?)
                }
                15 => ValueNode::Allocation(child_index(&graph.nodes, input.row.word()?)?),
                17 if callable_address(&typed.types, ty) => {
                    let item = input.ty(typed)?;
                    let (def, constructor) = match typed.types.get(item) {
                        Shape::Item(def, ..) => match input.item_kind(def) {
                            Kind::Function => (def, false),
                            Kind::Constructor | Kind::Variant => (def, true),
                            _ => return Err("invalid metadata constant callable application"),
                        },
                        Shape::Closure(id, _, _, store::UNIT) => (id.symbol(), false),
                        _ => return Err("invalid metadata constant callable application"),
                    };
                    if typed.types.has_parameters(item)
                        || !constructor
                            && !input.graph.has_metadata_body(def)
                            && input.graph.memory_op(def).is_none()
                            && input.graph.atomic_op(def).is_none()
                            && input.graph.atomic_constructor(def).is_none()
                    {
                        return Err("invalid metadata constant callable application");
                    }
                    if constructor {
                        // A value may be the only path to an imported constructor.
                        // Use the ordinary template demand path even for a closed
                        // signature. Generic declarations install their full frame.
                        typed.templates.entry(def).or_insert_with(|| {
                            super::super::instances::Template::new(std::iter::empty())
                        });
                    }
                    graph.has_template_callables = true;
                    ValueNode::Callable(item)
                }
                18 if ty == Primitive::Integer(crate::literal::number::IntType::U8).ty() => {
                    let heap = graph.heap.ensure();
                    let ordinal = wire_index(heap.len())?;
                    heap.push(HeapImage::read(&mut input.row, count)?);
                    ValueNode::Heap(ordinal)
                }
                19 if identity_pointer(&typed.types, ty) => {
                    let reflected = input.ty(typed)?;
                    let bits = input.row.wide()?;
                    if typed
                        .type_digest(input.graph, reflected)
                        .is_none_or(|digest| !digest.contains(&bits))
                    {
                        return Err("invalid metadata type identity fragment");
                    }
                    ValueNode::TypeIdentity { reflected, bits }
                }
                20 if identity_pointer(&typed.types, ty) => {
                    let concrete = input.ty(typed)?;
                    let object = input.ty(typed)?;
                    if !typed.types.sized(concrete)
                        || typed.types.has_parameters(concrete)
                        || typed.types.has_parameters(object)
                        || !matches!(typed.types.get(object), Shape::Object(..))
                    {
                        return Err("invalid metadata vtable relocation");
                    }
                    typed.demand_reflected_table(input.source, concrete, object);
                    ValueNode::Vtable { concrete, object }
                }
                21 => {
                    let bytes = input.row.bytes()?;
                    if typed.types.byte_array_length(ty) != Some(bytes.len() as u64) {
                        return Err("metadata byte array disagrees with its storage type");
                    }
                    ValueNode::ByteArray(graph.add_text(bytes)?)
                }
                _ => return Err("invalid metadata constant value tag"),
            };
            graph.nodes.push((ty, node));
        }
        if !graph
            .nodes
            .last()
            .is_some_and(|&(root, node)| root == ty && !node.is_allocation())
        {
            return Err("metadata constant root type disagrees with its declaration");
        }
        Ok(graph)
    }

    pub(in crate::names::types) fn materialize(
        &self,
        typed: &TypedCrate,
        storage: &mut constants::ProductStorage,
    ) -> WireResult<Value> {
        let mut values = Vec::with_capacity(self.nodes.len());
        let mut projections = Vec::new();
        let mut heap = Vec::new();
        let variant_info = |ty, ordinal| {
            let Shape::Aggregate(_, nominal, ..) = typed.types.get(ty) else {
                return Err("invalid metadata constant nominal type");
            };
            let variants = &typed.aggregates.nominals[nominal as usize].variants;
            let variant = variants
                .start
                .checked_add(ordinal)
                .filter(|variant| variants.contains(variant))
                .ok_or("metadata constant variant index out of bounds")?;
            Ok((variant, &typed.aggregates.variants[variant as usize].fields))
        };
        for &(ty, node) in &self.nodes {
            let value = match node {
                ValueNode::Scalar(bits) => Value::Scalar(bits),
                ValueNode::Variant(ordinal) => {
                    let (variant, fields) = variant_info(ty, ordinal)?;
                    if !fields.is_empty() || typed.aggregates.is_union(&typed.types, ty) {
                        return Err("metadata constant variant requires fields");
                    }
                    Value::Variant(variant)
                }
                ValueNode::Fields {
                    variant,
                    first,
                    end,
                } => {
                    let (variant, count) = if let Some(ordinal) = variant {
                        if typed.aggregates.is_union(&typed.types, ty) {
                            return Err("invalid metadata constant product type");
                        }
                        let (variant, fields) = variant_info(ty, ordinal)?;
                        (Some(variant), fields.len() as u64)
                    } else {
                        let count = match typed.types.get(ty) {
                            Shape::Tuple(fields) => typed.types.lists.get(fields).len() as u64,
                            Shape::Array(_, length) => store::array_length(length),
                            _ => return Err("invalid metadata constant product type"),
                        };
                        (None, count)
                    };
                    let children = &self.fields[first as usize..end as usize];
                    if count != children.len() as u64
                        || children.iter().enumerate().any(|(index, &child)| {
                            typed.constant_element_type(ty, variant, index)
                                != Some(self.nodes[child as usize].0)
                        })
                    {
                        return Err("metadata constant field types disagree with their product");
                    }
                    storage.pack(
                        variant,
                        children.iter().map(|&child| values[child as usize]),
                    )
                }
                ValueNode::Repeat { child, length } => {
                    let Shape::Array(element, words) = typed.types.get(ty) else {
                        return Err("invalid metadata constant repeat type");
                    };
                    if store::array_length(words) != length
                        || element != self.nodes[child as usize].0
                    {
                        return Err("metadata constant repeat disagrees with its array");
                    }
                    storage.repeat(values[child as usize], length)
                }
                ValueNode::Union {
                    variant,
                    field,
                    child,
                } => {
                    let (variant, fields) = variant_info(ty, variant)?;
                    let field = fields
                        .start
                        .checked_add(field)
                        .filter(|field| fields.contains(field))
                        .ok_or("metadata constant union field out of bounds")?;
                    if !typed.aggregates.is_union(&typed.types, ty)
                        || typed.aggregates.field_type(ty, field) != self.nodes[child as usize].0
                    {
                        return Err("metadata constant field disagrees with its union");
                    }
                    storage.union(variant, field, values[child as usize])
                }
                ValueNode::Reference(child) => {
                    let allocation = self.nodes[child as usize].0;
                    if !portable_reference(typed, ty, allocation)
                        && !self.valid_str_view(&typed.types, ty, child)
                    {
                        return Err("metadata reference type disagrees with its allocation");
                    }
                    storage.owned_reference(allocation, values[child as usize])
                }
                ValueNode::Text(range) | ValueNode::AllocationText(range) => {
                    let target = Primitive::Str.ty();
                    if if node.is_allocation() {
                        ty != target
                    } else {
                        !portable_reference(typed, ty, target)
                    } {
                        return Err("invalid metadata text target type");
                    }
                    storage.text_literal(
                        &self.text[range.first as usize..range.end as usize],
                        Some(target),
                    )
                }
                ValueNode::ByteArray(range) => {
                    storage.text_value(&self.text[range.first as usize..range.end as usize])
                }
                ValueNode::Allocation(child) => {
                    if self.nodes[child as usize].0 != ty || !typed.types.sized(ty) {
                        return Err("invalid metadata owned allocation type");
                    }
                    storage.owned_reference(ty, values[child as usize])
                }
                ValueNode::Absolute(pointer) => storage.pointer(pointer),
                ValueNode::TypeIdentity { reflected, bits } => storage.pointer(ConstantPointer {
                    address: PointerAddress::TypeIdentity { reflected, bits },
                    metadata: 0,
                }),
                ValueNode::Vtable { concrete, object } => storage.pointer(ConstantPointer {
                    address: PointerAddress::Vtable { concrete, object },
                    metadata: 0,
                }),
                ValueNode::RelocatedReference(path) => self
                    .relocations
                    .as_ref()
                    .ok_or("missing relocation table")?
                    .materialize(
                        typed,
                        storage,
                        (self, &values),
                        (path, ty),
                        None,
                        &mut projections,
                    )?,
                ValueNode::RelocatedPointer(path, metadata) => self
                    .relocations
                    .as_ref()
                    .ok_or("missing relocation table")?
                    .materialize(
                        typed,
                        storage,
                        (self, &values),
                        (path, ty),
                        Some((None, metadata)),
                        &mut projections,
                    )?,
                ValueNode::RelocatedSubslice(path, first, length) => self
                    .relocations
                    .as_ref()
                    .ok_or("missing relocation table")?
                    .materialize(
                        typed,
                        storage,
                        (self, &values),
                        (path, ty),
                        Some((Some(first), length)),
                        &mut projections,
                    )?,
                ValueNode::Function(def) => {
                    if typed.definitions[def.index()].is_none()
                        || typed
                            .templates
                            .get(&def)
                            .is_some_and(super::super::instances::Template::has_parameters)
                    {
                        return Err("metadata constant function has no native symbol");
                    }
                    Value::Function(def)
                }
                ValueNode::Callable(item) => Value::SpecializedFunction(item),
                ValueNode::Heap(index) => {
                    let value = storage.owned_reference(ty, Value::Unfilled);
                    let Value::Reference(id) = value else {
                        unreachable!()
                    };
                    heap.push((id, index));
                    value
                }
            };
            values.push(value);
        }
        for (id, index) in heap {
            let image =
                &self.heap.get().ok_or("missing imported allocation graph")?[index as usize];
            storage
                .restore_heap(
                    id,
                    image.align,
                    image.materialize(typed, &self.nodes, &values)?,
                )
                .map_err(|missing| missing.0)?;
        }
        values.pop().ok_or("metadata constant graph has no root")
    }
}

fn portable_callable(graph: &Graph, types: &Types, item: TypeId) -> bool {
    match types.get(item) {
        Shape::Item(def, ..) => graph.definitions.get(def.index()).is_some_and(|def| {
            matches!(def.kind, Kind::Function | Kind::Constructor | Kind::Variant)
        }),
        Shape::Closure(_, _, _, store::UNIT) => true,
        _ => false,
    }
}

fn callable_address(types: &Types, ty: TypeId) -> bool {
    match types.get(ty) {
        Shape::Function { .. } => true,
        Shape::Pointer(_, pointee) => types.thin_pointee(pointee),
        _ => false,
    }
}

fn located_backing(data: &constants::Data, path: std::num::NonZeroU32) -> Option<u32> {
    match data.location(path).0 {
        constants::LocationRoot::Referent(id) => Some(id),
        _ => None,
    }
}

fn portable_reference(crate_data: &TypedCrate, ty: TypeId, allocation: TypeId) -> bool {
    let types = &crate_data.types;
    let ty = types.storage_base(ty);
    if let Shape::Pointer(_, target) = types.get(ty) {
        return types.thin_pointee(target)
            || portable_absolute(crate_data, ty)
                && (allocation == Primitive::Str.ty()
                    || crate_data
                        .aggregates
                        .tail_array_length(types, allocation)
                        .is_some());
    }
    let Shape::Reference(false, _, target) = types.get(ty) else {
        return false;
    };
    // An unsized reference keeps its owned referent's concrete type, which
    // names the array behind a slice or the vtable behind a trait object.
    let unwrapped = transparent_unsized_storage(crate_data, target);
    types.same_constant_storage(allocation, target)
        || unwrapped != target && types.same_constant_storage(allocation, unwrapped)
        || crate_data.slice_storage_matches(unwrapped, allocation)
        || types.sized(allocation)
            && !types.sized(target)
            && crate_data
                .aggregates
                .object_storage_source(types, allocation, target)
                .is_some()
}

fn transparent_unsized_storage(crate_data: &TypedCrate, mut ty: TypeId) -> TypeId {
    for _ in 0..128 {
        ty = crate_data.types.storage_base(ty);
        if let Some((_, field_ty)) = crate_data.transparent_field(ty) {
            if field_ty == ty {
                break;
            }
            ty = field_ty;
            continue;
        }
        if crate_data.types.sized(ty) {
            break;
        }
        let Shape::Aggregate(_, nominal, ..) = crate_data.types.get(ty) else {
            break;
        };
        let record = &crate_data.aggregates.nominals[nominal as usize];
        if !record.repr.transparent
            || record.repr.align != 0
            || record.repr.packed != 0
            || record.is_enum
            || record.is_union
        {
            break;
        }
        let Some(field) = crate_data.aggregates.struct_tail(nominal) else {
            break;
        };
        let field_ty = crate_data.aggregates.field_type(ty, field);
        if field_ty == ty {
            break;
        }
        ty = field_ty;
    }
    ty
}

fn str_reference(types: &Types, ty: TypeId) -> bool {
    matches!(
        types.get(types.storage_base(ty)),
        Shape::Reference(false, _, target) if target == Primitive::Str.ty()
    )
}

fn portable_relocated_pointer(typed: &TypedCrate, ty: TypeId, metadata: u64) -> bool {
    if portable_absolute(typed, ty) {
        return true;
    }
    let Shape::Reference(false, _, target) = typed.types.get(typed.types.storage_base(ty)) else {
        return false;
    };
    typed.types.thin_pointee(target) && metadata == 0
        || matches!(
            typed.aggregates.storage_tail(&typed.types, target),
            Some(Shape::Slice(_) | Shape::Primitive(Primitive::Str))
        )
}

fn portable_subslice(typed: &TypedCrate, ty: TypeId) -> bool {
    if portable_absolute(typed, ty) {
        return true;
    }
    let Shape::Reference(false, _, target) = typed.types.get(typed.types.storage_base(ty)) else {
        return false;
    };
    matches!(typed.types.get(target), Shape::Array(..))
        || matches!(
            typed.aggregates.storage_tail(&typed.types, target),
            Some(Shape::Slice(_) | Shape::Primitive(Primitive::Str))
        )
}

fn identity_pointer(types: &Types, ty: TypeId) -> bool {
    matches!(types.get(types.storage_base(ty)), Shape::Pointer(_, target) if types.thin_pointee(target))
}

fn read_absolute(
    ty: TypeId,
    input: &mut DeclarationReader<'_, '_>,
    typed: &TypedCrate,
) -> WireResult<ConstantPointer> {
    // Absolute raw pointers need no backing. Only a zero-byte view may
    // cross the same boundary as a reference. Check it once on import.
    let pointer = ConstantPointer {
        address: PointerAddress::Absolute(input.row.wide()?),
        metadata: input.row.wide()?,
    };
    if let Shape::Reference(_, _, target) = typed.types.get(typed.types.storage_base(ty)) {
        let (element, count) = pointer.reference_extent(&typed.types, target)?;
        let work = input
            .work
            .reference_layouts
            .get_or_insert_with(Box::default);
        work.prepare_roots(typed, input.graph, std::iter::once(element))
            .map_err(|_| "invalid metadata reference layout")?;
        let layout = work
            .layouts
            .get(element)
            .ok_or("missing metadata reference layout")?;
        pointer.check_numeric_reference(layout, count)?;
    } else if !portable_absolute(typed, ty) {
        return Err("invalid metadata pointer type");
    }
    Ok(pointer)
}

fn portable_absolute(typed: &TypedCrate, ty: TypeId) -> bool {
    let Shape::Pointer(_, target) = typed.types.get(typed.types.storage_base(ty)) else {
        return false;
    };
    typed.types.thin_pointee(target)
        || matches!(
            typed.aggregates.storage_tail(&typed.types, target),
            Some(Shape::Slice(_) | Shape::Primitive(store::Primitive::Str))
        )
}
