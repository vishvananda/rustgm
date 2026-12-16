use super::{
    ALIGNED, Aggregates, Graph, Layout, Layouts, Nominal, Nullable, REFERENCES, Record, Repr,
    TypeId, Types, align_up,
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
            let mut record = Record::new(0);
            let mut bytes = 0u64;
            for field in fields {
                let layout = self.get(aggregates.field_type(ty, field))?;
                if !layout.inhabited() {
                    return None;
                }
                bytes = bytes.checked_add(layout.size)?;
                record.field(layout, Repr::default())?;
            }
            let layout = record.layout(0)?;
            if largest.is_none_or(|(_, size, _)| layout.size > size) {
                largest = Some((variant, layout.size, layout.align()));
            }
            payload = payload.max(bytes);
        }
        let (primary, size, align) = largest?;
        let direct_min = align_up(payload.checked_add(1)?, align)?;
        if direct_min <= size {
            return None;
        }
        let fields = aggregates.variants[primary as usize].fields.clone();
        let count = (nominal.variants.len() - 1) as u32;
        let mut candidate = None;
        for field in fields.clone() {
            let field_ty = aggregates.field_type(ty, field);
            let layout = self.get(field_ty)?;
            if layout.align() == align
                && let Some(niche) = self.field_niche(types, aggregates, field_ty, layout, graph)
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
        let mut result = self.band_record(
            aggregates,
            ty,
            fields,
            Some(carrier_field),
            0,
            all.start,
            offsets,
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
            let alternative = self.band_record(
                aggregates,
                ty,
                fields,
                None,
                prefix as u32,
                all.start,
                offsets,
            )?;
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

    fn band_record(
        &self,
        aggregates: &Aggregates,
        ty: TypeId,
        fields: std::ops::Range<u32>,
        carrier: Option<u32>,
        prefix: u32,
        first: u32,
        offsets: &mut [u64],
    ) -> Option<Layout> {
        let mut record = Record::new(prefix);
        // Put the carrier at offset zero, but retain the original field IDs.
        for field in carrier
            .into_iter()
            .chain(fields.filter(|field| Some(*field) != carrier))
        {
            let layout = self.get(aggregates.field_type(ty, field))?;
            offsets[(field - first) as usize] = record.field(layout, Repr::default())?;
        }
        record.layout(0)
    }
}
