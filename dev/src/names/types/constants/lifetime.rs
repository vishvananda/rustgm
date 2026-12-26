use super::places::RawPlace;
use super::{
    ClosureId, Evaluation, HashSet, LocationRoot, Missing, Result, Sequence, Shape, Site, TypeId,
    Value, products, regions,
};

impl Evaluation<'_, '_> {
    pub(super) fn validate_retained_storage(
        &mut self,
        root: Site,
        ty: TypeId,
        value: Value,
    ) -> Result<()> {
        if (!self.lifetimes.has_transient_borrows && self.checker.graph.atomic.is_none())
            || matches!(value, Value::Scalar(_) | Value::Variant(_))
        {
            return Ok(());
        }
        let mut pending = vec![(ty, value, None)];
        let mut seen = HashSet::default();
        while let Some((ty, value, capture)) = pending.pop() {
            let types = &self.checker.typed.types;
            let ty = types.revealed(ty).unwrap_or(ty);
            let capture = match types.get(ty) {
                Shape::Closure(id, ..) => Some(id),
                _ => capture,
            };
            if !seen.insert((ty, value, capture)) {
                continue;
            }
            match value {
                Value::Product(id) => {
                    let (variant, fields) = self.products.product(id);
                    match fields {
                        // A union stores the complete word. The byte array used to
                        // initialize it is not itself a published array value.
                        Sequence::Union(_, value @ Value::Image(_)) => {
                            pending.push((ty, value, capture));
                        }
                        Sequence::Union(field, value) => {
                            let child = self.checker.typed.aggregates.field_type(ty, field);
                            pending.push((child, value, capture));
                        }
                        Sequence::Fields(fields) => {
                            pending.extend(fields.iter().enumerate().filter_map(
                                |(index, &field)| {
                                    self.checker
                                        .typed
                                        .constant_element_type(ty, variant, index)
                                        .map(|ty| (ty, field, capture))
                                },
                            ));
                        }
                        Sequence::Repeat(element, length) if length != 0 => {
                            if let Some(ty) =
                                self.checker.typed.constant_element_type(ty, variant, 0)
                            {
                                pending.push((ty, element, capture));
                            }
                        }
                        Sequence::Repeat(..) => {}
                    }
                }
                Value::Reference(id) => {
                    self.validate_retained_referent(root, ty, id, capture, &mut pending)?;
                }
                Value::Pointer(pointer) => {
                    if let Some(id) = self.products.pointer(pointer).address.referent() {
                        self.validate_retained_referent(root, ty, id, capture, &mut pending)?;
                        self.check_published_view(root, ty, pointer)?;
                    }
                }
                Value::Image(id) => {
                    let image = self.products.image(id);
                    if types.byte_array_length(ty).is_some() && image.has_provenance(0..image.len())
                    {
                        return Err(self.checker.error(
                            root,
                            "constant byte array cannot publish symbolic pointer bytes",
                        ));
                    }
                    image
                        .validate_provenance(0, image.len(), |a, b| self.same_provenance(a, b))
                        .map_err(|message| self.checker.error(root, message))?;
                    pending.extend(
                        image
                            .relocations()
                            .map(|(_, _, ty, value)| (ty, value, capture)),
                    );
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn validate_retained_referent(
        &mut self,
        root: Site,
        ty: TypeId,
        id: u32,
        capture: Option<ClosureId>,
        pending: &mut Vec<(TypeId, Value, Option<ClosureId>)>,
    ) -> Result<()> {
        let place = self.products.referent(id);
        let pointer = matches!(self.checker.typed.types.get(ty), Shape::Pointer(..));
        let backing = place
            .origin
            .map(|origin| self.products.location(origin).root);
        if let Some(id) = capture
            && !pointer
            && self.has_expired_local(place)
        {
            let source = self
                .checker
                .typed
                .closure_body(id.symbol())
                .map_or(root, |closure| closure.source);
            return Err(self.checker.error(source, regions::OUTLIVES));
        }
        if place.byte_addressed
            && let Shape::Reference(_, _, target) = self.checker.typed.types.get(ty)
            && self.checker.typed.types.byte_array_length(target).is_some()
        {
            // A cast can expose a static pointer as bytes without ever
            // loading the array. Check that selected range at publication.
            let bytes = self.read_byte_place(place, root)?;
            pending.push((target, bytes, capture));
        }
        if !pointer
            && !backing
                .is_some_and(|root| root.is_static() || matches!(root, LocationRoot::Local(_)))
            && let Some(ty) = place.ty
            && self.value_has_interior_mutability(ty, place.value)
        {
            return Err(self.checker.error(
                root,
                "constant reference cannot escape with interior mutable allocation backing",
            ));
        }
        let escaped = if let Some(origin) = place.origin {
            match self.products.location(origin).root {
                LocationRoot::Local(_) => pointer || place.raw != RawPlace::None,
                LocationRoot::Static(_) | LocationRoot::ImportedStatic(_) => false,
                LocationRoot::Referent(id) => {
                    if let Some(allocation) =
                        self.products.heap_allocation(LocationRoot::Referent(id))
                    {
                        let message = match allocation.state {
                            products::HeapState::Live => {
                                "constant heap allocation escapes before being made global"
                            }
                            products::HeapState::Freed => {
                                "constant pointer refers to freed heap storage"
                            }
                            products::HeapState::Global | products::HeapState::Published => {
                                if allocation.state == products::HeapState::Global {
                                    self.products.set_heap_allocation(
                                        id,
                                        products::HeapAllocation {
                                            state: products::HeapState::Published,
                                            ..allocation
                                        },
                                    );
                                }
                                let backing = self.products.referent(id);
                                pending.push((
                                    backing.ty.ok_or(Missing("type of a constant place"))?,
                                    backing.value,
                                    capture,
                                ));
                                return Ok(());
                            }
                        };
                        return Err(self.checker.error(root, message));
                    }
                    let referent = self.products.referent(id);
                    if let Some(ty) = referent.ty {
                        pending.push((ty, referent.value, capture));
                    }
                    (referent.writable || place.writable) && pointer
                }
            }
        } else {
            if let Some(ty) = place.ty {
                pending.push((ty, place.value, capture));
            }
            place.writable && pointer
        };
        if escaped {
            return Err(self
                .checker
                .error(root, "constant pointer refers to expired storage"));
        }
        Ok(())
    }
}
