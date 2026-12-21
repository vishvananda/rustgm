mod band;

use crate::names::source_bindings::Role;

use super::super::patterns::ranks;
use super::super::type_patterns::PatternId;
use super::{
    ALIGNED, Aggregates, Graph, INHABITED, IntType, Layout, Layouts, Nominal, NonZeroU32,
    Primitive, REFERENCES, Record, Repr, Shape, TypeId, Types, ZERO_FIELDS, align_up, compact,
    primitive_size,
};

#[derive(Clone, Copy)]
pub(in crate::names::types) struct Nullable {
    pub(in crate::names::types) carrier: Carrier,
    pub(in crate::names::types) primary: u32,
}

impl Nullable {
    pub(in crate::names::types) fn encoded(
        self,
        first: u32,
        variant: u32,
        width: u32,
    ) -> Option<u128> {
        if variant == self.primary {
            return None;
        }
        let rank = variant - first - u32::from(variant > self.primary);
        let mask = u128::MAX >> (128 - width);
        Some(self.carrier.invalid().wrapping_add(u128::from(rank)) & mask)
    }

    pub(in crate::names::types) fn decoded(
        self,
        variants: std::ops::Range<u32>,
        bits: u128,
        width: u32,
    ) -> u32 {
        let mask = u128::MAX >> (128 - width);
        let rank = bits.wrapping_sub(self.carrier.invalid()) & mask;
        let Ok(rank) = u32::try_from(rank) else {
            return self.primary;
        };
        if rank >= variants.end - variants.start - 1 {
            return self.primary;
        }
        let variant = variants.start + rank;
        variant + u32::from(variant >= self.primary)
    }
}

#[derive(Clone, Copy)]
pub(in crate::names::types) struct Carrier {
    pub(in crate::names::types) base: TypeId,
    invalid: [u8; 16],
}

impl Carrier {
    fn new(base: TypeId, invalid: u128) -> Self {
        Self {
            base,
            invalid: invalid.to_ne_bytes(),
        }
    }

    pub(in crate::names::types) fn invalid(self) -> u128 {
        u128::from_ne_bytes(self.invalid)
    }

    pub(in crate::names::types) fn bytes(self, types: &Types) -> usize {
        match types.get(self.base) {
            Shape::Primitive(kind) => primitive_size(kind) as usize,
            Shape::Pointer(..) | Shape::Reference(..) | Shape::Function { .. } => 8,
            _ => unreachable!(),
        }
    }
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<Carrier>() == 20);
#[cfg(test)]
const _: () = assert!(std::mem::size_of::<Nullable>() == 24);

#[derive(Clone, Copy)]
pub(super) enum Niche {
    Single(Carrier),
    Boolean,
    Scalar {
        base: TypeId,
        start: [u8; 16],
        end: [u8; 16],
    },
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<Niche>() == 40);

impl Niche {
    fn scalar(base: TypeId, start: u128, end: u128) -> Self {
        Self::Scalar {
            base,
            start: start.to_ne_bytes(),
            end: end.to_ne_bytes(),
        }
    }

    fn reserve(self, types: &Types) -> Option<(Carrier, Option<Self>)> {
        self.reserve_count(types, 1)
    }

    fn reserve_count(self, types: &Types, count: u32) -> Option<(Carrier, Option<Self>)> {
        let (base, start, end) = match self {
            Self::Single(carrier) => return (count == 1).then_some((carrier, None)),
            Self::Boolean => {
                if count > 254 {
                    return None;
                }
                let storage = Primitive::Integer(IntType::U8).ty();
                let rest = (count < 254).then(|| Self::scalar(storage, 0, u128::from(1 + count)));
                return Some((Carrier::new(storage, 2), rest));
            }
            Self::Scalar { base, start, end } => {
                (base, u128::from_ne_bytes(start), u128::from_ne_bytes(end))
            }
        };
        let Shape::Primitive(kind) = types.get(base) else {
            unreachable!()
        };
        let width = primitive_size(kind) * 8;
        let mask = u128::MAX >> (128 - width);
        let count = u128::from(count);
        let edge = invalid_value(start, end, width)?;
        let available = start.wrapping_sub(end).wrapping_sub(1) & mask;
        if count > available {
            return None;
        }
        let (invalid, start, end) = if edge == start.wrapping_sub(1) & mask {
            let invalid = start.wrapping_sub(count) & mask;
            (invalid, invalid, end)
        } else {
            (edge, start, end.wrapping_add(count) & mask)
        };
        let remaining = invalid_value(start, end, width).map(|_| Self::scalar(base, start, end));
        Some((Carrier::new(base, invalid), remaining))
    }
}

