use super::super::declarations::generics::{
    Argument, Generics, substitute::Substitute, substitute_length,
};
use super::super::layout::{DependencyOrder, complete_nominal_properties};
use super::super::regions::substitute::is_identity;
use super::{
    Aggregates, ArenaRange, Checker, DefId, Graph, HashMap, List, Missing, Primitive, Range,
    Region, Result, Shape, Site, Terms, TypeId, TypedCrate, Types,
    has_independent_reference_region,
};
use crate::names::types::FactResult;
use crate::names::types::aggregates::AppliedField;

mod pointer_widths;
mod properties;
pub(in crate::names::types) use properties::StorageProperties;

const STORAGE_UNVISITED: u8 = 0;
const STORAGE_ACTIVE: u8 = 1;
const STORAGE_PREPARED: u8 = 2;
const STORAGE_OPEN_PREPARED: u8 = 3;

fn combine_storage_state(parent: u8, child: u8) -> u8 {
    match (parent, child) {
        (STORAGE_PREPARED, STORAGE_PREPARED) => STORAGE_PREPARED,
        (STORAGE_PREPARED | STORAGE_OPEN_PREPARED, STORAGE_OPEN_PREPARED)
        | (STORAGE_OPEN_PREPARED, STORAGE_PREPARED) => STORAGE_OPEN_PREPARED,
        _ => STORAGE_UNVISITED,
    }
}

fn is_storage_use_shape(shape: Shape<TypeId>) -> bool {
    matches!(
        shape,
        Shape::Aggregate(..)
            | Shape::Tuple(_)
            | Shape::Array(..)
            | Shape::DependentArray(..)
            | Shape::Slice(_)
            | Shape::Pattern(..)
            | Shape::Closure(..)
            | Shape::Opaque(..)
            | Shape::Projection(..)
            | Shape::Future(..)
            | Shape::Generator(..)
            | Shape::Coroutine(..)
    )
}

fn storage_child_requires_refresh(
    types: &Types,
    aggregates: &Aggregates,
    parent: TypeId,
    child: TypeId,
) -> bool {
    if !types.sized(child)
        || !types.well_formed(child)
        || types.foreign_tail(child) && !types.foreign_tail(parent)
        || types.storage_needs_drop(child) && !types.storage_needs_drop(parent)
    {
        return true;
    }
    match types.get(parent) {
        Shape::Aggregate(_, nominal, _, _) => {
            let derives = &aggregates.nominals[nominal as usize].derives;
            derives.copy && types.is_copy(child) != types.is_copy(parent)
                || derives.clone && types.is_clone(child) != types.is_clone(parent)
        }
        Shape::Tuple(_) | Shape::Array(..) | Shape::Pattern(..) | Shape::Closure(..) => {
            types.is_copy(child) != types.is_copy(parent)
                || types.is_clone(child) != types.is_clone(parent)
        }
        _ => false,
    }
}

#[derive(Default)]
pub(in crate::names::types) struct ApplicationWork {
    next: usize,
    pending: Vec<(TypeId, usize)>,
    explored: Vec<bool>,
    active: HashMap<u32, usize>,
    terms: Terms,
    order: DependencyOrder,
    postorder: Vec<TypeId>,
    last_retained_fields: Option<(TypeId, bool)>,
    projected_fields_ready: bool,
    pending_projected_fields: Vec<TypeId>,
    pointer_widths: Option<Box<pointer_widths::PointerWidths>>,
    storage_prepared: Vec<u8>,
    storage_stack: Vec<(TypeId, usize, u8, bool)>,
}

