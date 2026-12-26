use super::super::declarations::generics::{
    Argument, NominalApplications,
    substitute::{DeferredProjection, Substitute},
};
use super::super::declarations::traits::{
    Application, Goal, Outcome,
    projections::{ProjectionInputs, ProjectionPause, ProjectionProof, ProjectionSubstitution},
};
use super::super::declarations::{Annotation, BodyAnnotation};
use super::super::regions::substitute::Substituter;
use super::{
    Body, CapabilityCause, Class, DefId, HashMap, Kind, Missing, NonZeroU32, Predicate, Region,
    RegionFact, RegionOrigin, Relation, Result, Shape, Site, Syntax, Term, Terms, TypeId, UNIT,
    Value, closure, declarations, generics, store,
};
use crate::fasthash::HashSet;
use crate::names::types::FactResult;
use crate::on_demand::OnDemand;
use crate::source::output_index;
use std::cell::RefCell;

mod alias_initializer;

#[derive(Default)]
struct ProjectionPublication {
    applications: NominalApplications,
    substitute: Substituter,
    inputs: Vec<TypeId>,
    binders: HashMap<(u32, u32), Region>,
}

#[derive(Default)]
pub(super) struct RecordFieldStorage {
    pending: Vec<RecordField>,
    completed: HashSet<(TypeId, u32)>,
    returned: Vec<ReturnedRecord>,
    forwarded: OnDemand<Vec<ForwardedRecord>>,
}

#[derive(Clone, Copy)]
pub(super) struct ReturnedFieldStart {
    field: declarations::generics::ProjectedRecordResult,
    callable: Term,
    storage: (usize, usize),
}

struct ReturnedRecord {
    site: Site,
    owner: Term,
    callable: Term,
    storage_index: u32,
    forwarded: Option<NonZeroU32>,
}

struct ForwardedRecord {
    path: store::List,
    destination: Option<Term>,
    inner: Option<TypeId>,
}

struct RecordField {
    owner: Term,
    field: u32,
    coercions: std::ops::Range<u32>,
    first_nested: u32,
}

impl Body<'_, '_> {
    pub(super) fn retain_storage_outlives(&mut self, ty: TypeId) {
        let typed = &self.checker.typed;
        if self.checker.for_lowir
            && self.trait_owner.is_some()
            && (typed.types.contains_projection(ty)
                || typed.aggregates.has_projected_fields && typed.types.has_parameters(ty))
        {
            // A formation requirement can read a projection through applied fields.
            self.scratch
                .trait_work
                .storage_outlives
                .get_or_insert_with(Box::default)
                .insert(ty);
        }
    }

    pub(super) fn finish_storage_outlives(&mut self) -> Result<()> {
        let Some(owner) = self.trait_owner else {
            return Ok(());
        };
        if self
            .scratch
            .trait_work
            .storage_outlives
            .as_ref()
            .is_none_or(|roots| roots.is_empty())
        {
            return Ok(());
        }
        self.prepare_trait_assumptions()?;
        let work = &mut self.scratch.trait_work;
        let first = work.assumptions.derived.len();
        work.assumptions.extend_storage_projection_contracts(
            self.checker,
            self.regions.root,
            work.storage_outlives
                .as_mut()
                .ok_or(Missing("storage outlives"))?
                .drain(),
        )?;
        let derived = &work.assumptions.derived[first..];
        if !derived.is_empty() {
            self.checker
                .typed
                .contracts
                .nominal_implied_types
                .entry(self.initializer.unwrap_or(owner))
                .or_default()
                .extend_from_slice(derived);
        }
        Ok(())
    }

    pub(super) fn body_projected_record_result(
        &self,
    ) -> Option<declarations::generics::ProjectedRecordResult> {
        self.checker.projected_record_result(self.trait_owner?)
    }

    pub(super) fn retain_record_result_assumption(&mut self, site: Site, application: Application) {
        let Some(record) = self.body_projected_record_result() else {
            return;
        };
        let types = &self.checker.typed.types;
        let (_, written) = self.checker.projection_goal(record.input);
        let regions = types.region_lists.get(application.lifetimes);
        let work = &self.scratch.trait_work;
        if (
            application.definition,
            application.subject,
            application.arguments,
        ) == (written.definition, written.subject, written.arguments)
            && regions.iter().copied().eq(types
                .region_lists
                .get(written.lifetimes)
                .iter()
                .map(|&region| work.universal_alias(region)))
        {
            let root = self.regions.root;
            self.checker.typed.regions.extend(
                regions
                    .iter()
                    .copied()
                    .map(|region| RegionFact::equality(root, site, region, region)),
            );
        }
    }

    pub(super) fn retain_record_field_comparison(
        &mut self,
        site: Site,
        actual: Term,
        expected: Term,
    ) -> FactResult<()> {
        if self.checker.inspect_traits
            && let Some(record) = self.body_projected_record_result()
            && actual.concrete() == Some(record.input)
            && let Some((_, applied)) = self.scoped_projection_operand(actual)
            && applied == expected
        {
            let (_, application) = self.checker.projection_goal(applied.resolved_type()?);
            self.retain_record_result_assumption(site, application);
        }
        Ok(())
    }

    pub(super) fn local_projection_count(&self) -> usize {
        self.scratch.local_projections.pending.as_deref().map_or(
            0,
            super::super::declarations::traits::projections::LocalProjections::request_count,
        )
    }

    pub(super) fn begin_record_field_storage(&self) -> (usize, usize) {
        let first_nested = self
            .scratch
            .record_field_storage
            .as_ref()
            .map_or(0, |work| work.pending.len());
        (self.scratch.region_coercions.len(), first_nested)
    }

    pub(super) fn retain_record_field_storage(
        &mut self,
        owner: Term,
        field: u32,
        (first_coercion, first_nested): (usize, usize),
    ) -> FactResult<()> {
        self.scratch
            .record_field_storage
            .get_or_insert_with(Box::default)
            .pending
            .push(RecordField {
                owner,
                field,
                coercions: output_index(first_coercion)?
                    ..output_index(self.scratch.region_coercions.len())?,
                first_nested: output_index(first_nested)?,
            });
        Ok(())
    }

    pub(super) fn begin_returned_field(
        &self,
        callable: Option<Term>,
        shape: Option<Shape<Term>>,
    ) -> Option<ReturnedFieldStart> {
        let (Some(callable), Some(Shape::Item(def, ..))) = (callable, shape) else {
            return None;
        };
        Some(ReturnedFieldStart {
            field: self.checker.projected_record_result(def)?,
            callable,
            storage: self.begin_record_field_storage(),
        })
    }

    pub(super) fn retain_returned_field(
        &mut self,
        site: Site,
        owner: Term,
        start: ReturnedFieldStart,
    ) -> FactResult<bool> {
        if !matches!(self.shape(owner).1, Some(Shape::Aggregate(def, ..)) if def == start.field.nominal)
        {
            return Ok(false);
        }
        self.retain_record_field_storage(owner, start.field.field, start.storage)?;
        let work = self
            .scratch
            .record_field_storage
            .as_mut()
            .ok_or(Missing("record field storage"))?;
        let forwarded = if start.field.path == store::List::EMPTY {
            None
        } else {
            let records = work.forwarded.ensure();
            records.push(ForwardedRecord {
                path: start.field.path,
                destination: None,
                inner: None,
            });
            Some(
                NonZeroU32::new(output_index(records.len())?)
                    .ok_or(Missing("forwarded record slot"))?,
            )
        };
        work.returned.push(ReturnedRecord {
            site,
            owner,
            callable: start.callable,
            storage_index: output_index(work.pending.len())? - 1,
            forwarded,
        });
        Ok(true)
    }

    pub(super) fn collect_returned_record_formations(&mut self) -> FactResult<()> {
        if let Some(work) = &mut self.scratch.record_field_storage {
            for record in work.returned.drain(..) {
                self.scratch.generic_items.push((record.site, record.owner));
                if let Some(index) = record.forwarded
                    && let Some(inner) = work
                        .forwarded
                        .get()
                        .ok_or(Missing("forwarded record fields"))?
                        [(index.get() - 1) as usize]
                        .inner
                {
                    self.scratch.generic_items.push((record.site, inner.into()));
                }
            }
            if let Some(records) = work.forwarded.get_mut() {
                records.clear();
            }
        }
        Ok(())
    }

    pub(super) fn has_forwarded_record_destination(&self, site: Site) -> bool {
        self.scratch
            .record_field_storage
            .as_ref()
            .and_then(|work| work.returned.last())
            .is_some_and(|record| {
                record.site == self.transparent(site) && record.forwarded.is_some()
            })
    }

    pub(super) fn retain_forwarded_record_destination(&mut self, term: Term) -> FactResult<()> {
        let work = self
            .scratch
            .record_field_storage
            .as_mut()
            .ok_or(Missing("record field storage"))?;
        let index = work
            .returned
            .last()
            .ok_or(Missing("returned field"))?
            .forwarded
            .ok_or(Missing("forwarded field destination"))?;
        work.forwarded
            .get_mut()
            .ok_or(Missing("forwarded record fields"))?[(index.get() - 1) as usize]
            .destination = Some(term);
        Ok(())
    }

    fn forwarded_record_owner(
        &mut self,
        mut owner: TypeId,
        path: store::List,
    ) -> FactResult<TypeId> {
        let typed = &mut self.checker.typed;
        let fields = self
            .checker
            .body_regions
            .record_field_paths
            .as_ref()
            .ok_or(Missing("record field paths"))?
            .get(path);
        for &field in fields {
            let Shape::Aggregate(_, _, regions, arguments) = typed.types.get(owner) else {
                unreachable!();
            };
            let Shape::Aggregate(def, index, ..) =
                typed.types.get(typed.aggregates.fields[field as usize].ty)
            else {
                unreachable!();
            };
            // The recorded field forwards the parent's slots in order.
            owner = typed
                .types
                .intern(Shape::Aggregate(def, index, regions, arguments));
        }
        Ok(owner)
    }