impl Layouts {
    pub(super) fn pattern_carrier(
        &mut self,
        types: &Types,
        ty: TypeId,
        base: TypeId,
        domain: Option<PatternId>,
    ) -> super::Result<()> {
        let raw = types.storage_base(base);
        let carrier = if let Some(domain) = domain {
            let Shape::Primitive(primitive) = types.get(raw) else {
                unreachable!()
            };
            let width = match primitive {
                Primitive::Integer(kind) => kind.width(),
                Primitive::Char => 32,
                _ => unreachable!(),
            };
            let (start, end) = types
                .type_patterns
                .as_ref()
                .ok_or(super::Missing("type patterns"))?
                .get(domain)
                .bounds();
            let start = ranks::bits(primitive, start);
            let end = ranks::bits(primitive, end);
            invalid_value(start, end, width).map(|_| Niche::scalar(raw, start, end))
        } else {
            match types.get(raw) {
                Shape::Pointer(..)
                | Shape::Reference(..)
                | Shape::Function { .. }
                | Shape::Primitive(Primitive::Integer(_) | Primitive::Bool | Primitive::Char) => {
                    Some(Niche::Single(Carrier::new(raw, 0)))
                }
                _ => self.scalar_niche(types, base, false),
            }
        };
        if let Some(carrier) = carrier {
            self.carriers.insert(ty, carrier);
        }
        Ok(())
    }

    pub(super) fn nullable_enum(
        &mut self,
        types: &Types,
        aggregates: &Aggregates,
        graph: &Graph,
        ty: TypeId,
        index: u32,
    ) -> Option<Layout> {
        let nominal = &aggregates.nominals[index as usize];
        let repr = nominal.repr;
        if !nominal.is_enum
            || repr.c
            || repr.rust && !graph.compact_layout()
            || repr.transparent
            || repr.integer.is_some()
            || repr.align != 0
            || repr.packed != 0
            || nominal.discriminants.explicit
        {
            return None;
        }
        let [first, second] = aggregates.variants(index) else {
            return if graph.compact_layout()
                && !nominal.variants_info.fieldless
                && nominal.variants.len() > 2
            {
                self.multi_niche(types, aggregates, graph, ty, nominal)
            } else {
                None
            };
        };
        let source = source_enum_layout(types, graph, ty);
        let is_empty = |mut fields: std::ops::Range<u32>| {
            fields.all(|field| {
                self.get(aggregates.field_type(ty, field))
                    .is_some_and(|layout| {
                        layout.size == 0
                            && layout.align() == 1
                            && (layout.inhabited() || graph.compact_layout())
                    })
            })
        };
        let empty = |variant: &super::super::aggregates::Variant| {
            variant.fields.is_empty() || source && is_empty(variant.fields.clone())
        };
        let first_empty = empty(first);
        let second_empty = empty(second);
        let candidates: &[(bool, bool)] = match (first_empty, second_empty) {
            (true, false) => &[(false, true)],
            (false, true) => &[(true, true)],
            (false, false) if graph.compact_layout() => &[(true, false), (false, false)],
            _ => return None,
        };
        let source_option = graph.role(Role::Option).is_some_and(|option| {
            matches!(types.get(ty), Shape::Aggregate(definition, ..) if definition == option)
        });
        let prelude_option =
            source_option || aggregates.prelude_option == NonZeroU32::new(index + 1);
        for &(from_first, alternate_empty) in candidates {
            let (payload, alternate) = if from_first {
                (first, second)
            } else {
                (second, first)
            };
            let Some((mut layout, niche)) = self.niche_payload(
                types,
                aggregates,
                ty,
                (&payload.fields, graph, source),
                prelude_option,
            ) else {
                continue;
            };
            let Some((carrier, remaining)) = niche.reserve(types) else {
                continue;
            };
            if !alternate_empty
                && self
                    .place_niche_alternate(
                        types,
                        aggregates,
                        ty,
                        nominal,
                        &alternate.fields,
                        (u32::try_from(carrier.bytes(types)).ok()?, &mut layout),
                    )
                    .is_none()
            {
                continue;
            }
            let primary = nominal.variants.start + u32::from(!from_first);
            self.nullable.insert(ty, Nullable { carrier, primary });
            // An impossible alternative such as Result<Infallible, E>::Ok
            // never consumes a tag. Its enclosing enum may use that value.
            if alternate_empty
                && graph.compact_layout()
                && alternate.fields.clone().any(|field| {
                    self.get(aggregates.field_type(ty, field))
                        .is_some_and(|layout| !layout.inhabited())
                })
            {
                self.carriers.insert(ty, niche);
            } else if source && let Some(remaining) = remaining {
                self.carriers.insert(ty, remaining);
            }
            layout.flags |= INHABITED;
            if alternate_empty {
                layout.flags |= ZERO_FIELDS;
            }
            return Some(layout);
        }
        None
    }