impl ApplicationWork {
    pub(in crate::names::types) fn properties(
        &mut self,
        graph: &Graph,
        typed: &mut TypedCrate,
        generics: &Generics,
        range: Range<usize>,
    ) -> Result<()> {
        if range.is_empty() || typed.aggregates.applied_fields.is_empty() {
            return Ok(());
        }
        self.order.states.resize(typed.types.shapes.len(), 0);
        for index in range.clone() {
            let ty = TypeId::new(index);
            if !typed.aggregates.has_applied_fields(ty) {
                continue;
            }
            self.order.visit(
                &typed.types,
                &typed.aggregates,
                ty,
                |ty| {
                    self.postorder.push(ty);
                    Ok(())
                },
                graph,
            )?;
        }
        for ty in self.postorder.drain(..) {
            complete_nominal_properties(
                &mut typed.types,
                &typed.aggregates,
                graph,
                ty,
                !self.projected_fields_ready,
            )?;
        }
        for index in range.clone() {
            let ty = TypeId::new(index);
            if !matches!(typed.types.get(ty), Shape::Aggregate(..)) {
                typed.types.refresh_properties(ty);
            }
        }
        if graph.has_source_sysroot() {
            self.pointer_widths
                .get_or_insert_with(Box::default)
                .prepare(graph, typed, generics, range, &mut self.terms)?;
        }
        Ok(())
    }
    fn prepare(&mut self, checker: &mut Checker<'_>, inspect_fields: bool) -> Result<Range<usize>> {
        let start = self.next;
        let typed = &checker.typed;
        let mut end = typed.types.shapes.len();
        if start == end {
            return Ok(start..end);
        }
        // Completed applications retain canonical field types and advance a
        // cursor over the type arena. A surrounding proof cannot rewind IDs
        // once this pass has published them.
        checker.typed.types.publication_revision += 1;
        let typed = &checker.typed;
        if !typed.types.has_generic_aggregates()
            && !typed.aggregates.has_unparameterized_projected_fields
        {
            self.next = end;
            return Ok(start..end);
        }
        self.explored.resize(end, false);
        let mut index = start;
        while index < end {
            let root = TypeId::new(index);
            let typed = &checker.typed;
            if matches!(typed.types.get(root), Shape::Aggregate(_, nominal, _, args)
                if typed.aggregates.uses_applied_fields(nominal, args))
                && self.complete(checker, root, inspect_fields)?
            {
                // A selected field can introduce an applied type behind a
                // pointer, which is outside the by-value dependency walk.
                end = checker.typed.types.shapes.len();
            }
            index += 1;
        }
        self.next = checker.typed.types.shapes.len();
        Ok(start..self.next)
    }

    fn complete(
        &mut self,
        checker: &mut Checker<'_>,
        root: TypeId,
        inspect_fields: bool,
    ) -> Result<bool> {
        let graph = checker.graph;
        let typed = &checker.typed;
        let Shape::Aggregate(_, index, _, _) = typed.types.get(root) else {
            unreachable!()
        };
        let source = typed.aggregates.nominals[index as usize].source;
        let mut budget: usize = 1_000_000;
        let mut changed = false;
        self.pending.push((root, 0));
        while let Some(&(ty, cursor)) = self.pending.last() {
            let typed = &checker.typed;
            budget = budget.checked_sub(1).ok_or_else(|| {
                graph.type_diagnostic(source, "aggregate field substitution work budget exhausted")
            })?;
            let shape = typed.types.get(ty);
            if cursor == 0 {
                if ty.index() >= self.explored.len() {
                    self.explored.resize(typed.types.shapes.len(), false);
                }
                if std::mem::replace(&mut self.explored[ty.index()], true) {
                    self.pending.pop();
                    continue;
                }
                if let Shape::Aggregate(def, nominal, lifetimes, arguments) = shape
                    && typed.aggregates.uses_applied_fields(nominal, arguments)
                {
                    let active = self.active.entry(nominal).or_default();
                    if *active == 128 {
                        return Err(graph.type_diagnostic(
                            source,
                            "aggregate field substitution work budget exhausted",
                        ));
                    }
                    *active += 1;
                    let projected = typed.aggregates.nominals[nominal as usize].projected_fields
                        && !typed.types.has_parameters(ty);
                    if !self.projected_fields_ready || !typed.aggregates.has_applied_fields(ty) {
                        Self::fields(
                            &mut self.terms,
                            graph,
                            &checker.generics,
                            &mut checker.typed,
                            ty,
                            (def, nominal, lifetimes, arguments),
                            (inspect_fields, checker.inspect_traits),
                        )?;
                    }
                    if projected {
                        if self.projected_fields_ready {
                            changed |= checker.normalize_application_fields(ty, nominal)?;
                        } else {
                            self.pending_projected_fields.push(ty);
                        }
                    }
                }
            }
            let typed = &checker.typed;
            if let Some(child) =
                super::super::layout::dependency(&typed.types, &typed.aggregates, ty, cursor)
            {
                self.pending
                    .last_mut()
                    .ok_or(Missing("pending obligation"))?
                    .1 += 1;
                self.pending.push((child, 0));
            } else {
                self.pending.pop();
                if let Shape::Aggregate(_, nominal, _, arguments) = shape
                    && typed.aggregates.uses_applied_fields(nominal, arguments)
                {
                    *self
                        .active
                        .get_mut(&nominal)
                        .ok_or(Missing("active query"))? -= 1;
                }
            }
        }
        Ok(changed)
    }