    pub(super) fn finish_record_field_storage(&mut self) -> Result<bool> {
        let Some(mut work) = self.scratch.record_field_storage.take() else {
            return Ok(false);
        };
        let retained = !work.pending.is_empty();
        let root = self.regions.root;
        let mut returned = work.returned.iter_mut().peekable();
        for (index, entry) in work.pending.iter().enumerate() {
            let owner = self.resolve_term(entry.owner)?;
            let field = entry.field;
            let mut nested = None;
            if returned
                .peek()
                .is_some_and(|record| record.storage_index as usize == index)
            {
                let record = returned.next().ok_or(Missing("return type"))?;
                if let Some(slot) = record.forwarded {
                    let forwarded = &mut work
                        .forwarded
                        .get_mut()
                        .ok_or(Missing("forwarded arguments"))?[(slot.get() - 1) as usize];
                    let destination = forwarded
                        .destination
                        .map(|term| self.resolve_term(term))
                        .transpose()?;
                    nested = Some((forwarded, destination));
                }
                self.resolve_term(record.callable)?;
            }
            self.finish_record_field_coercions(&work.pending, index)?;
            if let Some((record, destination)) = nested {
                // The binding owns its storage application. The returned
                // value retains the callable's original lifetimes.
                for nominal in destination.into_iter().chain(std::iter::once(owner)) {
                    let inner = self.forwarded_record_owner(nominal, record.path)?;
                    if work.completed.insert((inner, field)) {
                        let result = self.nominal_field_type(
                            root,
                            inner.into(),
                            field,
                            generics::NominalFieldUse::ForwardedStorage,
                        )?;
                        let result = self.resolve_term(result)?;
                        self.retain_storage_reference_fields(result);
                    }
                    if nominal == owner {
                        record.inner = Some(inner);
                    }
                }
                continue;
            }
            if !work.completed.insert((owner, field)) {
                continue;
            }
            // The canonical field supplies storage. The original template
            // still supplies the parent proof in this body's region scope.
            self.checker.prepare_application(owner)?;
            let result = self.nominal_field_type(
                root,
                owner.into(),
                field,
                generics::NominalFieldUse::Open(None),
            )?;
            let result = self.resolve_term(result)?;
            self.retain_storage_reference_fields(result);
        }
        work.pending.clear();
        work.completed.clear();
        self.scratch.record_field_storage = Some(work);
        Ok(retained)
    }

    pub(super) fn retain_declared_record_storage(&mut self) -> FactResult<()> {
        if let Some(record) = self.body_projected_record_result()
            && record.path != store::List::EMPTY
            && let Some(result) = self.return_type.and_then(Term::concrete)
        {
            self.forwarded_record_owner(result, record.path)?;
        }
        Ok(())
    }

    fn finish_record_field_coercions(
        &mut self,
        fields: &[RecordField],
        index: usize,
    ) -> Result<()> {
        let entry = &fields[index];
        let mut end = entry.coercions.end;
        let mut nested = index;
        let first_nested = entry.first_nested as usize;
        // Nested initializers are queued before their parent. Skip each
        // child's entire subtree and finish the coercions between children.
        while nested > first_nested {
            let child = &fields[nested - 1];
            self.finish_field_coercion_range(child.coercions.end..end)?;
            end = child.coercions.start;
            nested = child.first_nested as usize;
        }
        self.finish_field_coercion_range(entry.coercions.start..end)
    }

    fn finish_field_coercion_range(&mut self, range: std::ops::Range<u32>) -> Result<()> {
        for index in range {
            let (_, actual, expected, _) = self.scratch.region_coercions[index as usize];
            self.resolve_term(actual)?;
            self.resolve_term(expected)?;
        }
        Ok(())
    }

    fn retain_storage_reference_fields(&mut self, mut owner: TypeId) {
        use super::super::store::List;
        while let Shape::Array(element, _) = self.checker.typed.types.get(owner) {
            owner = element;
        }
        let Shape::Aggregate(_, nominal, regions, List::EMPTY) =
            self.checker.typed.types.get(owner)
        else {
            return;
        };
        if regions == List::EMPTY {
            return;
        }
        let variants = self.checker.typed.aggregates.variants(nominal);
        let Some((first, last)) = variants.first().zip(variants.last()) else {
            return;
        };
        for field in first.fields.start..last.fields.end {
            let ty = self.checker.typed.aggregates.fields[field as usize].ty;
            if matches!(self.checker.typed.types.get(ty), Shape::Reference(..)) {
                self.region_field(owner, ty);
            }
        }
    }

    pub(super) fn projection_value(&self, source: Term, resolved: Term) -> Term {
        if source != resolved
            && self
                .scratch
                .local_projections
                .pending
                .as_deref()
                .is_some_and(|projections| projections.tracks_result(source))
        {
            source
        } else {
            resolved
        }
    }

    pub(super) fn normalize_callable_type(
        &mut self,
        site: Site,
        ty: Term,
        opened: bool,
    ) -> Result<Term> {
        let Some(canonical) = ty.concrete() else {
            return Ok(ty);
        };
        if !self.checker.typed.types.contains_projection(canonical) {
            return Ok(ty);
        }
        let mut pending = Vec::new();
        let root = Substitute::new(
            &mut self.checker.typed.types,
            &mut self.scratch.terms,
            self.checker.graph,
            site,
            |_| None,
        )
        .collect_projections(&mut pending)
        .apply_callable(canonical, false, &mut self.scratch.call_substitution)?;
        self.resolve_call_projections(site, root, pending, opened, ProjectionInputs::Fixed)
    }

    pub(super) fn instantiate_callable_predicate_type(
        &mut self,
        site: Site,
        owner: DefId,
        ty: TypeId,
        arguments: &[Argument],
    ) -> Result<Term> {
        use super::generics::function_argument;
        let generics = &self.checker.generics;
        let method = self.checker.typed.traits.method_traits.get(&owner).copied();
        let implementation = self.checker.inherent.methods.get(&owner).copied();
        let mut pending = Vec::new();
        let root = Substitute::new(
            &mut self.checker.typed.types,
            &mut self.scratch.terms,
            self.checker.graph,
            site,
            |parameter| {
                function_argument(
                    generics,
                    method,
                    implementation,
                    owner,
                    arguments,
                    parameter,
                )
            },
        )
        .collect_projections(&mut pending)
        .apply_callable(ty, false, &mut self.scratch.call_substitution)?;
        let types = &self.checker.typed.types;
        let terms = &self.scratch.terms;
        let inputs = if pending.iter().all(|request| {
            !types.has_regions(request.original)
                && request.regions == store::List::EMPTY
                && matches!(
                    terms.shape(types, terms.find_root(request.subject)),
                    Some(Shape::Aggregate(..))
                )
        }) {
            // A known nominal head can expose the selected associated
            // result while its callable field still needs inference.
            ProjectionInputs::Infer
        } else {
            ProjectionInputs::Fixed
        };
        let settle = self
            .checker
            .graph
            .role(crate::names::source_bindings::Role::Iterator)
            .is_some_and(|iterator| {
                pending.iter().any(|request| {
                    self.checker.typed.types.declaring_trait(request.member) == iterator
                })
            });
        let root = self.resolve_call_projections(site, root, pending, false, inputs)?;
        if settle {
            // Collecting an obligation can introduce a projection after
            // the invocation itself has settled its result.
            self.settle_callable_results(site)?;
        }
        Ok(root)
    }

    pub(super) fn normalize_callable_context(
        &mut self,
        site: Site,
        signature: Term,
    ) -> Result<Term> {
        if !self.checker.for_lowir
            || self.checker.typed.traits.results.is_none()
            || signature.concrete().is_some()
        {
            return Ok(signature);
        }
        let (
            signature,
            Some(Shape::Function {
                binders,
                parameters,
                mut result,
                unsafe_,
                abi,
                variadic,
            }),
        ) = self.shape(signature)
        else {
            return Ok(signature);
        };
        let terms = &self.scratch.terms;
        let types = &self.checker.typed.types;
        let count = terms.list_len(types, signature, parameters);
        let children =
            (0..count).map(|index| terms.list_child(types, signature, parameters, index));
        let mut inline = [Term::from(UNIT); 4];
        let mut wide;
        let inputs = if let Some(inputs) = inline.get_mut(..count) {
            for (input, child) in inputs.iter_mut().zip(children) {
                *input = child;
            }
            inputs
        } else {
            wide = children.collect::<Vec<_>>();
            &mut wide
        };
        let mut changed = false;
        for input in inputs.iter_mut().chain(std::iter::once(&mut result)) {
            let normalized = match self.scratch.terms.root(*input).concrete() {
                Some(ty)
                    if self.checker.typed.types.contains_projection(ty)
                        && !self.checker.typed.types.has_regions(ty) =>
                {
                    self.normalize_required_type(site, ty)?.into()
                }
                _ => *input,
            };
            changed |= normalized != *input;
            *input = normalized;
        }
        if !changed {
            return Ok(signature);
        }
        Ok(self.scratch.terms.structure(
            &mut self.checker.typed.types,
            Shape::Function {
                binders,
                parameters: store::List::EMPTY,
                result,
                unsafe_,
                abi,
                variadic,
            },
            inputs,
        ))
    }