    fn niche_payload(
        &mut self,
        types: &Types,
        aggregates: &Aggregates,
        ty: TypeId,
        (fields, graph, source): (&std::ops::Range<u32>, &Graph, bool),
        prelude_option: bool,
    ) -> Option<(Layout, Niche)> {
        let mut carrier = None;
        let mut record = Record::new(0);
        for index in fields.clone() {
            let field = aggregates.field_type(ty, index);
            let layout = self.get(field)?;
            if source && !layout.inhabited() {
                return None;
            }
            record.include(layout);
            if layout.size == 0 && layout.align() == 1 {
                continue;
            }
            if carrier.is_some() {
                return None;
            }
            // Source enums use the specialized payload's layout. Legacy
            // enums outside the prelude Option use the declaration niche.
            let declared = aggregates.fields[index as usize].ty;
            if !source && !prelude_option && types.has_parameters(declared) {
                self.scalar_niche(types, declared, false)?;
            }
            carrier = Some(self.field_niche(types, aggregates, field, layout, graph)?);
            record.size = layout.size;
            record.align = layout.align();
        }
        Some((record.layout(0)?, carrier?))
    }

    fn place_niche_alternate(
        &mut self,
        types: &Types,
        aggregates: &Aggregates,
        ty: TypeId,
        nominal: &Nominal,
        fields: &std::ops::Range<u32>,
        (prefix, layout): (u32, &mut Layout),
    ) -> Option<()> {
        // The niche is at byte zero. An alternate payload may use the
        // space after the carrier, but cannot expand the shared storage.
        let mut inline = [0u64; 8];
        let mut wide;
        let offsets = if let Some(offsets) = inline.get_mut(..fields.len()) {
            offsets
        } else {
            wide = vec![0; fields.len()];
            wide.as_mut_slice()
        };
        let mut record = Record::new(prefix);
        for (field, offset) in fields.clone().zip(offsets.iter_mut()) {
            let item = self.get(aggregates.field_type(ty, field))?;
            if !item.inhabited() {
                return None;
            }
            *offset = record.field(item, Repr::default())?;
        }
        let alternate = record.layout(0)?;
        if alternate.size > layout.size || alternate.align() > layout.align() {
            return None;
        }
        layout.flags |= alternate.flags & (REFERENCES | ALIGNED);
        let first = &aggregates.variants[nominal.variants.start as usize];
        let last = &aggregates.variants[(nominal.variants.end - 1) as usize];
        let all = first.fields.start..last.fields.end;
        let (specialized, start) = self.nominal_offsets(types, aggregates, ty, nominal, &all);
        let first = start + (fields.start - all.start) as usize;
        let table = if specialized {
            &mut self.applied_field_offsets
        } else {
            &mut self.field_offsets
        };
        table[first..first + fields.len()].copy_from_slice(offsets);
        Some(())
    }

