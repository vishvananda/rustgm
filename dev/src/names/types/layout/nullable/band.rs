use super::{
    ALIGNED, Aggregates, Carrier, Graph, Layout, Layouts, Nominal, Nullable, REFERENCES, Record,
    Repr, TypeId, Types, align_up, compact,
};

impl Layouts {
    // An impossible variant takes no part in layout only if all its
    // fields also have size zero and byte alignment. Even an impossible
    // variant can impose storage or alignment on the enclosing enum.
    pub(super) fn single_payload(
        &mut self,
        types: &Types,
        aggregates: &Aggregates,
        graph: &Graph,
        ty: TypeId,
        nominal: &Nominal,
    ) -> Option<Layout> {
        let mut selected = None;
        for id in nominal.variants.clone() {
            let fields = aggregates.variants[id as usize].fields.clone();
            let mut absent = false;
            for field in fields {
                let layout = self.get(aggregates.field_type(ty, field))?;
                if layout.size != 0 || layout.align() != 1 {
                    absent = false;
                    break;
                }
                absent |= !layout.inhabited();
            }
            if !absent && selected.replace(id).is_some() {
                return None;
            }
        }
        let Some(id) = selected else {
            return Some(Layout {
                flags: super::ZERO_FIELDS,
                ..Layout::scalar(0)
            });
        };
        let fields = aggregates.variants[id as usize].fields.clone();
        let first = &aggregates.variants[nominal.variants.start as usize];
        let last = &aggregates.variants[(nominal.variants.end - 1) as usize];
        let all = first.fields.start..last.fields.end;
        let (applied, start) = self.nominal_offsets(types, aggregates, ty, nominal, &all);
        let base = start + (fields.start - all.start) as usize;
        let offsets = if applied {
            compact::Offsets::Applied(base)
        } else {
            compact::Offsets::Declared(base)
        };
        let fields_by_type = fields.clone().map(|field| aggregates.field_type(ty, field));
        let layout = self
            .compact_record(types, fields_by_type, offsets, 0)
            .ok()?
            .layout(0)?;
        self.sole_variants
            .get_or_insert_with(Box::default)
            .insert(ty, id);
        // No invalid value was spent to encode the absent variants.
        if layout.inhabited()
            && let Some(niche) = self.compact_carrier(types, aggregates, graph, ty, fields, layout)
        {
            self.carriers.insert(ty, niche);
        }
        Some(layout)
    }

    // An alternate variant may occupy space wholly before or wholly
    // after the tag word. Trial offsets are published only on success.
    pub(super) fn beside_carrier(
        &mut self,
        types: &Types,
        fields: impl ExactSizeIterator<Item = TypeId> + Clone,
        offsets: &mut [u64],
        carrier: Carrier,
        primary: Layout,
    ) -> Option<Layout> {
        if carrier.offset != 0 {
            let before = self
                .compact_record(types, fields.clone(), compact::Offsets::Trial(offsets), 0)
                .ok()?
                .layout(0)?;
            if before.size <= carrier.offset && before.align() <= primary.align() {
                return Some(before);
            }
        }
        let prefix = u32::try_from(carrier.offset + carrier.bytes(types) as u64).ok()?;
        let after = self
            .compact_record(types, fields, compact::Offsets::Trial(offsets), prefix)
            .ok()?
            .layout(0)?;
        (after.size <= primary.size && after.align() <= primary.align()).then_some(after)
    }