    fn fields(
        terms: &mut Terms,
        graph: &Graph,
        generics: &Generics,
        crate_data: &mut TypedCrate,
        ty: TypeId,
        (def, nominal, lifetimes, arguments): (DefId, u32, List, List),
        (inspect_fields, inspect_traits): (bool, bool),
    ) -> Result<()> {
        let aggregates = &mut crate_data.aggregates;
        let types = &mut crate_data.types;
        let fields = aggregates.index_application_fields(types, nominal)?;
        let site = aggregates.nominals[nominal as usize].source;
        let arguments = types.arguments.get(arguments).to_vec();
        let lifetimes = types.region_lists.get(lifetimes).to_vec();
        let start = u32::try_from(aggregates.field_types.len())?;
        let defer_rigid_arrays = inspect_traits && types.has_parameters(ty);
        let declaration = &aggregates.nominals[nominal as usize];
        let defer_ground_projection = inspect_fields
            && inspect_traits
            && !declaration.derives.copy
            && !declaration.derives.clone;
        let defer_forwarded_storage = inspect_traits
            && !lifetimes.is_empty()
            && types.has_parameters(ty)
            && !declaration.derives.copy
            && !declaration.derives.clone;
        terms.reset();
        let mut substitute = Substitute::new(types, terms, graph, site, |parameter| {
            generics.argument(def, &arguments, parameter)
        });
        let bind_regions = !is_identity(&lifetimes);
        if bind_regions {
            substitute = substitute.with_region_arguments(&lifetimes);
        }
        let defer_field_regions = bind_regions && inspect_fields;
        for &field in &aggregates.application_field_ids[fields.as_usize()] {
            let field = aggregates.fields[field as usize].ty;
            // A projection can open this field's lifetime from the aggregate
            // argument. Property computation can use the declaration type.
            let applied = if defer_field_regions
                && has_independent_reference_region(substitute.types(), field)
                || inspect_fields
                    && property_only_field(substitute.types(), generics, def, &arguments, field)?
                || defer_ground_projection
                    && scalar_projection_field(substitute.types(), generics, def, &arguments, field)?
                || defer_rigid_arrays
                    && renamed_projection_array(substitute.types(), generics, def, &arguments, field)?
                // The field has the declaration's storage properties under
                // a rigid renaming. An exact consumer applies its arguments.
                || defer_forwarded_storage
                    && (aggregates.forwarded_record_field(substitute.types(), nominal, field)
                        .is_some_and(|(_, child)| aggregates.nominals[child as usize].projected_fields)
                        || renamed_lifetime_projection(
                            substitute.types(), generics, def, &arguments, field, lifetimes.len(),
                        )?) {
                None
            } else {
                Some(substitute.apply(field)?.resolved_type()?)
            };
            aggregates.field_types.push(applied);
        }
        // A trait probe can demand fields before the next batch of
        // applications. The table keeps both the owner and its field
        // types, even if the surrounding candidate is discarded.
        crate_data.types.publication_revision += 1;
        aggregates.applied_fields.insert(ty, start);
        Ok(())
    }
}

fn renamed_lifetime_projection(
    types: &Types,
    generics: &Generics,
    owner: DefId,
    arguments: &[Argument],
    field: TypeId,
    arity: usize,
) -> FactResult<bool> {
    let Shape::Projection(_, subject, lifetimes, List::EMPTY) = types.get(field) else {
        return Ok(false);
    };
    let Shape::Parameter(parameter, _) = types.get(subject) else {
        return Ok(false);
    };
    let lifetimes = types.region_lists.get(lifetimes);
    Ok(!lifetimes.is_empty()
        && lifetimes.len() == arity
        && is_identity(lifetimes)
        && matches!(
            generics.argument(owner, arguments, parameter),
            Some(Argument::Type(actual)) if actual != subject.into()
                && matches!(types.get(actual.resolved_type()?), Shape::Parameter(..))
        ))
}

fn scalar_projection_field(
    types: &Types,
    generics: &Generics,
    owner: DefId,
    arguments: &[Argument],
    field: TypeId,
) -> FactResult<bool> {
    let Shape::Projection(_, subject, List::EMPTY, List::EMPTY) = types.get(field) else {
        return Ok(false);
    };
    let Shape::Parameter(parameter, _) = types.get(subject) else {
        return Ok(false);
    };
    // Inspection can use the type's declared Sized contract. Selecting an
    // exact storage type here would materialize a field even when the only
    // use is a reference to the aggregate.
    Ok(types.sized(field)
        && matches!(generics.argument(owner, arguments, parameter), Some(Argument::Type(term))
            if matches!(types.get(term.resolved_type()?), Shape::Primitive(p) if p != Primitive::Str)))
}

