use crate::literal::StringKind;
use crate::names::types::FactResult;
use crate::names::types::store::length_words;
use crate::source::output_index;
use crate::syntax::PatternFlavor;
use crate::syntax::items::Shape as Form;

use super::super::declarations::generics::ConstArgument;
use super::super::declarations::traits::{Application, Goal, Outcome};
use super::super::patterns::{
    Binding, Capture, DeferredRange, Edges, Field, Kind, LimitValue, Member, PatternBindings,
    PatternId, Selected, ranks,
};
use super::super::regions::nominals::Nominal;
use super::super::store::{List, array_length};
use super::{
    Adjustment, Body, CallOperand, Checker, Children, Class, DefId, ExpansionError, HashMap,
    IntType, Literal, LocalInitializer, Missing, Namespace, Primitive, Region, RegionCoercion,
    RegionOrigin, Relation, Result, Shape, Site, Syntax, Term, TypeId, UNIT, UnaryOp, Value, store,
};
use crate::names::source_bindings::Role;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Value,
    Iteration,
    Assignee,
    Shared,
    Mutable,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum PatternBorrow {
    #[default]
    None,
    Shared,
    Mutable,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InputFormation {
    Immediate,
    EmptyClosureRepeat,
    DeferredReference,
    StoredTuple { deferred: bool },
    ProvedTuple,
    ScopedOpaque,
}

#[derive(Clone, Copy)]
pub(super) struct LocalStorageView {
    term: Term,
    operands: (usize, usize),
}

impl InputFormation {
    fn child(self) -> Self {
        match self {
            Self::StoredTuple { .. }
            | Self::ProvedTuple
            | Self::ScopedOpaque
            | Self::EmptyClosureRepeat => self,
            _ => Self::Immediate,
        }
    }
}

impl Mode {
    fn by_value(self) -> bool {
        matches!(self, Self::Value | Self::Iteration | Self::Assignee)
    }

    fn adjusted(self, mutable: bool) -> Self {
        if !mutable || self == Self::Shared {
            Self::Shared
        } else {
            Self::Mutable
        }
    }
}

#[derive(Default)]
pub(super) struct Selection {
    nodes: Vec<(PatternId, Selected<Term>)>,
    bindings: HashMap<(crate::names::NameId, u32), DefId>,
    fields: Vec<(Site, Term, Field)>,
    alternatives: Vec<Site>,
    ranges: Vec<PendingRange>,
    borrow: PatternBorrow,
    through_reference: bool,
    infer_array: bool,
    pub(super) track_borrow_origins: bool,
    borrow_origins: Option<Box<PatternOrigins>>,
}

#[derive(Default)]
struct PatternOrigins {
    current: Option<Region>,
    subject: Option<Site>,
    edges: Vec<(Site, Region, Region)>,
    places: Vec<(Site, Region, Site)>,
}

impl Selection {
    pub(super) fn borrow_origins(&self) -> &[(Site, Region, Region)] {
        self.borrow_origins
            .as_deref()
            .map_or(&[], |origins| origins.edges.as_slice())
    }

    pub(super) fn borrow_places(&self) -> &[(Site, Region, Site)] {
        self.borrow_origins
            .as_deref()
            .map_or(&[], |origins| origins.places.as_slice())
    }
}

#[derive(Clone, Copy)]
enum Endpoint {
    Literal {
        literal: Site,
        source: Site,
        id: u32,
        negative: bool,
    },
    Constant(Site, DefId),
    Immediate(Site, u32),
}

impl Endpoint {
    fn source(self) -> Site {
        match self {
            Self::Literal { source, .. }
            | Self::Constant(source, _)
            | Self::Immediate(source, _) => source,
        }
    }
}

#[derive(Clone, Copy)]
struct PendingRange {
    source: Site,
    range: u32,
    input: Term,
    lower: Option<Endpoint>,
    upper: Option<Endpoint>,
    inclusive: bool,
    single: bool,
}

fn selection_index(nodes: &[(PatternId, Selected<Term>)], id: PatternId) -> FactResult<usize> {
    if let Some((first, _)) = nodes.first()
        && let Some(offset) = id.index().checked_sub(first.index())
        && nodes
            .get(offset)
            .is_some_and(|&(selected, _)| selected == id)
    {
        return Ok(offset);
    }
    nodes
        .binary_search_by_key(&id.index(), |&(id, _)| id.index())
        .map_err(|_| Missing("selected pattern"))
}

impl Checker<'_> {
    pub(in crate::names::types) fn direct_pattern(&self, mut site: Site) -> bool {
        loop {
            let Some(active) = self.graph.unwrapped(site) else {
                return false;
            };
            site = active;
            match self.syntax(site) {
                Syntax::Group(inner) | Syntax::Expansion(_, Some(inner)) => {
                    site = site.child(inner);
                }
                Syntax::Wildcard => return true,
                Syntax::Name
                | Syntax::Receiver(..)
                | Syntax::Binding {
                    by_ref: false,
                    subpattern: None,
                    ..
                } => {
                    return self.bindings.contains_key(&site);
                }
                _ => return false,
            }
        }
    }

    /// Whether a pattern binds by `ref mut` anywhere, as rustc's
    /// `contains_explicit_ref_binding` reports a mutable binding.
    pub(in crate::names::types) fn binds_by_mutable_reference(&self, pattern: Site) -> bool {
        let mut work = vec![pattern];
        while let Some(site) = work.pop() {
            let Some(site) = self.graph.unwrapped(site) else {
                continue;
            };
            match self.syntax(site) {
                Syntax::Binding {
                    by_ref: true,
                    mutable: true,
                    ..
                } => return true,
                Syntax::Binding {
                    subpattern: Some(inner),
                    ..
                }
                | Syntax::Group(inner)
                | Syntax::Expansion(_, Some(inner))
                | Syntax::PatternField(_, inner)
                | Syntax::ReferencePattern(_, inner) => work.push(site.child(inner)),
                Syntax::Pattern(_, _, nodes) | Syntax::StructPattern(_, nodes, _) => {
                    work.extend(self.children(site, nodes));
                }
                _ => {}
            }
        }
        false
    }
}