    pub(super) fn projected_value_path(
        &mut self,
        site: Site,
        place: bool,
        reachable: bool,
    ) -> Result<Option<Value>> {
        let Syntax::Path(false, segments) = self.checker.syntax(site) else {
            return Ok(None);
        };
        let mut segments = self.checker.children(site, segments);
        if segments.len() < 3 || self.checker.typed.traits.results.is_none() {
            return Ok(None);
        }
        let Some(&parameter) = self.checker.associated_values.get(&site) else {
            return Ok(None);
        };
        if !matches!(
            self.checker.graph.def(parameter).kind,
            Kind::Generic | Kind::SelfType
        ) {
            return Ok(None);
        }
        let prefix = segments.next().ok_or(Missing("path segment"))?;
        let member = segments.next().ok_or(Missing("path segment"))?;
        let value = self.projected_value_member(segments)?;
        self.with_constant_qualifier(site, |body| {
            let ty = body.lower_body_annotation(BodyAnnotation::Shorthand {
                prefix,
                member,
                parameter,
            })?;
            body.value_for_subject(site, member, value, ty, (false, place, reachable))
                .map(Some)
        })
    }

    pub(super) fn projected_qualified_value(
        &mut self,
        site: Site,
        subject: Site,
        path: Site,
        tail: Site,
        (place, reachable): (bool, bool),
    ) -> Result<Option<Value>> {
        if self.checker.typed.traits.results.is_none() {
            return Ok(None);
        }
        let Syntax::Path(false, segments) = self.checker.syntax(tail) else {
            return Ok(None);
        };
        let mut segments = self.checker.children(tail, segments);
        if segments.len() < 2 {
            return Ok(None);
        }
        let member = segments.next().ok_or(Missing("path segment"))?;
        let value = self.projected_value_member(segments)?;
        self.with_constant_qualifier(site, |body| {
            let ty = body.lower_body_annotation(BodyAnnotation::Qualified {
                subject,
                path,
                member,
            })?;
            body.value_for_subject(site, member, value, ty, (true, place, reachable))
                .map(Some)
        })
    }

    fn projected_value_member(&self, mut segments: impl Iterator<Item = Site>) -> Result<Site> {
        let member = segments.next().ok_or(Missing("path segment"))?;
        if segments.next().is_some() {
            return Err(self.checker.error(
                member,
                "ambiguous shorthand associated type; qualify the intermediate type",
            ));
        }
        Ok(member)
    }

    pub(super) fn queue_projection_equality(&mut self, site: Site, left: TypeId, right: TypeId) {
        if self
            .scratch
            .local_projections
            .ready_equations
            .as_ref()
            .is_some_and(|ready| ready.contains(&(site, left, right)))
        {
            return;
        }
        self.scratch
            .local_projections
            .equations
            .ensure()
            .push((site, left, right));
    }

    pub(super) fn normalize_coercion_operand(
        &mut self,
        source: Site,
        operand: Term,
        original: Term,
    ) -> Result<(Term, Option<Shape<Term>>)> {
        let ty = self.normalize_required_type(source, original.resolved_type()?)?;
        let (actual, shape) = self.shape(ty.into());
        if self.checker.requests.bodies
            && matches!(shape, Some(Shape::Reference(..)))
            && self.scratch.terms.root(operand) == original
        {
            // The reborrow consumes the selected reference shape at the
            // operand, including through a transparent tail.
            let place = self.reborrow_source(source);
            self.record(place, actual, None, None);
            if place != source {
                self.record(source, actual, None, None);
            }
        }
        Ok((actual, shape))
    }

    pub(super) fn normalize_required_type(&mut self, site: Site, ty: TypeId) -> Result<TypeId> {
        self.normalize_body_requirement(site, ty, None)
    }

    pub(super) fn normalize_body_requirement(
        &mut self,
        site: Site,
        ty: TypeId,
        constant_parent: Option<Application>,
    ) -> Result<TypeId> {
        self.normalize_scoped_requirement(site, ty, (constant_parent, 0))
    }

    pub(super) fn normalize_scoped_requirement(
        &mut self,
        site: Site,
        ty: TypeId,
        (constant_parent, depth): (Option<Application>, u32),
    ) -> Result<TypeId> {
        if !self.checker.typed.types.contains_projection(ty) {
            return Ok(ty);
        }
        self.prepare_trait_assumptions()?;
        let work = &mut self.scratch.trait_work;
        let can_cache = constant_parent.is_none() && depth == 0;
        if can_cache
            && let Some(&result) = work
                .normalized_requirements
                .as_ref()
                .and_then(|cache| cache.get(&ty))
        {
            return Ok(result);
        }
        let witness = self.regions.next;
        // Match caller equations below the requirement's binders. Its
        // result may borrow an outer lifetime even when the trait input
        // names the innermost one.
        let result = work.proof.under_binders(depth, |proof| {
            proof.normalize_required_type(
                self.checker,
                site,
                &work.assumptions,
                ty,
                (witness, constant_parent, depth),
            )
        })?;
        if depth == 0 {
            work.proof
                .publish_witnesses(site, &mut self.regions, &mut self.checker.typed.regions);
        } else {
            work.proof.publish_quantified_witnesses(
                site,
                &mut self.regions,
                &mut self.checker.typed.regions,
            );
        }
        let equalities = std::mem::take(&mut work.proof.equalities);
        let requirements = std::mem::take(&mut work.proof.requirements);
        // Proofs with region obligations belong to the individual use site.
        if can_cache
            && self.checker.status.aggregate_properties_ready
            && self.regions.next == witness
            && equalities.is_empty()
            && requirements.is_empty()
            && !self.checker.typed.types.contains_projection(result)
        {
            let completed = work
                .normalized_requirements
                .get_or_insert_with(Box::default);
            if completed.len() < 65_536 {
                completed.insert(ty, result);
            }
        }
        for (left, right) in equalities {
            self.checker.typed.regions.push(RegionFact::equality(
                self.regions.root,
                site,
                left,
                right,
            ));
        }
        for predicate in requirements {
            self.require_predicate(site, predicate);
        }
        Ok(result)
    }

    // A tail call can instantiate an equality from the return bound
    // before checking the hidden type. Attribute a failure of that same
    // member and declared result to the promise that introduced it.
    fn projection_mismatch_site(&self, site: Site, left: TypeId, right: TypeId) -> Result<Site> {
        let typed = &self.checker.typed;
        if let Some((_, output)) = self.opaque_return
            && let Shape::Opaque(id, ..) = typed.types.get(output)
            && let Shape::Projection(member, ..) = typed.types.get(left)
            && let tail = self.reborrow_source(self.regions.root)
            && let Syntax::Call(callee, _) = self.checker.syntax(tail)
            && (tail == site || tail.child(callee) == site)
        {
            let declaration = typed.opaque_declaration(id)?;
            if declaration.bounds.iter().any(|&(_, predicate)| {
                matches!(predicate, Predicate::ProjectionEq(projection, result)
                    if result == right && matches!(typed.types.get(projection),
                        Shape::Projection(item, base, ..) if item == member && base == output))
            }) {
                return Ok(declaration.source);
            }
        }
        Ok(site)
    }

    pub(super) fn finish_projection_equalities(&mut self) -> Result<()> {
        let Some(mut equations) = self.scratch.local_projections.equations.take() else {
            return Ok(());
        };
        self.check_projection_equalities(&mut equations)?;
        self.scratch.local_projections.equations.restore(equations);
        Ok(())
    }

    pub(super) fn check_projection_equalities(
        &mut self,
        equations: &mut Vec<(Site, TypeId, TypeId)>,
    ) -> Result<()> {
        self.prepare_trait_assumptions()?;
        let mut completed = crate::fasthash::HashSet::default();
        for (site, left, right) in equations.drain(..) {
            if completed.contains(&(left, right)) {
                continue;
            }
            let work = &mut self.scratch.trait_work;
            let witness = self.regions.next;
            let scratch = self
                .checker
                .references
                .get(&site)
                .copied()
                .filter(|&def| self.checker.folded_signature(def).is_some())
                .filter(|_| {
                    let types = &self.checker.typed.types;
                    !types.has_regions(left) && !types.has_regions(right)
                })
                .map(|_| {
                    (
                        self.checker.typed.types.checkpoint(),
                        self.checker.type_publication_revision(),
                    )
                });
            if !work.proof.check_projection_equality(
                self.checker,
                site,
                &work.assumptions,
                (left, right),
                Some(witness),
            )? {
                let source = self.projection_mismatch_site(site, left, right)?;
                return Err(self.checker.error(source, "incompatible types"));
            }
            if let Some((checkpoint, revision)) = scratch
                && !work.proof.has_region_evidence(witness)
                && revision == self.checker.type_publication_revision()
            {
                // The folded callable retains the written application.
                // This comparison introduces no surviving proof types.
                self.checker.typed.types.rewind(checkpoint);
            }
            work.proof
                .publish_witnesses(site, &mut self.regions, &mut self.checker.typed.regions);
            let equalities = std::mem::take(&mut work.proof.equalities);
            let requirements = std::mem::take(&mut work.proof.requirements);
            if equalities.is_empty()
                && requirements.is_empty()
                && self.regions.next == witness
                && completed.len() < 65_536
            {
                completed.insert((left, right));
            }
            for (left, right) in equalities {
                self.checker.typed.regions.push(RegionFact::equality(
                    self.regions.root,
                    site,
                    left,
                    right,
                ));
            }
            for predicate in requirements {
                self.require_predicate(site, predicate);
            }
        }
        Ok(())
    }

