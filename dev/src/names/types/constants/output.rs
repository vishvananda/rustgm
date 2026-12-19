use std::collections::VecDeque;
use std::io::{self, BufWriter, Write};

use super::super::declarations::traits::constants::ConstantUse;
use super::super::layout::pointer::MetadataWord;
use super::image::Image;
use super::{
    AggregateOp, ClosureId, ConstantPointer, Data, DefId, Graph, HashMap, InitializerKind, IntType,
    LocationRoot, NonZeroU32, PointerAddress, Primitive, PromotionOwner, Reference, Sequence,
    Shape, Site, StorageProjection, TypeId, TypedCrate, TypedValue, Value, associated, inline,
    publication, site_key, store,
};
use crate::source::{Missing, output_index};

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum ValueKey {
    Atom(Value),
    Pointer(TypeId, AllocationKey, bool, Option<u64>),
    Subslice(u32),
    Address(u64, u64),
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum AllocationKey {
    Static(usize),
    ImportedStatic(DefId),
    Location(NonZeroU32),
    Referent(u32),
}

enum Row {
    Value(TypeId, ValueKey),
    Allocation(TypeId, AllocationKey),
}

struct Output<'a> {
    typed: &'a TypedCrate,
    graph: &'a Graph,
    data: &'a Data,
    values: HashMap<(TypeId, ValueKey), usize>,
    allocations: HashMap<(TypeId, AllocationKey), usize>,
    pending: VecDeque<Row>,
    closure_types: Option<Vec<Option<TypeId>>>,
}

struct AssociatedArguments<'a> {
    published: Option<&'a publication::Arguments>,
    mixed: HashMap<(store::List, store::List, Option<Site>), u32>,
    scoped_lifetimes: HashMap<(store::List, Site), u32>,
    unscoped_lifetimes: u32,
}

impl<'a> AssociatedArguments<'a> {
    fn new(typed: &'a TypedCrate) -> io::Result<Self> {
        let published = typed.constant_publication.as_deref();
        let mut result = Self {
            published,
            mixed: HashMap::default(),
            scoped_lifetimes: HashMap::default(),
            unscoped_lifetimes: output_index(typed.types.region_lists.checkpoint())?
                .max(published.map_or(0, publication::Arguments::lifetime_count)),
        };
        if result.published.is_some() {
            return Ok(result);
        }
        for &shape in &typed.types.shapes {
            let (Shape::Aggregate(_, _, regions, arguments)
            | Shape::Projection(_, _, regions, arguments)
            | Shape::Opaque(_, _, regions, arguments)
            | Shape::Item(_, _, arguments, regions)) = shape
            else {
                continue;
            };
            if arguments != store::List::EMPTY {
                result.bundle(regions, arguments, None)?;
            }
        }
        Ok(result)
    }

    fn next_number(base: u32, count: usize) -> io::Result<u32> {
        let count = output_index(count)?;
        base.checked_add(count)
            .and_then(|last| last.checked_add(1))
            .filter(|&next| next < 1 << 31)
            .ok_or_else(|| io::Error::other("associated constant argument table is full"))
    }

    fn bundle(
        &mut self,
        regions: store::List,
        arguments: store::List,
        owner: Option<Site>,
    ) -> io::Result<u32> {
        let count = self.published.map_or(0, publication::Arguments::count);
        let next = Self::next_number(count, self.mixed.len())?;
        Ok(*self
            .mixed
            .entry((regions, arguments, owner))
            .or_insert((1 << 31) | next))
    }

