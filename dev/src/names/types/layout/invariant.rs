use super::pointer::MetadataWord;
use super::{Graph, LayoutWork, Layouts, Result, Shape, TypeId, TypedCrate};

impl LayoutWork {
    pub(in crate::names::types) fn prepare_transmute_roots(
        &mut self,
        crate_data: &TypedCrate,
        graph: &Graph,
        roots: [TypeId; 2],
        unavailable: &mut Vec<TypeId>,
    ) -> Result<Option<(u64, u64)>> {
        let types = &crate_data.types;
        let aggregates = &crate_data.aggregates;
        self.prepare(aggregates, types, &[], graph, types.shapes.len())?;
        let layouts = &mut self.layouts;
        for ty in roots {
            self.order.visit(
                types,
                aggregates,
                ty,
                |ty| {
                    if !types.has_parameters(ty) || layouts.invariant_storage(crate_data, ty) {
                        layouts.complete_storage(types, aggregates, graph, ty)?;
                    }
                    if layouts.get(ty).is_none() {
                        unavailable.push(ty);
                    }
                    Ok(())
                },
                graph,
            )?;
        }
        let [from, to] = roots.map(|ty| layouts.get(ty).map(|layout| layout.size));
        let sizes = from.zip(to);
        if sizes.is_none() {
            // An application with a projected field can gain a layout
            // after selection. Completed field layouts still apply.
            for ty in unavailable.drain(..) {
                self.order.states[ty.index()] = 0;
            }
        } else {
            unavailable.clear();
        }
        Ok(sizes)
    }
}

impl Layouts {
    fn invariant_storage(&self, crate_data: &TypedCrate, ty: TypeId) -> bool {
        let types = &crate_data.types;
        let aggregates = &crate_data.aggregates;
        match types.get(ty) {
            Shape::Pointer(_, pointee) | Shape::Reference(_, _, pointee) => matches!(
                crate_data.pointee_metadata_word(pointee),
                Some(MetadataWord::Thin | MetadataWord::Length | MetadataWord::Table(_)),
            ),
            Shape::Function { .. } | Shape::Item(..) => true,
            Shape::Array(element, _) | Shape::Pattern(element, _) => self.get(element).is_some(),
            Shape::Tuple(fields) => types
                .lists
                .get(fields)
                .iter()
                .all(|&field| self.get(field).is_some()),
            Shape::Aggregate(_, nominal, ..) => {
                let record = &aggregates.nominals[nominal as usize];
                // A niche uses the same field layouts and scalar validity
                // facts as a closed application.
                !record.repr.simd
                    && types.sized(ty)
                    && aggregates.variants(nominal).iter().all(|variant| {
                        variant
                            .fields
                            .clone()
                            .all(|field| self.get(aggregates.field_type(ty, field)).is_some())
                    })
            }
            _ => false,
        }
    }
}