fn renamed_projection_array(
    types: &Types,
    generics: &Generics,
    owner: DefId,
    arguments: &[Argument],
    field: TypeId,
) -> FactResult<bool> {
    let Shape::Array(mut element, _) = types.get(field) else {
        return Ok(false);
    };
    if !types.contains_projection(field) {
        return Ok(false);
    }
    while let Shape::Array(inner, _) = types.get(element) {
        element = inner;
    }
    let Shape::Projection(_, subject, lifetimes, List::EMPTY) = types.get(element) else {
        return Ok(false);
    };
    let Shape::Parameter(parameter, _) = types.get(subject) else {
        return Ok(false);
    };
    // Renaming a rigid subject under a fixed-length array leaves the
    // declaration's storage properties available. Formation still uses
    // the nominal's own arguments and the field consumer substitutes it.
    Ok(lifetimes != List::EMPTY
        && matches!(generics.argument(owner, arguments, parameter), Some(Argument::Type(actual))
            if actual != subject.into()
                && matches!(types.get(actual.resolved_type()?), Shape::Parameter(..))))
}

fn property_only_field(
    types: &Types,
    generics: &Generics,
    def: DefId,
    arguments: &[Argument],
    field: TypeId,
) -> FactResult<bool> {
    // These fields preserve alignment and capabilities. The region walk
    // applies any reference bound directly, and projections need the exact type.
    let field = types.get(field);
    Ok(match field {
        Shape::DependentArray(element, _) => {
            matches!(types.get(element), Shape::Primitive(primitive) if primitive != Primitive::Str)
        }
        Shape::Projection(_, subject, List::EMPTY, List::EMPTY) => {
            // Renaming a rigid input changes neither the storage capabilities
            // of the member nor its region summary. Body field selection
            // still substitutes the real argument in its caller environment.
            let Shape::Parameter(parameter, _) = types.get(subject) else {
                return Ok(false);
            };
            matches!(generics.argument(def, arguments, parameter), Some(Argument::Type(term))
                if matches!(types.get(term.resolved_type()?), Shape::Parameter(..)))
        }
        Shape::Pointer(_, pointee)
        | Shape::Reference(_, Region::Bound { depth: 0, .. }, pointee) => {
            let Shape::Parameter(parameter, _) = types.get(pointee) else {
                return Ok(false);
            };
            let Some(Argument::Type(actual)) = generics.argument(def, arguments, parameter) else {
                return Ok(false);
            };
            let actual = actual.resolved_type()?;
            if matches!(field, Shape::Pointer(..)) {
                matches!(
                    types.get(actual),
                    Shape::Primitive(_) | Shape::Parameter(..)
                )
            } else {
                matches!(
                    types.get(actual),
                    Shape::Primitive(_) | Shape::Parameter(..)
                ) && types.sized(pointee) == types.sized(actual)
            }
        }
        _ => false,
    })
}