    fn number(&mut self, selection: ConstantUse, owner: Option<Site>) -> io::Result<u32> {
        if let Some(id) = self
            .published
            .and_then(|published| published.number(selection, owner))
        {
            return Ok(id);
        }
        if selection.arguments == store::List::EMPTY {
            let Some(owner) = owner else {
                return Ok(selection.lifetimes.raw());
            };
            let next = Self::next_number(self.unscoped_lifetimes, self.scoped_lifetimes.len())?;
            // A bound input list can be shared by independent caller proofs.
            return Ok(*self
                .scoped_lifetimes
                .entry((selection.lifetimes, owner))
                .or_insert(next));
        }
        // Generic argument bundles and lifetime-only lists have separate
        // number spaces. Keep the complete bundle when it contains both.
        self.bundle(selection.lifetimes, selection.arguments, owner)
    }
}

impl TypedCrate {
    pub(crate) fn write_constants(
        &self,
        graph: &Graph,
        writer: impl Write,
        counts: Option<&mut dyn Write>,
    ) -> io::Result<()> {
        let mut writer = BufWriter::new(writer);
        let empty = Data::default();
        let data = self.data.as_deref().unwrap_or(&empty);
        let mut output = Output {
            typed: self,
            graph,
            data,
            values: HashMap::default(),
            allocations: HashMap::default(),
            pending: VecDeque::new(),
            closure_types: None,
        };

        writeln!(writer, "constants 1")?;
        let declarations = output.declarations(&mut writer)?;
        let roots = output.roots(&mut writer)?;
        output.rows(&mut writer)?;
        // Presentation assigns dense numbers to reachable rows. Keep the
        // same traversal for counts, discarding rows before this footer.
        let writer: &mut dyn Write = if let Some(summary) = counts {
            summary
        } else {
            writer.write_all(b"eof ")?;
            &mut writer
        };
        writeln!(
            writer,
            "declarations={declarations} roots={roots} values={} allocations={}",
            output.values.len(),
            output.allocations.len()
        )?;
        writer.flush()
    }
}