    // A compact enum can test the invalid values of a leading field.
    // Prefer the current order. Try one packing with a different leading
    // field only if that can expose a niche without growing the record.
    fn compact_carrier(
        &mut self,
        types: &Types,
        aggregates: &Aggregates,
        graph: &Graph,
        ty: TypeId,
        fields: std::ops::Range<u32>,
        record: Layout,
    ) -> Option<Niche> {
        let mut candidate: Option<(u32, u32, Niche)> = None;
        let mut movable = true;
        for field in fields.clone() {
            let field_ty = aggregates.field_type(ty, field);
            let layout = self.get(field_ty)?;
            if layout.size == 0 {
                movable = false;
                continue;
            }
            let offset = self.field_offset(ty, field);
            if offset == 0 {
                if let Some(niche) = self.field_niche(types, aggregates, field_ty, layout, graph) {
                    return Some(niche);
                }
            } else if movable
                && candidate.is_none_or(|(align, ..)| layout.align() > align)
                && let Some(niche) = self.field_niche(types, aggregates, field_ty, layout, graph)
            {
                candidate = Some((layout.align(), field, niche));
            }
        }
        if !movable {
            return None;
        }
        let (_, field, niche) = candidate?;
        let mut inline = [0u64; 16];
        let mut wide;
        let trial = if let Some(offsets) = inline.get_mut(..fields.len()) {
            offsets
        } else {
            wide = vec![0; fields.len()];
            wide.as_mut_slice()
        };
        let packed = self.leading_record(types, aggregates, ty, fields.clone(), field, trial)?;
        if packed.size != record.size || packed.align() != record.align() {
            return None;
        }
        let offsets = if let Some(&(start, base)) = self.applied_offsets.get(&ty) {
            &mut self.applied_field_offsets[(start + fields.start - base) as usize..]
        } else {
            &mut self.field_offsets[fields.start as usize..]
        };
        offsets[..fields.len()].copy_from_slice(trial);
        Some(niche)
    }

    pub(super) fn record_carrier(
        &mut self,
        types: &Types,
        aggregates: &Aggregates,
        ty: TypeId,
        index: u32,
        graph: &Graph,
        record: Layout,
    ) {
        let nominal = &aggregates.nominals[index as usize];
        let repr = nominal.repr;
        let ordinary = graph.has_source_sysroot()
            && !nominal.is_enum
            && !repr.simd
            && repr.packed == 0
            && repr.align == 0;
        if nominal.is_union || !(repr.transparent || ordinary) {
            return;
        }
        let [variant] = aggregates.variants(index) else {
            return;
        };
        if graph.compact_layout()
            && !repr.c
            && !repr.transparent
            && types.sized(nominal.ty)
            && variant.fields.len() > 1
        {
            if let Some(niche) =
                self.compact_carrier(types, aggregates, graph, ty, variant.fields.clone(), record)
            {
                self.carriers.insert(ty, niche);
            }
            return;
        }
        let mut fields = variant.fields.clone();
        while let Some(field) = fields.next() {
            let field_ty = aggregates.field_type(ty, field);
            let Some(layout) = self.get(field_ty) else {
                // A foreign or dynamically sized field can contribute a
                // storage prefix without supplying a scalar niche.
                return;
            };
            if layout.size == 0 && layout.align() == 1 {
                continue;
            }
            if repr.transparent
                && let Some(restriction) = aggregates.restrictions.get(&index)
                && restriction.start == Some(1)
            {
                let max = match types.get(field_ty) {
                    Shape::Primitive(Primitive::Integer(kind)) if !kind.is_signed() => {
                        Some(u128::MAX >> (128 - kind.width()))
                    }
                    Shape::Pointer(..) if restriction.non_null => Some(u64::MAX.into()),
                    _ => None,
                };
                if let Some(max) = max
                    && restriction.end.is_none_or(|end| end == max)
                {
                    self.required_nonzero.insert(field, field_ty);
                    self.carriers
                        .insert(ty, Niche::Single(Carrier::new(field_ty, 0)));
                    return;
                }
            }
            if let Some(carrier) = self.field_niche(types, aggregates, field_ty, layout, graph)
                // C records preserve declaration order. Their first nonempty
                // field starts at byte zero, so its niche remains accessible
                // even when other fields occupy the rest of the payload.
                && (repr.transparent || repr.c
                    || fields.all(|field| {
                        self.get(aggregates.field_type(ty, field))
                            .is_some_and(|layout| layout.size == 0 && layout.align() == 1)
                    }))
            {
                self.carriers.insert(ty, carrier);
            }
            return;
        }
    }