impl Checker<'_> {
    pub(in crate::names::types) fn prepare_application_range(
        &mut self,
        inspect_fields: bool,
    ) -> Result<Range<usize>> {
        let mut work = std::mem::take(&mut self.applications);
        let result = work.prepare(self, inspect_fields);
        self.applications = work;
        result
    }

    pub(in crate::names::types) fn prepare_projected_fields(
        &mut self,
        retain_layout_order: bool,
    ) -> Result<()> {
        self.applications.projected_fields_ready = true;
        let recheck = std::mem::take(&mut self.typed.types.defer_storage_validation);
        if self.applications.pending_projected_fields.is_empty() && !recheck {
            return Ok(());
        }
        let mut work = std::mem::take(&mut self.applications);
        let pending = std::mem::take(&mut work.pending_projected_fields);
        let result = (|| {
            for &ty in &pending {
                work.explored[ty.index()] = false;
            }
            let mut changed = recheck;
            for ty in pending {
                let Shape::Aggregate(_, nominal, _, arguments) = self.typed.types.get(ty) else {
                    unreachable!();
                };
                let nominal = &self.typed.aggregates.nominals[nominal as usize];
                let validate_derives =
                    arguments == List::EMPTY && (nominal.derives.copy || nominal.derives.clone);
                changed |= work.complete(self, ty, self.listing.semantics)? || validate_derives;
            }
            if !changed {
                return Ok(());
            }
            work.storage_prepared.clear();
            work.prepare(self, self.listing.semantics)?;
            work.order.states.clear();
            self.complete_aggregate_properties(retain_layout_order, false)?;
            work.properties(self.graph, &mut self.typed, &self.generics, 0..work.next)
        })();
        self.applications = work;
        result
    }

    pub(in crate::names::types) fn prepare_scoped_application(&mut self, ty: TypeId) -> Result<()> {
        if self.typed.aggregates.has_applied_fields(ty) {
            return Ok(());
        }
        if ty.index() < self.applications.next {
            return self.complete_application_properties(ty);
        }
        self.complete_application(ty, true)
    }

    pub(in crate::names::types) fn retain_receiver_field_schema(
        &mut self,
        site: Site,
        ty: TypeId,
    ) -> Result<()> {
        self.retain_lifetime_fields(site, ty, false)
    }

    pub(in crate::names::types) fn retain_signature_field_regions(
        &mut self,
        site: Site,
        ty: TypeId,
    ) -> Result<()> {
        self.retain_lifetime_fields(site, ty, true)
    }

    fn retain_lifetime_fields(
        &mut self,
        site: Site,
        ty: TypeId,
        independent_only: bool,
    ) -> Result<()> {
        let Shape::Aggregate(_, nominal, lifetimes, _) = self.typed.types.get(ty) else {
            return Ok(());
        };
        let retain_projected = independent_only
            && self.inspect_traits
            && self.typed.aggregates.nominals[nominal as usize].projected_fields
            && self.typed.types.has_parameters(ty);
        if self.applications.last_retained_fields == Some((ty, independent_only))
            || (independent_only
                && !retain_projected
                && is_identity(self.typed.types.region_lists.get(lifetimes)))
            || !self.typed.aggregates.has_applied_fields(ty)
        {
            return Ok(());
        }
        let range = self.typed.aggregates.application_field_ranges[&nominal].as_usize();
        for index in range {
            let aggregates = &self.typed.aggregates;
            let field = aggregates.application_field_ids[index];
            let types = &self.typed.types;
            let declared = aggregates.fields[field as usize].ty;
            let select = if independent_only {
                retain_projected && matches!(types.get(declared), Shape::Projection(..))
                    || has_independent_reference_region(types, declared)
            } else {
                matches!(
                    types.get(declared),
                    Shape::Reference(_, Region::Bound { depth: 0, .. }, _)
                )
            };
            if select {
                self.resolve_applied_field(site, ty, field)?;
            }
        }
        self.applications.last_retained_fields = Some((ty, independent_only));
        Ok(())
    }

    pub(in crate::names::types) fn prepare_applications(&mut self) -> Result<()> {
        if self.applications.next == self.typed.types.shapes.len()
            || self.pending_fields.is_some()
            || !self.typed.types.has_generic_aggregates()
                && !self.typed.aggregates.has_unparameterized_projected_fields
        {
            return self.publish_source_copy();
        }
        // A nested constant query may find applications owned by its
        // enclosing body. Preserve their field schemas for those consumers.
        let inspect_fields = self.inspect_traits && self.checking_associated_constant();
        let range = self.prepare_application_range(inspect_fields)?;
        self.applications
            .properties(self.graph, &mut self.typed, &self.generics, range)?;
        self.publish_source_copy()
    }

    pub(in crate::names::types) fn prepare_const_application(
        &mut self,
        owner: TypeId,
    ) -> Result<()> {
        self.prepare_const_fields(owner, false)
    }

    pub(in crate::names::types) fn prepare_const_value_fields(
        &mut self,
        owner: TypeId,
    ) -> Result<()> {
        self.prepare_const_fields(owner, true)
    }

    pub(in crate::names::types) fn retain_static_constant_references(&mut self, nominal: u32) {
        let typed = &mut self.typed;
        for variant in typed.aggregates.nominals[nominal as usize].variants.clone() {
            for field in typed.aggregates.variants[variant as usize].fields.clone() {
                if let Shape::Reference(mutable, Region::Bound { depth: 0, .. }, referent) =
                    typed.types.get(typed.aggregates.fields[field as usize].ty)
                    && !typed.types.has_parameters(referent)
                    && !typed.types.has_regions(referent)
                {
                    typed
                        .types
                        .intern(Shape::Reference(mutable, Region::Static, referent));
                }
            }
        }
    }

    fn prepare_const_fields(&mut self, owner: TypeId, exact_lifetime_fields: bool) -> Result<()> {
        let Shape::Aggregate(def, nominal, regions, arguments) = self.typed.types.get(owner) else {
            unreachable!()
        };
        let aggregates = &self.typed.aggregates;
        if aggregates.has_applied_fields(owner)
            || !(aggregates.uses_applied_fields(nominal, arguments)
                || exact_lifetime_fields && regions != List::EMPTY)
        {
            return Ok(());
        }
        ApplicationWork::fields(
            &mut self.applications.terms,
            self.graph,
            &self.generics,
            &mut self.typed,
            owner,
            (def, nominal, regions, arguments),
            (false, false),
        )
    }

    fn complete_application(&mut self, owner: TypeId, inspect_fields: bool) -> Result<()> {
        let mut work = std::mem::take(&mut self.applications);
        let result = work.complete(self, owner, inspect_fields).map(|_| ());
        self.applications = work;
        result
    }

    pub(in crate::names::types) fn prepare_application(&mut self, owner: TypeId) -> Result<()> {
        self.prepare_applications()?;
        if self.typed.aggregates.has_applied_fields(owner) {
            return Ok(());
        }
        self.complete_application_properties(owner)
    }

    pub(in crate::names::types) fn prepare_result_application(
        &mut self,
        owner: TypeId,
    ) -> Result<()> {
        // Applied types interned as part of field substitution can precede
        // the cursor without a by-value use. Complete the demanded type here.
        // The normal application pass still owns newly interned types.
        if owner.index() >= self.applications.next
            || self.typed.aggregates.has_applied_fields(owner)
        {
            return Ok(());
        }
        self.complete_application_properties(owner)
    }

    fn complete_application_properties(&mut self, owner: TypeId) -> Result<()> {
        self.complete_application(owner, false)?;
        let start = owner.index();
        self.applications.properties(
            self.graph,
            &mut self.typed,
            &self.generics,
            start..start + 1,
        )
    }

    pub(in crate::names::types) fn storage_use_prepared(&self, ty: TypeId) -> bool {
        self.applications.storage_prepared.get(ty.index()).copied() == Some(STORAGE_PREPARED)
    }

    fn storage_use_cached(&self, ty: TypeId) -> bool {
        matches!(
            self.applications.storage_prepared.get(ty.index()).copied(),
            Some(STORAGE_PREPARED | STORAGE_OPEN_PREPARED)
        )
    }

    pub(in crate::names::types) fn prepare_storage_use(&mut self, ty: TypeId) -> Result<()> {
        if !self.for_lowir
            || !self.status.aggregate_properties_ready
            || self.pending_fields.is_some()
            || self.storage_use_cached(ty)
            || !is_storage_use_shape(self.typed.types.get(ty))
        {
            return Ok(());
        }
        self.prepare_applications()?;
        if self.pending_fields.is_some() || self.storage_use_cached(ty) {
            return Ok(());
        }
        let mut stack = std::mem::take(&mut self.applications.storage_stack);
        stack.clear();
        let result = self.walk_storage_use(ty, &mut stack);
        for (active, ..) in stack.drain(..) {
            if let Some(slot) = self.applications.storage_prepared.get_mut(active.index())
                && *slot == STORAGE_ACTIVE
            {
                *slot = STORAGE_UNVISITED;
            }
        }
        if stack.capacity() > self.applications.storage_stack.capacity() {
            self.applications.storage_stack = stack;
        }
        result
    }

    fn prepare_storage_aggregate(
        &mut self,
        current: TypeId,
        nominal: u32,
        arguments: List,
        state: &mut u8,
        updated: &mut bool,
    ) -> Result<()> {
        let parameterized = self.typed.types.has_parameters(current);
        let uses_applied = self
            .typed
            .aggregates
            .uses_applied_fields(nominal, arguments);
        if uses_applied {
            if !self.typed.aggregates.has_applied_fields(current) {
                // Replayed constant arguments or pointer-only first sightings
                // can precede the batch cursor. Complete the application when
                // a consumer needs its storage.
                self.complete_application_properties(current)?;
                *updated = true;
            } else if current != self.typed.aggregates.nominals[nominal as usize].ty
                && !self.applications.order.completed(current)
            {
                let start = current.index();
                self.applications.properties(
                    self.graph,
                    &mut self.typed,
                    &self.generics,
                    start..start + 1,
                )?;
                *updated = true;
            }
        }
        if self.typed.aggregates.destructors.contains_key(&nominal)
            && !self.typed.types.needs_drop(current)
        {
            *updated = true;
        }
        if !parameterized && self.typed.aggregates.nominals[nominal as usize].projected_fields {
            if self.applications.projected_fields_ready {
                self.prepare_storage_fields(current)?;
                *updated = true;
            } else {
                *state = STORAGE_UNVISITED;
            }
        }
        if uses_applied && !self.typed.aggregates.has_applied_fields(current) {
            *state = STORAGE_UNVISITED;
        }
        Ok(())
    }

    fn walk_storage_use(
        &mut self,
        root: TypeId,
        stack: &mut Vec<(TypeId, usize, u8, bool)>,
    ) -> Result<()> {
        stack.push((root, 0, STORAGE_PREPARED, false));
        while let Some(&(current, cursor, mut state, mut updated)) = stack.last() {
            if cursor == 0 {
                if current.index() >= self.applications.storage_prepared.len() {
                    self.applications
                        .storage_prepared
                        .resize(self.typed.types.shapes.len(), STORAGE_UNVISITED);
                }
                match self.applications.storage_prepared[current.index()] {
                    cached @ (STORAGE_PREPARED | STORAGE_OPEN_PREPARED) => {
                        stack.pop();
                        if let Some(parent) = stack.last_mut() {
                            parent.2 = combine_storage_state(parent.2, cached);
                            parent.3 |= storage_child_requires_refresh(
                                &self.typed.types,
                                &self.typed.aggregates,
                                parent.0,
                                current,
                            );
                        }
                        continue;
                    }
                    STORAGE_ACTIVE => {
                        stack.pop();
                        if let Some(parent) = stack.last_mut() {
                            parent.2 = STORAGE_UNVISITED;
                        }
                        continue;
                    }
                    _ => {
                        self.applications.storage_prepared[current.index()] = STORAGE_ACTIVE;
                    }
                }
                let shape = self.typed.types.get(current);
                let parameterized = self.typed.types.has_parameters(current);
                if current.index() >= self.applications.next {
                    state = STORAGE_UNVISITED;
                } else if parameterized {
                    state = STORAGE_OPEN_PREPARED;
                } else if !self.applications.projected_fields_ready {
                    state = STORAGE_UNVISITED;
                }
                match shape {
                    Shape::Aggregate(_, nominal, _, arguments) => {
                        self.prepare_storage_aggregate(
                            current,
                            nominal,
                            arguments,
                            &mut state,
                            &mut updated,
                        )?;
                    }
                    Shape::Opaque(..) => {
                        if self.typed.types.revealed(current).is_none() {
                            state = STORAGE_UNVISITED;
                        }
                    }
                    Shape::Projection(..) => {
                        if !parameterized && self.typed.types.revealed(current).is_none() {
                            state = STORAGE_UNVISITED;
                        }
                    }
                    Shape::Future(..) | Shape::Generator(..) | Shape::Coroutine(..) => {
                        if self.typed.types.revealed(current).is_none()
                            && self.typed.types.frame_storage(current).is_none()
                        {
                            state = STORAGE_UNVISITED;
                        }
                    }
                    Shape::DependentArray(..) if !parameterized => {
                        state = STORAGE_UNVISITED;
                    }
                    _ => {}
                }
                if let Some(top) = stack.last_mut() {
                    top.2 = state;
                    top.3 = updated;
                }
            }

            let mut next_cursor = cursor;
            let mut pushed = false;
            while let Some(child) = super::layout::dependency(
                &self.typed.types,
                &self.typed.aggregates,
                current,
                next_cursor,
            ) {
                next_cursor += 1;
                if !is_storage_use_shape(self.typed.types.get(child)) {
                    continue;
                }
                if child.index() >= self.applications.storage_prepared.len() {
                    self.applications
                        .storage_prepared
                        .resize(self.typed.types.shapes.len(), STORAGE_UNVISITED);
                }
                match self.applications.storage_prepared[child.index()] {
                    cached @ (STORAGE_PREPARED | STORAGE_OPEN_PREPARED) => {
                        state = combine_storage_state(state, cached);
                        if storage_child_requires_refresh(
                            &self.typed.types,
                            &self.typed.aggregates,
                            current,
                            child,
                        ) {
                            updated = true;
                        }
                    }
                    STORAGE_ACTIVE => {
                        state = STORAGE_UNVISITED;
                    }
                    _ => {
                        if let Some(top) = stack.last_mut() {
                            top.1 = next_cursor;
                            top.2 = state;
                            top.3 = updated;
                        }
                        stack.push((child, 0, STORAGE_PREPARED, false));
                        pushed = true;
                        break;
                    }
                }
            }
            if pushed {
                continue;
            }

            if updated {
                let shape = self.typed.types.get(current);
                match shape {
                    Shape::Aggregate(..) if state == STORAGE_PREPARED => {
                        complete_nominal_properties(
                            &mut self.typed.types,
                            &self.typed.aggregates,
                            self.graph,
                            current,
                            false,
                        )?;
                    }
                    Shape::Aggregate(_, nominal, _, arguments)
                        if self.typed.types.has_parameters(current)
                            && (!self
                                .typed
                                .aggregates
                                .uses_applied_fields(nominal, arguments)
                                || self.typed.aggregates.has_applied_fields(current)) =>
                    {
                        complete_nominal_properties(
                            &mut self.typed.types,
                            &self.typed.aggregates,
                            self.graph,
                            current,
                            !self.applications.projected_fields_ready,
                        )?;
                    }
                    Shape::Tuple(_)
                    | Shape::Array(..)
                    | Shape::DependentArray(..)
                    | Shape::Slice(_)
                    | Shape::Pattern(..)
                    | Shape::Closure(..) => {
                        self.typed.types.refresh_properties(current);
                    }
                    _ => {}
                }
            }
            if current.index() >= self.applications.storage_prepared.len() {
                self.applications
                    .storage_prepared
                    .resize(self.typed.types.shapes.len(), STORAGE_UNVISITED);
            }
            self.applications.storage_prepared[current.index()] = state;
            stack.pop();
            if let Some(parent) = stack.last_mut() {
                parent.2 = combine_storage_state(parent.2, state);
                parent.3 |= updated
                    || storage_child_requires_refresh(
                        &self.typed.types,
                        &self.typed.aggregates,
                        parent.0,
                        current,
                    );
            }
        }
        Ok(())
    }

    pub(in crate::names::types) fn prepare_memory_record_fields(
        &mut self,
        ty: TypeId,
    ) -> Result<()> {
        let Shape::Aggregate(def, nominal, regions, List::EMPTY) = self.typed.types.get(ty) else {
            unreachable!();
        };
        if self.pending_fields.is_some()
            || self.typed.aggregates.nominals[nominal as usize].projected_fields
            || self.typed.aggregates.has_applied_fields(ty)
        {
            return Ok(());
        }
        // Complete the field types of the storage being transferred. Field
        // projections and layout queries can reuse these applications.
        ApplicationWork::fields(
            &mut self.applications.terms,
            self.graph,
            &self.generics,
            &mut self.typed,
            ty,
            (def, nominal, regions, List::EMPTY),
            (false, self.inspect_traits),
        )
    }

    pub(in crate::names::types) fn resolve_applied_field(
        &mut self,
        site: Site,
        owner: TypeId,
        field: u32,
    ) -> Result<Option<TypeId>> {
        let types = &mut self.typed.types;
        let aggregates = &mut self.typed.aggregates;
        let Shape::Aggregate(def, _, lifetimes, arguments) = types.get(owner) else {
            unreachable!()
        };
        match aggregates.applied_field(owner, field) {
            AppliedField::Resolved(ty) => return Ok(Some(ty)),
            AppliedField::Declared => return Ok(None),
            AppliedField::Deferred => {}
        }
        // Properties can use the declaration while an exact consumer needs
        // the substituted type. Publish it in the existing field slot.
        let declared = aggregates.fields[field as usize].ty;
        let generics = &self.generics;
        let ty = if let Shape::DependentArray(element, parameter) = types.get(declared) {
            // Deferred arrays have a primitive element and only need a length.
            let length = generics.argument(def, types.arguments.get(arguments), parameter);
            types.intern(substitute_length(element, parameter, length)?)
        } else if let Shape::Reference(mutable, Region::Bound { depth: 0, index }, referent) =
            types.get(declared)
        {
            // Only independent references and direct type parameter
            // referents can have a deferred reference field here.
            let region = types.region_lists.get(lifetimes)[index as usize];
            let referent = if let Shape::Parameter(parameter, _) = types.get(referent)
                && let Some(Argument::Type(actual)) =
                    generics.argument(def, types.arguments.get(arguments), parameter)
            {
                actual.resolved_type()?
            } else {
                referent
            };
            types.intern(Shape::Reference(mutable, region, referent))
        } else {
            let arguments = types.arguments.get(arguments).to_vec();
            let lifetimes = types.region_lists.get(lifetimes).to_vec();
            let mut substitute = Substitute::new(
                types,
                &mut self.applications.terms,
                self.graph,
                site,
                |parameter| generics.argument(def, &arguments, parameter),
            );
            if !is_identity(&lifetimes) {
                substitute = substitute.with_region_arguments(&lifetimes);
            }
            substitute.apply(declared)?.resolved_type()?
        };
        // Filling a deferred slot also publishes a canonical type.
        types.publication_revision += 1;
        aggregates.cache_field_type(owner, field, ty)?;
        Ok(Some(ty))
    }
}