    pub(super) fn open_callable_equations(
        &mut self,
        site: Site,
        owner: DefId,
        arguments: &[Argument],
    ) -> Result<()> {
        let types = &self.checker.typed.types;
        let complete = arguments.iter().all(|&argument| match argument {
            Argument::Type(ty) => ty.concrete().is_some_and(|ty| {
                !types.has_parameters(ty)
                    && !types.has_regions(ty)
                    && !types.contains_projection(ty)
            }),
            Argument::Const(value) => value.is_closed(),
        });
        if !complete {
            return Ok(());
        }
        self.prepare_trait_assumptions()?;
        let Some(mut predicates) = self.scratch.generic_predicates.remove(&(site, owner)) else {
            return Ok(());
        };
        let mut declared_index = 0;
        let mut retained = 0;
        let empty_capture = self.checker.quantified_signature_captures(owner) == Some(true);
        for index in 0..predicates.len() {
            let predicate = predicates[index];
            if let Predicate::ForAll(id) = predicate
                && empty_capture
                && let clause = self.checker.typed.quantified(id)
                && clause.regions == 0
                && matches!(clause.predicate, Predicate::ProjectionEq(..))
            {
                let Predicate::ProjectionEq(left, right) = clause.open(
                    &mut self.checker.typed.types,
                    &mut self.scratch.substitutions,
                    &[],
                ) else {
                    unreachable!()
                };
                if self.check_open_callable_equation(site, owner, arguments, (left, right))? {
                    continue;
                }
            }
            if let Predicate::ProjectionEq(left, right) = predicate {
                let declared = self.checker.owner_predicates(owner);
                let written = declared[declared_index..]
                    .iter()
                    .copied()
                    .enumerate()
                    .find_map(|(offset, (_, predicate))| match predicate {
                        Predicate::ProjectionEq(left, right) => Some((offset, (left, right))),
                        _ => None,
                    });
                if let Some((offset, equation)) = written {
                    // Item specialization preserves the declaration's equation order.
                    declared_index += offset + 1;
                    let early = self
                        .checker
                        .caller_signature_equations(owner)
                        .binary_search_by_key(
                            &(equation.0.index(), equation.1.index()),
                            |&(left, right)| (left.index(), right.index()),
                        )
                        .is_ok();
                    if early
                        && self.check_open_callable_equation(
                            site,
                            owner,
                            arguments,
                            (left, right),
                        )?
                    {
                        continue;
                    }
                }
            }
            predicates[retained] = predicate;
            retained += 1;
        }
        predicates.truncate(retained);
        self.scratch
            .generic_predicates
            .insert((site, owner), predicates);
        Ok(())
    }

    fn check_open_callable_equation(
        &mut self,
        site: Site,
        owner: DefId,
        arguments: &[Argument],
        (left, right): (TypeId, TypeId),
    ) -> Result<bool> {
        let equation = self.instantiate_callable_equality(site, owner, arguments, left, right)?;
        let work = &mut self.scratch.trait_work;
        if !work.proof.check_opened_callable_equality(
            self.checker,
            site,
            &work.assumptions,
            equation,
            self.regions.next,
        )? {
            return Ok(false);
        }
        work.proof
            .publish_witnesses(site, &mut self.regions, &mut self.checker.typed.regions);
        for (left, right) in work.proof.equalities.drain(..) {
            self.checker.typed.regions.push(RegionFact::equality(
                self.regions.root,
                site,
                left,
                right,
            ));
        }
        self.checker
            .typed
            .contracts
            .uses
            .extend(work.proof.requirements.drain(..).filter_map(|predicate| {
                (!matches!(predicate, Predicate::Region(a, b) if a == b)).then_some((
                    self.regions.root,
                    site,
                    predicate,
                ))
            }));
        Ok(true)
    }

    pub(super) fn publish_opened_callable(
        &mut self,
        site: Site,
        item: Option<Term>,
        signature: Term,
        bound: bool,
    ) -> Result<()> {
        if bound {
            self.retain_ready_forwarded_invocation(site)?;
        }
        if let Some(item) = item
            && self
                .scratch
                .unopened_projected_items
                .as_mut()
                .is_some_and(|items| items.remove(&item))
        {
            self.scratch.terms.select_item_signature(item, signature);
        }
        Ok(())
    }

    pub(super) fn resolve_call_projections(
        &mut self,
        site: Site,
        root: Term,
        pending: Vec<DeferredProjection>,
        opened: bool,
        inputs: ProjectionInputs,
    ) -> Result<Term> {
        self.resolve_signature_projections(site, root, pending, (opened, inputs, None))
    }