    fn field_niche(
        &mut self,
        types: &Types,
        aggregates: &Aggregates,
        ty: TypeId,
        layout: Layout,
        graph: &Graph,
    ) -> Option<Niche> {
        // The producer can construct Option<Hidden> and expose it as
        // Option<impl Trait>. The size and alignment already come from
        // Hidden. Its invalid patterns must select the same payload.
        let mut ty = types.revealed(ty).unwrap_or(ty);
        let mut layout = layout;
        // The element at byte zero has the same invalid patterns in a
        // nonempty array or tuple as it has on its own. Follow the physical
        // offsets, since a compact tuple may reorder its prefix.
        while graph.compact_layout() && layout.size != 0 && layout.inhabited() {
            let first = match types.get(ty) {
                Shape::Array(element, _) => element,
                Shape::Tuple(list) => {
                    let fields = types.lists.get(list);
                    let offsets = &self.tuple_offsets[layout.tuple_start as usize..];
                    fields
                        .iter()
                        .copied()
                        .zip(offsets)
                        .find_map(|(field, &offset)| {
                            (offset == 0 && self.get(field)?.size != 0).then_some(field)
                        })?
                }
                _ => break,
            };
            ty = types.revealed(first).unwrap_or(first);
            layout = self.get(ty)?;
        }
        // The data word of a wide reference is non-null independently of
        // the slice length or vtable stored in its other word.
        if graph.compact_layout() && matches!(types.get(ty), Shape::Reference(..)) {
            return Some(Niche::Single(Carrier::new(ty, 0)));
        }
        if let Some(niche) = self.scalar_niche(types, ty, graph.has_source_sysroot()) {
            return Some(niche);
        }
        let tag = layout.tag.filter(|_| graph.compact_layout())?;
        let Shape::Aggregate(_, index, _, _) = types.get(ty) else {
            return None;
        };
        let nominal = &aggregates.nominals[index as usize];
        let repr = nominal.repr;
        if !nominal.is_enum
            || repr.c
            || repr.transparent
            || repr.integer.is_some() && !nominal.variants_info.fieldless
        {
            return None;
        }
        // A direct Rust tag starts at byte zero. Derive its invalid band
        // only when a parent needs it. For ordinal discriminants the band
        // is constant time. Cache explicit ranges, including full ones.
        let mask = u128::MAX >> (128 - tag.width());
        let sign = if tag.is_signed() {
            1u128 << (tag.width() - 1)
        } else {
            0
        };
        let (start, end) = compact::tag_range(
            nominal,
            |variant| aggregates.discriminant(variant),
            |bits| (bits & mask) ^ sign,
        )?;
        let niche = Niche::scalar(Primitive::Integer(tag).ty(), start ^ sign, end ^ sign);
        if nominal.discriminants.explicit {
            self.carriers.insert(ty, niche);
        }
        Some(niche)
    }

    fn scalar_niche(&self, types: &Types, ty: TypeId, source: bool) -> Option<Niche> {
        match types.get(ty) {
            Shape::Reference(_, _, referent) if types.thin_pointee(referent) => {
                Some(Niche::Single(Carrier::new(ty, 0)))
            }
            Shape::Function { .. } => Some(Niche::Single(Carrier::new(ty, 0))),
            // The tag needs access to all payload bytes, including bit
            // patterns outside the range of the logical scalar type.
            Shape::Primitive(Primitive::Bool) if source => Some(Niche::Boolean),
            Shape::Primitive(Primitive::Char) if source => Some(Niche::scalar(
                Primitive::Integer(IntType::U32).ty(),
                0,
                0x0010_ffff,
            )),
            _ => self.carriers.get(&ty).copied(),
        }
    }
}

fn source_enum_layout(types: &Types, graph: &Graph, ty: TypeId) -> bool {
    graph.has_source_sysroot()
        || matches!(types.get(ty), Shape::Aggregate(def, ..) if graph.portable_declaration(def))
}

fn invalid_value(start: u128, end: u128, width: u32) -> Option<u128> {
    let mask = u128::MAX >> (128 - width);
    let above = end.wrapping_add(1) & mask;
    if above == start {
        return None;
    }
    let below = start.wrapping_sub(1) & mask;
    let distance = |value: u128| value.min(value.wrapping_neg() & mask);
    // Rust's scalar layout reserves from the edge closest to zero.
    Some(if distance(below) <= distance(above) {
        below
    } else {
        above
    })
}
