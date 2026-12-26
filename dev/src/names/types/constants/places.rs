use super::control::Call;
use super::{
    AggregateOp, BodyEvaluation, ConstantPointer, DefId, DerefStep, Error, Evaluation,
    ExpansionError, HashSet, Initializer, InitializerKind, IntType, Key, Missing, NodeId,
    NonZeroU32, Operation, PointerAddress, Primitive, Range, Result, Sequence, Shape, Site, Syntax,
    TypeId, TypedCrate, Types, UnaryOp, Use, Value, pop_value, products, query, store,
};
use crate::names::types::FactResult;
use crate::names::types::store::length_words;
use crate::source::output_index;

mod memory;
mod raw;

#[derive(Clone, Copy)]
pub(in crate::names::types) struct Place {
    pub(super) value: Value,
    pub(super) origin: Option<NonZeroU32>,
    pub(super) ty: Option<TypeId>,
    pub(super) through: Option<NonZeroU32>,
    slice: Option<NonZeroU32>,
    inline_index: u64,
    pub(super) writable: bool,
    pub(super) byte_addressed: bool,
    pub(super) raw: RawPlace,
}

impl Place {
    pub(super) fn owned(value: Value) -> Self {
        Self {
            value,
            origin: None,
            ty: None,
            through: None,
            slice: None,
            inline_index: u64::MAX,
            writable: false,
            byte_addressed: false,
            raw: RawPlace::None,
        }
    }

    fn materialize_index(
        &mut self,
        products: &mut products::Products,
        types: &Types,
    ) -> std::result::Result<(), Missing> {
        if self.inline_index != u64::MAX {
            let owner = self.ty.ok_or(Missing("indexed constant type"))?;
            let Shape::Array(element, _) = types.get(owner) else {
                return Err(Missing("indexed constant array"));
            };
            self.origin = Some(products.location_child(
                self.origin.ok_or(Missing("indexed constant storage"))?,
                StorageProjection::Index(owner, self.inline_index),
            ));
            self.ty = Some(element);
            self.inline_index = u64::MAX;
        }
        Ok(())
    }

    fn projection_base(
        &mut self,
        products: &mut products::Products,
        types: &Types,
    ) -> Option<NonZeroU32> {
        self.materialize_index(products, types).ok()?;
        self.origin.or_else(|| {
            self.ty?;
            self.through
                .map(|reference| products.referent_root(reference.get() - 1))
        })
    }
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<Place>() == 48);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RawPlace {
    None,
    // The place keeps raw provenance across a field projection or reborrow.
    Derived,
    // A typed dereference or selected slice element needs aligned data access.
    Direct,
    // A projection based on a misaligned pointer can still supply an address.
    Misaligned,
    // The length can be inspected before a data element is selected.
    Slice,
    // An address and optional length with no readable backing storage.
    Numeric,
}

