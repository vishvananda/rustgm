//! Private Rust calling convention for small aggregate values.
use super::model::{Binary, Convert};
use super::{Address, Builder, Layout, Lower, Memory, Operand, Primitive, Shape, Slot, Ty, TypeId};
use crate::names::types::store::array_length;

fn abi_chunks(size: u64, align: u32) -> ([u8; 8], usize) {
    let max_chunk = match align {
        2 => 2u8,
        4 => 4u8,
        _ => 8u8,
    };
    let mut chunks = [0u8; 8];
    let mut len = 0;
    let mut rem = size;
    for chunk in [8u8, 4, 2, 1] {
        if chunk > max_chunk {
            continue;
        }
        while rem >= u64::from(chunk) {
            chunks[len] = chunk;
            len += 1;
            rem -= u64::from(chunk);
        }
    }
    (chunks, len)
}

fn chunk_ty(bytes: u8) -> Ty {
    match bytes {
        8 => Ty::I64,
        4 => Ty::U32,
        2 => Ty::U16,
        1 => Ty::U8,
        _ => unreachable!(),
    }
}

impl Lower<'_> {
    // A register load must cover only initialized fields. In particular,
    // never read padding, a union's inactive bytes or an enum payload.
    fn initialized_bits(&self, ty: TypeId) -> Option<u32> {
        let types = &self.source.types;
        let ty = types.revealed(ty).unwrap_or(ty);
        if let Some(layout) = self.layouts.get(ty) {
            if !layout.inhabited() {
                return None;
            }
            if layout.size == 0 {
                return Some(0);
            }
        }
        if self.wide_pointer(ty) {
            return Some(128);
        }
        let base = types.storage_base(ty);
        match types.get(base) {
            Shape::Primitive(Primitive::Integer(kind)) => Some(kind.width()),
            Shape::Primitive(Primitive::Char) => Some(32),
            Shape::Primitive(Primitive::Bool) => Some(8),
            Shape::Pointer(..) | Shape::Reference(..) | Shape::Function { .. } => Some(64),
            Shape::Array(element, length) => {
                let layout = self.layouts.get(base)?;
                let count = u32::try_from(array_length(length)).ok()?;
                let elem_bits = self.initialized_bits(element)?;
                let total = count.checked_mul(elem_bits)?;
                (u64::from(total) == layout.size.checked_mul(8)?).then_some(total)
            }
            Shape::Aggregate(..) | Shape::Tuple(_) => {
                if let Some(tag) = self.scalar_tag(base, true) {
                    return Some(tag.width());
                }
                self.integer_record(base).map(Ty::width)
            }
            _ => None,
        }
    }

    fn packed_nullable_16(
        &self,
        ty: TypeId,
        nullable: crate::names::types::layout::Nullable,
    ) -> bool {
        let Shape::Aggregate(_, id, ..) = self.source.types.get(ty) else {
            return false;
        };
        let aggregates = &self.source.aggregates;
        let nominal = &aggregates.nominals[id as usize];
        if !nominal.is_enum
            || nominal.is_union
            || nominal.repr.c
            || (nominal.projected_fields && !aggregates.has_applied_fields(ty))
        {
            return false;
        }
        let fields = aggregates.variants[nullable.primary as usize]
            .fields
            .clone();
        let bits = fields
            .map(|field| aggregates.field_type(ty, field))
            .try_fold(0u32, |acc, field| {
                acc.checked_add(self.initialized_bits(field)?)
            });
        bits == Some(128)
    }

    pub(super) fn integer_record(&self, ty: TypeId) -> Option<Ty> {
        let types = &self.source.types;
        let ty = types.revealed(ty).unwrap_or(ty);
        if self.wide_pointer(ty) {
            return Some(Ty::I128);
        }
        let shape = types.get(ty);
        if !matches!(
            shape,
            Shape::Tuple(_) | Shape::Aggregate(..) | Shape::Array(..)
        ) {
            return None;
        }
        let layout = self.layouts.get(ty)?;
        if !layout.inhabited() {
            return None;
        }
        let word = match layout.size {
            1 => Ty::U8,
            2 => Ty::U16,
            4 => Ty::U32,
            8 => Ty::I64,
            16 => Ty::I128,
            _ => return None,
        };
        let add = |bits: u32, field| bits.checked_add(self.initialized_bits(field)?);
        let bits = match shape {
            Shape::Tuple(fields) => types.lists.get(fields).iter().copied().try_fold(0, add)?,
            Shape::Array(element, length) => {
                let count = u32::try_from(array_length(length)).ok()?;
                count.checked_mul(self.initialized_bits(element)?)?
            }
            Shape::Aggregate(_, id, ..) => {
                let aggregates = &self.source.aggregates;
                let nominal = &aggregates.nominals[id as usize];
                if nominal.is_enum
                    || nominal.is_union
                    || nominal.projected_fields && !aggregates.has_applied_fields(ty)
                    || layout.vector()
                {
                    return None;
                }
                aggregates
                    .variants(id)
                    .first()?
                    .fields
                    .clone()
                    .map(|i| aggregates.field_type(ty, i))
                    .try_fold(0, add)?
            }
            _ => return None,
        };
        (bits == word.width()).then_some(word)
    }

    fn compact_aggregate_field_ok(&self, ty: TypeId, depth: u8) -> bool {
        if depth > 16 {
            return false;
        }
        let types = &self.source.types;
        let ty = types.revealed(ty).unwrap_or(ty);
        if let Some(layout) = self.layouts.get(ty) {
            if !layout.inhabited() || layout.size == 0 {
                return true;
            }
            if layout.vector() {
                return layout.size == 16;
            }
        }
        if self.wide_pointer(ty) {
            return true;
        }
        let base = types.storage_base(ty);
        match types.get(base) {
            Shape::Primitive(Primitive::Float(kind)) => {
                matches!(Ty::float(kind), Ty::F32 | Ty::F64)
            }
            Shape::Primitive(Primitive::Integer(_) | Primitive::Char | Primitive::Bool)
            | Shape::Pointer(..)
            | Shape::Reference(..)
            | Shape::Function { .. }
            | Shape::Never => true,
            Shape::Tuple(fields) => types
                .lists
                .get(fields)
                .iter()
                .all(|&field| self.compact_aggregate_field_ok(field, depth + 1)),
            Shape::Array(element, _) => self.compact_aggregate_field_ok(element, depth + 1),
            Shape::Aggregate(_, id, ..) => {
                let aggregates = &self.source.aggregates;
                let nominal = &aggregates.nominals[id as usize];
                if nominal.projected_fields && !aggregates.has_applied_fields(base) {
                    return false;
                }
                if nominal.is_union {
                    // A union has no active-field tag. Every permitted
                    // write must provide the entire word as scalar bits.
                    let Some(layout) = self.layouts.get(base) else {
                        return false;
                    };
                    return aggregates.variants(id).iter().all(|variant| {
                        variant.fields.clone().all(|field| {
                            let field = types.storage_base(aggregates.field_type(base, field));
                            let bits = match types.get(field) {
                                Shape::Primitive(Primitive::Float(kind)) => {
                                    Some(Ty::float(kind).width())
                                }
                                _ => self.initialized_bits(field),
                            };
                            bits.is_some_and(|width| u64::from(width) == layout.size * 8)
                        })
                    });
                }
                aggregates.variants(id).iter().all(|variant| {
                    variant.fields.clone().all(|field| {
                        self.compact_aggregate_field_ok(
                            aggregates.field_type(base, field),
                            depth + 1,
                        )
                    })
                })
            }
            _ => false,
        }
    }

    // Float and vector newtypes keep their register class through
    // nested wrappers. Ignore ZSTs, but stop at padding, multiple
    // leaves, a union, an enum or an unresolved substitution.
    fn register_leaf(&self, ty: TypeId, size: u64) -> Option<Ty> {
        let types = &self.source.types;
        let aggregates = &self.source.aggregates;
        let mut ty = ty;
        for _ in 0..16 {
            ty = types.storage_base(types.revealed(ty).unwrap_or(ty));
            let layout = self.layouts.get(ty)?;
            if layout.size != size {
                return None;
            }
            if layout.vector() {
                return (size == 16).then_some(Ty::V128);
            }
            let stored = |field| {
                self.layouts
                    .get(field)
                    .is_some_and(|layout| layout.size != 0)
            };
            ty = match types.get(ty) {
                Shape::Primitive(Primitive::Float(kind)) => {
                    return matches!(size, 4 | 8).then(|| Ty::float(kind));
                }
                Shape::Array(element, length) if array_length(length) == 1 => element,
                Shape::Tuple(list) => types
                    .lists
                    .get(list)
                    .iter()
                    .copied()
                    .find(|&field| stored(field))?,
                Shape::Aggregate(_, id, ..) => {
                    let nominal = &aggregates.nominals[id as usize];
                    if nominal.is_union
                        || nominal.is_enum
                        || nominal.projected_fields && !aggregates.has_applied_fields(ty)
                    {
                        return None;
                    }
                    aggregates
                        .variants(id)
                        .first()?
                        .fields
                        .clone()
                        .map(|id| aggregates.field_type(ty, id))
                        .find(|&field| stored(field))?
                }
                _ => return None,
            };
        }
        None
    }

    fn compact_aggregate_tag(&self, ty: TypeId) -> Option<Ty> {
        let types = &self.source.types;
        let ty = types.revealed(ty).unwrap_or(ty);
        if !matches!(
            types.get(ty),
            Shape::Tuple(_) | Shape::Aggregate(..) | Shape::Array(..)
        ) {
            return None;
        }
        let layout = self.layouts.get(ty)?;
        if !layout.inhabited() || layout.size == 0 || layout.size > 16 {
            return None;
        }
        if matches!(layout.size, 4 | 8 | 16)
            && let Some(leaf) = self.register_leaf(ty, layout.size)
        {
            return Some(leaf);
        }
        if !self.compact_aggregate_field_ok(ty, 0) {
            return None;
        }
        match layout.size {
            1 => Some(Ty::U8),
            2 => Some(Ty::U16),
            3..=4 => Some(Ty::U32),
            5..=8 => Some(Ty::I64),
            9..=16 => Some(Ty::I128),
            _ => None,
        }
    }

    pub(super) fn abi_tag(&self, ty: TypeId) -> Option<Ty> {
        if let Some(tag) = self.scalar_tag(ty, self.program.hosted()) {
            return Some(tag);
        }
        if self.program.hosted() {
            return self
                .integer_record(ty)
                .or_else(|| self.compact_aggregate_tag(ty));
        }
        None
    }

    pub(super) fn exact_abi_size(&self, ty: TypeId) -> bool {
        let Some(layout) = self.object_layout(ty) else {
            return true;
        };
        self.abi_tag(ty)
            .is_some_and(|tag| layout.size == u64::from(tag.width() / 8))
    }

    pub(super) fn needs_abi_zero(&self, ty: TypeId) -> bool {
        if !self.program.hosted() {
            return false;
        }
        let Some(layout) = self.object_layout(ty) else {
            return false;
        };
        let Some(tag) = self.abi_tag(ty) else {
            return false;
        };
        if matches!(tag, Ty::F32 | Ty::F64 | Ty::V128) {
            return false;
        }
        self.initialized_bits(ty)
            .is_none_or(|bits| u64::from(bits) != layout.size * 8)
    }

    pub(super) fn zero_abi_slot(
        build: &mut Builder,
        slot: Slot,
        layout: Layout,
        head: Option<(u32, u128)>,
    ) -> bool {
        let (chunks, count) = abi_chunks(layout.size, layout.align());
        let base = Address::slot(slot, layout.align());
        let zero = build.int(0);
        let merged = head.filter(|&(width, _)| width <= u32::from(chunks[0]) * 8);
        let mut offset = 0u64;
        for (i, &bytes) in chunks[..count].iter().enumerate() {
            let addr = base.offset(build, offset);
            let value = if i == 0
                && let Some((_, bits)) = merged
            {
                build.int(bits)
            } else {
                zero
            };
            build.store_memory(chunk_ty(bytes), value, addr.memory);
            offset += u64::from(bytes);
        }
        merged.is_some()
    }

    pub(super) fn abi_load_memory(
        &self,
        build: &mut Builder,
        ty: TypeId,
        tag: Ty,
        memory: Memory,
        align: u32,
    ) -> Operand {
        let Some(layout) = self.object_layout(ty) else {
            return build.load_memory(tag, memory);
        };
        let width = u64::from(tag.width() / 8);
        if layout.size == width {
            return build.load_memory(tag, memory);
        }
        if build.widen_slot(memory, layout.size, width) {
            // A preceding exact-size copy need not initialize the spare
            // register bytes. They are outside the Rust object's layout.
            let end = Address {
                memory,
                align,
                metadata: None,
            };
            let zero = build.int(0);
            let mut offset = layout.size;
            let (padding, count) = abi_chunks(width - offset, align);
            for &bytes in &padding[..count] {
                let address = end.offset(build, offset);
                build.store_memory(chunk_ty(bytes), zero, address.memory);
                offset += u64::from(bytes);
            }
            return build.load_memory(tag, memory);
        }
        let (chunks, count) = abi_chunks(layout.size, layout.align());
        let base = Address {
            memory,
            align,
            metadata: None,
        };
        let pack = |build: &mut Builder, word: Ty, start: u64, end: u64| -> Option<Operand> {
            let mut offset = 0u64;
            let mut acc = None;
            for &bytes in &chunks[..count] {
                let next = offset + u64::from(bytes);
                if offset >= start && next <= end {
                    let chunk = chunk_ty(bytes);
                    let addr = base.offset(build, offset);
                    let loaded = build.load_memory(chunk, addr.memory);
                    let widened = if chunk == word {
                        loaded
                    } else {
                        build.convert(Convert::ZExt, word, chunk, loaded)
                    };
                    let bit = (offset - start) * 8;
                    let shifted = if bit == 0 {
                        widened
                    } else {
                        let shift = build.int(u128::from(bit));
                        build.binary(Binary::Shl, word, widened, shift)
                    };
                    acc = Some(match acc {
                        Some(prev) => build.binary(Binary::Or, word, prev, shifted),
                        None => shifted,
                    });
                }
                offset = next;
            }
            acc
        };
        if tag == Ty::I128 {
            let lo = pack(build, Ty::I64, 0, 8).unwrap_or_else(|| build.int(0));
            let lo128 = build.convert(Convert::ZExt, Ty::I128, Ty::I64, lo);
            if let Some(hi) = pack(build, Ty::I64, 8, 16) {
                let hi128 = build.convert(Convert::ZExt, Ty::I128, Ty::I64, hi);
                let shift = build.int(64);
                let shifted = build.binary(Binary::Shl, Ty::I128, hi128, shift);
                build.binary(Binary::Or, Ty::I128, lo128, shifted)
            } else {
                lo128
            }
        } else {
            pack(build, tag, 0, layout.size).unwrap_or_else(|| build.int(0))
        }
    }

    pub(super) fn abi_load_slot(
        &self,
        build: &mut Builder,
        ty: TypeId,
        tag: Ty,
        slot: Slot,
    ) -> Operand {
        self.abi_load_memory(build, ty, tag, Memory::Slot(slot), self.slot_alignment(ty))
    }

    pub(super) fn abi_store_memory(
        &self,
        build: &mut Builder,
        ty: TypeId,
        tag: Ty,
        value: Operand,
        memory: Memory,
        align: u32,
    ) {
        let Some(layout) = self.object_layout(ty) else {
            build.store_memory(tag, value, memory);
            return;
        };
        let width = u64::from(tag.width() / 8);
        if layout.size == width || build.widen_slot(memory, layout.size, width) {
            build.store_memory(tag, value, memory);
            return;
        }
        let (chunks, count) = abi_chunks(layout.size, layout.align());
        let base = Address {
            memory,
            align,
            metadata: None,
        };
        let unpack = |build: &mut Builder, word: Ty, src: Operand, start: u64, end: u64| {
            let mut offset = 0u64;
            for &bytes in &chunks[..count] {
                let next = offset + u64::from(bytes);
                if offset >= start && next <= end {
                    let chunk = chunk_ty(bytes);
                    let bit = (offset - start) * 8;
                    let shifted = if bit == 0 {
                        src
                    } else {
                        let shift = build.int(u128::from(bit));
                        build.binary(Binary::UShr, word, src, shift)
                    };
                    let piece = if chunk == word {
                        shifted
                    } else {
                        build.convert(Convert::Trunc, chunk, word, shifted)
                    };
                    let addr = base.offset(build, offset);
                    build.store_memory(chunk, piece, addr.memory);
                }
                offset = next;
            }
        };
        if tag == Ty::I128 {
            let lo = build.convert(Convert::Trunc, Ty::I64, Ty::I128, value);
            unpack(build, Ty::I64, lo, 0, 8);
            if layout.size > 8 {
                let shift = build.int(64);
                let hi_shifted = build.binary(Binary::UShr, Ty::I128, value, shift);
                let hi = build.convert(Convert::Trunc, Ty::I64, Ty::I128, hi_shifted);
                unpack(build, Ty::I64, hi, 8, 16);
            }
        } else {
            unpack(build, tag, value, 0, layout.size);
        }
    }

    pub(super) fn abi_store_slot(
        &self,
        build: &mut Builder,
        ty: TypeId,
        tag: Ty,
        value: Operand,
        slot: Slot,
    ) {
        self.abi_store_memory(
            build,
            ty,
            tag,
            value,
            Memory::Slot(slot),
            self.slot_alignment(ty),
        );
    }

    pub(super) fn declared_tag(&self, ty: TypeId) -> Option<Ty> {
        self.scalar_tag(ty, false)
    }

    fn scalar_tag(&self, ty: TypeId, compact: bool) -> Option<Ty> {
        if let Some(&carrier) = self.layouts.transparent_pointers.get(&ty) {
            return Some(self.carrier_type(carrier));
        }
        if let Some(nullable) = self.layouts.nullable.get(&ty) {
            let native = self.carrier_type(nullable.carrier.base);
            let layout = self.layouts.get(ty)?;
            if layout.size == u64::from(native.width().div_ceil(8)) {
                return Some(native);
            }
            if compact && layout.size == 16 && self.packed_nullable_16(ty, *nullable) {
                return Some(Ty::I128);
            }
            return None;
        }
        let Shape::Aggregate(_, id, _, _) = self.source.types.get(ty) else {
            return None;
        };
        let nominal = &self.source.aggregates.nominals[id as usize];
        // A joined Rust enum can be just its tag even with data variants,
        // for example Result<(), Zst>. Other boundaries keep the declared ABI.
        let declared =
            nominal.variants_info.fieldless && (nominal.repr.integer.is_some() || nominal.repr.c);
        let joined = compact && nominal.is_enum && !nominal.repr.c;
        if !declared && !joined {
            return None;
        }
        let layout = self.layouts.get(ty)?;
        let tag = layout.tag?;
        (u64::from(tag.width() / 8) == layout.size).then(|| super::integer(tag).0)
    }
}