impl Output<'_> {
    fn def_number(&self, def: DefId) -> usize {
        let omitted = self
            .typed
            .source_constant_ids
            .as_deref()
            .unwrap_or(&self.typed.generic_parameters);
        store::declaration_number(def, omitted)
    }

    fn declarations(&self, writer: &mut impl Write) -> io::Result<usize> {
        let mut functions = self.typed.functions.iter().peekable();
        let mut constants = self.typed.initializers.iter().peekable();
        let mut count = 0;
        for (index, &ty) in self.typed.definitions.iter().enumerate() {
            let Some(ty) = ty else { continue };
            let def = DefId::new(index);
            if let Some(init) = constants.next_if(|init| init.def == def) {
                let def = self.def_number(def);
                let kind = match init.kind {
                    InitializerKind::Const => "const",
                    InitializerKind::Static => "static",
                    InitializerKind::StaticMut => "static-mut",
                };
                let status = if self.typed.traits.constant_owner(init.def).is_some() {
                    "deferred-initializer"
                } else {
                    "checked-value"
                };
                writeln!(
                    writer,
                    "declaration def={def} kind={kind} type={ty} const=true status={status}"
                )?;
            } else if let Some(function) = functions.next_if(|function| function.def == def) {
                let constant = self.graph.is_const_function(function.source);
                let ty = function.signature;
                let status = if self.typed.templates.contains_key(&def) {
                    "deferred-template"
                } else {
                    "checked-body"
                };
                let def = self.def_number(def);
                writeln!(
                    writer,
                    "declaration def={def} kind=function type={ty} const={constant} status={status}"
                )?;
            } else if self.typed.source_constant_ids.is_some()
                && let Shape::Item(item, signature, ..) = self.typed.types.get(ty)
                && item == def
                && self.graph.def(def).kind == crate::names::Kind::Function
                && let Some(source) = self.graph.def(def).site
            {
                let constant = self.graph.is_const_function(source);
                let def = self.def_number(def);
                writeln!(
                    writer,
                    "declaration def={def} kind=function type={signature} const={constant} status=deferred-template"
                )?;
            } else {
                continue;
            }
            count += 1;
        }
        for inline in &self.data.inline {
            let (source, parent, ty) = (inline.source, inline.parent, inline.ty);
            let status = match inline.status {
                inline::InlineStatus::Checked(_) => "checked-value",
                inline::InlineStatus::Template | inline::InlineStatus::Instance(..) => {
                    "deferred-template"
                }
                inline::InlineStatus::Unreachable => "deferred-unreachable",
                inline::InlineStatus::EmptyRepeat => "suppressed-zero-repeat",
            };
            writeln!(
                writer,
                "declaration source={source} kind=inline type={ty} const=true status={status} parent={parent}"
            )?;
            count += 1;
        }
        Ok(count)
    }

    fn roots(&mut self, writer: &mut impl Write) -> io::Result<usize> {
        let mut count = 0;
        for (index, entry) in self.data.named.iter().enumerate() {
            if matches!(entry.value.value, Value::Unfilled) {
                continue;
            }
            let def = self.def_number(entry.def);
            let ty = entry.value.ty;
            let value = self.value(ty, entry.value.value);
            write!(
                writer,
                "root initializer def={def} type={ty} value=v{value} storage="
            )?;
            if matches!(entry.kind, InitializerKind::Const) {
                writeln!(writer, "none")?;
            } else {
                let allocation = self.allocation(ty, AllocationKey::Static(index));
                writeln!(writer, "a{allocation}")?;
            }
            count += 1;
        }
        if let Some(values) = &self.data.associated {
            count += self.associated_roots(writer, values)?;
        }
        for inline in &self.data.inline {
            if let Some(value) = inline.value() {
                let (source, ty) = (inline.source, inline.ty);
                let value = self.value(ty, value);
                if let inline::InlineStatus::Instance(item, _) = inline.status {
                    writeln!(
                        writer,
                        "root inline-instance instance={source}@callable:{item} type={ty} value=v{value}"
                    )?;
                } else {
                    writeln!(
                        writer,
                        "root inline source={source} type={ty} value=v{value}"
                    )?;
                }
                count += 1;
            }
        }
        for &(owner, expression, typed) in &self.data.inspected_promotions {
            let value = self.value(typed.ty, typed.value);
            write!(writer, "root promotion owner=")?;
            match owner {
                PromotionOwner::Definition(def) => write!(writer, "def:{}", self.def_number(def))?,
                PromotionOwner::Inline(source) => write!(writer, "anonymous:{source}")?,
            }
            writeln!(
                writer,
                " instance=none expression={expression} type={} value=v{value}",
                typed.ty
            )?;
            count += 1;
        }
        Ok(count)
    }

    fn associated_roots(
        &mut self,
        writer: &mut impl Write,
        values: &associated::Values,
    ) -> io::Result<usize> {
        let mut selections: Vec<_> = values.inspection_selections().collect();
        if selections.is_empty() {
            return Ok(0);
        }
        selections.sort_by_key(|(selection, owner, _)| {
            (
                selection.declaration,
                owner.map(site_key),
                selection.arguments,
                selection.lifetimes,
            )
        });
        let mut numbering = AssociatedArguments::new(self.typed)?;
        let mut rows = Vec::with_capacity(selections.len());
        for (selection, owner, value) in selections {
            rows.push((
                self.def_number(selection.declaration),
                numbering.number(selection, owner)?,
                value,
            ));
        }
        rows.sort_by_key(|&(def, arguments, value)| (def, arguments, value.is_none()));
        rows.dedup_by_key(|row| (row.0, row.1));
        for &(def, arguments, value) in &rows {
            if let Some(TypedValue { ty, value }) = value {
                let value = self.value(ty, value);
                writeln!(
                    writer,
                    "root associated-instance instance={def}:{arguments} type={ty} value=v{value}"
                )?;
            } else {
                writeln!(
                    writer,
                    "associated-value instance={def}:{arguments} status=source-complete result=deferred"
                )?;
            }
        }
        Ok(rows.len())
    }

    fn value(&mut self, ty: TypeId, value: Value) -> usize {
        let key = match value {
            Value::Reference(id) => self.pointer_key(ty, id, None),
            Value::Pointer(id) => match self.data.pointer(id) {
                ConstantPointer {
                    address: PointerAddress::Absolute(address),
                    metadata,
                } => ValueKey::Address(address, metadata),
                ConstantPointer {
                    address: PointerAddress::Referent(id),
                    metadata,
                } => self.pointer_key(ty, id, Some(metadata)),
                ConstantPointer {
                    address: PointerAddress::Subslice { .. },
                    ..
                } => ValueKey::Subslice(id),
                ConstantPointer {
                    address: PointerAddress::TypeIdentity { .. } | PointerAddress::Vtable { .. },
                    ..
                } => ValueKey::Atom(value),
            },
            _ => ValueKey::Atom(value),
        };
        let next = self.values.len();
        *self.values.entry((ty, key)).or_insert_with(|| {
            self.pending.push_back(Row::Value(ty, key));
            next
        })
    }

    fn pointer_key(&self, ty: TypeId, id: u32, metadata: Option<u64>) -> ValueKey {
        let (backing, key, writable) = self.referent(ty, id);
        ValueKey::Pointer(backing, key, writable, metadata)
    }

    fn referent(&self, ty: TypeId, id: u32) -> (TypeId, AllocationKey, bool) {
        let place = self.data.products.referent(id);
        let key = match place
            .origin
            .map(|location| (location, self.data.location(location)))
        {
            Some((_, (LocationRoot::Static(index), None))) => AllocationKey::Static(index as usize),
            Some((_, (LocationRoot::ImportedStatic(def), None))) => {
                AllocationKey::ImportedStatic(def)
            }
            Some((_, (LocationRoot::Referent(root), None))) => AllocationKey::Referent(root),
            Some((location, _)) => AllocationKey::Location(location),
            None => AllocationKey::Referent(id),
        };
        let backing = match key {
            AllocationKey::Static(index) => Some(self.data.named[index].value.ty),
            AllocationKey::ImportedStatic(def) => self.typed.definitions[def.index()],
            AllocationKey::Referent(root) => self.data.products.referent(root).ty,
            AllocationKey::Location(_) => place.ty,
        };
        (
            backing.or(place.ty).unwrap_or_else(|| self.pointee(ty)),
            key,
            place.writable,
        )
    }

    fn allocation(&mut self, ty: TypeId, key: AllocationKey) -> usize {
        let next = self.allocations.len();
        *self.allocations.entry((ty, key)).or_insert_with(|| {
            self.pending.push_back(Row::Allocation(ty, key));
            next
        })
    }

    fn rows(&mut self, writer: &mut impl Write) -> io::Result<()> {
        let (mut value, mut allocation) = (0, 0);
        let mut allocations = Vec::new();
        // Visit both kinds of edges in discovery order. The file still
        // groups value rows before allocation rows.
        while let Some(row) = self.pending.pop_front() {
            match row {
                Row::Value(ty, key) => {
                    write!(writer, "value v{value} type={ty} ")?;
                    self.value_row(writer, ty, key)?;
                    value += 1;
                }
                Row::Allocation(ty, key) => {
                    write!(allocations, "allocation a{allocation} type={ty} ")?;
                    self.allocation_row(&mut allocations, ty, key)?;
                    allocation += 1;
                }
            }
        }
        writer.write_all(&allocations)
    }

    fn value_row(&mut self, writer: &mut impl Write, ty: TypeId, key: ValueKey) -> io::Result<()> {
        let value = match key {
            ValueKey::Pointer(backing, key, writable, metadata) => {
                return self.pointer_row(writer, (ty, backing), key, writable, metadata, None);
            }
            ValueKey::Subslice(id) => {
                let ConstantPointer {
                    address: PointerAddress::Subslice { referent, first },
                    metadata,
                } = self.data.pointer(id)
                else {
                    unreachable!()
                };
                let (backing, key, writable) = self.referent(ty, referent);
                return self.pointer_row(
                    writer,
                    (ty, backing),
                    key,
                    writable,
                    Some(metadata),
                    Some(first),
                );
            }
            ValueKey::Address(bits, metadata) => {
                write!(writer, "address bits={bits:016x} metadata=")?;
                self.pointer_metadata(writer, ty, Some(metadata), None)?;
                return writeln!(writer);
            }
            ValueKey::Atom(value) => value,
        };
        match value {
            Value::Pointer(id) => match self.data.pointer(id).address {
                PointerAddress::TypeIdentity { reflected, bits } => {
                    write!(writer, "type-id reflected={reflected} fragment={bits:016x}")?;
                }
                PointerAddress::Vtable { concrete, object } => {
                    write!(writer, "vtable concrete={concrete} object={object}")?;
                }
                _ => unreachable!(),
            },
            Value::Scalar(bits) => self.scalar_row(writer, ty, u128::from_ne_bytes(bits))?,
            Value::Variant(variant) => write!(writer, "product variant={variant} fields=[]")?,
            Value::Product(id) => self.product_row(writer, ty, id)?,
            Value::Function(def) | Value::Constructor(_, def) => {
                if let Some(closure) = ClosureId::from_symbol(def, self.typed.closure_count) {
                    let instance = self.closure_instance(closure)?;
                    write!(
                        writer,
                        "function closure={} instance={instance} signature={ty} const=false",
                        closure.0
                    )?;
                } else {
                    let instance = self.typed.definition_type(def)?;
                    let constant = self
                        .typed
                        .function_body(def)
                        .is_some_and(|body| self.graph.is_const_function(body.source));
                    write!(
                        writer,
                        "function def={} instance={instance} signature={ty} const={constant}",
                        self.def_number(def)
                    )?;
                }
            }
            Value::SpecializedFunction(instance) => match self.typed.types.get(instance) {
                Shape::Item(def, signature, ..) => {
                    let constant = self
                        .typed
                        .function_body(def)
                        .is_some_and(|body| self.graph.is_const_function(body.source));
                    write!(
                        writer,
                        "function def={} instance={instance} signature={signature} const={constant}",
                        self.def_number(def)
                    )?;
                }
                Shape::Closure(id, signature, ..) => write!(
                    writer,
                    "function closure={} instance={instance} signature={signature} const=false",
                    id.0
                )?,
                _ => unreachable!(),
            },
            Value::Image(id) => {
                let image = self.data.image(id);
                image.write_contents(writer)?;
                for (offset, width, child, pointer) in image.relocations() {
                    let value = self.value(child, pointer);
                    write!(writer, " relocation={offset}:{width}:v{value}")?;
                }
            }
            Value::Reference(_) | Value::Text(_) | Value::Unfilled => {
                return Err(Missing("printable constant value").into());
            }
        }
        writeln!(writer, " metadata=none")
    }

    fn scalar_row(&self, writer: &mut impl Write, ty: TypeId, bits: u128) -> io::Result<()> {
        match self.typed.types.get(ty) {
            Shape::Primitive(Primitive::Bool) => write!(writer, "bool bits={bits}"),
            Shape::Primitive(Primitive::Char) => write!(writer, "char bits={bits:08x}"),
            Shape::Primitive(Primitive::Float(kind)) => {
                let width = kind.hex_digits();
                write!(writer, "{} bits={bits:0width$x}", kind.spelling())
            }
            _ => write!(writer, "integer bits={bits:032x}"),
        }
    }

    fn closure_instance(&mut self, closure: ClosureId) -> io::Result<TypeId> {
        let instances = self.closure_types.get_or_insert_with(|| {
            let mut instances = vec![None; self.typed.closure_count as usize];
            for (index, &shape) in self.typed.types.shapes.iter().enumerate() {
                if let Shape::Closure(id, ..) = shape
                    && let Some(first) = instances.get_mut(id.0 as usize)
                {
                    first.get_or_insert_with(|| TypeId::new(index));
                }
            }
            instances
        });
        Ok(instances
            .get(closure.0 as usize)
            .copied()
            .flatten()
            .ok_or(Missing("constant closure instance"))?)
    }

    fn product_row(&mut self, writer: &mut impl Write, ty: TypeId, id: u32) -> io::Result<()> {
        let (variant, sequence) = self.data.product(id);
        match sequence {
            Sequence::Union(field, value) => {
                let owner = self.typed.types.revealed(ty).unwrap_or(ty);
                let child = self.typed.aggregates.field_type(owner, field);
                if let Value::Scalar(_) = value
                    && let Shape::Primitive(primitive) = self.typed.types.get(child)
                    && let Some(&size) = self.data.products.union_sizes.get(&owner)
                {
                    let width = super::super::layout::primitive_size(primitive);
                    let width = usize::try_from(width).map_err(io::Error::other)?;
                    if width > size {
                        return Err(Missing("constant union field storage").into());
                    }
                    let mut image = Image::new(size);
                    image.write_scalar(0, width, value.bits());
                    return image.write_contents(writer);
                }
                write!(
                    writer,
                    "union field={field} value=v{}",
                    self.value(child, value)
                )
            }
            Sequence::Repeat(element, length) => {
                write!(writer, "repeat length={length} element=")?;
                if length == 0 {
                    write!(writer, "none")
                } else {
                    let element_ty = self
                        .typed
                        .constant_element_type(ty, variant, 0)
                        .ok_or(crate::source::Missing("repeated constant element type"))?;
                    write!(writer, "v{}", self.value(element_ty, element))
                }
            }
            Sequence::Fields(fields) => {
                write!(writer, "product variant=")?;
                match variant {
                    Some(variant) => write!(writer, "{variant}")?,
                    None => write!(writer, "none")?,
                }
                write!(writer, " fields=[")?;
                for (index, &field) in fields.iter().enumerate() {
                    if index != 0 {
                        write!(writer, ",")?;
                    }
                    let ty = self
                        .typed
                        .constant_element_type(ty, variant, index)
                        .ok_or(crate::source::Missing("constant element type"))?;
                    write!(writer, "v{}", self.value(ty, field))?;
                }
                write!(writer, "]")
            }
        }
    }

    fn pointer_row(
        &mut self,
        writer: &mut impl Write,
        (ty, backing): (TypeId, TypeId),
        key: AllocationKey,
        writable: bool,
        metadata: Option<u64>,
        first: Option<u64>,
    ) -> io::Result<()> {
        if let AllocationKey::Referent(id) = key
            && let Reference::Owned {
                value: Value::Text(text),
                ..
            } = self.data.reference(id)?
        {
            // A shortened view of the text keeps its own length and start.
            let whole = self.data.bytes(text).len() as u64;
            let (length, first) = if matches!(
                self.typed.pointee_metadata_word(self.pointee(ty)),
                Some(MetadataWord::Length)
            ) {
                (metadata.unwrap_or(whole), first.unwrap_or(0))
            } else {
                (whole, 0)
            };
            let allocation = self.allocation(Primitive::Integer(IntType::U8).ty(), key);
            write!(
                writer,
                "text allocation=a{allocation} length={length} metadata=none"
            )?;
            if first != 0 {
                write!(writer, " first={first}")?;
            }
            return writeln!(writer);
        }
        let allocation = self.allocation(backing, key);
        let permission = if writable {
            "mutable-derived"
        } else {
            "shared-derived"
        };
        write!(
            writer,
            "pointer allocation=a{allocation} write={permission} metadata="
        )?;
        self.pointer_metadata(writer, ty, metadata, Some(backing))?;
        if let Some(first) = first {
            write!(writer, " first={first}")?;
        }
        writeln!(writer)
    }

    fn pointer_metadata(
        &self,
        writer: &mut impl Write,
        ty: TypeId,
        metadata: Option<u64>,
        backing: Option<TypeId>,
    ) -> io::Result<()> {
        if matches!(
            self.typed.pointee_metadata_word(self.pointee(ty)),
            Some(MetadataWord::Length)
        ) {
            let length = metadata
                .or_else(|| {
                    self.typed
                        .aggregates
                        .tail_array_length(&self.typed.types, backing?)
                })
                .unwrap_or(0);
            write!(writer, "length:{length}")
        } else {
            write!(writer, "none")
        }
    }

    fn pointee(&self, ty: TypeId) -> TypeId {
        let (Shape::Reference(_, _, pointee) | Shape::Pointer(_, pointee)) =
            self.typed.types.get(ty)
        else {
            unreachable!();
        };
        pointee
    }

    fn allocation_row(
        &mut self,
        writer: &mut impl Write,
        ty: TypeId,
        key: AllocationKey,
    ) -> io::Result<()> {
        match key {
            AllocationKey::Static(index) => {
                let entry = self.data.named[index];
                let def = self.def_number(entry.def);
                let value = self.value(ty, entry.value.value);
                writeln!(writer, "origin=static:{def} contents=v{value}")
            }
            AllocationKey::ImportedStatic(def) => {
                let def = self.def_number(def);
                writeln!(writer, "origin=static:{def} contents=external")
            }
            AllocationKey::Location(location) => {
                let (_, projection) = self.data.location(location);
                let (parent, projection) =
                    projection.ok_or(crate::source::Missing("constant allocation projection"))?;
                let owner = match projection {
                    StorageProjection::Field(owner, _)
                    | StorageProjection::Index(owner, _)
                    | StorageProjection::ByteOffset(owner, _) => owner,
                };
                let parent_key = match self.data.location(parent) {
                    (LocationRoot::Static(index), None) => AllocationKey::Static(index as usize),
                    (LocationRoot::ImportedStatic(def), None) => AllocationKey::ImportedStatic(def),
                    (LocationRoot::Referent(id), None) => AllocationKey::Referent(id),
                    _ => AllocationKey::Location(parent),
                };
                let id = self.allocation(owner, parent_key);
                let member = match projection {
                    StorageProjection::Field(owner, AggregateOp::Field(field)) => {
                        let Shape::Aggregate(_, nominal, ..) = self.typed.types.get(owner) else {
                            unreachable!()
                        };
                        let variants = self.typed.aggregates.variants(nominal);
                        let index = variants.partition_point(|variant| variant.fields.end <= field);
                        u64::from(field - variants[index].fields.start)
                    }
                    StorageProjection::Field(_, AggregateOp::TupleField(field)) => u64::from(field),
                    StorageProjection::Index(_, index) => index,
                    StorageProjection::ByteOffset(_, bytes) => {
                        return writeln!(writer, "origin=byte-offset:a{id}:{bytes} contents=alias");
                    }
                    StorageProjection::Field(_, AggregateOp::Constructor(_)) => {
                        return Err(Missing("constant allocation field").into());
                    }
                };
                writeln!(writer, "origin=projection:a{id}:{member} contents=alias")
            }
            AllocationKey::Referent(id) => {
                let Reference::Owned { value, .. } = self.data.reference(id)? else {
                    unreachable!()
                };
                if let Value::Text(text) = value {
                    write!(writer, "origin=literal bytes=")?;
                    for byte in self.data.bytes(text) {
                        write!(writer, "{byte:02x}")?;
                    }
                    writeln!(writer)
                } else {
                    let value = self.value(ty, value);
                    writeln!(writer, "origin=allocation contents=v{value}")
                }
            }
        }
    }
}