impl<'g> Body<'_, 'g> {
    pub(super) fn finish_local_input_borrows(&mut self) -> Result<()> {
        for index in self.scratch.local_input_borrows.drain(..) {
            let (site, actual, expected, _) = self.scratch.region_coercions[index as usize];
            for term in [expected, actual] {
                self.scratch
                    .terms
                    .finish_known(&mut self.checker.typed.types, term)
                    .map_err(|failure| self.checker.error(site, failure.message()))?;
            }
        }
        Ok(())
    }

    pub(super) fn direct_pattern(&self, site: Site) -> bool {
        self.checker.direct_pattern(self.transparent(site))
    }

    pub(super) fn infer_local_input(
        &mut self,
        source: Site,
        target: Term,
        actual: Value,
        expected: Term,
        planned_borrow: bool,
    ) -> Result<Value> {
        self.unify(target, expected, source)?;
        self.record_local_input(source, actual.term, expected, planned_borrow)?;
        Ok(actual)
    }

    pub(super) fn record_local_input(
        &mut self,
        source: Site,
        actual: Term,
        expected: Term,
        planned_borrow: bool,
    ) -> FactResult<()> {
        if planned_borrow
            || self.checker.listing.semantics
                && actual.concrete().is_none()
                && matches!(self.shape(actual).1, Some(Shape::Reference(true, ..)))
        {
            self.scratch
                .local_input_borrows
                .push(output_index(self.scratch.region_coercions.len())?);
        }
        self.scratch
            .region_coercions
            .push((source, actual, expected, RegionCoercion::LocalInput));
        self.adjusted(source, Adjustment::Equality, expected);
        Ok(())
    }

    pub(super) fn check_initializer(
        &mut self,
        value: Site,
        pattern: Site,
        ty: Term,
        (inferred, annotation_root): (bool, Option<usize>),
        (selected, wildcard, reachable): (bool, bool, bool),
    ) -> Result<Value> {
        let source = (inferred
            && !selected
            && !wildcard
            && self.checker.for_lowir
            && self.checker.graph.has_source_memory())
        .then(|| self.reborrow_source(value))
        .filter(|&source| matches!(self.checker.syntax(source), Syntax::Call(..)));
        let context = (selected, wildcard, reachable);
        let annotation = (inferred, annotation_root);
        let Some(source) = source else {
            let demand = self.begin_binding_demand(value, |body| {
                body.checker.binds_by_mutable_reference(pattern)
            });
            let result = self.infer_initializer(value, pattern, ty, annotation, context)?;
            if let Some(scope) = demand {
                self.finish_place_demand(scope, true)?;
            }
            return Ok(result);
        };
        let parent = self
            .local_initializer
            .replace(LocalInitializer { source, read: None });
        let result = self.infer_initializer(value, pattern, ty, annotation, context);
        let local = std::mem::replace(&mut self.local_initializer, parent);
        let value = result?;
        if let Some(read) = local.and_then(|local| local.read) {
            self.complete_memory_read_storage(value.term, ty)?;
            self.publish_memory_callable(source, read)?;
        }
        Ok(value)
    }

    fn infer_initializer(
        &mut self,
        value: Site,
        pattern: Site,
        ty: Term,
        (inferred, annotation_root): (bool, Option<usize>),
        (selected, wildcard, reachable): (bool, bool, bool),
    ) -> Result<Value> {
        if !self.checker.requests.bodies {
            return self.expect(value, ty, value, reachable);
        }
        let planned_borrow = self
            .checker
            .body_regions
            .borrowed_locals
            .as_ref()
            .filter(|_| inferred)
            .filter(|locals| {
                self.checker
                    .bindings
                    .get(&self.transparent(pattern))
                    .is_some_and(|def| locals.contains(def))
            })
            .map(|_| self.transparent(value))
            .filter(|&site| matches!(self.checker.syntax(site), Syntax::Unary(UnaryOp::Borrow, _)));
        let previous = self.call_operand;
        if let Some(site) = planned_borrow {
            self.call_operand = Some(CallOperand::DeferredBorrow(site));
        }
        let first_coercion = self.scratch.region_coercions.len();
        let actual = self.expression_in_context(value, Some(ty), reachable, wildcard || selected);
        if planned_borrow.is_some() {
            self.call_operand = previous;
        }
        let actual = actual?;
        if selected {
            self.settle_pattern_input(actual.term)?;
        }
        if wildcard
            && inferred
            && let Some(target) = self.fresh_opaque_drop_input(value, actual.term)?
        {
            return self.infer_local_input(value, ty, actual, target, false);
        }
        if let Some(result) = self.prepare_local_initializer(
            value,
            ty,
            actual,
            annotation_root,
            inferred && !selected,
            first_coercion,
        )? {
            return Ok(result);
        }
        if self.checker.inspect_generics
            && inferred
            && !selected
            && matches!(self.shape(actual.term).1, Some(Shape::Tuple(_)))
            && !matches!(
                self.checker.syntax(self.transparent(value)),
                Syntax::Tuple(_)
            )
        {
            let fresh = self.stored_tuple_input(value, actual.term)?;
            if fresh != actual.term {
                return self.infer_local_input(value, ty, actual, fresh, false);
            }
        }
        if self.checker.inspect_generics
            && inferred
            && !wildcard
            && !selected
            && let Some(fresh) = self.fresh_projected_callable_local(value, actual.term)
        {
            self.coerce(actual.term, fresh, value, value)?;
            self.unify(fresh, ty, value)?;
            return Ok(actual);
        }
        if self.checker.flow.loans
            && inferred
            && !selected
            && let (open, Some(Shape::Array(_, [0, 0]))) = self.shape(actual.term)
            && open.concrete().is_none()
            && matches!(
                self.checker.syntax(self.transparent(value)),
                Syntax::Repeat(..)
            )
        {
            // Compare the open storage shape while keeping the repeat's
            // independently inferred element region as the local's type.
            let storage = self.pattern_input(value, open, 0, false)?;
            self.relate(open, storage, Relation::Coerce, value)?;
        }
        if inferred
            && (selected
                || self.checker.flow.patterns
                || self.inherited_header_initializer(value)
                || self.checker.flow.loans
                    && match self.shape(actual.term).1 {
                        Some(Shape::Tuple(_)) => true,
                        // An array local initialized from a place, call, or
                        // control-flow result owns fresh element lifetimes so
                        // later writes do not pin the source's regions (array
                        // and repeat literals already form fresh storage).
                        Some(Shape::Array(..) | Shape::DependentArray(..)) => !matches!(
                            self.checker.syntax(self.transparent(value)),
                            Syntax::Array(..) | Syntax::Repeat(..)
                        ),
                        _ => false,
                    })
        {
            // A literal pattern establishes its own type before
            // finalizing the inferred reference to its input.
            let literal = selected
                && matches!(
                    self.checker.syntax(self.transparent(pattern)),
                    Syntax::Literal(_)
                );
            let fresh = self.pattern_input(value, actual.term, 0, literal)?;
            if fresh != actual.term {
                return self.infer_local_input(value, ty, actual, fresh, false);
            }
        }
        if self.checker.flow.regions
            && inferred
            && !wildcard
            && let Some(fresh) = self.fresh_nominal_local(value, actual.term)?
        {
            return self.infer_local_input(value, ty, actual, fresh, false);
        }
        if inferred
            && (!wildcard || self.checker.flow.regions)
            && let (_, Some(Shape::Reference(mutable, _, referent))) = self.shape(actual.term)
        {
            let expected =
                self.local_reference_input(value, mutable, referent, planned_borrow.is_some())?;
            return self.infer_local_input(value, ty, actual, expected, planned_borrow.is_some());
        }
        // A written mutable reference type requests a reborrow even
        // when the initializer has exactly that lifetime already.
        if !inferred && matches!(self.shape(ty).1, Some(Shape::Reference(true, ..))) {
            self.coerce_to(
                actual.term,
                ty,
                value,
                value,
                (None, None),
                super::ReborrowTarget::AnnotatedLocal,
            )?;
        } else {
            self.coerce(actual.term, ty, value, value)?;
        }
        Ok(actual)
    }

    fn complete_memory_read_storage(&mut self, result: Term, destination: Term) -> Result<()> {
        for term in [result, destination] {
            if let (term, Some(Shape::Aggregate(_, _, regions, store::List::EMPTY))) =
                self.shape(term)
                && regions != store::List::EMPTY
                && let Some(ty) = term.concrete()
            {
                self.checker.prepare_memory_record_fields(ty)?;
            }
        }
        Ok(())
    }

    pub(super) fn prepare_local_initializer(
        &mut self,
        site: Site,
        target: Term,
        actual: Value,
        annotation_root: Option<usize>,
        inferred: bool,
        first_coercion: usize,
    ) -> Result<Option<Value>> {
        if let Some(index) = annotation_root {
            self.prepare_constructor_annotation(index, site, target)?;
        }
        if self.checker.inspect_traits
            && self
                .scratch
                .local_projections
                .pending
                .as_mut()
                .is_some_and(|work| work.take_captured_initializer(site))
            && let Some(source) = self.fresh_tuple_storage(site, actual.term)?
        {
            // A projected callable input and a stored field can constrain
            // the same alias argument. Infer the tuple's shape with a
            // region slot for each occurrence. The ordinary coercion of
            // the original operands retains the lifetime constraints.
            self.relate(source, target, Relation::Coerce, site)?;
        }
        if inferred && self.checker.inspect_generics {
            self.infer_opaque_local_input(site, target, actual, first_coercion)
        } else {
            Ok(None)
        }
    }

    pub(super) fn infer_opaque_local_input(
        &mut self,
        site: Site,
        target: Term,
        actual: Value,
        first_coercion: usize,
    ) -> Result<Option<Value>> {
        let (term, Some(Shape::Opaque(id, flags, regions, arguments))) = self.shape(actual.term)
        else {
            return Ok(None);
        };
        let pending_receiver = regions != List::EMPTY && self.has_pending_opaque_receiver(id);
        let scoped = self.scoped_opaque_destination(site);
        let defer = scoped.is_some()
            || !pending_receiver && self.defers_opaque_local_view(regions, arguments);
        let Some(fresh) =
            self.fresh_opaque_local(site, term, (id, flags, regions, arguments), defer)?
        else {
            return Ok(None);
        };
        // The new local has its own capture slots. A consumer can demand
        // its opaque view before completing the producer's adjustments.
        let staged =
            arguments != store::List::EMPTY && self.retain_opaque_capture_destination(site, fresh);
        let end = self.scratch.region_coercions.len();
        if let Some(source) = scoped {
            self.retain_scoped_opaque_destination(source, fresh)?;
        } else if defer {
            self.remember_local_storage_view(fresh, (first_coercion, end));
        } else if regions != List::EMPTY && !pending_receiver && !staged {
            self.finish_opaque_local_operands(first_coercion..end)?;
        }
        self.infer_local_input(site, target, actual, fresh, false)
            .map(Some)
    }

    fn defers_opaque_local_view(&self, regions: List, arguments: List) -> bool {
        self.checker.inspect_generics
            && !self.const_query
            && regions != List::EMPTY
            && arguments == List::EMPTY
    }

    pub(super) fn remember_local_storage_view(&mut self, term: Term, (first, end): (usize, usize)) {
        self.scratch
            .local_storage_views
            .ensure()
            .push(LocalStorageView {
                term,
                operands: (first, end),
            });
    }

    pub(super) fn finish_local_storage_views(&mut self) -> Result<()> {
        let count = self.scratch.local_storage_views.as_slice().len();
        for index in 0..count {
            let LocalStorageView {
                term,
                operands: (first, end),
            } = self
                .scratch
                .local_storage_views
                .get()
                .ok_or(Missing("local storage views"))?[index];
            self.scratch
                .terms
                .finish_known(&mut self.checker.typed.types, term)
                .map_err(|failure| self.checker.error(self.regions.root, failure.message()))?;
            self.finish_opaque_local_operands(first..end)?;
        }
        if let Some(views) = self.scratch.local_storage_views.get_mut() {
            views.clear();
        }
        Ok(())
    }

    fn finish_opaque_local_operands(&mut self, operands: std::ops::Range<usize>) -> Result<()> {
        for index in operands {
            let (source, operand, _, kind) = self.scratch.region_coercions[index];
            if matches!(kind, RegionCoercion::Reborrow | RegionCoercion::SameShape) {
                self.scratch
                    .terms
                    .finish_known(&mut self.checker.typed.types, operand)
                    .map_err(|failure| self.checker.error(source, failure.message()))?;
            }
        }
        Ok(())
    }

    // A new local owns region variables for the structural type it receives.
    // Nominal types and function pointers keep their own type/binder identity.
    pub(super) fn pattern_input(
        &mut self,
        site: Site,
        term: Term,
        depth: usize,
        defer_reference: bool,
    ) -> Result<Term> {
        let scoped = self.scoped_opaque_destination(site);
        let formation = if scoped.is_some() {
            InputFormation::ScopedOpaque
        } else if defer_reference {
            InputFormation::DeferredReference
        } else {
            InputFormation::Immediate
        };
        let mut opaque = false;
        let input = self.form_local_input(site, term, depth, formation, false, &mut opaque)?;
        if let Some(source) = scoped {
            self.retain_scoped_opaque_destination(source, input)?;
        } else if opaque {
            self.remember_local_storage_view(input, (0, 0));
        }
        Ok(input)
    }

    pub(super) fn stored_tuple_input(&mut self, site: Site, term: Term) -> Result<Term> {
        let captured = self.captured_result_callee(site);
        let capability = self.callable_capability_scope(site);
        let scope = self
            .projected_quantifier_callee(site)
            .or_else(|| capability.and_then(|(callee, completed)| (!completed).then_some(callee)));
        let scoped = self.scoped_opaque_destination(site);
        let formation = if scoped.is_some() {
            InputFormation::ScopedOpaque
        } else if scope.is_none() && capability.is_some_and(|(_, completed)| completed) {
            InputFormation::ProvedTuple
        } else {
            InputFormation::StoredTuple {
                deferred: scope.is_some() || captured.is_some(),
            }
        };
        let mut opaque = false;
        let input = self.form_local_input(site, term, 0, formation, false, &mut opaque)?;
        if let Some(callee) = captured {
            // The local owns its result lifetimes. Complete the captured
            // parent's obligation before interning the initialized tuple.
            self.prove_captured_result_parent(callee)?;
            return Ok(self.finish_term(input)?.into());
        }
        if let Some(source) = scoped {
            self.retain_scoped_opaque_destination(source, input)?;
        } else if opaque && scope.is_none() {
            self.remember_local_storage_view(input, (0, 0));
        }
        if let Some(callee) = scope.filter(|_| input != term) {
            self.scratch
                .tuple_call_inputs
                .get_or_insert_with(Box::default)
                .insert(callee, input);
        }
        Ok(input)
    }

    pub(super) fn empty_repeat_input(&mut self, site: Site, term: Term) -> Result<Term> {
        if self.closure_lexical.is_none() {
            return self.pattern_input(site, term, 0, false);
        }
        self.form_local_input(
            site,
            term,
            0,
            InputFormation::EmptyClosureRepeat,
            false,
            &mut false,
        )
    }

    fn form_local_input(
        &mut self,
        site: Site,
        term: Term,
        depth: usize,
        formation: InputFormation,
        tuple_field: bool,
        deferred_opaque: &mut bool,
    ) -> Result<Term> {
        if depth >= 256 {
            return Err(self
                .checker
                .error(site, "pattern input type nesting limit exceeded"));
        }
        let (owner, shape) = self.shape(term);
        // These initializer inputs were solved when their callable bound
        // was checked. Form concrete storage children in component order.
        let term = if formation == InputFormation::ProvedTuple {
            owner
        } else {
            term
        };
        if matches!(
            formation,
            InputFormation::StoredTuple { .. } | InputFormation::ProvedTuple
        ) && owner
            .concrete()
            .is_some_and(|ty| !self.checker.typed.types.has_regions(ty))
        {
            return Ok(term);
        }
        let fresh = match shape {
            // A record moved out of a tuple can shorten covariant
            // lifetimes just like a record bound directly. Preserve the
            // original constraints when no lifetime can be shortened.
            Some(Shape::Aggregate(def, _, regions, _))
                if tuple_field
                    && self.checker.flow.regions
                    && regions != List::EMPTY
                    && self
                        .checker
                        .typed
                        .contracts
                        .nominals
                        .get(&def)
                        .is_some_and(Nominal::has_covariant_lifetime) =>
            {
                return Ok(self.fresh_nominal_local(site, owner)?.unwrap_or(term));
            }
            Some(Shape::Opaque(id, flags, regions, arguments)) if self.checker.flow.regions => {
                let defer = formation == InputFormation::ScopedOpaque
                    || self.defers_opaque_local_view(regions, arguments);
                let fresh = self
                    .fresh_opaque_local(site, owner, (id, flags, regions, arguments), defer)?
                    .unwrap_or(term);
                *deferred_opaque |= defer;
                return Ok(fresh);
            }
            Some(Shape::Reference(mutable, _, referent)) => {
                let origin = if formation == InputFormation::EmptyClosureRepeat {
                    // An empty result has a type but carries no operand loan.
                    RegionOrigin::ClosureResult
                } else {
                    RegionOrigin::LocalInput
                };
                let region = self.region_var(site, origin);
                let referent = self.form_local_input(
                    site,
                    referent,
                    depth + 1,
                    formation.child(),
                    false,
                    deferred_opaque,
                )?;
                Shape::Reference(mutable, region, referent)
            }
            Some(Shape::Tuple(list)) => {
                let len = self
                    .scratch
                    .terms
                    .list_len(&self.checker.typed.types, owner, list);
                let start = self.scratch.local_input_children.len();
                for index in 0..len {
                    let child = self.scratch.terms.list_child(
                        &self.checker.typed.types,
                        owner,
                        list,
                        index,
                    );
                    let fresh = self.form_local_input(
                        site,
                        child,
                        depth + 1,
                        formation.child(),
                        true,
                        deferred_opaque,
                    )?;
                    if self.scratch.local_input_children.len() == start && fresh != child {
                        for previous in 0..index {
                            self.scratch
                                .local_input_children
                                .push(self.scratch.terms.list_child(
                                    &self.checker.typed.types,
                                    owner,
                                    list,
                                    previous,
                                ));
                        }
                    }
                    if self.scratch.local_input_children.len() != start || fresh != child {
                        self.scratch.local_input_children.push(fresh);
                    }
                }
                let children = &self.scratch.local_input_children[start..];
                let result = if children.is_empty() {
                    term
                } else if matches!(
                    formation,
                    InputFormation::StoredTuple { deferred: true } | InputFormation::ScopedOpaque
                ) {
                    self.scratch
                        .terms
                        .defer_structure(Shape::Tuple(list), children)
                } else {
                    self.scratch.terms.structure(
                        &mut self.checker.typed.types,
                        Shape::Tuple(list),
                        children,
                    )
                };
                self.scratch.local_input_children.truncate(start);
                return Ok(result);
            }
            Some(shape @ (Shape::Array(child, _) | Shape::DependentArray(child, _))) => {
                let element_nominal = !self.checker.flow.patterns
                    && !matches!(
                        self.checker.syntax(self.transparent(site)),
                        Syntax::Array(..) | Syntax::Repeat(..)
                    );
                let fresh = self.form_local_input(
                    site,
                    child,
                    depth + 1,
                    formation.child(),
                    element_nominal,
                    deferred_opaque,
                )?;
                if fresh == child {
                    return Ok(term);
                }
                match shape {
                    Shape::Array(_, length) => Shape::Array(fresh, length),
                    Shape::DependentArray(_, parameter) => Shape::DependentArray(fresh, parameter),
                    _ => return Ok(term),
                }
            }
            _ => return Ok(term),
        };
        if matches!(
            formation,
            InputFormation::StoredTuple { deferred: true } | InputFormation::ScopedOpaque
        ) || formation == InputFormation::DeferredReference
            && matches!(fresh, Shape::Reference(..))
        {
            return Ok(self.scratch.terms.defer_structure(fresh, &[]));
        }
        Ok(self
            .scratch
            .terms
            .structure(&mut self.checker.typed.types, fresh, &[]))
    }

    pub(super) fn select_local_binding(
        &mut self,
        site: Site,
        input: Term,
        invalid: bool,
        subject: Option<Site>,
    ) -> Result<PatternId> {
        // A fixed local pattern supplies an array length even when a later
        // assignment supplies its element type. A parameter or a match must
        // already distinguish a slice from an array.
        self.scratch.selection.infer_array = true;
        let pattern = self.select_binding(site, input, invalid, subject);
        self.scratch.selection.infer_array = false;
        pattern
    }

    pub(super) fn select_binding(
        &mut self,
        site: Site,
        input: Term,
        invalid: bool,
        subject: Option<Site>,
    ) -> Result<PatternId> {
        let pattern = self.select_pattern(site, input, subject);
        Ok(self.record_binding(site, pattern?, invalid))
    }

    pub(super) fn select_iteration_binding(
        &mut self,
        site: Site,
        input: Term,
    ) -> Result<PatternId> {
        let pattern = self.select_with_mode(site, input, Mode::Iteration)?;
        Ok(self.record_binding(site, pattern, false))
    }

    fn record_binding(&mut self, site: Site, pattern: PatternId, invalid: bool) -> PatternId {
        self.checker.typed.patterns.bindings.push(Binding {
            source: site,
            pattern,
            module: self.module,
            invalid,
        });
        pattern
    }

    pub(super) fn scrutinee_type(&mut self, site: Site, value: Value) -> Result<Term> {
        if value.diverges && self.is_never(value.term) {
            let input = self.scratch.terms.variable(Class::Any);
            self.coerce(value.term, input, site, site)?;
            return Ok(input);
        }
        self.settle_pattern_input(value.term)?;
        Ok(value.term)
    }

    pub(super) fn select_pattern(
        &mut self,
        site: Site,
        input: Term,
        subject: Option<Site>,
    ) -> Result<PatternId> {
        let (pattern, borrow) = self.select_subject_pattern(site, input, subject)?;
        if let Some(subject) = subject {
            self.record_pattern_promotion(subject, borrow)?;
        }
        Ok(pattern)
    }

    pub(super) fn select_subject_pattern(
        &mut self,
        site: Site,
        input: Term,
        subject: Option<Site>,
    ) -> Result<(PatternId, PatternBorrow)> {
        let mode = if self
            .checker
            .graph
            .expansion
            .as_ref()
            .and_then(|expansion| expansion.assignment_patterns.as_ref())
            .is_some_and(|patterns| patterns.contains(&site))
        {
            Mode::Assignee
        } else {
            Mode::Value
        };
        let previous_subject = if self.scratch.selection.track_borrow_origins
            && let Some(subject) = subject
        {
            Some(
                self.scratch
                    .selection
                    .borrow_origins
                    .get_or_insert_with(Box::default)
                    .subject
                    .replace(subject),
            )
        } else {
            None
        };
        let pattern = self.select_with_mode(site, input, mode);
        if let Some(previous) = previous_subject
            && let Some(origins) = &mut self.scratch.selection.borrow_origins
        {
            origins.subject = previous;
        }
        let pattern = pattern?;
        if let Some(subject) = subject {
            self.select_capture_pattern(subject, pattern)?;
        }
        Ok((pattern, self.scratch.selection.borrow))
    }

    fn select_with_mode(&mut self, site: Site, input: Term, mode: Mode) -> Result<PatternId> {
        self.scratch.selection.bindings.clear();
        self.scratch.selection.borrow = PatternBorrow::None;
        let pattern = self.reserve_pattern(site, input);
        self.checker.typed.patterns.roots.push((site, pattern));
        self.fill_pattern(pattern, site, input, mode)?;
        Ok(pattern)
    }

    pub(super) fn settle_pattern_input(&mut self, input: Term) -> Result<()> {
        if !self.checker.for_lowir || !self.checker.has_trait_predicates() {
            return Ok(());
        }
        let (input, shape) = self.shape(input);
        let open_fields = input.concrete().is_none()
            && matches!(shape, Some(Shape::Aggregate(..) | Shape::Tuple(_)))
            && self.checker.graph.has_source_sysroot()
            && self
                .scratch
                .terms
                .finish_known(&mut self.checker.typed.types, input)
                .map_err(|failure| self.checker.error(self.regions.root, failure.message()))?
                .is_none();
        if shape.is_none() || open_fields {
            // A known constructor can still carry a hole determined by
            // an earlier call. Let ready proofs relate those fields before
            // binding them, without defaulting an open inference variable.
            self.advance_callable_traits()?;
        }
        Ok(())
    }

    pub(super) fn record_pattern_promotion(
        &mut self,
        subject: Site,
        borrow: PatternBorrow,
    ) -> FactResult<()> {
        // All arms borrow the same scrutinee storage. Any mutable binding
        // requires writable storage and rules out a readonly promotion.
        if !self.checker.flow.regions || borrow != PatternBorrow::Shared {
            return Ok(());
        }
        let typed = &mut self.checker.typed;
        let candidate = (output_index(typed.body_facts.len())?, subject);
        if typed.contracts.promotion_inputs.last() != Some(&candidate) {
            typed.contracts.promotion_inputs.push(candidate);
        }
        Ok(())
    }

    pub(super) fn pattern_end(&self) -> PatternId {
        PatternId::new(self.checker.typed.patterns.nodes.len())
    }

    pub(super) fn selected_term_pattern(&self, id: PatternId) -> FactResult<Selected<Term>> {
        let nodes = &self.scratch.selection.nodes;
        Ok(nodes[selection_index(nodes, id)?].1)
    }

    pub(super) fn mark_guard_bindings(&mut self, start: PatternId, end: PatternId) -> usize {
        let mark = self.scratch.guard_binding_stack.len();
        let nodes = &self.scratch.selection.nodes;
        let first = nodes.partition_point(|&(id, _)| id.index() < start.index());
        let last = nodes.partition_point(|&(id, _)| id.index() < end.index());
        for (_, node) in &nodes[first..last] {
            if let Kind::Bind { def, .. } = node.kind
                && self.scratch.guard_bindings.insert(def)
            {
                self.scratch.guard_binding_stack.push(def);
            }
        }
        mark
    }

    fn reserve_pattern(&mut self, source: Site, input: Term) -> PatternId {
        let patterns = &mut self.scratch.selection.nodes;
        let id = self.checker.typed.patterns.reserve(source, UNIT);
        patterns.push((
            id,
            Selected {
                source,
                input,
                kind: Kind::Wildcard,
                unconditional: false,
                specializes: false,
                bindings: PatternBindings::default(),
            },
        ));
        id
    }

    fn fill_pattern(&mut self, id: PatternId, site: Site, input: Term, mode: Mode) -> Result<()> {
        let site = self.transparent(site);
        let constant = self.pattern_constant(site, input)?;
        self.fill_resolved_pattern(id, site, input, mode, constant, None)
    }

    fn with_pattern_origin(
        &mut self,
        origin: Region,
        fill: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        let through_reference =
            std::mem::replace(&mut self.scratch.selection.through_reference, true);
        if !self.scratch.selection.track_borrow_origins {
            let result = fill(self);
            self.scratch.selection.through_reference = through_reference;
            return result;
        }
        let origins = self
            .scratch
            .selection
            .borrow_origins
            .get_or_insert_with(Box::default);
        let previous = origins.current.replace(origin);
        let result = fill(self);
        self.scratch.selection.through_reference = through_reference;
        self.scratch
            .selection
            .borrow_origins
            .as_mut()
            .ok_or(Missing("borrow origins"))?
            .current = previous;
        result
    }

    fn fill_resolved_pattern(
        &mut self,
        id: PatternId,
        site: Site,
        input: Term,
        mode: Mode,
        named_constant: Option<(DefId, TypeId)>,
        mut qualifier: Option<Term>,
    ) -> Result<()> {
        let syntax = self.checker.syntax(site);
        // A unit variant can match through references. Keep the
        // written type across adjustments so we open it only once.
        // Named constants retain their own adjustment rules.
        if let Syntax::Qualified(subject, None, _) = syntax
            && named_constant.is_none()
            && qualifier.is_none()
        {
            qualifier = Some(self.written_qualifier(site, site.child(subject))?);
        }
        let reference = self.checker.references.get(&site).copied();
        let text = if let Syntax::Literal(id) = syntax {
            self.checker.literal(site, id, |literal| match literal {
                Literal::String(kind, bytes) => Some((id, *kind, bytes.len())),
                _ => None,
            })
        } else {
            None
        };
        let mut non_reference = matches!(
            syntax,
            Syntax::Pattern(
                PatternFlavor::Tuple | PatternFlavor::Slice | PatternFlavor::Variant,
                ..
            ) | Syntax::StructPattern(..)
                | Syntax::Literal(_)
                | Syntax::PatternRange(..)
                | Syntax::Unary(UnaryOp::Negate, _)
        ) || reference.is_some()
            || qualifier.is_some_and(|ty| matches!(self.shape(ty).1, Some(Shape::Aggregate(..))))
            || matches!(syntax, Syntax::Path(..))
                && self.checker.associated_values.contains_key(&site);
        // A projection is matched against the scrutinee before normalization.
        // Its scalar result cannot retroactively enable an implicit dereference.
        if let Some((def, ty)) = named_constant
            && (matches!(self.checker.typed.types.get(ty), Shape::Reference(..))
                || self.checker.typed.definitions[def.index()].is_some_and(|declared| {
                    matches!(
                        self.checker.typed.types.get(declared),
                        Shape::Projection(..)
                    )
                }))
        {
            non_reference = false;
        }
        let (mut input, mut shape) = self.shape(input);
        if shape.is_none() && matches!(syntax, Syntax::Pattern(PatternFlavor::Slice, ..)) {
            // A slice pattern structurally resolves its input first. A
            // pending obligation, such as the bound selected for a method
            // call, can still determine an array, slice or reference.
            self.advance_callable_traits()?;
            (input, shape) = self.shape(input);
        }
        let kind = if let Some((literal, kind, len)) = text {
            self.text_pattern(id, site, input, literal, kind, len)?
        } else if non_reference
            && mode != Mode::Assignee
            && let Some(Shape::Reference(mutable, origin, referent)) = shape
        {
            let child = self.reserve_pattern(site, referent);
            self.with_pattern_origin(origin, |body| {
                body.fill_resolved_pattern(
                    child,
                    site,
                    referent,
                    mode.adjusted(mutable),
                    named_constant,
                    qualifier,
                )
            })?;
            Kind::Deref {
                mutable,
                implicit: true,
                structural: false,
                pattern: child,
            }
        } else {
            match syntax {
                Syntax::Path(..) | Syntax::Qualified(..)
                    if let Some((ty, bits)) =
                        self.primitive_pattern_constant(site, qualifier)? =>
                {
                    self.unify(input, ty.into(), site)?;
                    let endpoint = self.immediate_endpoint(site, ty, bits)?;
                    self.save_pattern_range(site, input, Some(endpoint), None, (true, true))?
                }
                _ if let Some((def, ty)) = named_constant => {
                    if matches!(self.checker.typed.types.get(ty), Shape::Primitive(..)) {
                        self.unify(input, ty.into(), site)?;
                        self.save_pattern_range(
                            site,
                            input,
                            Some(Endpoint::Constant(site, def)),
                            None,
                            (true, true),
                        )?
                    } else {
                        let expected = if self.checker.flow.regions
                            && self.shape(input).1.is_none()
                            && self.checker.typed.types.has_regions(ty)
                        {
                            // A constant pattern with `'static` borrows (such
                            // as `const KEY: &str`) fixes the scrutinee's
                            // shape, not its lifetime.
                            self.fresh_operand_regions(site, ty)?
                        } else {
                            ty
                        };
                        self.relate(input, expected.into(), Relation::Coerce, site)?;
                        self.checker.typed.patterns.pending_products.push((id, def));
                        Kind::Wildcard
                    }
                }
                Syntax::Wildcard | Syntax::RestPattern => Kind::Wildcard,
                Syntax::Literal(_)
                | Syntax::Unary(UnaryOp::Negate, _)
                | Syntax::PatternRange(..) => self.scalar_pattern(site, input)?,

                Syntax::Binding {
                    mutable,
                    by_ref,
                    name,
                    subpattern,
                } if reference.is_none() => {
                    if !mode.by_value()
                        && (mutable || by_ref)
                        && self
                            .checker
                            .graph
                            .edition_at(site.file, self.checker.span(site).start)
                            >= crate::edition::Edition::E2024
                    {
                        return Err(self.checker.error(site, "explicit binding qualifiers require the move default binding mode in edition 2024"));
                    }
                    let key = (
                        self.checker.graph.modules.file(site.file).name(site.node),
                        self.checker.graph.syntax_context(site.file, name.start),
                    );
                    let def =
                        if let Some(&def) = self.checker.bindings.get(&site) {
                            self.scratch.selection.bindings.insert(key, def);
                            def
                        } else {
                            *self.scratch.selection.bindings.get(&key).ok_or_else(|| {
                                self.checker.error(site, "unresolved pattern binding")
                            })?
                        };
                    let existing = self.scratch.locals.get(&def).copied();
                    let in_or_pattern = !self.scratch.selection.alternatives.is_empty();
                    let (local, capture) = if !by_ref && (mode.by_value() || mutable) {
                        let local = if self.checker.flow.regions
                            && (mode == Mode::Iteration && mutable || in_or_pattern)
                            && let Some(Shape::Reference(mutable, origin, referent)) = shape
                        {
                            // Alternatives can supply independent borrows. A
                            // mutable loop binding can also be reassigned to a
                            // borrow valid only for this iteration. Shorten the
                            // outer lifetime without changing the referent.
                            let region = self.region_var(site, RegionOrigin::PatternInput);
                            self.require_predicate(site, super::Predicate::Region(origin, region));
                            self.scratch.terms.structure(
                                &mut self.checker.typed.types,
                                Shape::Reference(mutable, region, referent),
                                &[],
                            )
                        } else if self.checker.flow.regions && in_or_pattern {
                            self.bind_or_pattern_value(site, input, existing)?
                        } else {
                            input
                        };
                        (local, Capture::Value)
                    } else {
                        let mutable = if by_ref {
                            mutable
                        } else {
                            mode == Mode::Mutable
                        };
                        let selection = &mut self.scratch.selection;
                        let permission = if mutable {
                            PatternBorrow::Mutable
                        } else {
                            PatternBorrow::Shared
                        };
                        if !selection.through_reference || !self.checker.for_lowir {
                            selection.borrow = selection.borrow.max(permission);
                        }
                        let region = self.region_var(site, RegionOrigin::PatternBorrow);
                        if let Some(origins) = &mut self.scratch.selection.borrow_origins {
                            if let Some(origin) = origins.current {
                                origins.edges.push((site, origin, region));
                            } else if let Some(subject) = origins.subject {
                                origins.places.push((site, region, subject));
                            }
                        }
                        let borrowed = self.scratch.terms.structure(
                            &mut self.checker.typed.types,
                            Shape::Reference(mutable, region, input),
                            &[],
                        );
                        let Region::Pending(region) = region else {
                            unreachable!()
                        };
                        (borrowed, Capture::Ref(region, mutable))
                    };
                    let local = if let Some(original) = existing {
                        if original != local {
                            self.unify(original, local, site)?;
                        }
                        original
                    } else {
                        self.scratch.locals.insert(def, local);
                        self.scratch.local_types.push((def, local));
                        self.scratch.sized.push((site, local, true));
                        local
                    };
                    self.record(site, local, Some(def), None);
                    let subpattern = subpattern
                        .map(|node| {
                            let site = site.child(node);
                            let child = self.reserve_pattern(site, input);
                            self.fill_pattern(child, site, input, mode)?;
                            Ok::<_, ExpansionError>(child)
                        })
                        .transpose()?;
                    Kind::Bind {
                        def,
                        local,
                        mutable: mutable && !by_ref,
                        capture,
                        subpattern,
                    }
                }
                Syntax::ReferencePattern(mutable, child) => {
                    if !mode.by_value()
                        && self
                            .checker
                            .graph
                            .edition_at(site.file, self.checker.span(site).start)
                            >= crate::edition::Edition::E2024
                    {
                        return Err(self.checker.error(site, "reference patterns require the move default binding mode in edition 2024"));
                    }
                    let (referent, origin) = match shape {
                        Some(Shape::Reference(actual, region, referent)) if mutable == actual => {
                            (referent, region)
                        }
                        Some(Shape::Reference(..)) => {
                            return Err(self.checker.error(
                                site,
                                "reference pattern mutability disagrees with its type",
                            ));
                        }
                        None => {
                            let referent = self.scratch.terms.variable(Class::Any);
                            let region = self.region_var(site, RegionOrigin::PatternInput);
                            let reference = self.scratch.terms.structure(
                                &mut self.checker.typed.types,
                                Shape::Reference(mutable, region, referent),
                                &[],
                            );
                            self.unify(input, reference, site)?;
                            (referent, region)
                        }
                        _ => {
                            return Err(self
                                .checker
                                .error(site, "reference pattern requires a reference type"));
                        }
                    };
                    let site = site.child(child);
                    let child = self.reserve_pattern(site, referent);
                    self.with_pattern_origin(origin, |body| {
                        body.fill_pattern(child, site, referent, Mode::Value)
                    })?;
                    Kind::Deref {
                        mutable,
                        implicit: false,
                        structural: false,
                        pattern: child,
                    }
                }
                Syntax::Pattern(PatternFlavor::Or, _, children) => {
                    let first = self.checker.typed.patterns.alternatives.len();
                    let scratch = self.scratch.selection.alternatives.len();
                    for child in self.pattern_children(site, children) {
                        let pattern = self.reserve_pattern(child, input);
                        self.checker.typed.patterns.alternatives.push(pattern);
                        self.scratch.selection.alternatives.push(child);
                    }
                    let end = self.checker.typed.patterns.alternatives.len();
                    for index in first..end {
                        let child = self.scratch.selection.alternatives[scratch + index - first];
                        let pattern = self.checker.typed.patterns.alternatives[index];
                        self.fill_pattern(pattern, child, input, mode)?;
                    }
                    self.scratch.selection.alternatives.truncate(scratch);
                    Kind::Or(Edges::new(first, end))
                }
                Syntax::Pattern(PatternFlavor::Tuple, _, children) => {
                    self.tuple_pattern(site, input, shape, children, mode)?
                }
                Syntax::Pattern(PatternFlavor::Slice, _, children) => {
                    self.array_pattern(site, input, shape, children, mode)?
                }
                Syntax::Pattern(PatternFlavor::Variant, Some(path), children) => self
                    .constructor_pattern(
                        site,
                        (site.child(path), None),
                        input,
                        Some(children),
                        Form::Tuple,
                        false,
                        mode,
                    )?,
                Syntax::StructPattern(path, children, rest) => self.constructor_pattern(
                    site,
                    (site.child(path), None),
                    input,
                    Some(children),
                    Form::Record,
                    rest,
                    mode,
                )?,
                Syntax::Binding { .. }
                | Syntax::Name
                | Syntax::Path(..)
                | Syntax::Qualified(..) => self.constructor_pattern(
                    site,
                    (site, qualifier),
                    input,
                    None,
                    Form::Unit,
                    false,
                    mode,
                )?,
                _ => return Err(self.checker.error(site, "unsupported pattern")),
            }
        };
        let nodes = &mut self.scratch.selection.nodes;
        let index = selection_index(nodes, id)?;
        nodes[index].1 = Selected {
            source: site,
            input,
            kind,
            unconditional: false,
            specializes: false,
            bindings: PatternBindings::default(),
        };
        Ok(())
    }

    fn pattern_children(
        &self,
        site: Site,
        children: Children,
    ) -> impl Iterator<Item = Site> + use<'g> {
        let graph = self.checker.graph;
        let nodes = graph.modules.file(site.file).arena.children(children);
        nodes.filter_map(move |child| graph.unwrapped(site.child(child)))
    }

    // A pattern can supply the arity that selects a tuple implementation.
    // Apply its associated item equality in the caller before the closure
    // imports the input into a separate inference scope.
    pub(super) fn infer_tuple_parameters(
        &mut self,
        source: Site,
        parameters: Children,
        signature: Term,
    ) -> Result<()> {
        if !self.checker.for_lowir || self.scratch.local_projections.pending.is_none() {
            return Ok(());
        }
        let (
            signature,
            Some(Shape::Function {
                parameters: inputs, ..
            }),
        ) = self.shape(signature)
        else {
            return Ok(());
        };
        let count = self
            .scratch
            .terms
            .list_len(&self.checker.typed.types, signature, inputs);
        let graph = self.checker.graph;
        let file = graph.modules.file(source.file);
        for (index, param) in file
            .arena
            .children(parameters)
            .filter_map(|node| graph.unwrapped(source.child(node)))
            .take(count)
            .enumerate()
        {
            let Syntax::Parameter(pattern, None) = self.checker.syntax(param) else {
                continue;
            };
            let input =
                self.scratch
                    .terms
                    .list_child(&self.checker.typed.types, signature, inputs, index);
            self.preview_tuple_pattern(param.child(pattern), input)?;
        }
        Ok(())
    }

    fn preview_tuple_pattern(&mut self, pattern: Site, input: Term) -> Result<()> {
        if !matches!(
            self.checker.syntax(self.transparent(pattern)),
            Syntax::Pattern(PatternFlavor::Tuple, ..)
        ) {
            return Ok(());
        }
        let mut pending = vec![(pattern, input)];
        while let Some((site, input)) = pending.pop() {
            let site = self.transparent(site);
            let Syntax::Pattern(PatternFlavor::Tuple, _, children) = self.checker.syntax(site)
            else {
                continue;
            };
            let Some(arity) = self
                .pattern_children(site, children)
                .try_fold(0, |count, child| {
                    (self.rest(child) != Some(false)).then_some(count + 1)
                })
            else {
                continue;
            };
            if self.shape(input).1.is_none() {
                self.infer_tuple_pattern(site, input, arity, true)?;
            }
            // A zip can supply the outer pair while its first iterator
            // still needs the arity of a nested tuple to select an impl.
            if let (root, Some(Shape::Tuple(fields))) = self.shape(input) {
                let terms = &self.scratch.terms;
                let types = &self.checker.typed.types;
                if terms.list_len(types, root, fields) == arity {
                    for (index, child) in self.pattern_children(site, children).enumerate() {
                        pending.push((child, terms.list_child(types, root, fields, index)));
                    }
                }
            }
        }
        Ok(())
    }

    fn infer_tuple_pattern(
        &mut self,
        site: Site,
        input: Term,
        required: usize,
        preview: bool,
    ) -> Result<Term> {
        let terms = &self.scratch.terms;
        let projections = if let Some(work) = self.scratch.local_projections.pending.as_deref() {
            work.subject_projections(terms, terms.find_root(input))?
        } else {
            Vec::new()
        };
        if preview && projections.is_empty() {
            return Ok(input);
        }
        let elements: Vec<_> = (0..required)
            .map(|_| self.scratch.terms.variable(Class::Any))
            .collect();
        let tuple = self.scratch.terms.structure(
            &mut self.checker.typed.types,
            Shape::Tuple(List::EMPTY),
            &elements,
        );
        self.unify(input, tuple, site)?;
        if !projections.is_empty() {
            self.settle_selected_projections(site, projections, true)?;
            self.advance_callable_traits()?;
        }
        Ok(tuple)
    }

    fn tuple_pattern(
        &mut self,
        site: Site,
        input: Term,
        shape: Option<Shape<Term>>,
        children: Children,
        mode: Mode,
    ) -> Result<Kind<Term>> {
        let children: Vec<_> = self.pattern_children(site, children).collect();
        let rest = children
            .iter()
            .position(|&child| self.rest(child) == Some(false));
        let required = children.len() - usize::from(rest.is_some());
        let (input, list) = match shape {
            Some(Shape::Tuple(list)) => (input, list),
            None if rest.is_none() => {
                let tuple = self.infer_tuple_pattern(site, input, required, false)?;
                let (root, Some(Shape::Tuple(list))) = self.shape(tuple) else {
                    unreachable!()
                };
                (root, list)
            }
            _ => {
                return Err(self
                    .checker
                    .error(site, "tuple pattern requires a tuple type"));
            }
        };
        let len = self
            .scratch
            .terms
            .list_len(&self.checker.typed.types, input, list);
        if !fits(required as u64, len as u64, rest.is_some()) {
            return Err(self
                .checker
                .error(site, "tuple pattern length disagrees with its type"));
        }
        let scratch_start = self.scratch.selection.fields.len();
        for (index, child) in children.into_iter().enumerate() {
            if rest == Some(index) {
                continue;
            }
            let index = usize::try_from(position(index as u64, rest, required as u64, len as u64))?;
            let ty = self
                .scratch
                .terms
                .list_child(&self.checker.typed.types, input, list, index);
            self.add_field(child, ty, Member::Tuple(u32::try_from(index)?));
        }
        let fields = self.finish_fields(scratch_start, mode)?;
        Ok(Kind::Product {
            variant: None,
            fields,
        })
    }

    fn bind_or_pattern_value(
        &mut self,
        site: Site,
        input: Term,
        existing: Option<Term>,
    ) -> Result<Term> {
        if let Some(original) = existing {
            // Alternatives can supply covariant nominals or tuples with
            // different lifetimes (e.g. `Range<'a>` vs `Range<'b>`). Relate
            // with variance instead of forcing exact equality.
            if self.relate(input, original, Relation::Coerce, site)? {
                self.scratch.region_coercions.push((
                    site,
                    input,
                    original,
                    RegionCoercion::SameShape,
                ));
            }
            return Ok(original);
        }
        if let Some(ty) = self.finish_known_input(site, input)?
            && self.checker.typed.types.has_regions(ty)
        {
            let fresh: Term = self.fresh_operand_regions(site, ty)?.into();
            self.scratch
                .region_coercions
                .push((site, input, fresh, RegionCoercion::SameShape));
            return Ok(fresh);
        }
        Ok(input)
    }

    fn array_pattern(
        &mut self,
        site: Site,
        input: Term,
        shape: Option<Shape<Term>>,
        children: Children,
        mode: Mode,
    ) -> Result<Kind<Term>> {
        let children: Vec<_> = self.pattern_children(site, children).collect();
        let mut rests = children
            .iter()
            .enumerate()
            .filter(|&(_, &child)| self.rest(child).is_some());
        let rest = rests.next().map(|(index, _)| index);
        if let Some((_, &duplicate)) = rests.next() {
            return Err(self
                .checker
                .error(duplicate, "multiple rest patterns in one array"));
        }
        let required = (children.len() - usize::from(rest.is_some())) as u64;
        let (element, len) = match shape {
            Some(Shape::Array(element, length)) => (element, Some(array_length(length))),
            Some(Shape::DependentArray(element, parameter))
                if self.checker.graph.has_source_sysroot() =>
            {
                let length = self
                    .scratch
                    .terms
                    .const_root(ConstArgument::from_array_parameter(parameter));
                let len = if let Some(length) = length.array() {
                    array_length(length)
                } else if matches!(length, ConstArgument::Infer(_)) && rest.is_none() {
                    // A fixed pattern determines an inferred length through
                    // the same const equation as an explicit array type.
                    self.scratch
                        .terms
                        .unify_consts(length, ConstArgument::array_length(required))
                        .map_err(|failure| self.checker.error(site, failure.message()))?;
                    required
                } else {
                    return Err(self
                        .checker
                        .error(site, "array pattern requires a known length"));
                };
                (element, Some(len))
            }
            Some(Shape::Slice(element)) => (element, None),
            None if !self.scratch.selection.infer_array => {
                return Err(self.checker.error(site, "type annotations needed"));
            }
            None if rest.is_none() => {
                let element = self.scratch.terms.variable(Class::Any);
                let array = self.make_array(element, required);
                self.unify(input, array, site)?;
                (element, Some(required))
            }
            _ => {
                return Err(self
                    .checker
                    .error(site, "array pattern requires an array or slice type"));
            }
        };
        if len.is_some_and(|len| !fits(required, len, rest.is_some())) {
            return Err(self
                .checker
                .error(site, "array pattern length disagrees with its type"));
        }
        if len.is_some()
            && rest.is_none()
            && required != 0
            && self.checker.for_lowir
            && self.checker.graph.has_source_sysroot()
            && self.has_open_callable_traits()
            && self.shape(element).1.is_none()
        {
            // Fixing the array length can make a conversion ready to prove.
            // Resolve its element before a borrow of the binding can infer
            // the dereference target instead.
            self.advance_callable_traits()?;
        }
        let scratch_start = self.scratch.selection.fields.len();
        for (index, child) in children.into_iter().enumerate() {
            let (member, ty) = if rest == Some(index) {
                if self.rest(child) == Some(false) {
                    continue;
                }
                let prefix = index as u64;
                let suffix = required - prefix;
                if let Some(len) = len {
                    (
                        Member::subarray(prefix, len - suffix),
                        self.make_array(element, len - required),
                    )
                } else {
                    (
                        Member::Subslice(u32::try_from(prefix)?, u32::try_from(suffix)?),
                        input,
                    )
                }
            } else if let Some(len) = len {
                (
                    Member::index(position(index as u64, rest, required, len)),
                    element,
                )
            } else if rest.is_some_and(|start| index > start) {
                (
                    Member::FromEnd(u32::try_from(required + 1 - index as u64)?),
                    element,
                )
            } else {
                (Member::index(index as u64), element)
            };
            self.add_field(child, ty, member);
        }
        let fields = self.finish_fields(scratch_start, mode)?;
        Ok(if len.is_some() {
            Kind::Product {
                variant: None,
                fields,
            }
        } else {
            Kind::Slice {
                minimum: u32::try_from(required)?,
                exact: rest.is_none(),
                fields,
            }
        })
    }

    fn make_array(&mut self, element: Term, length: u64) -> Term {
        self.scratch.terms.structure(
            &mut self.checker.typed.types,
            Shape::Array(element, length_words(length)),
            &[],
        )
    }

    fn rest(&self, site: Site) -> Option<bool> {
        match self.checker.syntax(self.transparent(site)) {
            Syntax::RestPattern => Some(false),
            Syntax::Binding {
                subpattern: Some(node),
                ..
            } if matches!(
                self.checker.syntax(self.transparent(site.child(node))),
                Syntax::RestPattern
            ) =>
            {
                Some(true)
            }
            _ => None,
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "pattern form, rest position and binding mode are independent of the resolved constructor and input type"
    )]
    fn constructor_pattern(
        &mut self,
        site: Site,
        (path, qualifier): (Site, Option<Term>),
        input: Term,
        children: Option<Children>,
        form: Form,
        rest: bool,
        mode: Mode,
    ) -> Result<Kind<Term>> {
        let namespace = if matches!(form, Form::Record) {
            Namespace::Type
        } else {
            Namespace::Value
        };
        let selected = if let Syntax::Qualified(ty, None, member) = self.checker.syntax(path) {
            let member = path.child(member);
            let subject = match qualifier {
                Some(subject) => subject,
                None => self.written_qualifier(path, path.child(ty))?,
            };
            let Syntax::Name = self.checker.syntax(member) else {
                return Err(self.checker.error(member, "expected a single variant name"));
            };
            let name = self
                .checker
                .graph
                .modules
                .file(member.file)
                .name(member.node);
            self.variant_def(path, subject, name, namespace)?
                .map(|def| (subject, def))
        } else {
            self.associated_variant(path, namespace)?
        };
        let crate_data = &self.checker.typed;
        let definition = self
            .checker
            .references
            .get(&path)
            .copied()
            .or_else(|| selected.map(|(_, variant)| variant));
        let alias = definition.filter(|&def| {
            matches!(form, Form::Record)
                && self.checker.graph.def(def).kind == crate::names::Kind::Alias
        });
        let resolved = definition.and_then(|def| {
            if let Some(&(ty, variant)) = crate_data.aggregates.constructors.get(&def) {
                return Some((ty, variant, def));
            }
            let ty = crate_data.definitions[def.index()]?;
            let Shape::Aggregate(owner, nominal, _, _) = crate_data.types.get(ty) else {
                return None;
            };
            let def = if alias.is_some()
                || self.checker.graph.def(def).kind == crate::names::Kind::SelfType
            {
                owner
            } else {
                def
            };
            let nominal = &crate_data.aggregates.nominals[nominal as usize];
            (!nominal.is_enum && self.checker.graph.def(def).kind == crate::names::Kind::Struct)
                .then_some((ty, nominal.variants.start, def))
        });
        let Some((ty, variant, constructor)) = resolved else {
            return Err(self
                .checker
                .error(path, "pattern requires a resolved constructor"));
        };
        if self.checker.graph.foreign_non_exhaustive(constructor)
            && (!matches!(form, Form::Record) || !rest)
        {
            return Err(self.checker.error(
                site,
                "foreign non-exhaustive pattern requires braces and `..`",
            ));
        }
        let ty = if let Some((subject, _)) = selected {
            subject
        } else if self.checker.flow.regions
            && let Some(alias) = alias
        {
            // Use the underlying struct for visibility and field selection.
            // The alias itself can fix or reorder generic arguments even
            // when the scrutinee already has the same nominal head.
            self.alias_value(path, alias, false)?
        } else if self.checker.flow.regions {
            let (owner, owner_shape) = self.shape(input);
            let types = &self.checker.typed.types;
            match owner_shape {
                Some(Shape::Aggregate(b, _, _, _)) if matches!(types.get(ty), Shape::Aggregate(a, _, _, _) if a == b) => {
                    owner
                }
                _ => self.nominal_value(path, ty)?,
            }
        } else {
            ty.into()
        };
        self.unify(input, ty, site)?;
        let info = &self.checker.typed.aggregates.variants[variant as usize];
        let range = info.fields.clone();
        let is_union = self.checker.typed.aggregates.nominals[info.owner as usize].is_union;
        if is_union && rest {
            return Err(self
                .checker
                .error(site, "union patterns cannot contain rest"));
        }
        if !matches!(
            (form, info.form),
            (Form::Record, _) | (Form::Unit, Form::Unit) | (Form::Tuple, Form::Tuple)
        ) {
            return Err(self
                .checker
                .error(site, "variant pattern does not match its constructor form"));
        }
        let scratch_start = self.scratch.selection.fields.len();
        if let Some(children) = children {
            let children: Vec<_> = self.pattern_children(site, children).collect();
            if is_union && children.len() != 1 {
                return Err(self
                    .checker
                    .error(site, "union pattern requires exactly one field"));
            }
            match form {
                Form::Tuple => {
                    let rest = children
                        .iter()
                        .position(|&child| self.rest(child) == Some(false));
                    let required = (children.len() - usize::from(rest.is_some())) as u64;
                    if !fits(required, range.len() as u64, rest.is_some()) {
                        return Err(self
                            .checker
                            .error(site, "variant pattern field count mismatch"));
                    }
                    for (index, child) in children.into_iter().enumerate() {
                        if rest == Some(index) {
                            continue;
                        }
                        let index = range.start
                            + u32::try_from(position(
                                index as u64,
                                rest,
                                required,
                                range.len() as u64,
                            ))?;
                        let field = self.checker.typed.aggregates.fields[index as usize];
                        self.check_field_access(child, field.access)?;
                        let field_type = if self.checker.flow.regions {
                            self.nominal_field(child, ty, index)?
                        } else {
                            field.ty.into()
                        };
                        self.add_field(child, field_type, Member::Nominal(index));
                    }
                }
                Form::Record => {
                    let mut seen = crate::fasthash::HashSet::default();
                    for field in children {
                        let Syntax::PatternField(name, child) = self.checker.syntax(field) else {
                            unreachable!()
                        };
                        if is_union
                            && !matches!(
                                self.checker.syntax(self.transparent(field.child(child))),
                                Syntax::Wildcard
                            )
                        {
                            self.require_unsafe(
                                site,
                                "union pattern access requires an unsafe context",
                            )?;
                        }
                        let file = self.checker.graph.modules.file(field.file);
                        let index = self
                            .field_name(variant, file.source.spelling(name))
                            .ok_or_else(|| self.checker.error(field, "unknown aggregate field"))?;
                        if !seen.insert(index) {
                            return Err(self.checker.error(field, "duplicate pattern field"));
                        }
                        let info = self.checker.typed.aggregates.fields[index as usize];
                        self.check_field_access(field, info.access)?;
                        let field_type = if self.checker.flow.regions {
                            self.nominal_field(field, ty, index)?
                        } else {
                            info.ty.into()
                        };
                        self.add_field(field.child(child), field_type, Member::Nominal(index));
                    }
                    if !is_union && !rest && seen.len() != range.len() {
                        return Err(self
                            .checker
                            .error(site, "variant pattern field count mismatch"));
                    }
                }
                Form::Unit => unreachable!(),
            }
        }
        let fields = self.finish_fields(scratch_start, mode)?;
        Ok(Kind::Product {
            variant: Some(variant),
            fields,
        })
    }

    fn add_field(&mut self, site: Site, input: Term, member: Member) {
        let pattern = self.reserve_pattern(site, input);
        self.scratch
            .selection
            .fields
            .push((site, input, Field { member, pattern }));
    }

    fn finish_fields(&mut self, scratch: usize, mode: Mode) -> Result<Edges> {
        let fields = &mut self.checker.typed.patterns.fields;
        let first = fields.len();
        let end = self.scratch.selection.fields.len();
        fields.extend(
            self.scratch.selection.fields[scratch..end]
                .iter()
                .map(|&(_, _, field)| field),
        );
        for index in scratch..end {
            let (site, input, field) = self.scratch.selection.fields[index];
            self.fill_pattern(field.pattern, site, input, mode)?;
        }
        self.scratch.selection.fields.truncate(scratch);
        Ok(Edges::new(first, first + end - scratch))
    }

    fn text_pattern(
        &mut self,
        root: PatternId,
        source: Site,
        input: Term,
        literal: u32,
        kind: StringKind,
        len: usize,
    ) -> Result<Kind<Term>> {
        let u8_ty = Primitive::Integer(IntType::U8).ty();
        let str_ty = Primitive::Str.ty();
        let literal_referent = match kind {
            StringKind::Utf8 => str_ty,
            StringKind::Bytes => self.make_array(u8_ty.into(), len as u64).resolved_type()?,
            StringKind::C => {
                return Err(self
                    .checker
                    .error(source, "C-string patterns require a later assignment"));
            }
        };
        let expected = self.checker.typed.types.intern(Shape::Reference(
            false,
            Region::Static,
            literal_referent,
        ));
        let bytes = matches!(kind, StringKind::Bytes);
        if self.shape(input).1.is_none() {
            if bytes {
                // As in rustc, a byte-string pattern resolves its input's
                // structure first, so a pending goal such as a method's
                // trait bound can still supply it.
                self.advance_callable_traits()?;
                if self.shape(input).1.is_none() {
                    return Err(self.checker.error(source, "type annotations needed"));
                }
            } else {
                // A string pattern determines the input's referent.
                // The scrutinee can still borrow from a local receiver
                // for less than the literal's static lifetime.
                let expected = if self.checker.flow.regions {
                    let input = self.region_var(source, RegionOrigin::PatternInput);
                    self.checker.typed.types.intern(Shape::Reference(
                        false,
                        input,
                        literal_referent,
                    ))
                } else {
                    expected
                };
                self.unify(input, expected.into(), source)?;
            }
        }
        let Some(Shape::Reference(false, _, referent)) = self.shape(input).1 else {
            return Err(self.checker.error(source, "incompatible types"));
        };
        if self.open_text_referent(referent)? {
            // The literal's type settles an open referent: a string is
            // `str`, and a byte string is `[u8]` only when the referent
            // already is a slice and `[u8; N]` otherwise.
            if bytes && self.shape(referent).1.is_none() {
                self.advance_callable_traits()?;
            }
            let settled = if bytes && matches!(self.shape(referent).1, Some(Shape::Slice(_))) {
                self.checker.typed.types.intern(Shape::Slice(u8_ty))
            } else {
                literal_referent
            };
            self.unify(referent, settled.into(), source)?;
        }
        let referent = self.finish_term(referent)?;
        let valid = referent == literal_referent
            || bytes
                && matches!(self.checker.typed.types.get(referent), Shape::Slice(element) if element == u8_ty);
        if !valid {
            return Err(self.checker.error(source, "incompatible types"));
        }
        if referent != literal_referent {
            self.checker
                .typed
                .types
                .intern(Shape::Reference(false, Region::Static, referent));
        }
        self.checker
            .typed
            .patterns
            .pending_text
            .push(super::super::patterns::PendingText {
                root,
                source,
                literal,
                referent,
                bytes,
            });
        Ok(Kind::Wildcard)
    }

    /// Whether a text pattern's referent still has an inference hole. A
    /// structural term can remain after all its fields have resolved, and
    /// finishing it interns exactly what the pattern's own finish would.
    fn open_text_referent(&mut self, referent: Term) -> Result<bool> {
        let (root, shape) = self.shape(referent);
        if shape.is_none() {
            return Ok(true);
        }
        if root.concrete().is_some() {
            return Ok(false);
        }
        let known = self
            .scratch
            .terms
            .finish_known(&mut self.checker.typed.types, root)
            .map_err(|failure| self.checker.error(self.regions.root, failure.message()))?;
        Ok(known.is_none())
    }

    fn scalar_pattern(&mut self, source: Site, input: Term) -> Result<Kind<Term>> {
        let (lower, upper, inclusive, single) = match self.checker.syntax(source) {
            Syntax::PatternRange(lower, upper, end) => {
                if let crate::syntax::RangeEnd::Ellipsis(at) = end {
                    self.checker.lint_range_ellipsis(source, at)?;
                }
                (
                    lower.map(|node| source.child(node)),
                    upper.map(|node| source.child(node)),
                    end.inclusive(),
                    false,
                )
            }
            _ => (Some(source), None, true, true),
        };
        let lower = lower
            .map(|site| self.pattern_endpoint(site, input))
            .transpose()?;
        let upper = upper
            .map(|site| self.pattern_endpoint(site, input))
            .transpose()?;
        Ok(self.save_pattern_range(source, input, lower, upper, (inclusive, single))?)
    }

    fn save_pattern_range(
        &mut self,
        source: Site,
        input: Term,
        lower: Option<Endpoint>,
        upper: Option<Endpoint>,
        (inclusive, single): (bool, bool),
    ) -> FactResult<Kind<Term>> {
        let ranges = &mut self.checker.typed.patterns.ranges;
        let range = output_index(ranges.len())?;
        ranges.push(ranks::Ranks::default());
        self.scratch.selection.ranges.push(PendingRange {
            source,
            range,
            input,
            lower,
            upper,
            inclusive,
            single,
        });
        Ok(Kind::Range(range))
    }

    fn pattern_endpoint(&mut self, source: Site, input: Term) -> Result<Endpoint> {
        let source = self.transparent(source);
        let (literal, negative) = match self.checker.syntax(source) {
            Syntax::Unary(UnaryOp::Negate, inner) => (source.child(inner), true),
            _ => (source, false),
        };
        if let Syntax::Literal(id) = self.checker.syntax(literal) {
            let actual = self.literal_term(literal, id)?;
            self.unify(input, actual, source)?;
            return Ok(Endpoint::Literal {
                literal,
                source,
                id,
                negative,
            });
        }
        if let Some((ty, bits)) = self.primitive_pattern_constant(source, None)? {
            self.unify(input, ty.into(), source)?;
            return Ok(self.immediate_endpoint(source, ty, bits)?);
        }
        let Some((def, ty)) = self.pattern_constant(source, input)? else {
            return Err(self.checker.error(
                source,
                "pattern endpoint requires a scalar literal or constant",
            ));
        };
        self.unify(input, ty.into(), source)?;
        Ok(Endpoint::Constant(source, def))
    }

    fn immediate_endpoint(&mut self, source: Site, ty: TypeId, bits: u128) -> FactResult<Endpoint> {
        Ok(Endpoint::Immediate(
            source,
            self.primitive_scalar(source, ty, bits)?,
        ))
    }

    fn require_pattern_negation(&mut self, site: Site, subject: TypeId) -> Result<()> {
        let definition = self.checker.graph.role(Role::Neg).ok_or_else(|| {
            self.checker.error(
                site,
                "source - requires its actual Neg language declaration",
            )
        })?;
        self.checker.require_trait_environment(definition)?;
        let goal = Goal::from_application(
            &self.checker.typed.types,
            Application {
                definition,
                subject,
                lifetimes: List::EMPTY,
                arguments: List::EMPTY,
            },
        );
        if matches!(self.prove_body_trait(site, &goal)?, Outcome::Proven(_)) {
            Ok(())
        } else {
            Err(self.checker.error(
                site,
                "user trait obligation requires a matching assumption or implementation",
            ))
        }
    }

    fn complete_range(&mut self, pending: PendingRange, ty: TypeId) -> Result<()> {
        let Shape::Primitive(primitive) = self.checker.typed.types.get(ty) else {
            return Err(self
                .checker
                .error(pending.source, "scalar pattern requires a scalar type"));
        };
        if !pending.single && primitive == Primitive::Bool {
            let site = pending
                .lower
                .or(pending.upper)
                .map_or(pending.source, Endpoint::source);
            return Err(self
                .checker
                .error(site, "boolean ranges are not valid patterns"));
        }
        let mut convert = |endpoint: Endpoint| -> Result<LimitValue> {
            let (literal, source, id, negative) = match endpoint {
                Endpoint::Literal {
                    literal,
                    source,
                    id,
                    negative,
                } => (literal, source, id, negative),
                Endpoint::Constant(site, def) => return Ok(LimitValue::Constant(site, def)),
                Endpoint::Immediate(_, index) => {
                    let bits = u128::from_ne_bytes(self.checker.typed.scalars[index as usize].bits);
                    let rank = ranks::rank(primitive, bits).ok_or_else(|| {
                        self.checker
                            .error(pending.source, "NaN is not a valid pattern value")
                    })?;
                    return Ok(LimitValue::Rank(rank));
                }
            };
            let scalar = self.scalar_literal(literal, source, id, ty, negative)?;
            if self.checker.listing.types {
                self.checker.typed.record(literal, ty);
                self.checker.typed.scalars.push(scalar);
            }
            let mut bits = u128::from_ne_bytes(scalar.bits);
            if negative {
                if self.checker.graph.has_source_sysroot() {
                    self.require_pattern_negation(source, ty)?;
                }
                bits = match primitive {
                    Primitive::Integer(kind) => {
                        bits.wrapping_neg() & (u128::MAX >> (128 - kind.width()))
                    }
                    Primitive::Float(kind) => bits | (1 << (kind.hex_digits() * 4 - 1)),
                    _ => {
                        return Err(self
                            .checker
                            .error(source, "invalid negative pattern endpoint"));
                    }
                };
            }
            let rank = ranks::rank(primitive, bits).ok_or_else(|| {
                self.checker
                    .error(source, "NaN is not a valid pattern value")
            })?;
            Ok(LimitValue::Rank(rank))
        };
        let lower = pending
            .lower
            .map(&mut convert)
            .transpose()?
            .unwrap_or(LimitValue::Rank(0));
        let upper = if let Some(endpoint) = pending.upper {
            convert(endpoint)?
        } else {
            LimitValue::Rank(ranks::numeric_max(primitive).ok_or(Missing("pattern upper bound"))?)
        };
        let range = DeferredRange {
            source: pending.source,
            range: pending.range,
            primitive,
            lower,
            upper,
            exclusive: pending.upper.is_some() && !pending.inclusive,
            single: pending.single,
        };
        if matches!(lower, LimitValue::Constant(..)) || matches!(upper, LimitValue::Constant(..)) {
            self.checker.typed.patterns.deferred_ranges.push(range);
        } else {
            let result = range.complete(self.checker.graph, |value| {
                let LimitValue::Rank(rank) = value else {
                    unreachable!()
                };
                Ok(rank)
            })?;
            self.checker.typed.patterns.ranges[pending.range as usize] = result;
        }
        Ok(())
    }

    pub(super) fn finish_selection(&mut self) -> Result<()> {
        for index in 0..self.scratch.selection.nodes.len() {
            let (
                id,
                Selected {
                    source,
                    input,
                    kind,
                    ..
                },
            ) = self.scratch.selection.nodes[index];
            let input = self.finish_term(input)?;
            let kind = match kind {
                Kind::Wildcard => Kind::Wildcard,
                Kind::Range(id) => Kind::Range(id),
                Kind::Text(id) => Kind::Text(id),
                Kind::Bind {
                    def,
                    local,
                    mutable,
                    capture,
                    subpattern,
                } => Kind::Bind {
                    def,
                    local: self.finish_term(local)?,
                    mutable,
                    capture,
                    subpattern,
                },
                Kind::Deref {
                    mutable,
                    implicit,
                    structural,
                    pattern,
                } => Kind::Deref {
                    mutable,
                    implicit,
                    structural,
                    pattern,
                },
                Kind::Product { variant, fields } => Kind::Product { variant, fields },
                Kind::Slice {
                    minimum,
                    exact,
                    fields,
                } => Kind::Slice {
                    minimum,
                    exact,
                    fields,
                },
                Kind::Or(edges) => Kind::Or(edges),
            };
            if self.checker.listing.types && !matches!(kind, Kind::Deref { implicit: true, .. }) {
                self.checker.typed.record(source, input);
            }
            self.checker.typed.patterns.nodes[id.index()] = Selected {
                source,
                input,
                kind,
                unconditional: false,
                specializes: false,
                bindings: PatternBindings::default(),
            };
        }
        self.scratch.selection.nodes.clear();
        self.scratch.selection.track_borrow_origins = false;
        if let Some(origins) = &mut self.scratch.selection.borrow_origins {
            origins.subject = None;
            origins.edges.clear();
            origins.places.clear();
        }
        for index in 0..self.scratch.selection.ranges.len() {
            let pending = self.scratch.selection.ranges[index];
            let ty = self.finish_term(pending.input)?;
            self.complete_range(pending, ty)?;
        }
        self.scratch.selection.ranges.clear();
        Ok(())
    }
}

fn position(index: u64, rest: Option<usize>, required: u64, len: u64) -> u64 {
    if rest.is_some_and(|rest| index > rest as u64) {
        len - (required + 1 - index)
    } else {
        index
    }
}

fn fits(required: u64, len: u64, rest: bool) -> bool {
    required == len || rest && required <= len
}