#[derive(Clone, Copy)]
pub(super) struct SliceView {
    pub(super) referent: u32,
    pub(super) first: u64,
    pub(super) length: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::names::types) enum StorageProjection {
    Field(TypeId, AggregateOp),
    Index(TypeId, u64),
    ByteOffset(TypeId, u64),
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(in crate::names::types) enum LocationRoot {
    Static(u32),
    ImportedStatic(DefId),
    Referent(u32),
    Local(u32),
}

impl LocationRoot {
    pub(super) fn is_static(self) -> bool {
        matches!(self, Self::Static(_) | Self::ImportedStatic(_))
    }
}

#[derive(Clone, Copy)]
pub(super) struct Location {
    pub(super) root: LocationRoot,
    pub(super) parent: Option<NonZeroU32>,
    pub(super) projection: Option<StorageProjection>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Access {
    Owned,
    Static,
    Borrowed,
    Indexed,
}

pub(super) enum Task {
    Eval(Site),
    Stored,
    ConstantBacking(TypeId, bool),
    Update(bool),
    Read(Site),
    Load(Place),
    Initialized(Site),
    InspectPointer(Site),
    LoadProjection(NonZeroU32),
    Borrow {
        source: Site,
        operand: Site,
        mutable: bool,
    },
    Reborrow(Site, bool, Option<TypeId>),
    Dereference(Site),
    DereferenceReference(Site),
    Autoderef(Site, u32),
    BorrowReceiver(Site, TypeId),
    Field(Site, AggregateOp),
    Index(Site),
}

impl Evaluation<'_, '_> {
    pub(super) fn const_drop_initialized(&mut self, source: Site, place: Place) -> Result<bool> {
        if let Some(origin) = place.origin
            && let LocationRoot::Local(slot) = self.products.location(origin).root
        {
            return Ok(!matches!(
                self.read_local_place(place, slot, source)?,
                Value::Unfilled
            ));
        }
        Ok(true)
    }

    pub(super) fn local_place(&mut self, slot: u32, ty: TypeId) -> FactResult<Place> {
        let control = self
            .control
            .as_mut()
            .ok_or(Missing("constant control stack"))?;
        let root =
            control.roots[slot as usize].get_or_insert_with(|| self.products.local_root(slot));
        Ok(Place {
            origin: Some(*root),
            ty: Some(ty),
            ..Place::owned(Value::Unfilled)
        })
    }

    pub(super) fn owned_drop_base(&mut self, key: Key, site: Site) -> Result<Option<Site>> {
        if !self.lifetimes.has_destructors {
            return Ok(None);
        }
        let base = self.extending_place_base(site);
        let ty = self.constant_type(base);
        Ok((self.checker.typed.types.needs_drop(ty)
            && matches!(self.const_access(site), Access::Owned | Access::Indexed)
            && self.const_local_definition(base).is_none()
            && !self.scoped_copy(key, base, ty)?)
        .then_some(base))
    }

    pub(super) fn destruction_error(&self, site: Site) -> ExpansionError {
        self.checker
            .error(site, "constant expression cannot destroy this temporary")
    }

    pub(super) fn moves_all_drop_fields(&self, mut site: Site, root: Site) -> bool {
        if !self
            .checker
            .graph
            .requests_feature("const_precise_live_drops")
        {
            return false;
        }
        let crate_data = &self.checker.typed;
        let types = &crate_data.types;
        while site != root {
            let Syntax::Field(base, _) = self.checker.syntax(site) else {
                return false;
            };
            let base = site.child(base);
            let owner = self.constant_type(base);
            match (types.get(owner), self.operations.get(&site)) {
                (
                    Shape::Tuple(fields),
                    Some(Operation::Aggregate(AggregateOp::TupleField(moved))),
                ) => {
                    if types
                        .lists
                        .get(fields)
                        .iter()
                        .enumerate()
                        .any(|(index, &ty)| {
                            index != *moved as usize && types.storage_needs_drop(ty)
                        })
                    {
                        return false;
                    }
                }
                (
                    Shape::Aggregate(_, id, ..),
                    Some(Operation::Aggregate(AggregateOp::Field(moved))),
                ) => {
                    let aggregates = &crate_data.aggregates;
                    let nominal = &aggregates.nominals[id as usize];
                    if nominal.is_enum
                        || nominal.is_union
                        || aggregates.destructors.contains_key(&id)
                        || aggregates.variants(id)[0].fields.clone().any(|field| {
                            field != *moved
                                && types.storage_needs_drop(aggregates.field_type(owner, field))
                        })
                    {
                        return false;
                    }
                }
                _ => return false,
            }
            site = base;
            while let Syntax::Group(inner) | Syntax::Attributed(_, _, inner) =
                self.checker.syntax(site)
            {
                site = site.child(inner);
            }
        }
        true
    }

    pub(super) fn check_read(&mut self, access: Access, ty: TypeId, source: Site) -> Result<()> {
        if access == Access::Owned || self.checker.typed.types.is_copy(ty) {
            return Ok(());
        }
        // A type-level length can read another initializer before
        // Copy proofs are published. Prove the concrete read once in
        // this evaluation, without assuming a generic impl applies.
        if self.checker.source_copy_next.is_none()
            && !self.checker.typed.types.has_parameters(ty)
            && self.prove_const_copy(None, source, ty)?
        {
            return Ok(());
        }
        let message = match access {
            Access::Static => "cannot move a non-Copy constant value out of static storage",
            Access::Borrowed => {
                "cannot move a non-Copy constant value out of borrowed or static storage"
            }
            Access::Indexed => "cannot move a non-Copy value through an array index",
            Access::Owned => unreachable!(),
        };
        Err(self.checker.error(source, message))
    }

    pub(super) fn check_place_read(
        &mut self,
        place: Place,
        ty: TypeId,
        source: Site,
    ) -> Result<()> {
        let access = if place.through.is_some() {
            Access::Borrowed
        } else if place
            .origin
            .is_some_and(|id| self.products.location(id).root.is_static())
        {
            Access::Static
        } else {
            Access::Owned
        };
        let ty = if access != Access::Owned && self.checker.typed.types.has_parameters(ty) {
            let ty = self.specialize_call_type(source, ty)?;
            self.specialize_associated_type(source, ty)?
        } else {
            ty
        };
        self.check_read(access, ty, source)
    }

    pub(super) fn validate_const_read(
        &mut self,
        key: Key,
        access: Access,
        site: Site,
    ) -> Result<()> {
        let ty = self.constant_type(site);
        if access == Access::Owned
            || self.checker.typed.types.is_copy(ty)
            || self.scoped_copy(key, site, ty)?
        {
            return Ok(());
        }
        self.check_read(access, ty, site)
    }

    pub(super) fn const_access(&self, mut site: Site) -> Access {
        let mut owned = Access::Owned;
        loop {
            let syntax = self.checker.syntax(site);
            site = match syntax {
                Syntax::Group(inner)
                | Syntax::Attributed(_, _, inner)
                | Syntax::Expansion(_, Some(inner)) => site.child(inner),
                Syntax::Unary(UnaryOp::Deref, _) => return Access::Borrowed,
                Syntax::Field(base, _) | Syntax::Index(base, _) => {
                    if self.checker.typed.autoderefs.contains_key(&site) {
                        return Access::Borrowed;
                    }
                    if matches!(syntax, Syntax::Index(..)) {
                        owned = Access::Indexed;
                    }
                    site.child(base)
                }
                Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..) => {
                    return if self.imported_static(site).is_some()
                        || self.path(site).is_ok_and(|target| {
                            target.is_err_and(|initializer| {
                                matches!(
                                    self.checker.typed.initializers[initializer].kind,
                                    InitializerKind::Static
                                )
                            })
                        }) {
                        Access::Static
                    } else {
                        owned
                    };
                }
                _ => return owned,
            };
        }
    }

    pub(super) fn validate_const_borrow(
        &mut self,
        key: Key,
        source: Site,
        mut place: Site,
    ) -> Result<()> {
        let typed = &self.checker.typed;
        let referent = place;
        let mut packing = u32::MAX;
        let mut union = false;
        loop {
            place = match self.checker.syntax(place) {
                Syntax::Group(inner)
                | Syntax::Attributed(_, _, inner)
                | Syntax::Expansion(_, Some(inner)) => place.child(inner),
                Syntax::Field(base, _) => {
                    let base = place.child(base);
                    let overloaded = self.deref_call_steps(place).last();
                    let mut ty = if let Some(step) = overloaded {
                        match typed.deref_steps[step as usize] {
                            DerefStep::Trait { signature, .. } => {
                                let Shape::Function { result, .. } = typed.types.get(signature)
                                else {
                                    unreachable!()
                                };
                                let Shape::Reference(_, _, target) = typed.types.get(result) else {
                                    unreachable!()
                                };
                                target
                            }
                            DerefStep::OwnedBox { owner, .. } => {
                                typed
                                    .aggregates
                                    .box_storage(&typed.types, owner)
                                    .ok_or(Missing("box storage type"))?
                                    .1
                            }
                        }
                    } else {
                        self.constant_type(base)
                    };
                    let derefs = typed.autoderefs.get(&place).copied().unwrap_or(0);
                    for _ in 0..derefs {
                        let Shape::Reference(_, _, inner) = typed.types.get(ty) else {
                            unreachable!("typed field autoderef requires a reference");
                        };
                        ty = inner;
                    }
                    if let Shape::Aggregate(_, nominal, _, _) = typed.types.get(ty) {
                        let nominal = &typed.aggregates.nominals[nominal as usize];
                        union |= nominal.is_union;
                        let packed = nominal.repr.packed;
                        if packed != 0 {
                            packing = packing.min(packed);
                        }
                    }
                    if derefs != 0 || overloaded.is_some() {
                        break;
                    }
                    base
                }
                Syntax::Index(base, _) if !typed.autoderefs.contains_key(&place) => {
                    place.child(base)
                }
                _ => break,
            };
        }
        if matches!(
            self.checker.syntax(source),
            Syntax::Unary(UnaryOp::BorrowMut, _)
        ) && let Some(def) = self.const_local_definition(place)
            && let Some(binding) = self.checker.graph.def(def).site
            && !matches!(
                self.checker.syntax(binding),
                Syntax::Binding {
                    mutable: true,
                    by_ref: false,
                    ..
                }
            )
        {
            let location = match key {
                Key::Initializer(index) => typed.initializers[index].value,
                _ => source,
            };
            return Err(self
                .checker
                .error(location, "cannot mutably borrow an immutable local"));
        }
        if packing != u32::MAX {
            // Natural alignment can depend on discriminants that are still
            // being evaluated.
            let ty = self.constant_type(referent);
            let place_diagnostic = union || self.raw_deref_mutability(place).is_some();
            self.packed_borrows
                .push((source, ty, packing, place_diagnostic));
            if self.checker.flow.loans
                && !matches!(key, Key::Body { .. })
                && !matches!(self.checker, query::Access::Query(_))
            {
                self.packed_layouts
                    .entry(key)
                    .or_default()
                    .push((source, ty));
            }
        }
        Ok(())
    }

    pub(super) fn require_layout(&mut self, ty: TypeId, source: Site) -> Result<()> {
        let typed = &self.checker.typed;
        let ty = match typed.types.get(ty) {
            Shape::Slice(element) => element,
            _ => ty,
        };
        if self.complete_layouts.contains(&ty) {
            return Ok(());
        }
        if !self.active_layouts.insert(ty) {
            return Err(self.checker.error(
                source,
                "cycle in enum discriminant or constant dependencies",
            ));
        }
        self.tasks.push(super::Task::LayoutComplete(ty));
        if let Shape::Aggregate(_, id, _, _) = typed.types.get(ty) {
            let nominal = &typed.aggregates.nominals[id as usize];
            if nominal.discriminants.explicit {
                for variant in nominal.variants.clone().rev() {
                    self.tasks.extend([
                        super::Task::Discard,
                        super::Task::Need(Key::Variant(variant)),
                    ]);
                }
            }
        }
        let mut index = 0;
        while let Some(child) =
            super::super::layout::dependency(&typed.types, &typed.aggregates, ty, index)
        {
            self.tasks.push(super::Task::Layout(child, source));
            index += 1;
        }
        Ok(())
    }

    /// Whether the pending place chain projects fields or elements from this
    /// value before borrowing it, returning whether that borrow is mutable.
    fn constant_backing_mode(&self) -> Option<bool> {
        let mut projected = false;
        let mut tasks = self.tasks.iter().rev();
        while let Some(task) = tasks.next() {
            match task {
                super::Task::Place(Task::Field(..)) => projected = true,
                super::Task::Eval(_) => {
                    if matches!(tasks.next(), Some(super::Task::Place(Task::Index(_)))) {
                        projected = true;
                    } else {
                        return None;
                    }
                }
                super::Task::Place(Task::Borrow { mutable, .. }) => {
                    return projected.then_some(*mutable);
                }
                super::Task::Place(Task::BorrowReceiver(_, borrow)) => {
                    let mutable = matches!(
                        self.checker.typed.types.get(*borrow),
                        Shape::Reference(true, ..)
                    );
                    return projected.then_some(mutable);
                }
                _ => return None,
            }
        }
        None
    }

    fn normalize_backing_type(&mut self, site: Site, mut ty: TypeId) -> Result<Option<TypeId>> {
        if self.checker.typed.types.contains_projection(ty)
            && let query::Access::Query(checker) | query::Access::Complete(checker) =
                &mut self.checker
        {
            ty = checker.normalize_projected_storage(site, ty)?;
        }
        ty = self.checker.typed.types.revealed(ty).unwrap_or(ty);
        let types = &self.checker.typed.types;
        if types.has_parameters(ty)
            || types.contains_projection(ty)
            || !types.sized(ty)
            || matches!(types.get(ty), Shape::Opaque(..))
        {
            return Ok(None);
        }
        Ok(Some(ty))
    }

    fn projected_backing(&mut self, site: Site) -> Result<Option<(TypeId, bool)>> {
        let Some(writable) = self.constant_backing_mode() else {
            return Ok(None);
        };
        let ty = self.specialized_constant_type(site)?;
        Ok(self
            .normalize_backing_type(site, ty)?
            .map(|ty| (ty, writable)))
    }

    fn queue_stored_place(&mut self, site: Site, evaluate: super::Task) -> Result<()> {
        let storage = if let Some((ty, writable)) = self.projected_backing(site)? {
            Task::ConstantBacking(ty, writable)
        } else {
            Task::Stored
        };
        self.tasks.extend([super::Task::Place(storage), evaluate]);
        Ok(())
    }

    fn push_constant_backing(&mut self, ty: TypeId, value: Value, writable: bool) {
        if writable {
            self.lifetimes.has_transient_borrows = true;
            self.products.share(value);
        }
        let place = Place {
            ty: Some(ty),
            writable,
            ..Place::owned(value)
        };
        let Value::Reference(id) = self
            .products
            .storage(self.active.is_empty() && !self.retaining_promotion)
            .reference(place)
        else {
            unreachable!()
        };
        self.place_stack.push(Place {
            origin: Some(self.products.referent_root(id)),
            ..place
        });
    }

    fn initializer_place(&mut self, site: Site, initializer: usize) -> Result<()> {
        let info = self.checker.typed.initializers[initializer];
        if matches!(
            info.kind,
            InitializerKind::Static | InitializerKind::StaticMut
        ) {
            let id = self
                .products
                .static_root(LocationRoot::Static(output_index(initializer)?));
            self.place_stack.push(Place {
                origin: Some(id),
                ty: Some(info.ty),
                ..Place::owned(Value::Unfilled)
            });
            return Ok(());
        }
        let backing = self.constant_backing_mode();
        let storage = if self.has_interior_mutability(info.ty) {
            let ty = self
                .normalize_backing_type(site, info.ty)?
                .unwrap_or(info.ty);
            Task::ConstantBacking(ty, backing.unwrap_or(false))
        } else if let Some(writable) = backing
            && let Some(ty) = self.normalize_backing_type(site, info.ty)?
        {
            Task::ConstantBacking(ty, writable)
        } else {
            Task::Stored
        };
        self.tasks.extend([
            super::Task::Place(storage),
            super::Task::Need(Key::Initializer(initializer)),
        ]);
        Ok(())
    }

    pub(super) fn mutable_reference_operand(&self, site: Site) -> bool {
        matches!(
            self.checker.typed.types.get(self.constant_type(site)),
            Shape::Reference(true, ..)
        )
    }

    pub(super) fn place_expression(&mut self, site: Site, adjusted: bool) -> Result<()> {
        use super::Task::{Eval, EvalUnadjusted, Place};
        let evaluate = if adjusted {
            Eval(site)
        } else {
            EvalUnadjusted(site)
        };
        if self.push_const_capture_place(site)? {
            return Ok(());
        }
        match self.checker.syntax(site) {
            Syntax::Group(inner)
            | Syntax::Attributed(_, _, inner)
            | Syntax::Expansion(_, Some(inner)) => {
                self.tasks.push(Place(Task::Eval(site.child(inner))));
            }
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
                if let Some(slot) = self.local_slot(site)
                    && self.const_local_definition(site).is_some() =>
            {
                let ty = self.specialized_constant_type(site)?;
                let place = self.local_place(slot, ty)?;
                self.place_stack.push(place);
            }
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
                if let Some(value) = self
                    .local_constant(site)
                    .or_else(|| self.const_instance_value(site)) =>
            {
                if let Some((ty, writable)) = self.projected_backing(site)? {
                    self.push_constant_backing(ty, value, writable);
                } else {
                    self.place_stack.push(self::Place::owned(value));
                }
            }
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
                if self.has_associated_use(site) || self.scalars.contains_key(&site) =>
            {
                self.queue_stored_place(site, evaluate)?;
            }
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
                if let Some((def, info)) = self.imported_static(site) =>
            {
                let origin = self.products.static_root(LocationRoot::ImportedStatic(def));
                self.place_stack.push(self::Place {
                    origin: Some(origin),
                    ty: Some(info.ty),
                    ..self::Place::owned(Value::Unfilled)
                });
            }
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
                if !self.function_item(site) && self.imported_constant(site).is_none() =>
            {
                if let Err(initializer) = self.path(site)? {
                    self.initializer_place(site, initializer)?;
                } else {
                    self.queue_stored_place(site, evaluate)?;
                }
            }
            Syntax::Field(base, _) => {
                let (selection, steps) = match self.operations[&site] {
                    Operation::Aggregate(selection) => (selection, 0..0),
                    Operation::FieldDeref(selection, first, count) => {
                        (selection, first..first + count)
                    }
                    _ => unreachable!(),
                };
                self.tasks.push(Place(Task::Field(site, selection)));
                self.project_const_base(site, base, steps)?;
            }
            Syntax::Index(base, index) => {
                let index = site.child(index);
                let steps = self.deref_call_steps(site);
                if let Some(&Operation::IndexCall(item, signature, ..)) = self.operations.get(&site)
                {
                    let call = self.receiver_place_call(site, item, signature);
                    self.tasks.extend([
                        Place(Task::DereferenceReference(site)),
                        call.0,
                        Eval(index),
                        call.1,
                    ]);
                } else {
                    self.tasks.push(Place(Task::Index(site)));
                    if steps.is_empty()
                        && !matches!(
                            self.checker.syntax(index),
                            Syntax::Name | Syntax::Literal(_)
                        )
                        && !self.checker.typed.autoderefs.contains_key(&site)
                        && self.queue_raw_index_base(site.child(base), index)
                    {
                        return Ok(());
                    }
                    self.tasks.push(Eval(index));
                }
                self.project_const_base(site, base, steps)?;
            }
            Syntax::Unary(UnaryOp::Deref, operand) if !self.deref_call_steps(site).is_empty() => {
                self.project_const_base(site, operand, self.deref_call_steps(site))?;
            }
            Syntax::Unary(UnaryOp::Deref, operand) => {
                let operand = site.child(operand);
                self.tasks.push(Place(Task::Dereference(site)));
                if self.mutable_reference_operand(operand) {
                    self.tasks.extend([
                        Place(Task::InspectPointer(operand)),
                        Place(Task::Eval(operand)),
                    ]);
                } else {
                    self.tasks.push(Eval(operand));
                }
            }
            _ => self.queue_stored_place(site, evaluate)?,
        }
        Ok(())
    }

    fn project_const_base(&mut self, site: Site, base: NodeId, steps: Range<u32>) -> Result<()> {
        let references = self
            .checker
            .typed
            .autoderefs
            .get(&site)
            .copied()
            .unwrap_or(0);
        self.queue_deref_steps(site, site.child(base), steps, references)
    }

    pub(super) fn queue_deref_steps(
        &mut self,
        site: Site,
        base: Site,
        steps: Range<u32>,
        references: u32,
    ) -> Result<()> {
        if references != 0 {
            self.tasks
                .push(super::Task::Place(Task::Autoderef(site, references)));
        }
        for step in steps.rev() {
            self.tasks
                .push(super::Task::Place(Task::DereferenceReference(site)));
            let references = self.queue_deref_call(site, step)?;
            if references != 0 {
                self.tasks
                    .push(super::Task::Place(Task::Autoderef(site, references)));
            }
        }
        self.tasks.push(super::Task::Place(Task::Eval(base)));
        Ok(())
    }

    // Reference coercions keep the library call for runtime lowering,
    // whereas field selection records an OwnedBox step. Both use the
    // built-in projection for const checking. An explicit Deref::deref
    // call is checked as an ordinary function call.
    fn trait_deref_call(&self, step: u32) -> Option<(TypeId, TypeId, u32)> {
        let typed = &self.checker.typed;
        let DerefStep::Trait {
            item,
            signature,
            references,
        } = typed.deref_steps[step as usize]
        else {
            return None;
        };
        if let Shape::Function { parameters, .. } = typed.types.get(signature)
            && let [receiver] = typed.types.lists.get(parameters)
            && let Shape::Reference(_, _, owner) = typed.types.get(*receiver)
            && let Shape::Aggregate(def, ..) = typed.types.get(owner)
            && typed.aggregates.is_owned_box(def)
        {
            return None;
        }
        Some((item, signature, references))
    }

    pub(super) fn queue_deref_call(&mut self, site: Site, step: u32) -> Result<u32> {
        let Some((item, signature, references)) = self.trait_deref_call(step) else {
            return Err(self
                .checker
                .error(site, "constant execution cannot dereference an owned box"));
        };
        let (invoke, borrow) = self.receiver_place_call(site, item, signature);
        self.tasks.extend([invoke, borrow]);
        Ok(references)
    }

    fn receiver_place_call(
        &self,
        site: Site,
        item: TypeId,
        signature: TypeId,
    ) -> (super::Task, super::Task) {
        let types = &self.checker.typed.types;
        let Shape::Function { parameters, .. } = types.get(signature) else {
            unreachable!()
        };
        let borrow = types.lists.get(parameters)[0];
        let Shape::Item(def, ..) = types.get(item) else {
            unreachable!()
        };
        (
            super::Task::InvokeConst(Call::direct(def, item, site)),
            super::Task::Place(Task::BorrowReceiver(site, borrow)),
        )
    }

    pub(super) fn deref_call_steps(&self, site: Site) -> Range<u32> {
        match self.operations.get(&site) {
            Some(&Operation::DerefCall(step)) => step..step + 1,
            Some(
                &Operation::FieldDeref(_, first, count)
                | &Operation::MethodDeref(_, first, count)
                | &Operation::IndexDeref(first, count, _)
                | &Operation::IndexCall(_, _, first, count),
            ) => first..first + count,
            _ => 0..0,
        }
    }

    pub(super) fn validate_projection_calls(
        &mut self,
        site: Site,
        root: Site,
        key: Key,
        promotion: bool,
        context: Option<BodyEvaluation>,
    ) -> Result<bool> {
        let steps = self.deref_call_steps(site);
        if !steps.is_empty()
            && self.checker.typed.deref_steps[steps.start as usize].references() == 0
        {
            let (Syntax::Field(base, _)
            | Syntax::Unary(UnaryOp::Deref, base)
            | Syntax::MethodCall(base, ..)
            | Syntax::GenericMethodCall(base, ..)
            | Syntax::Index(base, _)) = self.checker.syntax(site)
            else {
                unreachable!()
            };
            self.validate_const_borrow(key, site, site.child(base))?;
        }
        let overloaded = !steps.is_empty();
        for step in steps {
            self.require_deref_call(site, root, key, step, promotion, context)?;
        }
        Ok(overloaded)
    }

    pub(super) fn require_deref_call(
        &mut self,
        site: Site,
        root: Site,
        key: Key,
        step: u32,
        promotion: bool,
        context: Option<BodyEvaluation>,
    ) -> Result<()> {
        let Some((item, ..)) = self.trait_deref_call(step) else {
            // Box has a built-in place projection. A const fn may read
            // the pointee at runtime or take another arm in a constant.
            // Check for owned storage when executing that projection.
            return Ok(());
        };
        self.validate_const_place_call(site, item, root, key, promotion, context)
    }

    pub(super) fn validate_const_index(
        &mut self,
        site: Site,
        (base, index, item): (NodeId, NodeId, TypeId),
        (root, key): (Site, Key),
        (promotion, context): (bool, Option<BodyEvaluation>),
    ) -> Result<()> {
        self.validate_const_place_call(site, item, root, key, promotion, context)?;
        let overloaded = self.validate_projection_calls(site, root, key, promotion, context)?;
        if !overloaded && !self.checker.typed.autoderefs.contains_key(&site) {
            self.validate_const_borrow(key, site, site.child(base))?;
        }
        self.syntax.extend([
            (site.child(index), Use::Value),
            (site.child(base), Use::Place),
        ]);
        Ok(())
    }

    pub(super) fn validate_const_place_call(
        &mut self,
        site: Site,
        item: TypeId,
        root: Site,
        key: Key,
        promotion: bool,
        context: Option<BodyEvaluation>,
    ) -> Result<()> {
        let call = self
            .const_item_call(site, item, None)
            .filter(|call| {
                !promotion
                    || self
                        .checker
                        .graph
                        .policy_flag(call.def, crate::names::api_policy::PROMOTABLE)
            })
            .ok_or_else(|| self.non_const_call(root, context))?;
        if let Key::Initializer(index) = key {
            self.initializer_calls.insert(index);
        }
        self.require_const_call(call, root, key)
    }

    pub(super) fn const_slice_length(&mut self, site: Site) -> Result<()> {
        let value = pop_value(&mut self.values)?;
        if let Value::Pointer(id) = value {
            let length = self.products.pointer(id).metadata;
            self.values.push(Value::scalar(length.into()));
            return Ok(());
        }
        let place = self.dereference_place(site, value)?;
        let length = place
            .ty
            .and_then(|ty| match self.checker.typed.types.get(ty) {
                Shape::Array(_, length) => Some(store::array_length(length)),
                _ => None,
            });
        if let Some(length) = length {
            self.values.push(Value::scalar(length.into()));
        } else {
            self.tasks.extend([
                super::Task::SliceLength(site),
                super::Task::Place(Task::Load(place)),
            ]);
        }
        Ok(())
    }

    pub(super) fn loaded_slice_length(&mut self, site: Site) -> Result<()> {
        let value = pop_value(&mut self.values)?;
        let length = self.value_length(value).ok_or_else(|| {
            self.checker.error(
                site,
                "constant slice length requires initialized slice metadata",
            )
        })?;
        self.values.push(Value::scalar(length.into()));
        Ok(())
    }

    fn value_length(&self, value: Value) -> Option<u64> {
        use super::products::Sequence;
        match value {
            Value::Text(id) => Some(self.products.text(id).len() as u64),
            Value::Image(id) => Some(self.products.image(id).len() as u64),
            Value::Product(id) => match self.products.product(id).1 {
                Sequence::Fields(values) => Some(values.len() as u64),
                Sequence::Repeat(_, length) => Some(length),
                Sequence::Union(..) => None,
            },
            _ => None,
        }
    }

    pub(super) fn dereference_place(&self, site: Site, value: Value) -> Result<Place> {
        let (id, slice) = match value {
            Value::Reference(id) => (id, None),
            Value::Pointer(pointer) => match self.products.pointer(pointer).address {
                PointerAddress::Referent(id) => (id, None),
                PointerAddress::Subslice { referent, .. } => {
                    (referent, NonZeroU32::new(pointer + 1))
                }
                PointerAddress::Absolute(_) => {
                    return Err(self
                        .checker
                        .error(site, "constant pointer has no allocation provenance"));
                }
                PointerAddress::TypeIdentity { .. } => {
                    return Err(self.checker.error(
                        site,
                        "constant execution cannot dereference a type identity",
                    ));
                }
                PointerAddress::Vtable { .. } => {
                    return Err(self.checker.error(
                        site,
                        "constant execution cannot dereference a vtable directly",
                    ));
                }
            },
            Value::Unfilled => {
                return Err(self
                    .checker
                    .error(site, "local may be uninitialized at this read"));
            }
            _ => {
                return Err(self
                    .checker
                    .error(site, "constant dereference does not have reference storage"));
            }
        };
        let referent = self.products.referent(id);
        Ok(Place {
            through: NonZeroU32::new(id + 1),
            slice,
            ..referent
        })
    }

    pub(super) fn slice_view(&self, place: Place) -> Option<SliceView> {
        let referent = place.through?.get() - 1;
        if let Some(id) = place.slice {
            let pointer = self.products.pointer(id.get() - 1);
            let first = match pointer.address {
                PointerAddress::Subslice { first, .. } => first,
                PointerAddress::Referent(_) => 0,
                _ => unreachable!(),
            };
            return Some(SliceView {
                referent,
                first,
                length: pointer.metadata,
            });
        }
        // A UTF-8 literal and its as_bytes view share backing storage.
        let length = match (self.checker.typed.types.get(place.ty?), place.value) {
            (Shape::Array(_, length), _) => store::array_length(length),
            (Shape::Primitive(Primitive::Str), Value::Text(text)) => {
                self.products.text(text).len() as u64
            }
            (Shape::Slice(element), Value::Text(text))
                if element == Primitive::Integer(IntType::U8).ty() =>
            {
                self.products.text(text).len() as u64
            }
            _ => return None,
        };
        Some(SliceView {
            referent,
            first: 0,
            length,
        })
    }

    pub(super) fn subslice_place(
        &mut self,
        site: Site,
        place: Place,
        first: u64,
        trailing: u64,
    ) -> Result<Place> {
        let view = self.slice_view(place).ok_or_else(|| {
            self.checker
                .error(site, "constant subslice requires slice storage")
        })?;
        let length = view
            .length
            .checked_sub(first)
            .and_then(|len| len.checked_sub(trailing))
            .ok_or_else(|| {
                self.checker
                    .error(site, "constant subslice is out of bounds")
            })?;
        Ok(self.offset_slice(place, view, first, length))
    }

    /// The caller checks the new range against either the source slice
    /// or its backing allocation before projecting it.
    fn offset_slice(&mut self, place: Place, view: SliceView, first: u64, length: u64) -> Place {
        let Value::Pointer(pointer) = self.constant_pointer(ConstantPointer {
            address: PointerAddress::Subslice {
                referent: view.referent,
                first: view.first + first,
            },
            metadata: length,
        }) else {
            unreachable!()
        };
        Place {
            slice: NonZeroU32::new(pointer + 1),
            ..place
        }
    }

    pub(super) fn subarray_place(
        &mut self,
        site: Site,
        mut place: Place,
        first: u64,
        length: u64,
    ) -> Result<Place> {
        if self.slice_view(place).is_none() {
            let mutable = place.writable
                || place.through.is_none()
                    && place.origin.is_some_and(|id| {
                        matches!(self.products.location(id).root, LocationRoot::Local(_))
                    });
            let reference = self.borrow_const_place(site, place, mutable)?;
            place = self.dereference_place(site, reference)?;
        }
        let trailing = self
            .slice_view(place)
            .and_then(|view| view.length.checked_sub(first)?.checked_sub(length))
            .ok_or_else(|| {
                self.checker
                    .error(site, "constant subarray is out of bounds")
            })?;
        self.subslice_place(site, place, first, trailing)
    }

    pub(super) fn selected_array_view(&self, place: Place) -> Option<SliceView> {
        place.slice?;
        self.slice_view(place)
    }

    pub(super) fn copy_const_array_range(
        &mut self,
        site: Site,
        value: Value,
        view: SliceView,
    ) -> Result<Value> {
        let temporary = self.active.is_empty() && !self.retaining_promotion;
        if let Value::Image(id) = value {
            let start = usize::try_from(view.first)?;
            let end = start
                .checked_add(usize::try_from(view.length)?)
                .ok_or(Missing("byte range end"))?;
            let snapshot = self
                .products
                .image(id)
                .byte_snapshot(start..end)
                .ok_or_else(|| {
                    self.checker
                        .error(site, "constant subarray requires initialized array storage")
                })?;
            return Ok(self.products.save_image(None, snapshot, temporary)?);
        }
        self.products
            .copy_array_range(value, view.first, view.length, temporary)
            .ok_or_else(|| {
                self.checker
                    .error(site, "constant subarray requires initialized array storage")
            })
    }

    pub(super) fn store_const_array_view(
        &mut self,
        site: Site,
        place: Place,
        view: SliceView,
        value: Value,
    ) -> Result<()> {
        if !place.writable {
            return Err(self.checker.error(
                site,
                "constant execution cannot write through shared storage",
            ));
        }
        if self.value_length(value) != Some(view.length) {
            return Err(self
                .checker
                .error(site, "constant subarray assignment has the wrong length"));
        }
        if let Value::Image(id) = value {
            return self.store_byte_range(view, id, site);
        }
        for index in 0..view.length {
            let element = self
                .products
                .element(value, index)
                .ok_or(Missing("element"))?;
            self.products.share(element);
            let target = self.index_const_place(place, index, site)?;
            self.write_const_place(site, target, element)?;
        }
        Ok(())
    }

    pub(super) fn constant_length(&mut self, place: Place, site: Site) -> Result<u64> {
        if let Some(view) = self.slice_view(place) {
            return Ok(view.length);
        }
        if let Some(ty) = place.ty
            && let Shape::Array(_, length) = self.checker.typed.types.get(ty)
        {
            return Ok(store::array_length(length));
        }
        let value = self.pattern_place_value(place, site)?;
        self.value_length(value).ok_or_else(|| {
            self.checker.error(
                site,
                "constant slice length requires initialized slice metadata",
            )
        })
    }

    pub(super) fn view_raw_place(&mut self, place: &mut Place, ty: TypeId) {
        if place.byte_addressed {
            place.ty = Some(ty);
            return;
        }
        let Some(backing) = place.ty else { return };
        let types = &self.checker.typed.types;
        if types.sized(ty)
            && !types.has_parameters(ty)
            && !types.contains_projection(ty)
            && !self.same_transfer_type(place.ty, ty)
            && types.sized(backing)
            && place.slice.is_none()
            && let Some(origin) = place.projection_base(&mut self.products, types)
        {
            place.origin = Some(
                self.products
                    .location_child(origin, StorageProjection::ByteOffset(backing, 0)),
            );
            place.ty = Some(ty);
            place.byte_addressed = true;
        }
    }

    pub(in crate::names::types) fn metadata_dereference_place(
        &mut self,
        source: Site,
        value: Value,
        raw: Option<(TypeId, bool)>,
    ) -> Result<Place> {
        let mut place = self.reference_place(source, value, raw.map(|(ty, _)| ty))?;
        if let Some((ty, aligned)) = raw
            && place.raw != RawPlace::Numeric
        {
            self.view_raw_place(&mut place, ty);
            if let Value::Pointer(pointer) = value
                && place.slice.is_none()
                && matches!(
                    self.checker.typed.types.get(ty),
                    Shape::Slice(_) | Shape::Primitive(Primitive::Str)
                )
            {
                // A slice built from raw parts keeps its own length.
                let view = self.whole_or_subslice(place, pointer);
                if view != pointer {
                    place.slice = NonZeroU32::new(view + 1);
                }
            }
            if aligned
                && let Some(ty) = place.ty
                && self.checker.typed.types.sized(ty)
                && !self.memory_is_aligned(place, ty)?
            {
                return Err(self
                    .checker
                    .error(source, "constant raw pointer read is unaligned"));
            }
        }
        Ok(place)
    }

    pub(super) fn pattern_place_value(&mut self, place: Place, site: Site) -> Result<Value> {
        if place.raw == RawPlace::Slice {
            return Ok(Value::Unfilled);
        }
        self.check_raw_read(place, self.memory_diagnostic_site(site))?;
        if place.byte_addressed {
            return self.read_byte_place(place, site);
        }
        let Some(id) = place.origin else {
            return Ok(place.value);
        };
        let value = match self.products.location(id).root {
            // A pattern inspects the live value. Only a by-value binding
            // shares a product with the arm.
            LocationRoot::Local(slot) => self.read_local_place(place, slot, site)?,
            LocationRoot::Referent(root) => {
                self.read_projection(id, self.products.referent(root).value, site)?
            }
            LocationRoot::Static(initializer) => {
                let init = self.checker.typed.initializers[initializer as usize];
                self.check_static_read(site, init, place.raw != RawPlace::None)?;
                let key = Key::Initializer(initializer as usize);
                let value = if let Some(value) = self.value(key) {
                    value
                } else {
                    if self.active.len() >= 128 {
                        return Err(self
                            .checker
                            .error(site, "constant execution frame limit exceeded"));
                    }
                    let floor = self.tasks.len();
                    self.tasks.push(super::Task::Need(key));
                    self.evaluate_tasks_above(site, false, floor)?
                };
                self.read_projection(id, value, site)?
            }
            LocationRoot::ImportedStatic(def) => {
                let value = self.read_imported_static(def, site)?;
                self.read_projection(id, value, site)?
            }
        };
        if matches!(value, Value::Unfilled) {
            return Err(self
                .checker
                .error(site, "constant pattern requires initialized storage"));
        }
        Ok(value)
    }

    pub(super) fn slice_backing_place(&self, view: SliceView) -> Place {
        let mut place = self.products.referent(view.referent);
        place.through = NonZeroU32::new(view.referent + 1);
        place
    }

    pub(super) fn project_pattern_place(
        &mut self,
        mut place: Place,
        ty: TypeId,
        projection: StorageProjection,
    ) -> Option<Place> {
        if let StorageProjection::Field(owner, AggregateOp::Field(field)) = projection
            && let Some(backing) = place.ty
            && backing != owner
            && (self.checker.typed.transparent_field(owner) == Some((field, ty))
                || raw::is_transparent_unsized_tail(&self.checker.typed, owner, field))
            && self.checker.typed.slice_storage_matches(ty, backing)
        {
            // The converted reference points straight at the slice storage.
            // Keep its original address and extent when selecting the wrapper field.
            return Some(place);
        }
        let parent = place.projection_base(&mut self.products, &self.checker.typed.types)?;
        place.origin = Some(self.products.location_child(parent, projection));
        place.ty = Some(ty);
        place.value = Value::Unfilled;
        Some(place)
    }

    pub(super) fn borrow_const_place(
        &mut self,
        site: Site,
        place: Place,
        mutable: bool,
    ) -> Result<Value> {
        if mutable && !place.writable && place.through.is_some() && place.raw == RawPlace::None {
            return Err(self.checker.error(
                site,
                "constant execution cannot borrow shared storage mutably",
            ));
        }
        let writable = mutable && (place.through.is_none() || place.writable);
        self.reference_const_place(site, place, writable)
    }

    /// A length pointer at its referent's start views the whole referent
    /// only when the lengths agree. Any other view, such as a shortened
    /// slice built from raw parts, is a subslice, so a later dereference
    /// keeps the pointer's own length.
    fn whole_or_subslice(&mut self, place: Place, pointer: u32) -> u32 {
        let value = self.products.pointer(pointer);
        let PointerAddress::Referent(referent) = value.address else {
            return pointer;
        };
        let whole = self.slice_view(Place {
            slice: None,
            ..place
        });
        if whole.is_some_and(|view| view.length == value.metadata) {
            return pointer;
        }
        // Publication checks that the view stays inside its allocation.
        self.lifetimes.has_transient_borrows = true;
        let Value::Pointer(id) = self.constant_pointer(ConstantPointer {
            address: PointerAddress::Subslice { referent, first: 0 },
            ..value
        }) else {
            unreachable!()
        };
        id
    }

    fn reference_const_place(
        &mut self,
        site: Site,
        mut place: Place,
        writable: bool,
    ) -> Result<Value> {
        if place.raw == RawPlace::Numeric {
            return Ok(place.value);
        }
        place.materialize_index(&mut self.products, &self.checker.typed.types)?;
        if place.raw != RawPlace::None {
            place.raw = RawPlace::Derived;
        }
        if let Some(reference) = place.through {
            let reference = reference.get() - 1;
            let previous = self.products.referent(reference);
            if let Some(id) = place.slice {
                let pointer = self.whole_or_subslice(place, id.get() - 1);
                if writable == previous.writable && place.raw == previous.raw {
                    return Ok(Value::Pointer(pointer));
                }
                let mut backing = previous;
                if backing.origin.is_none() {
                    backing.origin = Some(self.products.referent_root(reference));
                }
                backing.writable = writable;
                backing.raw = place.raw;
                let temporary = self.active.is_empty() && !self.retaining_promotion;
                let Value::Reference(referent) =
                    self.products.storage(temporary).reference(backing)
                else {
                    unreachable!()
                };
                let pointer = self.products.pointer(pointer);
                let address = match pointer.address {
                    PointerAddress::Subslice { first, .. } => {
                        PointerAddress::Subslice { referent, first }
                    }
                    PointerAddress::Referent(_) => PointerAddress::Referent(referent),
                    _ => unreachable!(),
                };
                return Ok(self.constant_pointer(ConstantPointer { address, ..pointer }));
            }
            if place.origin == previous.origin
                && place.ty == previous.ty
                && place.raw == previous.raw
                && writable == previous.writable
            {
                return Ok(Value::Reference(reference));
            }
        }
        let root = place.origin.map(|id| self.products.location(id).root);
        let local = matches!(root, Some(LocationRoot::Local(_)));
        if local || writable && !root.is_some_and(LocationRoot::is_static) {
            self.lifetimes.has_transient_borrows = true;
        }
        place.writable = writable;
        if place.ty.is_none() {
            place.ty = Some(self.specialized_constant_type(site)?);
        }
        let value = self
            .products
            .storage(self.active.is_empty() && !self.retaining_promotion)
            .reference(place);
        if local && let Some(origins) = &mut self.pattern_borrows {
            let Value::Reference(id) = value else {
                unreachable!()
            };
            origins.insert(id, site);
        }
        Ok(value)
    }

    fn checked_borrow(
        &mut self,
        site: Site,
        place: Place,
        mutable: bool,
        root: Site,
    ) -> Result<()> {
        if self.checker.graph.has_source_memory()
            && let Some(origin) = place.origin
            && let LocationRoot::Local(slot) = self.products.location(origin).root
            && self.products.location(origin).parent.is_none()
            && self.live_local(origin, slot) == Some(Value::Unfilled)
        {
            return Err(self
                .checker
                .error(root, "borrowed place may be uninitialized or moved"));
        }
        let value = self.borrow_const_place(site, place, mutable)?;
        self.values.push(value);
        Ok(())
    }

    fn inspect_pointer_place(&mut self, site: Site) -> Result<Value> {
        let place = self.pop_place()?;
        if place.byte_addressed {
            self.read_byte_place(place, site)
        } else {
            self.pattern_place_value(place, site)
        }
    }

    pub(super) fn place_task(&mut self, task: &Task, root: Site) -> Result<()> {
        match *task {
            Task::Eval(site) => self.place_expression(site, true)?,
            Task::Stored => self
                .place_stack
                .push(Place::owned(pop_value(&mut self.values)?)),
            Task::ConstantBacking(ty, writable) => {
                let value = pop_value(&mut self.values)?;
                self.push_constant_backing(ty, value, writable);
            }
            Task::Update(load) => {
                let place = self.pop_place()?;
                if load {
                    self.tasks.push(super::Task::Place(Task::Load(place)));
                } else {
                    self.values.push(Value::Unfilled);
                }
            }
            Task::Read(site) => {
                let place = self.pop_place()?;
                if place.raw != RawPlace::None {
                    self.check_raw_read(place, self.index_diagnostic_site(root, site))?;
                }
                self.check_place_read(place, self.constant_type(site), site)?;
                if let Some(origin) = place.origin
                    && let LocationRoot::Local(slot) = self.products.location(origin).root
                {
                    let value = self.load_local_place(place, slot, root)?;
                    if matches!(value, Value::Unfilled) {
                        if self.const_access(site) == Access::Indexed {
                            return Err(self.checker.error(
                                self.index_diagnostic_site(root, site),
                                "indexed array may be uninitialized or moved",
                            ));
                        }
                        return Err(self.checker.error(
                            self.const_callable_body().unwrap_or(site),
                            "local may be uninitialized at this read",
                        ));
                    }
                    if self.const_access(site) == Access::Owned
                        && self.const_value_moves(site, self.constant_type(site))?
                    {
                        self.move_const_place(site, place)?;
                    }
                    self.values.push(value);
                    return Ok(());
                }
                self.tasks.extend([
                    super::Task::Place(Task::Initialized(site)),
                    super::Task::Place(Task::Load(place)),
                ]);
            }
            Task::Initialized(site) => {
                if matches!(self.values.last(), Some(Value::Unfilled)) {
                    return Err(self.checker.error(
                        self.const_callable_body().unwrap_or(site),
                        "local may be uninitialized at this read",
                    ));
                }
            }
            Task::Load(place) => {
                self.check_raw_read(place, root)?;
                if place.byte_addressed {
                    let value = self.read_byte_place(place, root)?;
                    self.products.share(value);
                    self.values.push(value);
                    return Ok(());
                }
                if let Some(id) = place.origin {
                    match self.products.location(id).root {
                        LocationRoot::Static(initializer) => {
                            let init = self.checker.typed.initializers[initializer as usize];
                            self.check_static_read(root, init, place.raw != RawPlace::None)?;
                            self.tasks.extend([
                                super::Task::Place(Task::LoadProjection(id)),
                                super::Task::Need(Key::Initializer(initializer as usize)),
                            ]);
                        }
                        LocationRoot::ImportedStatic(def) => {
                            let value = self.read_imported_static(def, root)?;
                            let value = self.read_projection(id, value, root)?;
                            self.products.share(value);
                            self.values.push(value);
                        }
                        LocationRoot::Referent(referent) => {
                            let value = self.read_projection(
                                id,
                                self.products.referent(referent).value,
                                root,
                            )?;
                            self.products.share(value);
                            self.values.push(value);
                        }
                        LocationRoot::Local(slot) => {
                            let value = self.load_local_place(place, slot, root)?;
                            self.values.push(value);
                        }
                    }
                } else {
                    self.products.share(place.value);
                    self.values.push(place.value);
                }
            }
            Task::LoadProjection(id) => {
                let value = pop_value(&mut self.values)?;
                let value = self.read_projection(id, value, root)?;
                self.products.share(value);
                self.values.push(value);
            }
            Task::Borrow {
                source,
                operand,
                mutable,
            } => {
                let place = self.pop_place()?;
                let diagnostic = self.index_diagnostic_site(root, source);
                if matches!(
                    self.checker.syntax(source),
                    Syntax::Unary(UnaryOp::RawConst | UnaryOp::RawMut, _)
                ) {
                    let value = self.raw_address(operand, place, mutable, diagnostic)?;
                    self.values.push(value);
                } else if place.raw != RawPlace::None {
                    let value = self.raw_reference(operand, place, mutable, diagnostic)?;
                    self.values.push(value);
                } else {
                    self.checked_borrow(operand, place, mutable, root)?;
                }
                if let Some(origins) = &mut self.pattern_borrows
                    && let Some(Value::Reference(id)) = self.values.last()
                    && let Some(site) = origins.get_mut(id)
                    && *site == operand
                {
                    *site = source;
                }
            }
            Task::InspectPointer(site) => {
                let pointer = self.inspect_pointer_place(site)?;
                self.values.push(pointer);
            }
            Task::Reborrow(site, mutable, target) => {
                let pointer = self.inspect_pointer_place(site)?;
                let referent = self.reference_place(site, pointer, None)?;
                self.checked_borrow(site, referent, mutable, root)?;
                let value = pop_value(&mut self.values)?;
                let value = self.reborrow_pointer_metadata(pointer, value);
                self.values.push(value);
                if let Some(target) = target {
                    let source = self.specialized_constant_type(site)?;
                    let target = self.specialize_call_type(site, target)?;
                    let target = self.specialize_associated_type(site, target)?;
                    self.convert_pointer(source, target)?;
                }
            }
            Task::Dereference(site) | Task::DereferenceReference(site) => {
                let value = pop_value(&mut self.values)?;
                let explicit = matches!(task, Task::Dereference(_));
                let raw = explicit && self.raw_deref_mutability(site).is_some();
                let diagnostic = if raw {
                    self.index_diagnostic_site(root, site)
                } else {
                    site
                };
                let target = raw
                    .then(|| self.specialized_constant_type(site))
                    .transpose()?;
                let mut place = self.reference_place(diagnostic, value, target)?;
                // An implicit dereference uses the reference's retained
                // pointee. The site may describe a later field or index.
                if place.raw != RawPlace::Numeric && (raw || explicit && place.byte_addressed) {
                    let ty = match target {
                        Some(ty) => ty,
                        None => self.specialized_constant_type(site)?,
                    };
                    self.view_raw_place(&mut place, ty);
                    if raw {
                        place.raw = if self.checker.typed.types.sized(ty) {
                            RawPlace::Direct
                        } else {
                            RawPlace::Derived
                        };
                        if matches!(
                            self.checker.typed.types.get(ty),
                            Shape::Slice(_) | Shape::Primitive(Primitive::Str)
                        ) {
                            place = Self::raw_slice_place(place, value);
                        }
                    }
                }
                self.place_stack.push(place);
            }
            Task::Autoderef(site, count) => {
                if count > 1 {
                    self.tasks
                        .push(super::Task::Place(Task::Autoderef(site, count - 1)));
                }
                let place = self.pop_place()?;
                self.tasks.extend([
                    super::Task::Place(Task::DereferenceReference(site)),
                    super::Task::Place(Task::Load(place)),
                ]);
            }
            Task::BorrowReceiver(site, borrow) => {
                let mut place = self.pop_place()?;
                let Shape::Reference(mutable, _, owner) = self.checker.typed.types.get(borrow)
                else {
                    unreachable!()
                };
                if place.ty.is_none() {
                    let owner = self.specialize_call_type(site, owner)?;
                    place.ty = Some(self.specialize_associated_type(site, owner)?);
                }
                self.checked_borrow(site, place, mutable, root)?;
            }
            Task::Field(site, selection) => {
                let mut place = self.pop_place()?;
                self.project_raw_alignment(&mut place)?;
                if self.project_viewed_field(site, &mut place, selection)? {
                    // The field was projected through the pointer's original backing storage.
                } else if let Some(parent) =
                    place.projection_base(&mut self.products, &self.checker.typed.types)
                {
                    let owner = place.ty.ok_or(Missing("type of a constant place"))?;
                    let ty = self.projected_field_type(site, owner, selection)?;
                    place.ty = Some(ty);
                    place.value = Value::Unfilled;
                    place.origin = Some(
                        self.products
                            .location_child(parent, StorageProjection::Field(owner, selection)),
                    );
                } else {
                    let Syntax::Field(base, _) = self.checker.syntax(site) else {
                        unreachable!()
                    };
                    let owner = self.specialized_constant_type(site.child(base))?;
                    place.value = self
                        .project_const_value(
                            place.value,
                            StorageProjection::Field(owner, selection),
                            root,
                        )?
                        .unwrap_or(Value::Unfilled);
                    place.ty = None;
                }
                self.place_stack.push(place);
            }
            Task::Index(site) => {
                if matches!(self.operations.get(&site), Some(Operation::IndexRange(..))) {
                    return Err(self.non_const_call(root, None));
                }
                let index = u64::try_from(pop_value(&mut self.values)?.bits())?;
                let mut place = self.pop_place()?;
                let diagnostic = |evaluation: &Self| evaluation.index_diagnostic_site(root, site);
                self.project_raw_alignment(&mut place)?;
                let place = if place.raw == RawPlace::Slice || self.element_backed_slice(place) {
                    let element = self.specialized_constant_type(site)?;
                    self.slice_element(place, index, element, diagnostic(self))?
                } else if let Some(owner) = place.ty
                    && let Shape::Array(stored, _) = self.checker.typed.types.get(owner)
                    && let Some(referent) = place.through
                    && matches!(
                        self.operations.get(&site),
                        Some(Operation::IndexDynamic | Operation::IndexDeref(_, _, true))
                    )
                    && let element = self.specialized_constant_type(site)?
                    && element != stored
                {
                    // A transmuted slice keeps its allocation and length.
                    // Index the allocation using the viewed element layout.
                    let slice = place
                        .slice
                        .map_or(Value::Reference(referent.get() - 1), |slice| {
                            Value::Pointer(slice.get() - 1)
                        });
                    if self
                        .slice_view(place)
                        .is_some_and(|view| index >= view.length)
                    {
                        self.outcome.runtime_fault = true;
                        return Err(self
                            .checker
                            .error(diagnostic(self), "constant index is out of bounds"));
                    }
                    let pointer = self.const_slice_element(site, slice, index, element, element)?;
                    self.dereference_place(site, pointer)?
                } else {
                    self.index_const_place_with(place, index, site, diagnostic)?
                };
                self.place_stack.push(place);
            }
        }
        Ok(())
    }

    fn projected_field_type(
        &mut self,
        site: Site,
        owner: TypeId,
        selection: AggregateOp,
    ) -> Result<TypeId> {
        let mut ty = match selection {
            AggregateOp::TupleField(index) => {
                let Shape::Tuple(fields) = self.checker.typed.types.get(owner) else {
                    unreachable!()
                };
                self.checker.typed.types.lists.get(fields)[index as usize]
            }
            AggregateOp::Field(id) => {
                if let query::Access::Query(checker) | query::Access::Complete(checker) =
                    &mut self.checker
                    && matches!(checker.typed.types.get(owner), Shape::Aggregate(..))
                {
                    checker.prepare_const_value_fields(owner)?;
                }
                let typed = &self.checker.typed;
                let field = typed.aggregates.field_type(owner, id);
                if typed.types.has_parameters(field) {
                    self.specialized_constant_type(site)?
                } else {
                    field
                }
            }
            AggregateOp::Constructor(_) => unreachable!(),
        };
        if self.checker.typed.types.contains_projection(ty)
            && let query::Access::Query(checker) | query::Access::Complete(checker) =
                &mut self.checker
        {
            ty = checker.normalize_projected_storage(site, ty)?;
        }
        Ok(ty)
    }

    pub(super) fn index_const_place(
        &mut self,
        place: Place,
        index: u64,
        site: Site,
    ) -> Result<Place> {
        self.index_const_place_with(place, index, site, |_| site)
    }

    pub(super) fn index_diagnostic_site(&self, root: Site, site: Site) -> Site {
        self.const_callable_body().unwrap_or_else(|| {
            if self.checker.site_contains(root, site)
                && matches!(self.checker.syntax(root), Syntax::Block(..))
            {
                root
            } else {
                site
            }
        })
    }

    fn index_const_place_with(
        &mut self,
        mut place: Place,
        mut index: u64,
        site: Site,
        diagnostic: impl Fn(&Self) -> Site,
    ) -> Result<Place> {
        let out_of_bounds = |this: &mut Self| {
            this.outcome.runtime_fault = true;
            this.checker
                .error(diagnostic(this), "constant index is out of bounds")
        };
        if let Some(slice) = place.slice.take() {
            let pointer = self.products.pointer(slice.get() - 1);
            if index >= pointer.metadata {
                return Err(out_of_bounds(self));
            }
            let PointerAddress::Subslice { first, .. } = pointer.address else {
                unreachable!()
            };
            index += first;
        }
        if let Some(parent) = place.projection_base(&mut self.products, &self.checker.typed.types) {
            let owner = place.ty.ok_or(Missing("type of a constant place"))?;
            let (owner, element, length) =
                if let Shape::Array(element, length) = self.checker.typed.types.get(owner) {
                    (owner, element, store::array_length(length))
                } else {
                    let owner = self.text_backing_array(parent, owner).ok_or_else(|| {
                        self.checker
                            .error(site, "constant index requires array storage")
                    })?;
                    let Shape::Array(element, length) = self.checker.typed.types.get(owner) else {
                        unreachable!();
                    };
                    (owner, element, store::array_length(length))
                };
            if index >= length {
                return Err(out_of_bounds(self));
            }
            place.value = Value::Unfilled;
            if matches!(self.products.location(parent).root, LocationRoot::Local(_)) {
                place.origin = Some(parent);
                place.inline_index = index;
            } else {
                place.ty = Some(element);
                place.origin = Some(
                    self.products
                        .location_child(parent, StorageProjection::Index(owner, index)),
                );
            }
        } else {
            place.value = self
                .products
                .element(place.value, index)
                .ok_or_else(|| out_of_bounds(self))?;
            place.ty = None;
        }
        Ok(place)
    }

    fn text_backing_array(&mut self, root: NonZeroU32, owner: TypeId) -> Option<TypeId> {
        let element = Primitive::Integer(IntType::U8).ty();
        let types = &self.checker.typed.types;
        if !matches!(types.get(owner), Shape::Primitive(Primitive::Str))
            && !matches!(types.get(owner), Shape::Slice(item) if item == element)
        {
            return None;
        }
        let Location {
            root: LocationRoot::Referent(referent),
            parent: None,
            ..
        } = self.products.location(root)
        else {
            return None;
        };
        let backing = self.products.referent(referent);
        let Value::Text(text) = backing.value else {
            return None;
        };
        if let Some(array) = backing.ty
            && types.byte_array_length(array).is_some()
        {
            return Some(array);
        }
        // A byte view keeps the original literal allocation. Record its
        // physical array shape so indexing and relocations share one path.
        let length = self.products.text(text).len() as u64;
        let shape = Shape::Array(element, length_words(length));
        let array = if let Some(array) = types.find_shape(shape) {
            array
        } else {
            let (super::query::Access::Query(checker) | super::query::Access::Complete(checker)) =
                &mut self.checker
            else {
                return None;
            };
            checker.typed.types.intern(shape)
        };
        self.products.set_text_backing(referent, array);
        Some(array)
    }

    fn load_local_place(&mut self, place: Place, slot: u32, source: Site) -> Result<Value> {
        let value = self.read_local_place(place, slot, source)?;
        self.products.share(value);
        Ok(value)
    }

    fn read_local_place(&mut self, place: Place, slot: u32, source: Site) -> Result<Value> {
        if place.byte_addressed {
            return self.read_byte_place(place, source);
        }
        let root = self.collect_place_projections(place)?;
        let mut value = self.live_local(root, slot).unwrap_or(Value::Unfilled);
        if let Value::Image(id) = value {
            return self.read_image_place(id, place, source);
        }
        while let Some(projection) = self.storage_projections.pop() {
            value = self
                .project_const_value(value, projection, source)?
                .unwrap_or(Value::Unfilled);
        }
        Ok(value)
    }

    fn collect_place_projections(&mut self, place: Place) -> Result<NonZeroU32> {
        if place.inline_index != u64::MAX {
            self.storage_projections.push(StorageProjection::Index(
                place.ty.ok_or(Missing("constant array projection type"))?,
                place.inline_index,
            ));
        }
        self.collect_projections(place.origin.ok_or(Missing("constant storage origin"))?)
    }

    fn collect_projections(&mut self, mut id: NonZeroU32) -> Result<NonZeroU32> {
        while let Some(parent) = self.products.location(id).parent {
            self.storage_projections.push(
                self.products
                    .location(id)
                    .projection
                    .ok_or(Missing("constant storage projection"))?,
            );
            id = parent;
        }
        Ok(id)
    }

    fn live_local(&self, root: NonZeroU32, slot: u32) -> Option<Value> {
        let control = self.control.as_ref()?;
        (control.roots.get(slot as usize).copied().flatten() == Some(root))
            .then(|| control.slots[slot as usize])
    }

    pub(super) fn has_expired_local(&self, place: Place) -> bool {
        let Some(mut root) = place.origin else {
            return false;
        };
        let LocationRoot::Local(slot) = self.products.location(root).root else {
            return false;
        };
        while let Some(parent) = self.products.location(root).parent {
            root = parent;
        }
        self.live_local(root, slot).is_none()
    }

    fn read_projection(&mut self, id: NonZeroU32, mut value: Value, source: Site) -> Result<Value> {
        self.collect_projections(id)?;
        while let Some(projection) = self.storage_projections.pop() {
            value = self
                .project_const_value(value, projection, source)?
                .unwrap_or(Value::Unfilled);
        }
        Ok(value)
    }

    pub(super) fn project_const_value(
        &mut self,
        value: Value,
        projection: StorageProjection,
        source: Site,
    ) -> Result<Option<Value>> {
        if matches!(value, Value::Unfilled) {
            return Ok(None);
        }
        if let Value::Image(id) = value {
            return self.project_image(id, projection, source).map(Some);
        }
        let typed = &self.checker.typed;
        Ok(match projection {
            StorageProjection::Field(owner, AggregateOp::Field(field))
                if typed.aggregates.is_union(&typed.types, owner) =>
            {
                if let query::Access::Query(checker) | query::Access::Complete(checker) =
                    &mut self.checker
                {
                    checker.prepare_const_value_fields(owner)?;
                }
                let typed = &self.checker.typed;
                match self.products.read_union_field(typed, owner, field, value) {
                    Ok(Some(value)) => Some(value),
                    Ok(None) => {
                        let child = typed.aggregates.field_type(owner, field);
                        Some(self.read_union_image(owner, value, child, source)?)
                    }
                    Err(message) => return Err(self.checker.error(source, message)),
                }
            }
            StorageProjection::Field(_, selection) => {
                self.products.field(&typed.aggregates, value, selection)
            }
            StorageProjection::Index(_, index) => self.products.element(value, index),
            StorageProjection::ByteOffset(..) => {
                return Err(self.checker.error(
                    source,
                    "constant byte projection requires layout-aware access",
                ));
            }
        })
    }

    pub(super) fn check_static_read(
        &self,
        site: Site,
        init: Initializer,
        through_raw: bool,
    ) -> Result<()> {
        if matches!(init.kind, InitializerKind::StaticMut) && !self.static_reads {
            if let Some(source) = self.executed_associated_initializer() {
                return Err(self.checker.error(
                    source,
                    "constant execution cannot read mutable static storage",
                ));
            }
            let source = self.execution_diagnostic_site(site);
            if through_raw || source != site {
                return Err(self.checker.error(
                    source,
                    "constant execution cannot read mutable static storage",
                ));
            }
            return Err(self.checker.error(
                init.value,
                "constant evaluation cannot read mutable static storage",
            ));
        }
        Ok(())
    }

    fn requires_image_store(
        &self,
        current: Value,
        projection: StorageProjection,
        replacement: Value,
    ) -> bool {
        if matches!(current, Value::Image(_)) {
            return true;
        }
        let StorageProjection::Field(owner, AggregateOp::Field(field)) = projection else {
            return false;
        };
        let typed = &self.checker.typed;
        // An address taken before an enum assignment still names bytes at
        // its original offset, even if that field is no longer selected.
        let (variant, fields) = match current {
            Value::Variant(_) => return true,
            Value::Product(id) => self.products.product(id),
            _ => return false,
        };
        if variant.is_some_and(|id| {
            !typed.aggregates.variants[id as usize]
                .fields
                .contains(&field)
        }) {
            return true;
        }
        let Sequence::Union(active, previous) = fields else {
            return false;
        };
        active != field
            && (!self.storage_projections.is_empty()
                || !matches!(
                    (previous, replacement),
                    (Value::Scalar(_), Value::Scalar(_))
                )
                || [active, field].into_iter().any(|member| {
                    !matches!(
                        typed.types.get(typed.aggregates.field_type(owner, member)),
                        Shape::Primitive(_)
                    )
                }))
    }

    pub(super) fn write_const_place(
        &mut self,
        site: Site,
        place: Place,
        value: Value,
    ) -> Result<()> {
        if place.byte_addressed {
            return self.write_byte_place(place, value, site);
        }
        if let Some(view) = self.selected_array_view(place) {
            return self.store_const_array_view(site, place, view, value);
        }
        if place.through.is_some() && !place.writable {
            return Err(self.checker.error(
                site,
                "constant execution cannot write through shared storage",
            ));
        }
        let location = if let Some(id) = place.origin {
            let root = self.collect_place_projections(place)?;
            (self.products.location(id).root, Some(root))
        } else if let Some(id) = place.through {
            (LocationRoot::Referent(id.get() - 1), None)
        } else {
            return Err(self
                .checker
                .error(site, "constant execution requires writable local storage"));
        };
        let mut result = match location {
            (LocationRoot::Local(slot), Some(root)) => {
                self.live_local(root, slot).ok_or_else(|| {
                    self.checker
                        .error(site, "constant borrow outlives its local storage")
                })?
            }
            (LocationRoot::Referent(id), _) => self.products.referent(id).value,
            _ => {
                return Err(self
                    .checker
                    .error(site, "constant execution cannot write static storage"));
            }
        };
        if matches!(result, Value::Image(_)) {
            return self.write_image_place(place, value, site);
        }
        let mut target = None;
        while let Some(projection) = self.storage_projections.pop() {
            if self.requires_image_store(result, projection, value) {
                return self.write_image_place(place, value, site);
            }
            if self.storage_projections.is_empty()
                && let StorageProjection::Field(owner, AggregateOp::Field(field)) = projection
                && self
                    .checker
                    .typed
                    .aggregates
                    .is_union(&self.checker.typed.types, owner)
            {
                let value = self
                    .products
                    .write_union_field(&self.checker.typed, owner, field, result, value)
                    .ok_or_else(|| {
                        self.checker
                            .error(site, "constant union write requires initialized storage")
                    })?;
                if let Some((product, index)) = target {
                    self.products.set_field(product, index, value);
                } else {
                    self.write_const_root(location.0, value)?;
                }
                return Ok(());
            }
            let (product, index) = self
                .products
                .writable_field(&self.checker.typed.aggregates, result, projection)
                .ok_or_else(|| {
                    self.checker
                        .error(site, "constant execution storage limit exceeded")
                })?;
            if let Some((owner, field)) = target {
                self.products
                    .set_field(owner, field, Value::Product(product));
            } else {
                self.write_const_root(location.0, Value::Product(product))?;
            }
            target = Some((product, index));
            result = self
                .project_const_value(Value::Product(product), projection, site)?
                .ok_or(Missing("projected constant"))?;
        }
        if let Some((product, index)) = target {
            self.products.set_field(product, index, value);
        } else {
            self.write_const_root(location.0, value)?;
        }
        Ok(())
    }

    pub(in crate::names::types) fn move_const_place(
        &mut self,
        site: Site,
        place: Place,
    ) -> Result<()> {
        if let Some(view) = self.selected_array_view(place) {
            for index in 0..view.length {
                let element = self.index_const_place(place, index, site)?;
                self.write_const_place(site, element, Value::Unfilled)?;
            }
            return Ok(());
        }
        self.write_const_place(site, place, Value::Unfilled)
    }

    fn write_const_root(&mut self, root: LocationRoot, value: Value) -> Result<()> {
        match root {
            LocationRoot::Local(slot) => {
                let control = self
                    .control
                    .as_mut()
                    .ok_or(Missing("constant local storage"))?;
                *control
                    .slots
                    .get_mut(slot as usize)
                    .ok_or(Missing("constant local slot"))? = value;
            }
            LocationRoot::Referent(id) => self.products.save_referent_value(id, value),
            LocationRoot::Static(_) | LocationRoot::ImportedStatic(_) => {
                return Err(Missing("writable constant storage").into());
            }
        }
        Ok(())
    }

    pub(super) fn check_packed_borrows(&mut self) -> Result<()> {
        if self.packed_borrows.is_empty() {
            return Ok(());
        }
        let typed = &self.checker.typed;
        for &(site, ty, packed, place_diagnostic) in &self.packed_borrows {
            let align = self.alignments.get(
                &typed.types,
                &typed.aggregates,
                self.checker.graph,
                ty,
                |id| {
                    self.variants.get(&id).map_or_else(
                        || typed.aggregates.discriminant(id),
                        |bytes| u128::from_le_bytes(*bytes),
                    )
                },
            )?;
            if align > packed {
                let message = if place_diagnostic {
                    "reference to an unaligned packed field"
                } else {
                    "constant reference to packed storage is unaligned"
                };
                return Err(self.checker.error(site, message));
            }
        }
        Ok(())
    }
}
