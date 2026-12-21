use super::{
    ALIGNED, Aggregates, Graph, Layout, Layouts, Nominal, Nullable, REFERENCES, Record, Repr,
    TypeId, Types, align_up, compact,
};

impl Layouts {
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
                && candidate.is_none_or(|(_, prefix, _, _)| carrier.bytes(types) < prefix)
            {
                candidate = Some((field, carrier.bytes(types), carrier, remaining));
            }
        }
        let (carrier_field, prefix, carrier, remaining) = candidate?;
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
            let alternative = self
                .compact_record(
                    types,
                    fields.clone().map(|id| aggregates.field_type(ty, id)),
                    compact::Offsets::Trial(&mut offsets[start..start + fields.len()]),
                    u32::try_from(prefix).ok()?,
                )
                .ok()?
                .layout(0)?;
            if alternative.size > result.size || alternative.align() > result.align() {
                return None;
            }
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
