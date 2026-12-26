use super::{
    AggregateOp, Evaluation, IntType, LocationRoot, Operation, Place, PointerAddress, Primitive,
    RawPlace, Result, Shape, Site, Syntax, Task, TypeId, TypedCrate, UnaryOp, Value, query,
};

impl Evaluation<'_, '_> {
    pub(super) fn queue_raw_index_base(&mut self, mut base: Site, index: Site) -> bool {
        use super::super::Task::{Eval, Place};

        let start = self.tasks.len();
        let mut raw = false;
        loop {
            base = match self.checker.syntax(base) {
                Syntax::Group(inner)
                | Syntax::Attributed(_, _, inner)
                | Syntax::Expansion(_, Some(inner)) => base.child(inner),
                Syntax::Field(owner, _)
                    if !self.checker.typed.autoderefs.contains_key(&base)
                        && let Some(&Operation::Aggregate(field)) = self.operations.get(&base) =>
                {
                    self.tasks.push(Place(Task::Field(base, field)));
                    base.child(owner)
                }
                Syntax::Unary(UnaryOp::Deref, pointer)
                    if self.raw_deref_mutability(base).is_some() =>
                {
                    let pointer = base.child(pointer);
                    self.tasks
                        .extend([Place(Task::Dereference(base)), Place(Task::Read(pointer))]);
                    raw = true;
                    pointer
                }
                _ => break,
            };
        }
        if raw {
            // Evaluate the base expression once, then the index, then read
            // pointer slots while forming the final element place.
            self.tasks.extend([Eval(index), Place(Task::Eval(base))]);
        } else {
            self.tasks.truncate(start);
        }
        raw
    }

    pub(in crate::names::types::constants) fn raw_deref_mutability(
        &self,
        site: Site,
    ) -> Option<bool> {
        let Syntax::Unary(UnaryOp::Deref, operand) = self.checker.syntax(site) else {
            return None;
        };
        if let Shape::Pointer(mutable, _) = self
            .checker
            .typed
            .types
            .get(self.constant_type(site.child(operand)))
        {
            Some(mutable)
        } else {
            None
        }
    }

    pub(in crate::names::types::constants) fn raw_store_type_check(
        &self,
        site: Site,
        diagnostic: Site,
    ) -> Result<()> {
        let Syntax::Binary(_, left, _) = self.checker.syntax(site) else {
            return Ok(());
        };
        let mut place = site.child(left);
        loop {
            place = match self.checker.syntax(place) {
                Syntax::Group(inner)
                | Syntax::Attributed(_, _, inner)
                | Syntax::Expansion(_, Some(inner)) => place.child(inner),
                Syntax::Field(base, _) | Syntax::Index(base, _)
                    if !self.checker.typed.autoderefs.contains_key(&place) =>
                {
                    place.child(base)
                }
                _ => break,
            };
        }
        if self.raw_deref_mutability(place) == Some(false) {
            return Err(self
                .checker
                .error(diagnostic, "cannot assign through a shared reference"));
        }
        Ok(())
    }

    pub(super) fn raw_address(
        &mut self,
        operand: Site,
        place: Place,
        mutable: bool,
        diagnostic: Site,
    ) -> Result<Value> {
        if matches!(place.raw, RawPlace::Derived | RawPlace::Misaligned) {
            self.check_raw_lifetime(place, diagnostic)?;
        }
        if place.raw == RawPlace::None {
            self.check_local_address_initialized(place, diagnostic)?;
        }
        // Pointer mutability describes the type of the view. Forming a raw
        // const address does not turn a local allocation into shared storage.
        let writable = if place.through.is_some() {
            place.writable
        } else {
            mutable
                || place.origin.is_some_and(|id| {
                    matches!(self.products.location(id).root, LocationRoot::Local(_))
                })
        };
        self.reference_const_place(operand, place, writable)
    }