    pub(super) fn resolve_signature_projections(
        &mut self,
        site: Site,
        root: Term,
        mut pending: Vec<DeferredProjection>,
        (opened, inputs, context): (
            bool,
            ProjectionInputs,
            Option<ProjectionSubstitution<'static>>,
        ),
    ) -> Result<Term> {
        if pending.is_empty() {
            return Ok(root);
        }
        // A closure's inputs can still be set by its enclosing caller.
        // Selecting an impl header here would guess those inputs from an
        // associated result before the callable's operands constrain them.
        let inputs = if self.scratch.closure_body {
            ProjectionInputs::Fixed
        } else {
            inputs
        };
        self.prepare_trait_assumptions()?;
        let instantiated = self
            .checker
            .references
            .get(&site)
            .and_then(|&def| self.scratch.generic_predicates.get(&(site, def)));
        let context = if let Some(ProjectionSubstitution::CapturedSignature(lifetimes, _)) = context
        {
            let predicates = instantiated.map_or(&[][..], Vec::as_slice);
            ProjectionSubstitution::CapturedSignature(lifetimes, predicates)
        } else if matches!(context, Some(ProjectionSubstitution::BorrowedFamily(_))) {
            let predicates = instantiated
                .filter(|_| !opened)
                .map_or(&[][..], Vec::as_slice);
            ProjectionSubstitution::BorrowedFamily(predicates)
        } else if let Some(context) = context {
            context
        } else if self.checker.inspect_traits
            && !opened
            && let Some(predicates) = instantiated
        {
            ProjectionSubstitution::Callable(predicates)
        } else {
            ProjectionSubstitution::Ordinary
        };
        // A direct projection of an item parameter can be resolved in the
        // caller when the substitution contains no bound region yet. This
        // includes a producer with an open element type. A later argument
        // can supply a lifetime from the caller, and that lifetime must
        // not become a new binder of the item.
        if self.checker.for_lowir && !opened && matches!(context, ProjectionSubstitution::Ordinary)
        {
            let types = &self.checker.typed.types;
            let terms = &mut self.scratch.terms;
            // Substitution visits inner projections first. If P::Item
            // belongs to the caller, so does the argument of a later
            // <C as Consumer<P::Item>>::Result. Otherwise a borrow in
            // P::Item could be mistaken for a lifetime bound by the callee.
            let track_results =
                pending.len() > 1 && pending.iter().any(|r| !r.arguments.is_empty());
            let mut caller_results = HashSet::default();
            'requests: for request in &mut pending {
                if request.depth != 1
                    || request.family.is_some()
                    || request.regions != store::List::EMPTY
                    || !matches!(types.get(request.original), Shape::Projection(_, ty, ..)
                        if matches!(types.get(ty), Shape::Parameter(..)))
                {
                    continue;
                }
                let root = terms.find_root(request.subject);
                // An item or adapter can receive a borrowed argument
                // after its output has supplied a callback input. Resolve
                // that projection in the caller when neither the receiver nor
                // its trait arguments refer to the callback's binder.
                let caller_input = !request.arguments.is_empty()
                    && root.concrete().is_none()
                    && matches!(
                        terms.shape(types, root),
                        Some(
                            Shape::Item(..)
                                | Shape::Opaque(..)
                                | Shape::Aggregate(..)
                                | Shape::Tuple(..)
                        )
                    )
                    && !types.has_regions(request.original)
                    && !terms
                        .has_free_bound_regions(types, root)
                        .map_err(|failure| self.checker.error(site, failure.message()))?;
                for &argument in &request.arguments {
                    let Argument::Type(input) = argument else {
                        continue 'requests;
                    };
                    if !caller_results.contains(&input)
                        && (!caller_input
                            || terms
                                .has_free_bound_regions(types, input)
                                .map_err(|failure| self.checker.error(site, failure.message()))?)
                    {
                        continue 'requests;
                    }
                }
                if caller_input
                    || terms.variable_class(root) == Some(super::Class::Any)
                    || !request.arguments.is_empty()
                        && matches!(terms.shape(types, root), Some(Shape::Parameter(..)))
                    || root.concrete().is_none()
                        && matches!(terms.shape(types, root), Some(Shape::Aggregate(..)))
                        && !terms
                            .has_free_bound_regions(types, root)
                            .map_err(|failure| self.checker.error(site, failure.message()))?
                {
                    request.depth = 0;
                    if track_results {
                        caller_results.insert(request.result);
                    }
                }
            }
        }
        let root = Annotation::new(
            self.checker,
            &mut self.scratch.terms,
            &mut self.scratch.annotations,
            None,
            None,
        )
        .with_projection_regions(&mut self.regions)
        .with_local_projections(&mut self.scratch.local_projections)
        .with_projection_assumptions(&self.scratch.trait_work.assumptions)
        .finish_projection_substitution(
            site,
            (root, context),
            pending,
            (0, opened, inputs),
        )?;
        self.elaborate_local_result_contracts()?;
        Ok(root)
    }

    pub(super) fn publish_invocation_projections(&mut self, call: Site, callee: Site) {
        if let Some(parents) = &mut self.scratch.local_projections.callable_parents
            && parents.0 == Some(callee)
        {
            parents.0 = None;
            self.checker
                .typed
                .traits
                .uses
                .extend(parents.1.drain(..).map(|selection| selection.at(call)));
        }
    }

    pub(super) fn prepare_local_result_contract(
        &mut self,
        site: Site,
        ty: TypeId,
        member: DefId,
    ) -> Result<()> {
        if self
            .checker
            .typed
            .traits
            .results
            .as_ref()
            .is_some_and(|results| {
                results
                    .written_contract(member)
                    .iter()
                    .any(|&(_, predicate)| {
                        matches!(predicate, Predicate::Trait(_) | Predicate::ForAll(_))
                    })
            })
        {
            // An unnamed receiver can carry the same result contract as
            // a written annotation. Lookup and result inference both use it.
            self.prepare_trait_assumptions()?;
            let (_, parent) = self.checker.projection_goal(ty);
            let mut equalities = Vec::new();
            if self.scratch.trait_work.assumptions.contains(parent)
                || self
                    .scratch
                    .trait_work
                    .assumptions
                    .proves_quantified_parent(self.checker, site, parent, Some(&mut equalities))?
            {
                let root = self.regions.root;
                for (left, right) in equalities {
                    self.checker
                        .typed
                        .regions
                        .push(RegionFact::equality(root, site, left, right));
                }
                self.scratch
                    .local_projections
                    .assumed_contracts
                    .push((site, member, parent));
                self.elaborate_local_result_contracts()?;
            }
        }
        Ok(())
    }

    pub(super) fn elaborate_local_result_contracts(&mut self) -> Result<()> {
        let requests = &mut self.scratch.local_projections.assumed_contracts;
        if requests.is_empty() {
            return Ok(());
        }
        let Some(owner) = self.trait_owner else {
            requests.clear();
            return Ok(());
        };
        let work = &mut self.scratch.trait_work;
        let start = work.assumptions.derived.len();
        let mut changed = false;
        // Annotation lowering records these requests only after finding
        // their exact parent in this body's parameter environment.
        for (site, member, goal) in requests.drain(..) {
            changed |=
                work.assumptions
                    .extend_local_result_contract(self.checker, site, member, goal)?;
        }
        if changed {
            work.invalidate_assumption_proofs();
        }
        if start != work.assumptions.derived.len() {
            self.checker
                .typed
                .contracts
                .nominal_implied_types
                .entry(self.initializer.unwrap_or(owner))
                .or_default()
                .extend_from_slice(&work.assumptions.derived[start..]);
        }
        Ok(())
    }

    pub(super) fn finish_projection_and_callable_types(&mut self) -> Result<()> {
        let has_pending = self
            .scratch
            .local_projections
            .pending
            .as_ref()
            .is_some_and(|work| work.request_count() != 0);
        if self.checker.for_lowir && (has_pending || self.has_open_generic_item_equations()) {
            // Callable proofs can fix a shared projection input before
            // local projection completion defaults a numeric variable.
            self.prepare_trait_assumptions()?;
            self.advance_callable_traits()?;
            if has_pending {
                // The ordinary trait proof has now connected the inputs. A
                // parked operand can still supply a receiver's open capture.
                self.infer_pending_operand_equations(None)?;
            }
            while self.infer_generic_item_equations()? || self.infer_callable_quantified_traits()? {
                self.advance_callable_traits()?;
            }
        }
        self.finish_local_projections()?;
        self.solve_callable_traits()
    }

    fn has_open_generic_item_equations(&self) -> bool {
        if self.checker.typed.traits.results.is_none() {
            return false;
        }
        let types = &self.checker.typed.types;
        let terms = &self.scratch.terms;
        self.scratch.generic_items.iter().any(|&(site, item)| {
            let root = terms.find_root(item);
            let Some(Shape::Item(def, _, arguments, _)) = terms.shape(types, root) else {
                return false;
            };
            let actuals = terms.item_arguments(types, root, arguments);
            if !actuals.iter().any(|&argument| {
                matches!(argument, Argument::Type(ty) if terms.find_root(ty).concrete().is_none())
            }) {
                return false;
            }
            self.scratch
                .generic_predicates
                .get(&(site, def))
                .map_or_else(
                    || {
                        self.checker
                            .owner_predicates(def)
                            .iter()
                            .any(|&(_, predicate)| matches!(predicate, Predicate::ProjectionEq(..)))
                    },
                    |predicates| {
                        predicates
                            .iter()
                            .any(|predicate| matches!(predicate, Predicate::ProjectionEq(..)))
                    },
                )
        })
    }

    // A generic function item passed as a value (such as `Iterator::cloned`)
    // may have its receiver inferred only when a caller's `Fn` bound settles
    // its signature. Once its projection inputs are concrete, apply its
    // associated equalities so remaining open type parameters settle before
    // local projections and trait obligations finish.
    pub(super) fn infer_generic_item_equations(&mut self) -> Result<bool> {
        if !self.checker.for_lowir
            || self.checker.typed.traits.results.is_none()
            || self.scratch.generic_items.is_empty()
        {
            return Ok(false);
        }
        let mut progress = false;
        for index in 0..self.scratch.generic_items.len() {
            let (site, item) = self.scratch.generic_items[index];
            let (item, Some(Shape::Item(def, _, arguments, _))) = self.shape(item) else {
                continue;
            };
            let has_open = {
                let types = &self.checker.typed.types;
                let terms = &self.scratch.terms;
                terms
                    .item_arguments(types, item, arguments)
                    .iter()
                    .any(|&argument| {
                        matches!(argument, Argument::Type(ty) if terms.find_root(ty).concrete().is_none())
                    })
            };
            if !has_open {
                continue;
            }
            let (equations, specialized) =
                if let Some(predicates) = self.scratch.generic_predicates.get(&(site, def)) {
                    (
                        predicates
                            .iter()
                            .filter_map(|&predicate| match predicate {
                                Predicate::ProjectionEq(left, right) => Some((left, right)),
                                _ => None,
                            })
                            .collect::<Vec<_>>(),
                        true,
                    )
                } else {
                    (
                        self.checker
                            .owner_predicates(def)
                            .iter()
                            .filter_map(|&(_, predicate)| match predicate {
                                Predicate::ProjectionEq(left, right) => Some((left, right)),
                                _ => None,
                            })
                            .collect::<Vec<_>>(),
                        false,
                    )
                };
            if equations.is_empty() {
                continue;
            }
            progress |= self.infer_item_projection_equations(
                site,
                def,
                (item, arguments),
                &equations,
                specialized,
            )?;
        }
        Ok(progress)
    }

    fn infer_item_projection_equations(
        &mut self,
        site: Site,
        def: DefId,
        (item, arguments): (Term, store::List),
        equations: &[(TypeId, TypeId)],
        specialized: bool,
    ) -> Result<bool> {
        let mut actuals = self
            .scratch
            .terms
            .item_arguments(&self.checker.typed.types, item, arguments)
            .to_vec();
        for argument in &mut actuals {
            match argument {
                Argument::Type(ty) => {
                    if let Some(known) = self
                        .scratch
                        .terms
                        .finish_known(&mut self.checker.typed.types, *ty)
                        .map_err(|failure| self.checker.error(site, failure.message()))?
                    {
                        *ty = known.into();
                    }
                }
                Argument::Const(value) => *value = self.scratch.terms.const_root(*value),
            }
        }
        let trait_method = self.checker.typed.traits.method_traits.get(&def).copied();
        let implementation = self.checker.inherent.methods.get(&def).copied();
        let mut progress = false;
        for &(left, right) in equations {
            let changed = if let Some((borrow, target, formal)) = self.open_item_equation_target(
                (def, trait_method, implementation),
                &actuals,
                (left, right),
                specialized,
            ) {
                let generics = &self.checker.generics;
                let argument = |parameter| {
                    generics::function_argument(
                        generics,
                        trait_method,
                        implementation,
                        def,
                        &actuals,
                        parameter,
                    )
                };
                let result = if let Some(formal) = formal {
                    let Some(Argument::Type(result)) = argument(formal) else {
                        continue;
                    };
                    result
                } else {
                    Substitute::new(
                        &mut self.checker.typed.types,
                        &mut self.scratch.terms,
                        self.checker.graph,
                        site,
                        argument,
                    )
                    .apply_reusing(target, &mut self.scratch.call_substitution)?
                };
                let Some(projection) = Substitute::new(
                    &mut self.checker.typed.types,
                    &mut self.scratch.terms,
                    self.checker.graph,
                    site,
                    argument,
                )
                .apply_reusing(left, &mut self.scratch.call_substitution)?
                .concrete() else {
                    continue;
                };
                let normal = self.normalize_required_type(site, projection)?;
                let types = &self.checker.typed.types;
                let normal = match (borrow, types.get(normal)) {
                    (None, _) => normal,
                    (Some(expected), Shape::Reference(actual, _, inner)) if actual == expected => {
                        inner
                    }
                    _ => continue,
                };
                if !self.can_infer_projected_equation(site, normal, result, formal.is_some())? {
                    continue;
                }
                self.relate(result, normal.into(), Relation::Equal, site)?;
                self.scratch
                    .terms
                    .finish_known(&mut self.checker.typed.types, result)
                    .map_err(|failure| self.checker.error(site, failure.message()))?
                    .is_some()
            } else {
                self.preview_open_item_equation(
                    site,
                    (def, trait_method, implementation),
                    &actuals,
                    (left, right),
                    specialized,
                )?
            };
            if changed {
                progress = true;
                for argument in &mut actuals {
                    if let Argument::Type(ty) = argument
                        && let Some(known) = self
                            .scratch
                            .terms
                            .finish_known(&mut self.checker.typed.types, *ty)
                            .map_err(|failure| self.checker.error(site, failure.message()))?
                    {
                        *ty = known.into();
                    }
                }
            }
        }
        Ok(progress)
    }

    // A generic function item's projection bound such as `Input: Stream<Token = u8>`
    // can constrain an open element inside a structured receiver like `&[{integer}]`
    // or `Partial<&[{integer}]>` before numeric fallback defaults it to `i32`.
    fn preview_open_item_equation(
        &mut self,
        site: Site,
        (def, trait_method, implementation): (DefId, Option<(DefId, DefId)>, Option<DefId>),
        actuals: &[Argument],
        (left, right): (TypeId, TypeId),
        specialized: bool,
    ) -> Result<bool> {
        let types = &self.checker.typed.types;
        let Shape::Projection(_, subject, lifetimes, inputs) = types.get(left) else {
            return Ok(false);
        };
        if types.arguments.family_arguments(inputs) != (store::List::EMPTY, store::List::EMPTY)
            || types.contains_projection(right)
        {
            return Ok(false);
        }
        if !specialized
            && (lifetimes != store::List::EMPTY
                || self
                    .scratch
                    .region_types
                    .any_free_region(&self.checker.typed, left, |region| region != Region::Static)
                || self.scratch.region_types.any_free_region(
                    &self.checker.typed,
                    right,
                    |region| region != Region::Static,
                ))
        {
            return Ok(false);
        }
        let types = &self.checker.typed.types;
        let subject_param = match types.get(subject) {
            Shape::Parameter(formal, _) => formal,
            Shape::Reference(_, _, inner) => match types.get(inner) {
                Shape::Parameter(formal, _) => formal,
                _ => return Ok(false),
            },
            _ => return Ok(false),
        };
        let Some(Argument::Type(operand)) = generics::function_argument(
            &self.checker.generics,
            trait_method,
            implementation,
            def,
            actuals,
            subject_param,
        ) else {
            return Ok(false);
        };
        let root = self.scratch.terms.find_root(operand);
        if root.concrete().is_some() || self.scratch.terms.shape(types, root).is_none() {
            return Ok(false);
        }
        self.prepare_trait_assumptions()?;
        let checkpoint = self.scratch.terms.checkpoint();
        let types_checkpoint = self.checker.typed.types.checkpoint();
        let revision = self.checker.type_publication_revision();
        let result = (|| {
            let mut projections = Vec::new();
            let generics = &self.checker.generics;
            let argument = |parameter| {
                generics::function_argument(
                    generics,
                    trait_method,
                    implementation,
                    def,
                    actuals,
                    parameter,
                )
            };
            let (left, right) = Substitute::new(
                &mut self.checker.typed.types,
                &mut self.scratch.terms,
                self.checker.graph,
                site,
                argument,
            )
            .collect_projections(&mut projections)
            .reuse(&mut self.scratch.call_substitution, |substitute| {
                Ok((substitute.apply(left)?, substitute.apply(right)?))
            })?;
            declarations::traits::TraitProof::equate_previewed_results(
                self.checker,
                site,
                &mut self.scratch.terms,
                &self.scratch.trait_work.assumptions,
                (left, right),
                projections,
            )
        })();
        let retain = matches!(result, Ok(true));
        let changed = retain && !self.scratch.terms.preserves_bindings(&checkpoint);
        self.scratch.terms.resolve_checkpoint(checkpoint, retain);
        if !retain && revision == self.checker.type_publication_revision() {
            self.checker.typed.types.rewind(types_checkpoint);
        }
        result.map(|_| changed)
    }

    /// Whether the normalized associated type `normal` of a settled projection
    /// can constrain the open equation target `result`. A type that reduced
    /// past its outer projection (including one containing rigid inner
    /// projections, such as `Option<A::Out>`) is already backed by the proven
    /// normalization step. When `normal` is still a projection at its root,
    /// constrain an unconstrained formal parameter only when that projection's
    /// parent trait holds in this body, so unsatisfied projections keep their
    /// trait obligation diagnostics and structured targets do not mismatch.
    pub(super) fn can_infer_projected_equation(
        &mut self,
        site: Site,
        normal: TypeId,
        result: Term,
        formal: bool,
    ) -> Result<bool> {
        if !matches!(self.checker.typed.types.get(normal), Shape::Projection(..)) {
            return Ok(true);
        }
        if !formal
            || self
                .scratch
                .terms
                .variable_class(self.scratch.terms.find_root(result))
                != Some(Class::Any)
        {
            return Ok(false);
        }
        self.prepare_trait_assumptions()?;
        let (_, parent) = self.checker.projection_goal(normal);
        match self.checker.typed.types.get(parent.subject) {
            Shape::Opaque(..) => self.prepare_opaque_contract(site, parent.subject)?,
            Shape::Object(..) => self.prepare_object_contract(parent.subject),
            _ => {}
        }
        if self.scratch.trait_work.assumptions.contains(parent) {
            return Ok(true);
        }
        let goal = Goal::from_application(&self.checker.typed.types, parent);
        let witness = self.regions.next;
        let work = &mut self.scratch.trait_work;
        let mut terms = Terms::default();
        let proven = matches!(
            work.proof.prove(
                self.checker,
                site,
                &mut terms,
                &work.assumptions,
                &goal,
                Some(witness),
            )?,
            Outcome::Proven(_)
        );
        work.proof.requirements.clear();
        work.proof.equalities.clear();
        Ok(proven)
    }

    fn open_item_equation_target(
        &self,
        (def, trait_method, implementation): (DefId, Option<(DefId, DefId)>, Option<DefId>),
        actuals: &[Argument],
        (left, right): (TypeId, TypeId),
        specialized: bool,
    ) -> Option<(Option<bool>, TypeId, Option<DefId>)> {
        let types = &self.checker.typed.types;
        let Shape::Projection(_, _, lifetimes, inputs) = types.get(left) else {
            return None;
        };
        if types.arguments.family_arguments(inputs) != (store::List::EMPTY, store::List::EMPTY)
            || !specialized && (lifetimes != store::List::EMPTY || types.has_regions(left))
        {
            return None;
        }
        let generics = &self.checker.generics;
        let known = |parameter| match generics::function_argument(
            generics,
            trait_method,
            implementation,
            def,
            actuals,
            parameter,
        ) {
            Some(Argument::Type(term)) => term.concrete().is_some(),
            Some(Argument::Const(value)) => value.is_closed(),
            None => false,
        };
        let (target, borrow) = match types.get(right) {
            Shape::Reference(mutable, _, ty) => (ty, Some(mutable)),
            _ => (right, None),
        };
        let formal = match types.get(target) {
            Shape::Parameter(formal, _) if !known(formal) => Some(formal),
            Shape::Aggregate(..)
            | Shape::Tuple(..)
            | Shape::Array(..)
            | Shape::DependentArray(..)
            | Shape::Slice(_)
                if types.has_parameters(target)
                    && !types.contains_projection(target)
                    && (specialized || !types.has_regions(target))
                    && !types.generic_inputs(target).into_iter().all(known) =>
            {
                None
            }
            _ => return None,
        };
        if !types.generic_inputs(left).into_iter().all(known) {
            return None;
        }
        Some((borrow, target, formal))
    }

    pub(super) fn finish_local_projections(&mut self) -> Result<()> {
        self.elaborate_local_result_contracts()?;
        let Some(mut work) = self.scratch.local_projections.pending.take() else {
            return Ok(());
        };
        self.prepare_trait_assumptions()?;
        let mut stalled = None;
        let mut pause = (self.checker.for_lowir
            && (!self.scratch.pending_closures.is_empty()
                || self.has_open_generic_item_equations()
                || self.has_open_callable_quantifiers()
                || self.scratch.trait_work.unsettled_uses().next().is_some()))
        .then_some(ProjectionPause::BeforeDefault);
        let mut earlier = Vec::new();
        let completed = loop {
            let closures = &self.scratch.pending_closures;
            let proofs = work.finish(
                self.checker,
                &mut self.scratch.terms,
                &mut self.scratch.trait_work.assumptions,
                &mut self.regions,
                (
                    &mut stalled,
                    &|id| closure::Pending::source_for(closures, id),
                    pause,
                ),
            );
            let Some(stage) = pause else {
                break proofs;
            };
            let Ok(proofs) = proofs else {
                break proofs;
            };
            if work.request_count() == 0 {
                break Ok(proofs);
            }
            earlier.extend(proofs);
            self.advance_child_calls()?;
            // A projection can determine the input of a parked function,
            // whose result in turn supplies another projection's subject.
            self.advance_callable_traits()?;
            while self.infer_generic_item_equations()? || self.infer_callable_quantified_traits()? {
                self.advance_callable_traits()?;
            }
            pause = match stage {
                ProjectionPause::BeforeDefault => Some(ProjectionPause::AfterDefault),
                ProjectionPause::AfterDefault => None,
            };
        };
        let mut completed = completed.map_err(|error| {
            if self.checker.for_lowir
                && let Some((site, goal, result)) = stalled
            {
                if let Some(error) = self.unresolved_opaque_parent(&goal) {
                    return error;
                }
                let mut inputs = Vec::new();
                if let Some(source) = self.unresolved_child_dispatch(site, &goal) {
                    return self
                        .checker
                        .error(source, declarations::traits::UNSATISFIED);
                }
                if self
                    .scratch
                    .terms
                    .dependencies(
                        &self.checker.typed.types,
                        std::iter::once(Argument::Type(result)),
                        &mut inputs,
                    )
                    .is_ok()
                    && self
                        .scratch
                        .trait_work
                        .blocked_projection_consumer(site, &inputs)
                {
                    return self.checker.error(site, declarations::traits::UNSATISFIED);
                }
            }
            error
        })?;
        let mut publication = ProjectionPublication::default();
        for proof in earlier.into_iter().chain(completed.drain(..)) {
            self.publish_projection(proof, &mut publication)?;
        }
        let reuse_field_storage = self
            .scratch
            .record_field_storage
            .as_ref()
            .is_some_and(|work| !work.returned.is_empty());
        if work.clear_for_reuse(completed, reuse_field_storage) {
            self.scratch.local_projections.spare = Some(work);
        }
        Ok(())
    }

    // The call's bounds can fix the input of a generic function item. Use
    // its identity even if the caller stored the item or a pair of readers
    // in a local before passing it to this call.
    fn collect_projected_items(&self, input: Term, source: Option<Site>, sites: &mut Vec<Site>) {
        let Some(work) = self.scratch.local_projections.pending.as_deref() else {
            return;
        };
        let terms = &self.scratch.terms;
        let types = &self.checker.typed.types;
        let root = terms.find_root(input);
        let mut collect = |value| {
            if let Some(site) = work.projected_item_site(terms.find_root(value)) {
                sites.push(site);
            }
        };
        match terms.shape(types, root) {
            Some(Shape::Item(..)) => {
                if let Some(site) = source.filter(|&site| work.has_call_projections(site)) {
                    sites.push(site);
                } else {
                    collect(root);
                }
            }
            Some(Shape::Tuple(fields)) if work.has_projected_items() => {
                for index in 0..terms.list_len(types, root, fields) {
                    collect(terms.list_child(types, root, fields, index));
                }
            }
            Some(Shape::Aggregate(_, _, _, args)) if work.has_projected_items() => {
                for arg in terms.item_arguments(types, root, args) {
                    if let Argument::Type(t) = *arg {
                        collect(t);
                    }
                }
            }
            _ => {}
        }
    }

    fn settle_projected_items(&mut self, sites: Vec<Site>) -> Result<()> {
        if !sites.is_empty() {
            self.advance_callable_traits()?;
            for item in sites {
                self.settle_callable_results(item)?;
            }
            self.advance_callable_traits()?;
        }
        Ok(())
    }

    pub(super) fn settle_argument_projections(
        &mut self,
        signature: Term,
        parameters: store::List,
        offset: usize,
    ) -> Result<()> {
        if !self
            .scratch
            .local_projections
            .pending
            .as_ref()
            .is_some_and(|work| work.has_projected_items())
        {
            return Ok(());
        }
        let terms = &self.scratch.terms;
        let types = &self.checker.typed.types;
        let mut sites = Vec::new();
        for index in offset..terms.list_len(types, signature, parameters) {
            let arg = terms.list_child(types, signature, parameters, index);
            self.collect_projected_items(arg, None, &mut sites);
        }
        self.settle_projected_items(sites)
    }

    pub(super) fn settle_receiver_projections(
        &mut self,
        (site, source): (Site, Site),
        actual: Term,
        receiver: super::methods::SelectedReceiver,
        method_index: usize,
    ) -> Result<()> {
        use super::methods::ReceiverInspection;

        if self.checker.for_lowir && self.scratch.local_projections.pending.is_some() {
            let mut sites = Vec::new();
            self.collect_projected_items(actual, Some(self.transparent(source)), &mut sites);
            self.settle_projected_items(sites)?;
        }
        if receiver.inspection == ReceiverInspection::AssociatedOutput
            && let Some(Shape::Opaque(id, _, regions, arguments)) = self.shape(receiver.base).1
            && self.mixed_borrowed_opaque_capture(id, regions, arguments)
            && let Some(invocation) = self.scratch.method_calls.get(method_index)
        {
            // The selected signature precedes the actual borrow of this
            // opaque receiver. Publish both before visiting the next call.
            self.known_method_subject(site, invocation.actual)?;
        }
        Ok(())
    }

    pub(super) fn settle_callable_results(&mut self, site: Site) -> Result<()> {
        self.settle_call_projections(site, false)
    }

    pub(super) fn settle_call_equation(&mut self, site: Site) -> Result<()> {
        self.settle_call_projections(site, true)
    }

    fn settle_call_projections(&mut self, site: Site, preview_selected: bool) -> Result<()> {
        let Some(projections) = self
            .scratch
            .local_projections
            .pending
            .as_mut()
            .and_then(|work| work.take_call_projections(site))
        else {
            return Ok(());
        };
        self.settle_selected_projections(site, projections, preview_selected)
    }

    pub(super) fn advance_receiver_projections(&mut self, site: Site, actual: Term) -> Result<()> {
        if self.shape(actual).1.is_none() && self.checker.has_trait_predicates() {
            self.advance_callable_traits()?;
            if self.checker.for_lowir && self.shape(actual).1.is_none() {
                // An adapter may only now have fixed the input of a
                // function returning an associated type. Lookup needs
                // the receiver before building the autoderef chain.
                self.settle_field_projections(site, actual)?;
            }
        }
        Ok(())
    }

    pub(super) fn settle_field_projections(&mut self, site: Site, owner: Term) -> Result<()> {
        // Try the closest producer first. Do not finish unrelated calls
        // whose inputs may depend on later statements in this body.
        let mut end = self.local_projection_count();
        while let Some(work) = self.scratch.local_projections.pending.as_deref()
            && let Some(index) = work
                .field_projection(
                    &self.checker.typed.types,
                    &mut self.scratch.terms,
                    owner,
                    end,
                )
                .map_err(|failure| self.checker.error(site, failure.message()))?
        {
            self.settle_selected_projections(site, [u32::try_from(index)?], true)?;
            if self.shape(owner).1.is_some() {
                break;
            }
            end = index;
        }
        Ok(())
    }

    // A nullary factory can return an adapter containing a generic
    // function. Resolve its associated output before collecting the
    // borrow sources of the adapter, since it can borrow the input.
    pub(super) fn advance_factory_projections(&mut self) -> Result<()> {
        let Some(work) = self.scratch.local_projections.pending.as_deref() else {
            return Ok(());
        };
        let ready = work
            .ready_factory_projections(&mut self.checker.typed.types, &mut self.scratch.terms)
            .map_err(|failure| self.checker.error(self.regions.root, failure.message()))?;
        if !ready.is_empty() {
            self.settle_selected_projections(self.regions.root, ready, true)?;
            self.advance_callable_traits()?;
        }
        Ok(())
    }

    pub(super) fn settle_selected_projections(
        &mut self,
        site: Site,
        projections: impl IntoIterator<Item = u32>,
        preview_selected: bool,
    ) -> Result<()> {
        let mut publication = ProjectionPublication::default();
        for index in projections {
            let work = self
                .scratch
                .local_projections
                .pending
                .as_ref()
                .ok_or(Missing("pending work"))?;
            let subject = work
                .call_projection_subject(
                    &mut self.checker.typed.types,
                    &mut self.scratch.terms,
                    index,
                )
                .map_err(|failure| self.checker.error(site, failure.message()))?;
            let mut opaque = false;
            if let Some((subject, nesting)) = subject {
                match self.checker.typed.types.get(subject) {
                    Shape::Opaque(..) => {
                        self.prepare_opaque_contract(site, subject)?;
                        opaque = true;
                    }
                    Shape::Projection(member, ..) => {
                        use declarations::generics::rebase_callable_types;
                        if let Some([subject]) = rebase_callable_types(
                            &mut self.checker.typed.types,
                            &mut self.scratch.substitutions,
                            [subject],
                            nesting,
                        ) {
                            self.prepare_local_result_contract(site, subject, member)?;
                        }
                    }
                    _ => {}
                }
            }
            let work = self
                .scratch
                .local_projections
                .pending
                .as_ref()
                .ok_or(Missing("pending work"))?;
            let eager = opaque || work.is_iterator_result(self.checker.graph, index);
            let closures = &self.scratch.pending_closures;
            let proof = self
                .scratch
                .local_projections
                .pending
                .as_mut()
                .ok_or(Missing("pending work"))?
                .advance_call_result(
                    self.checker,
                    &mut self.scratch.terms,
                    &self.scratch.trait_work.assumptions,
                    &mut self.regions,
                    (index, eager, preview_selected),
                    &|id| closure::Pending::source_for(closures, id),
                )?;
            if let Some(proof) = proof {
                self.publish_projection(proof, &mut publication)?;
            }
        }
        Ok(())
    }

    pub(super) fn settle_projected_call(
        &mut self,
        call: Site,
        callee: Site,
        (receiver, callable): (Option<super::methods::SelectedReceiver>, Option<Term>),
        signature: Term,
    ) -> Result<()> {
        use super::methods::ReceiverInspection;

        let inferred_opaque =
            receiver.is_none() && self.prepare_family_call_subject(callee, callable)?;
        let inspect = self.checker.inspect_generics || inferred_opaque;
        if let Some(work) = &mut self.scratch.local_projections.pending
            && (inspect || self.checker.for_lowir && work.has_pending_families())
        {
            if inspect {
                work.finish_borrowed_family_call(self.checker, &mut self.regions, callee)?;
            }
            let assumptions = &self.scratch.trait_work.assumptions;
            work.advance_call_families(
                self.checker,
                &mut self.scratch.terms,
                assumptions,
                &mut self.regions,
                callee,
            )?;
            if call != callee {
                work.advance_call_families(
                    self.checker,
                    &mut self.scratch.terms,
                    assumptions,
                    &mut self.regions,
                    call,
                )?;
            }
        }

        if !inspect {
            return Ok(());
        }
        if let Some(receiver) = receiver.filter(|receiver| {
            receiver.inspection.borrowed_family()
                || matches!(receiver.inspection, ReceiverInspection::QuantifiedFamily(_))
        }) {
            if matches!(
                receiver.inspection,
                ReceiverInspection::CapturedFamily(_) | ReceiverInspection::QuantifiedFamily(_)
            ) {
                self.scratch
                    .borrowed_family_calls
                    .get_or_insert_with(Box::default)
                    .insert(
                        callee,
                        (
                            signature,
                            receiver.borrow_term.ok_or(Missing("borrowed type"))?,
                        ),
                    );
            } else {
                let base = self.scratch.terms.root(receiver.base);
                self.retain_receiver_shape(
                    base,
                    receiver.borrow.ok_or(Missing("borrow information"))?,
                );
            }
        }
        if self.checker.has_region_free_projected_method(callee) {
            self.prove_ready_dispatch(callee)?;
        }
        Ok(())
    }

    fn prepare_family_call_subject(
        &mut self,
        callee: Site,
        callable: Option<Term>,
    ) -> Result<bool> {
        if !self.checker.has_associated_families() {
            return Ok(false);
        }
        let Some((item, Some(Shape::Item(def, _, arguments, _)))) =
            callable.map(|item| self.shape(item))
        else {
            return Ok(false);
        };
        if self.checker.borrowed_family_result(def).is_none() {
            return Ok(false);
        }
        let types = &self.checker.typed.types;
        let Some(&Argument::Type(subject)) = self
            .scratch
            .terms
            .item_arguments(types, item, arguments)
            .first()
        else {
            return Ok(false);
        };
        let Some(subject) = self
            .scratch
            .terms
            .root(subject)
            .concrete()
            .filter(|&ty| matches!(types.get(ty), Shape::Opaque(..)))
        else {
            return Ok(false);
        };
        // A qualified call can infer Self from its operands. Its family
        // request can use the opaque type's published equality at this point.
        self.prepare_opaque_contract(callee, subject)?;
        Ok(true)
    }

    fn retain_ready_forwarded_invocation(&mut self, site: Site) -> Result<()> {
        if self
            .forwarded_family_invocation()
            .is_some_and(|call| !call.checked && call.invocation == site)
            && let Some(proof) = self
                .scratch
                .local_projections
                .pending
                .as_mut()
                .and_then(|work| work.take_ready_family_invocation(site))
        {
            self.publish_projection(proof, &mut ProjectionPublication::default())?;
        }
        Ok(())
    }

    fn publish_projection(
        &mut self,
        mut proof: ProjectionProof,
        publication: &mut ProjectionPublication,
    ) -> Result<()> {
        use crate::names::types::regions::scoped_proofs::Position;
        let forwarded = self.forwarded_family_invocation().filter(|call| {
            proof.application.subject == call.subject
                && proof.family_arguments == store::List::EMPTY
        });
        if let Some(call) = forwarded
            && call.checked
            && proof.site == call.source
            && proof.nesting == 1
        {
            // A used callable supplies this lifetime at invocation. There
            // is no independent outlives demand on the uncalled binder.
            proof.retain_requirements(|predicate| {
                !matches!(*predicate,
                Predicate::Type(ty, Region::Bound { depth: 0, index: 0 }) if ty == call.subject)
            });
        }
        proof.retain_requirements(|predicate| {
            !matches!(*predicate, Predicate::Region(a, b) if a == b || a == Region::Static)
        });
        let ProjectionProof {
            site,
            operand,
            nesting,
            application,
            family_arguments,
            family_requirements,
            mut equalities,
            mut requirements,
            ..
        } = proof;
        if !self.checker.inspect_traits {
            equalities.retain(|&(left, right)| left != right);
        }
        let typed = &mut self.checker.typed;
        let inputs = &mut publication.inputs;
        let bare_parameter = nesting == 0
            && application.arguments == store::List::EMPTY
            && family_arguments == store::List::EMPTY
            && matches!(typed.types.get(application.subject), Shape::Parameter(..));
        if !bare_parameter {
            inputs.push(application.subject);
            let arguments = typed.types.arguments.get(application.arguments);
            inputs.extend(
                arguments
                    .iter()
                    .chain(typed.types.arguments.get(family_arguments))
                    .filter_map(|arg| match arg {
                        Argument::Type(term) => term.concrete(),
                        Argument::Const(_) => None,
                    }),
            );
        }
        if nesting != 0 {
            let subst = &mut publication.substitute;
            subst.reset();
            publication.binders.clear();
            let mut quantified: Vec<_> = requirements
                .iter()
                .enumerate()
                .filter_map(|(index, predicate)| {
                    let Predicate::ForAll(id) = *predicate else {
                        return None;
                    };
                    Some((index, typed.quantified(id)))
                })
                .collect();
            let first = self.regions.next;
            let anchors = RefCell::new((
                &mut publication.binders,
                &mut self.regions,
                &mut typed.regions,
            ));
            let open = |region, inner| match region {
                Region::Bound { depth, index } if depth >= inner => {
                    if depth >= inner + nesting {
                        return Region::Bound {
                            depth: depth - nesting,
                            index,
                        };
                    }
                    let (map, unit, facts) = &mut *anchors.borrow_mut();
                    *map.entry((depth - inner, index))
                        .or_insert_with(|| unit.fresh(facts, site, RegionOrigin::ProjectionBinder))
                }
                _ => region,
            };
            for ty in inputs.iter_mut() {
                let written = *ty;
                *ty = subst.rewrite(&mut typed.types, written, 0, &open);
                if written != *ty && family_arguments == store::List::EMPTY {
                    // As in declaration checking, a freshly opened input
                    // such as View<&'v mut T> supplies T: 'v for this
                    // application. Its outer lifetime obligations remain
                    // requirements of the enclosing body.
                    let (_, unit, facts) = &mut *anchors.borrow_mut();
                    if unit.next != first {
                        facts.push(RegionFact::BoundInput {
                            body: unit.root,
                            source: site,
                            ty: *ty,
                            first,
                        });
                    }
                }
            }
            for predicate in &mut requirements {
                let mut ty = |ty| subst.rewrite(&mut typed.types, ty, 0, &open);
                *predicate = match *predicate {
                    Predicate::Region(a, b) => Predicate::Region(open(a, 0), open(b, 0)),
                    Predicate::Type(t, r) => Predicate::Type(ty(t), open(r, 0)),
                    Predicate::Capability(t, cap, cause) => {
                        Predicate::Capability(ty(t), cap, cause)
                    }
                    Predicate::WellFormed(t) => Predicate::WellFormed(ty(t)),
                    Predicate::ProjectionEq(left, right) => {
                        Predicate::ProjectionEq(ty(left), ty(right))
                    }
                    Predicate::Trait(goal) => {
                        Predicate::Trait(subst.application(&mut typed.types, goal, &open))
                    }
                    Predicate::ForAll(_) => *predicate,
                };
            }
            for (left, right) in &mut equalities {
                *left = open(*left, 0);
                *right = open(*right, 0);
            }
            for (_, clause) in &mut quantified {
                clause.predicate = crate::names::types::regions::quantified::rewrite(
                    &mut typed.types,
                    subst,
                    clause.predicate,
                    &|region, depth| open(region, depth + 1),
                );
            }
            for (index, clause) in quantified {
                requirements[index] = typed.intern_quantified(clause);
            }
        }
        let equality_source = if self.checker.for_lowir {
            operand.unwrap_or(site)
        } else {
            site
        };
        let invocation = forwarded.filter(|call| {
            !call.checked
                && site == call.invocation
                && nesting == 0
                && requirements.contains(&Predicate::Type(call.subject, call.lifetime))
        });
        let position = if let Some(call) = invocation {
            let start = Position::body(&self.checker.typed, self.regions.next.get())?;
            self.checker.typed.regions.push(RegionFact::equality(
                self.regions.root,
                site,
                call.lifetime,
                call.lifetime,
            ));
            Some(start)
        } else {
            None
        };
        for (left, right) in equalities {
            self.checker.typed.regions.push(RegionFact::equality(
                self.regions.root,
                equality_source,
                left,
                right,
            ));
        }
        let parent_source = if self.checker.for_lowir && !requirements.is_empty() {
            operand.unwrap_or_else(|| self.projection_parent_source(site, application.subject))
        } else {
            site
        };
        for (index, predicate) in requirements.into_iter().enumerate() {
            let source = if matches!(predicate, Predicate::Region(..) | Predicate::Type(..)) {
                parent_source
            } else {
                site
            };
            if family_requirements.contains(&u32::try_from(index)?)
                && let Some(fact) =
                    RegionFact::family_requirement(self.regions.root, site, predicate)
            {
                self.checker.typed.regions.push(fact);
                continue;
            }
            match predicate {
                Predicate::Trait(goal) => self.queue_trait(source, goal),
                Predicate::ProjectionEq(left, right) => {
                    self.queue_projection_equality(source, left, right);
                }
                Predicate::ForAll(id) => self.queue_quantified(source, id),
                _ => self.require_predicate(source, predicate),
            }
        }
        if let Some((start, call)) = position.zip(invocation) {
            self.retain_forwarding_proof(site, start, 0)?;
            self.retain_forwarded_invocation_use(site, call);
        }
        if bare_parameter {
            // A type parameter is well formed and contains no nested nominal applications.
            self.require_predicate(site, Predicate::WellFormed(application.subject));
            return Ok(());
        }
        publication.applications.start(inputs.iter().copied());
        for ty in inputs.drain(..) {
            if !self.checker.typed.types.well_formed(ty) {
                return Err(self
                    .checker
                    .error(site, "associated type input must be well-formed"));
            }
            if self.checker.typed.types.has_regions(ty)
                || self.checker.typed.types.has_parameters(ty)
            {
                self.require_predicate(site, Predicate::WellFormed(ty));
            }
        }
        while let Some((ty, _)) = publication.applications.next(&self.checker.typed.types) {
            self.require_nominal_capabilities(
                site,
                ty,
                generics::NominalRequirementContext::Annotation(Some(
                    CapabilityCause::NominalArgument,
                )),
            )?;
        }
        Ok(())
    }
}