    pub(super) fn multi_niche(
        &mut self,
        types: &Types,
        aggregates: &Aggregates,
        graph: &Graph,
        ty: TypeId,
        nominal: &Nominal,
    ) -> Option<Layout> {
        // Only consider layouts where an untagged largest variant could
        // be smaller than even the byte-count lower bound for a direct tag.
        let mut largest = None;
        let mut payload = 0u64;
        for variant in nominal.variants.clone() {
            let fields = aggregates.variants[variant as usize].fields.clone();
            let mut alignment = 1;
            let mut bytes = 0u64;
            for field in fields {
                let layout = self.get(aggregates.field_type(ty, field))?;
                if !layout.inhabited() {
                    return None;
                }
                bytes = bytes.checked_add(layout.size)?;
                alignment = alignment.max(layout.align());
            }
            // The compact order groups equal alignments. Only the end
            // of an untagged payload needs padding.
            let size = align_up(bytes, alignment)?;
            if largest.is_none_or(|(_, previous, _)| size > previous) {
                largest = Some((variant, size, alignment));
            }
            payload = payload.max(bytes);
        }
        let (primary, size, align) = largest?;
        let direct_min = align_up(payload.checked_add(1)?, align)?;
        if direct_min <= size {
            return None;
        }
        let fields = aggregates.variants[primary as usize].fields.clone();
        let count = u32::try_from(nominal.variants.len() - 1).ok()?;
        let mut candidate = None;
        for field in fields.clone() {
            let field_ty = aggregates.field_type(ty, field);
            let layout = self.get(field_ty)?;
            if let Some(niche) = self.field_niche(types, aggregates, field_ty, layout, graph)
                && let Some((carrier, remaining)) = niche.reserve_count(types, count)
                && candidate.is_none_or(|(_, available, _, _)| niche.available(types) > available)
            {
                candidate = Some((field, niche.available(types), carrier, remaining));
            }
        }
        let (carrier_field, _, carrier, remaining) = candidate?;
        let first = &aggregates.variants[nominal.variants.start as usize];
        let last = &aggregates.variants[(nominal.variants.end - 1) as usize];
        let all = first.fields.start..last.fields.end;
        let mut inline = [0u64; 32];
        let mut wide;
        let offsets = if let Some(offsets) = inline.get_mut(..all.len()) {
            offsets
        } else {
            wide = vec![0; all.len()];
            wide.as_mut_slice()
        };
        let mut result = self.leading_record(
            types,
            aggregates,
            ty,
            fields.clone(),
            carrier_field,
            &mut offsets[(fields.start - all.start) as usize..(fields.end - all.start) as usize],
        )?;
        if result.size >= direct_min {
            return None;
        }
        for variant in nominal
            .variants
            .clone()
            .filter(|&variant| variant != primary)
        {
            let fields = aggregates.variants[variant as usize].fields.clone();
            let start = (fields.start - all.start) as usize;
            let alternative = self.beside_carrier(
                types,
                fields.clone().map(|id| aggregates.field_type(ty, id)),
                &mut offsets[start..start + fields.len()],
                carrier,
                result,
            )?;
            result.flags |= alternative.flags & (REFERENCES | ALIGNED);
        }
        let (specialized, start) = self.nominal_offsets(types, aggregates, ty, nominal, &all);
        let table = if specialized {
            &mut self.applied_field_offsets
        } else {
            &mut self.field_offsets
        };
        table[start..start + all.len()].copy_from_slice(offsets);
        self.nullable.insert(ty, Nullable { carrier, primary });
        if let Some(niche) = remaining {
            self.carriers.insert(ty, niche);
        }
        Some(result)
    }

    /// Put the field containing the niche first. Pack the others into
    /// scratch offsets, preserving their original field identities.
    pub(super) fn leading_record(
        &mut self,
        types: &Types,
        aggregates: &Aggregates,
        ty: TypeId,
        fields: std::ops::Range<u32>,
        first: u32,
        offsets: &mut [u64],
    ) -> Option<Layout> {
        let mut record = Record::new(0);
        record.field(self.get(aggregates.field_type(ty, first))?, Repr::default())?;
        let rest = (fields.start..fields.end - 1)
            .map(|id| aggregates.field_type(ty, id + u32::from(id >= first)));
        let layout = self
            .pack_fields(types, rest, compact::Offsets::Trial(offsets), record)
            .ok()?
            .layout(0)?;
        let index = (first - fields.start) as usize;
        offsets.copy_within(index..fields.len() - 1, index + 1);
        offsets[index] = 0;
        Some(layout)
    }
}