    pub(super) fn raw_reference(
        &mut self,
        operand: Site,
        place: Place,
        mutable: bool,
        diagnostic: Site,
    ) -> Result<Value> {
        self.check_raw_lifetime(place, diagnostic)?;
        self.check_local_address_initialized(place, diagnostic)?;
        if place.raw == RawPlace::Slice
            && let Some(view) = self.slice_view(place)
        {
            let ty = self.specialized_constant_type(operand)?;
            let element = match self.checker.typed.types.get(ty) {
                Shape::Slice(element) => element,
                Shape::Primitive(Primitive::Str) => Primitive::Integer(IntType::U8).ty(),
                _ => unreachable!("raw slice places have a slice or str type"),
            };
            self.check_slice_reference(place, element, view.length, mutable, diagnostic)?;
            return self.borrow_const_place(operand, place, mutable);
        }
        if let Some(ty) = self.raw_place_extent_type(place) {
            self.check_raw_reference_extent(place, ty, mutable, diagnostic)?;
            if place.byte_addressed && self.checker.typed.types.byte_array_length(ty).is_some() {
                self.lifetimes.has_transient_borrows = true;
            }
        }
        self.borrow_const_place(operand, place, mutable)
    }

    // A raw pointer can form a reference without an allocation only when
    // the view covers no bytes. A reborrow through a typed reference has
    // already passed this check. Keep its address and length together.
    pub(super) fn reference_place(
        &mut self,
        source: Site,
        value: Value,
        raw_target: Option<TypeId>,
    ) -> Result<Place> {
        if let Value::Pointer(id) = value
            && matches!(
                self.products.pointer(id).address,
                PointerAddress::Absolute(_)
            )
        {
            if let Some(target) = raw_target {
                let pointer = self.products.pointer(id);
                let (element, count) = pointer
                    .reference_extent(&self.checker.typed.types, target)
                    .map_err(|message| self.checker.error(source, message))?;
                let layout = self.transfer_layout(element)?;
                pointer
                    .check_numeric_reference(layout, count)
                    .map_err(|message| self.checker.error(source, message))?;
            }
            return Ok(Place {
                raw: RawPlace::Numeric,
                ..Place::owned(value)
            });
        }
        self.dereference_place(source, value)
    }

    fn check_local_address_initialized(&self, place: Place, site: Site) -> Result<()> {
        if let Some(origin) = place.origin
            && let LocationRoot::Local(slot) = self.products.location(origin).root
            && {
                let mut root = origin;
                while let Some(parent) = self.products.location(root).parent {
                    root = parent;
                }
                self.live_local(root, slot) == Some(Value::Unfilled)
            }
        {
            return Err(self
                .checker
                .error(site, "borrowed place may be uninitialized or moved"));
        }
        Ok(())
    }

    pub(super) fn check_raw_lifetime(&self, place: Place, site: Site) -> Result<()> {
        if self.has_expired_local(place) {
            return Err(self
                .checker
                .error(site, "constant pointer refers to expired storage"));
        }
        Ok(())
    }

    fn raw_place_extent_type(&self, place: Place) -> Option<TypeId> {
        // A typed local slot and its array elements already have their
        // natural alignment. Casts and packed projections need an extent.
        if !place.byte_addressed
            && place.origin.is_some_and(|id| {
                let location = self.products.location(id);
                location.parent.is_none() && matches!(location.root, LocationRoot::Local(_))
            })
        {
            return None;
        }
        let types = &self.checker.typed.types;
        let ty = place.ty.filter(|&ty| types.sized(ty))?;
        if place.inline_index == u64::MAX {
            return Some(ty);
        }
        let Shape::Array(element, _) = types.get(ty) else {
            unreachable!()
        };
        Some(element)
    }

    fn raw_place_is_aligned(&mut self, place: Place) -> Result<bool> {
        if let Some(ty) = self.raw_place_extent_type(place) {
            self.memory_is_aligned(place, ty)
        } else {
            Ok(true)
        }
    }

    pub(in crate::names::types::constants) fn project_raw_alignment(
        &mut self,
        place: &mut Place,
    ) -> Result<()> {
        if place.raw == RawPlace::Direct {
            place.raw = if self.raw_place_is_aligned(*place)? {
                RawPlace::Derived
            } else {
                RawPlace::Misaligned
            };
        }
        Ok(())
    }

    /// A pointer cast, union read or transmute can view unsized storage
    /// through another type. A transparent wrapper selects the backing
    /// place itself. A struct with a prefix needs a field offset too.
    pub(super) fn project_viewed_field(
        &mut self,
        site: Site,
        place: &mut Place,
        selection: AggregateOp,
    ) -> Result<bool> {
        let AggregateOp::Field(field) = selection else {
            return Ok(false);
        };
        if !is_viewed_field(&self.checker.typed, *place, field) {
            return Ok(false);
        }
        let Syntax::Field(base, _) = self.checker.syntax(site) else {
            return Ok(false);
        };
        let owner = self.specialized_constant_type(site.child(base))?;
        self.project_viewed_field_owner(site, place, owner, selection)
    }

    pub(in crate::names::types::constants) fn project_viewed_field_owner(
        &mut self,
        site: Site,
        place: &mut Place,
        mut owner: TypeId,
        selection: AggregateOp,
    ) -> Result<bool> {
        let AggregateOp::Field(field) = selection else {
            return Ok(false);
        };
        if !is_viewed_field(&self.checker.typed, *place, field) {
            return Ok(false);
        }
        while let Shape::Reference(_, _, target) = self.checker.typed.types.get(owner) {
            owner = target;
        }
        if !self.checker.typed.types.has_parameters(owner) {
            match &mut self.checker {
                query::Access::Query(checker) => {
                    checker.require_const_type_properties(owner)?;
                    checker.prepare_storage_use(owner)?;
                }
                query::Access::Complete(checker) => {
                    checker.prepare_storage_use(owner)?;
                    if !checker.storage_use_prepared(owner)
                        && let Shape::Aggregate(_, id, ..) = checker.typed.types.get(owner)
                        && checker.typed.aggregates.nominals[id as usize].projected_fields
                    {
                        checker.prepare_storage_fields(owner)?;
                    }
                }
                query::Access::Read(_) => {}
            }
        }
        let typed = &self.checker.typed;
        if typed.types.sized(owner) {
            return Ok(false);
        }
        if typed
            .transparent_field(owner)
            .is_some_and(|(selected, _)| selected == field)
            || is_transparent_unsized_tail(typed, owner, field)
        {
            return Ok(true);
        }
        if let Some(projected) = self.project_sequence_field(site, *place, owner, field)? {
            *place = projected;
            return Ok(true);
        }
        Err(self.checker.error(
            site,
            "constant field projection cannot view this unsized storage",
        ))
    }

    fn check_raw_access_alignment(
        &mut self,
        place: Place,
        site: Site,
        message: &'static str,
    ) -> Result<()> {
        if place.raw == RawPlace::Numeric {
            return Err(self
                .checker
                .error(site, "constant pointer has no allocation provenance"));
        }
        if place.raw == RawPlace::Misaligned
            || place.raw == RawPlace::Direct && !self.raw_place_is_aligned(place)?
        {
            return Err(self.checker.error(site, message));
        }
        Ok(())
    }

    pub(in crate::names::types::constants) fn check_raw_read(
        &mut self,
        place: Place,
        site: Site,
    ) -> Result<()> {
        if place.raw != RawPlace::None {
            self.check_raw_lifetime(place, site)?;
            self.check_raw_access_alignment(place, site, "constant raw pointer read is unaligned")?;
        }
        Ok(())
    }

    pub(in crate::names::types::constants) fn check_raw_write(
        &mut self,
        place: Place,
        site: Site,
    ) -> Result<()> {
        self.check_raw_lifetime(place, site)?;
        if place
            .origin
            .is_some_and(|id| self.products.location(id).root.is_static())
        {
            return Err(self
                .checker
                .error(site, "constant execution cannot write static storage"));
        }
        if !place.writable && !self.raw_write_inside_cell(place)? {
            return Err(self.checker.error(
                site,
                "constant raw pointer write is derived from a shared reference",
            ));
        }
        self.check_raw_access_alignment(place, site, "constant raw pointer write is unaligned")
    }
}

fn is_viewed_field(typed: &TypedCrate, place: Place, field: u32) -> bool {
    match place.ty.map(|ty| typed.types.get(ty)) {
        Some(Shape::Aggregate(_, nominal, ..)) => !typed
            .aggregates
            .variants(nominal)
            .iter()
            .any(|variant| variant.fields.contains(&field)),
        Some(_) => true,
        None => !matches!(place.value, Value::Product(_)),
    }
}

pub(super) fn is_transparent_unsized_tail(typed: &TypedCrate, owner: TypeId, field: u32) -> bool {
    if typed.types.sized(owner) {
        return false;
    }
    let Shape::Aggregate(_, nominal, ..) = typed.types.get(owner) else {
        return false;
    };
    let record = &typed.aggregates.nominals[nominal as usize];
    if !record.repr.transparent
        || record.repr.align != 0
        || record.repr.packed != 0
        || record.is_enum
        || record.is_union
    {
        return false;
    }
    let [variant] = typed.aggregates.variants(nominal) else {
        return false;
    };
    !variant.fields.is_empty() && variant.fields.end - 1 == field
}
