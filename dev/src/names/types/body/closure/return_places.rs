use super::{
    Adjustment, Body, CapturedRegions, DerefStep, FactStart, HashMap, HashSet, List, Missing,
    NonZeroU32, Operation, PendingAdjustment, PendingOp, Predicate, Region, RegionCoercion,
    RegionFact, RegionOrigin, Result, Scope, Shape, Site, Syntax, Term, Terms, TypedCrate, Types,
    UnaryOp, Walk, declarations, methods,
};
use crate::names::types::FactResult;

#[derive(Clone, Copy)]
struct BorrowedOutputBounds<'a> {
    requested: &'a [(u32, Region)],
    contextual_reference: Option<(Region, Region)>,
    object_borrow: Option<(Region, Region)>,
    borrows: &'a HashMap<Region, ResultBorrow>,
    inferred: &'a HashMap<Region, Site>,
    result_arguments: &'a HashMap<Region, Site>,
}

struct OutputBorrowFlow {
    inferred_inputs: HashSet<Region>,
    flow: Option<OutputSources>,
    targets: Vec<Region>,
    shared_inputs: Vec<(NonZeroU32, Region, Site)>,
}

#[derive(Default)]
struct ExportedOutputRegions {
    replacements: HashMap<Region, Region>,
    input_bounds: HashMap<Region, Region>,
    param_replacements: HashMap<Region, Region>,
    has_storage: bool,
    contextual_coercion: bool,
}

#[derive(Clone, Copy)]
struct ExportTarget {
    region: Region,
    witness: Site,
    shared: Option<(Option<NonZeroU32>, Site)>,
    storage: bool,
    is_input: bool,
    has_inferred_source: bool,
}

type ResultBound<'a> = (&'a [(u32, Region)], Option<(Region, Region)>);

pub(super) fn visit_component_regions(
    crate_data: &TypedCrate,
    terms: &Terms,
    walk: &mut Walk,
    term: Term,
    mut visit: impl FnMut(Region),
) {
    let types = &crate_data.types;

    let signatures = walk.includes_signatures();
    let mut visit_concrete = |ty, depth, visit: &mut _| {
        if types.has_regions(ty) {
            walk.summary(crate_data, ty)
                .free
                .iter()
                .copied()
                .filter_map(|region| outside(region, depth))
                .for_each(visit);
        }
    };
    let term = terms.find_root(term);
    if let Some(ty) = term.concrete() {
        visit_concrete(ty, 0, &mut visit);
        return;
    }
    if terms.shape(types, term).is_none() {
        return;
    }
    let mut work = vec![(term, 0)];
    let mut seen = HashSet::default();
    while let Some((term, depth)) = work.pop() {
        let term = terms.find_root(term);
        if !seen.insert((term, depth)) {
            continue;
        }
        if let Some(ty) = term.concrete() {
            visit_concrete(ty, depth, &mut visit);
            continue;
        }
        match terms.shape(types, term) {
            Some(Shape::Reference(_, region, child)) => {
                if let Some(region) = outside(region, depth) {
                    visit(region);
                }
                work.push((child, depth));
            }
            Some(Shape::Tuple(list)) => {
                let width = terms.list_len(types, term, list);
                work.extend(
                    (0..width)
                        .rev()
                        .map(|index| (terms.list_child(types, term, list, index), depth)),
                );
            }
            Some(Shape::Array(child, _) | Shape::DependentArray(child, _)) => {
                work.push((child, depth));
            }
            Some(Shape::Closure(_, signature, _, env)) => {
                work.push((env, depth));
                if signatures {
                    work.push((signature, depth));
                }
            }
            Some(Shape::Function {
                parameters, result, ..
            }) if signatures => {
                // Match the concrete signature walk even while an output
                // field is open. Only free lifetimes cross this binder.
                let depth = depth + 1;
                work.push((result, depth));
                let width = terms.list_len(types, term, parameters);
                work.extend(
                    (0..width)
                        .rev()
                        .map(|index| (terms.list_child(types, term, parameters, index), depth)),
                );
            }
            Some(
                Shape::Aggregate(_, _, regions, arguments)
                | Shape::Opaque(_, _, regions, arguments),
            ) => {
                types
                    .region_lists
                    .get(regions)
                    .iter()
                    .copied()
                    .filter_map(|region| outside(region, depth))
                    .for_each(&mut visit);
                work.extend(
                    terms.deferred_arguments(arguments).iter().filter_map(
                        |&argument| match argument {
                            Argument::Type(ty) => Some((ty, depth)),
                            Argument::Const(_) => None,
                        },
                    ),
                );
            }
            _ => {}
        }
    }
}
use crate::names::types::regions::{capture::OutputSources, substitute::shift, types::outside};
use declarations::generics::Argument;

struct PlaceSources<'a> {
    types: &'a Types,
    terms: &'a Terms,
    steps: &'a [DerefStep<Term>],
    references: Vec<(bool, Region)>,
}

impl PlaceSources<'_> {
    fn shape(&self, term: Term) -> Option<Shape<Term>> {
        self.terms.shape(self.types, self.terms.find_root(term))
    }

    fn follow_references(
        &mut self,
        flow: &mut OutputSources,
        site: Site,
        region: Region,
        term: Option<Term>,
        count: u32,
    ) -> bool {
        if count == 0 {
            return true;
        }
        let Some(mut ty) = term else { return false };
        self.references.clear();
        for _ in 0..count {
            let Some(Shape::Reference(mutable, from, child)) = self.shape(ty) else {
                return false;
            };
            self.references.push((mutable, from));
            ty = child;
        }
        for &(mutable, from) in self.references.iter().rev() {
            flow.provenance(site, from, region);
            if !mutable {
                return false;
            }
        }
        true
    }

    fn through_trait(
        &self,
        flow: &mut OutputSources,
        site: Site,
        signature: Term,
        region: Region,
    ) -> Option<Region> {
        let Shape::Function {
            parameters, result, ..
        } = self.shape(signature)?
        else {
            return None;
        };
        let receiver =
            self.terms
                .list_child(self.types, self.terms.find_root(signature), parameters, 0);
        let (Some(Shape::Reference(_, input, _)), Some(Shape::Reference(_, output, _))) =
            (self.shape(receiver), self.shape(result))
        else {
            return None;
        };
        flow.provenance(site, output, region);
        Some(input)
    }

    fn target(&self, step: DerefStep<Term>) -> Option<Term> {
        match step {
            DerefStep::OwnedBox { owner, .. } => {
                let owner = self.terms.find_root(owner);
                let Shape::Aggregate(_, _, _, arguments) = self.shape(owner)? else {
                    return None;
                };
                let Some(&Argument::Type(payload)) = self
                    .terms
                    .item_arguments(self.types, owner, arguments)
                    .first()
                else {
                    return None;
                };
                Some(payload)
            }
            DerefStep::Trait { signature, .. } => {
                let Shape::Function { result, .. } = self.shape(signature)? else {
                    return None;
                };
                let Shape::Reference(_, _, target) = self.shape(result)? else {
                    return None;
                };
                Some(target)
            }
        }
    }

    fn through_chain(
        &mut self,
        flow: &mut OutputSources,
        (borrow, place): (Site, Site),
        mut region: Region,
        base: Option<Term>,
        (first, count, trailing): (u32, u32, u32),
    ) -> Option<Region> {
        let end = first + count;
        let target_before = |this: &Self, index| {
            if index == first {
                base
            } else {
                this.target(this.steps[index as usize - 1])
            }
        };
        if trailing != 0
            && !self.follow_references(flow, borrow, region, target_before(self, end), trailing)
        {
            return None;
        }
        for index in (first..end).rev() {
            let step = self.steps[index as usize];
            // An owned dereference projects storage without introducing a
            // new loan. Trait dereference has the call's result and input.
            if let DerefStep::Trait { signature, .. } = step {
                region = self.through_trait(flow, place, signature, region)?;
            }
            let references = step.references();
            if references != 0
                && !self.follow_references(
                    flow,
                    borrow,
                    region,
                    target_before(self, index),
                    references,
                )
            {
                return None;
            }
        }
        Some(region)
    }
}

#[derive(Clone, Copy)]
struct ResultBorrow {
    site: Site,
    mutable: bool,
}

fn result_bound(
    captures: &CapturedRegions,
    incoming: &[Region],
    (target, witness): (Region, Site),
    (requested, contextual_reference): ResultBound<'_>,
    from_static: bool,
    allow_result_argument: bool,
) -> (Region, bool) {
    if let Region::Pending(id) = target
        && (from_static || !incoming.is_empty())
        && let Ok(slot) = requested.binary_search_by_key(&id, |&(_, region)| {
            let Region::Pending(id) = region else {
                unreachable!()
            };
            id
        })
    {
        // The result's type was chosen by the call. Its sources must
        // outlive that choice, not force the call's slot to equal theirs.
        let target = Region::Bound {
            depth: 0,
            index: requested[slot].0,
        };
        for &origin in incoming {
            if origin != target {
                captures.storage_write(origin, target, witness);
            }
        }
        return (target, true);
    }
    let bound = match incoming {
        // A promoted constant may supply no incoming edge at all.
        // Keep the caller's outer reference bound in either case.
        [] if from_static || !allow_result_argument => contextual_reference
            .filter(|&(local, _)| local == target)
            .map_or(Region::Static, |(_, requested)| requested),
        // A raw-pointer borrow can use a caller-selected region if the
        // local place proof establishes that the source outlives it.
        [] => captures.join(Vec::new()),
        [region] => *region,
        _ => captures.join(incoming.to_vec()),
    };
    (bound, false)
}

impl Body<'_, '_> {
    fn pending_input_regions(&self, inputs: &[Term]) -> Result<HashSet<Region>> {
        let mut regions = HashSet::default();
        for &input in inputs {
            regions.extend(
                self.output_signature_regions(input, |region| {
                    matches!(region, Region::Pending(_))
                })?,
            );
        }
        Ok(regions)
    }

    pub(super) fn anchor_borrowed_outputs(
        &mut self,
        output: Term,
        (scope, captures): (&Scope, &CapturedRegions),
        start: &FactStart,
        inputs: &mut [Term],
        (contextual, expected, requested): (bool, Option<Term>, &[(u32, Region)]),
    ) -> Result<Term> {
        let source_profile = self.checker.for_lowir && self.checker.graph.has_source_sysroot();
        let source_context = contextual && source_profile;
        let mut known = self
            .scratch
            .terms
            .finish_known(&mut self.checker.typed.types, output)
            .map_err(|failure| self.checker.error(self.regions.root, failure.message()))?;
        // An inferred collection can obtain a borrowed item from a method
        // bound after another match arm determines its constructor. Settle
        // that item before computing the output's borrow sources.
        if known.is_none()
            && self.checker.for_lowir
            && contextual
            && expected.is_some()
            && !self.checker.inspect_traits
            && self.has_open_callable_traits()
            && matches!(
                self.shape(output).1,
                Some(Shape::Aggregate(..) | Shape::Opaque(..))
            )
        {
            self.prepare_trait_assumptions()?;
            self.advance_callable_traits()?;
            if inputs.is_empty() {
                self.advance_factory_projections()?;
            }
            known = self
                .scratch
                .terms
                .finish_known(&mut self.checker.typed.types, output)
                .map_err(|failure| self.checker.error(self.regions.root, failure.message()))?;
        }
        let output = known.map_or(output, Into::into);
        // A closure written where `FnOnce` is expected, or one whose body
        // already moves a capture out, is consumed by its call. It can hand
        // an exclusive loan it holds to its result.
        let consuming = contextual && scope.consuming
            || self
                .scratch
                .capture_uses
                .as_ref()
                .is_some_and(|uses| !uses.moving && uses.consumes_capture());
        let contextual_bounds = self.checker.for_lowir
            && (captures.has_inferred_origins() || contextual && scope.has_contextual_regions());
        let object_borrow = source_context
            .then(|| self.borrowed_output_object(output))
            .flatten();
        let contextual_reference = expected
            .filter(|_| contextual && self.checker.for_lowir && scope.has_contextual_regions())
            .and_then(|expected| self.contextual_reference_result(scope, expected, output));
        let mut inferred_inputs = if !contextual && self.checker.for_lowir {
            self.pending_input_regions(inputs)?
        } else {
            HashSet::default()
        };
        let targets = self.output_signature_regions(output, |region| {
            matches!(region, Region::Pending(_))
                || (source_context || !inferred_inputs.is_empty())
                    && scope.is_captured_storage(region, captures)
        })?;
        let shared_inputs = self
            .scratch
            .capture_uses
            .as_mut()
            .and_then(|uses| uses.borrows.as_mut())
            .map_or_else(Vec::new, |borrows| {
                std::mem::take(&mut borrows.shared_arguments)
            });
        let storage_writes = self
            .scratch
            .capture_uses
            .as_mut()
            .and_then(|uses| uses.borrows.as_mut())
            .map_or_else(Vec::new, |borrows| {
                std::mem::take(&mut borrows.storage_writes)
            });
        let typed = &self.checker.typed;
        let consuming_borrows = consuming
            && scope.imported() != 0
            && self
                .scratch
                .capture_uses
                .as_ref()
                .is_some_and(|uses| uses.has_reborrow());
        if !contextual_bounds
            && !consuming_borrows
            && targets.is_empty()
            && shared_inputs.is_empty()
            && storage_writes.is_empty()
        {
            return Ok(output);
        }
        let mut inferred = HashMap::default();
        let mut result_arguments = HashMap::default();
        let mut borrows: HashMap<_, _> = typed.regions[start.regions..]
            .iter()
            .filter_map(|fact| {
                if let RegionFact::Variable {
                    source,
                    region,
                    origin: RegionOrigin::ClosureResult,
                    ..
                } = *fact
                {
                    inferred.insert(region, source);
                }
                // A local object cast with an omitted lifetime can supply
                // a closure result, including behind a smart pointer. Its
                // pointee must outlive the exported lifetime even when no
                // explicit borrow occurs at the conversion.
                if let RegionFact::Variable {
                    body,
                    source,
                    region,
                    origin: RegionOrigin::Annotation,
                } = *fact
                    && body == self.regions.root
                    && !targets.is_empty()
                    && matches!(self.checker.syntax(source), Syntax::TraitType(false, _))
                {
                    inferred.insert(region, source);
                }
                if let RegionFact::Variable {
                    body,
                    source,
                    region,
                    origin: RegionOrigin::ResultArgument,
                } = *fact
                    && body == self.regions.root
                {
                    result_arguments.insert(region, source);
                }
                if let RegionFact::Variable {
                    source,
                    region,
                    origin: RegionOrigin::ExpressionBorrow,
                    ..
                } = *fact
                    && let Syntax::Unary(op @ (UnaryOp::Borrow | UnaryOp::BorrowMut), _) =
                        self.checker.syntax(source)
                {
                    Some((
                        region,
                        ResultBorrow {
                            site: source,
                            mutable: op == UnaryOp::BorrowMut,
                        },
                    ))
                } else {
                    None
                }
            })
            .collect();
        // A method call's automatic receiver borrow is the same borrow
        // expression as an explicit `&place` or `&mut place`.
        let terms = &self.scratch.terms;
        for call in &self.scratch.method_calls {
            if let Some((site, borrow, _)) = call.receiver_borrow()
                && let Some(Shape::Reference(mutable, region @ Region::Pending(_), _)) =
                    terms.shape(&typed.types, terms.find_root(borrow))
            {
                borrows
                    .entry(region)
                    .or_insert(ResultBorrow { site, mutable });
            }
        }
        if !inferred.is_empty()
            || !shared_inputs.is_empty()
            || consuming && !targets.is_empty()
            || consuming_borrows
        {
            // A nominal result can record its lifetime without tagging it
            // as an inferred result slot. Check reborrows on its fields too.
            self.collect_result_reborrows(&mut borrows, consuming);
        }
        let capture_borrows = self
            .scratch
            .capture_uses
            .as_deref()
            .and_then(|uses| uses.borrows.as_deref());
        if targets.is_empty()
            && borrows.is_empty()
            && inferred.is_empty()
            && result_arguments.is_empty()
            && shared_inputs.is_empty()
            && storage_writes.is_empty()
            && scope.imported() == 0
            && !captures.has_imports()
            && capture_borrows.is_none_or(|borrows| borrows.origins.is_empty())
        {
            return Ok(output);
        }
        let names_enclosing = contextual_bounds
            && !self
                .output_signature_regions(output, |region| {
                    scope.is_captured_storage(region, captures)
                })?
                .is_empty();
        let object_result = !inferred.is_empty()
            && targets.iter().any(|target| {
                inferred.get(target).is_some_and(|&source| {
                    matches!(self.checker.syntax(source), Syntax::TraitType(false, _))
                })
            });
        let mut flow = self.borrow_result_flow(
            start,
            captures.end(),
            &borrows,
            (&targets, names_enclosing, object_result),
        )?;
        if let Some(flow) = &mut flow {
            if contextual_bounds || consuming_borrows {
                self.anchor_contextual_requirements(
                    flow,
                    scope,
                    captures,
                    consuming_borrows.then_some(&borrows),
                )?;
            }
            self.anchor_capture_writes(flow, (scope, captures), &borrows, storage_writes)?;
        }
        if targets.is_empty() {
            inferred_inputs.clear();
        }
        self.export_borrowed_output(
            output,
            inputs,
            (scope, captures, start),
            (contextual, source_context, consuming),
            BorrowedOutputBounds {
                requested,
                contextual_reference,
                object_borrow,
                borrows: &borrows,
                inferred: &inferred,
                result_arguments: &result_arguments,
            },
            OutputBorrowFlow {
                inferred_inputs,
                flow,
                targets,
                shared_inputs,
            },
        )
    }

    // A consumer can require a static element in inferred storage. The
    // forming body must prove that bound for the slot, even on later writes.
    fn forward_static_storage(
        &self,
        flow: &mut OutputSources,
        (target, bound): (Region, Region),
        captures: &CapturedRegions,
        witness: Site,
    ) -> Result<()> {
        let mut required = false;
        if !flow.visit(Region::Static, |region| required |= region == target) {
            return Err(self.checker.error(
                self.regions.root,
                "closure result region work budget exhausted",
            ));
        }
        if required {
            captures.storage_write(bound, Region::Static, witness);
        }
        Ok(())
    }

    // An inferred input may feed the result through another call. If the
    // inner call ties that input to a capture, give it a caller lifetime
    // before collecting the sources of the outer call's result.
    fn intermediate_inputs(
        &self,
        flow: Option<&mut OutputSources>,
        inputs: &HashSet<Region>,
        outputs: &[Region],
    ) -> Result<Vec<Region>> {
        let mut pending = Vec::new();
        let Some(flow) = flow else {
            return Ok(pending);
        };
        if inputs.is_empty()
            || inputs.len() == 1 && outputs.len() == 1 && inputs.contains(&outputs[0])
        {
            return Ok(pending);
        }
        let mut visited: HashSet<_> = outputs.iter().copied().collect();
        for &output in outputs {
            if !flow.visit(output, |region| {
                if inputs.contains(&region) && visited.insert(region) {
                    pending.push(region);
                }
            }) {
                return Err(self.checker.error(
                    self.regions.root,
                    "closure result region work budget exhausted",
                ));
            }
        }
        pending.reverse();
        Ok(pending)
    }

    // A literal pattern can determine the reference type of an
    // unannotated parameter. When that parameter alone flows into a
    // branch join with static text, the literal may shorten to its
    // lifetime. Keep the ordinary coercion proof on both branches.
    fn matched_result_bound(
        &self,
        intermediate: &[Region],
        results: &[Region],
        first_fact: usize,
    ) -> Option<(Region, Region)> {
        let ([input], [output]) = (intermediate, results) else {
            return None;
        };
        self.checker.typed.regions[first_fact..]
            .iter()
            .find_map(|fact| {
                let RegionFact::Variable {
                    body,
                    region,
                    origin: RegionOrigin::PatternInput,
                    ..
                } = *fact
                else {
                    return None;
                };
                (body == self.regions.root && region == *input).then_some((*output, region))
            })
    }

    // A diverging fallback has no borrowed place that could supply
    // its contextual result. Keep the call's lifetime choice for a
    // result slot, subject to the usual outlives proof in the caller.
    fn caller_result_region(
        &self,
        inferred: &HashMap<Region, Site>,
        target: Region,
        witness: Site,
    ) -> bool {
        self.checker.for_lowir
            && inferred.get(&target) == Some(&witness)
            && matches!(self.checker.syntax(witness), Syntax::Closure { .. })
    }

    fn collect_captured_borrow_source(
        &mut self,
        region: Region,
        (scope, captures): (&Scope, &CapturedRegions),
        (exclusive, storage, consuming, shared_none, can_transfer): (bool, bool, bool, bool, bool),
        incoming: &mut Vec<Region>,
    ) {
        let Some(uses) = self.scratch.capture_uses.as_mut() else {
            return;
        };
        let Some(origins) = uses.borrows.as_mut() else {
            return;
        };
        let Some(&path) = origins.origins.get(&region) else {
            return;
        };
        if uses.moving {
            let types = &self.checker.typed.types;
            if let Some((origin, mutable)) =
                uses.moved_reference_origin(path, types, &self.scratch.terms)
                && scope.has_capture_origin(origin, captures)
                && (!mutable || can_transfer)
            {
                incoming.push(origin);
                if mutable {
                    uses.transfer_loan(path);
                }
            }
        } else if !exclusive || storage || consuming && shared_none {
            // A consuming callback can transfer its captured loan to the
            // result instead of lending through a reference to the closure.
            let anchor = *origins
                .anchors
                .entry(path)
                .or_insert_with(|| captures.reserve_borrow());
            incoming.push(anchor);
            if storage && exclusive {
                uses.transfer_loan(path);
            } else if consuming && shared_none {
                uses.transfer_scoped_loan(path);
            }
        }
    }

    fn bind_inferred_output_target(
        &mut self,
        captures: &CapturedRegions,
        (target, witness, is_input): (Region, Site, bool),
        incoming: &mut Vec<Region>,
        input_sources: &mut Vec<Region>,
        exported: &mut ExportedOutputRegions,
    ) {
        let bound = captures.join(std::mem::take(incoming));
        if is_input {
            self.checker.typed.regions.push(RegionFact::equality(
                self.regions.root,
                witness,
                target,
                bound,
            ));
            exported.input_bounds.insert(target, bound);
            exported.param_replacements.insert(target, bound);
        } else {
            self.require_predicate(witness, Predicate::Region(target, bound));
        }
        self.bind_input_sources_to_target(captures, exported, input_sources, bound, witness);
        exported.replacements.insert(target, bound);
    }

    fn bind_shared_output_input(
        &mut self,
        captures: &CapturedRegions,
        flow: Option<&mut OutputSources>,
        (target, input, witness, storage): (Region, NonZeroU32, Site, bool),
        incoming: &mut Vec<Region>,
        exported: &mut ExportedOutputRegions,
    ) -> Result<()> {
        if incoming.is_empty() && !storage {
            self.require_predicate(witness, Predicate::Region(target, Region::Static));
        }
        // An inferred region in the callee's result is shared by its
        // invocations. Export the capture's outlives requirement to the
        // same region in the enclosing body.
        let bound = captures.join_input(Some(input), std::mem::take(incoming));
        if storage && let Some(flow) = flow {
            self.forward_static_storage(flow, (target, bound), captures, witness)?;
            if !flow.visit_region_parameters(&self.checker.typed, target, |ty| {
                captures.parameter_bound(ty, bound, witness);
            }) {
                return Err(self.checker.error(
                    self.regions.root,
                    "closure result region work budget exhausted",
                ));
            }
        }
        self.require_predicate(witness, Predicate::Region(target, bound));
        exported.input_bounds.insert(target, bound);
        exported.replacements.insert(target, bound);
        exported.replacements.insert(Region::Pending(input), bound);
        Ok(())
    }

    fn bind_input_sources_to_target(
        &mut self,
        captures: &CapturedRegions,
        exported: &mut ExportedOutputRegions,
        input_sources: &mut Vec<Region>,
        target: Region,
        source: Site,
    ) {
        for input_region in input_sources.drain(..) {
            let bound = *exported
                .input_bounds
                .entry(input_region)
                .or_insert_with(|| {
                    let slot = captures.join(Vec::new());
                    self.checker.typed.regions.push(RegionFact::equality(
                        self.regions.root,
                        source,
                        input_region,
                        slot,
                    ));
                    exported.param_replacements.insert(input_region, slot);
                    exported.replacements.entry(input_region).or_insert(slot);
                    slot
                });
            captures.storage_write(bound, target, source);
        }
    }

    fn object_borrow_fallback(
        scope: &Scope,
        captures: &CapturedRegions,
        replacements: &HashMap<Region, Region>,
        object_borrow: Option<(Region, Region)>,
        target: Region,
    ) -> Option<Region> {
        let (object, borrow) = object_borrow?;
        (target == object).then_some(())?;
        replacements
            .get(&borrow)
            .copied()
            .or_else(|| {
                scope
                    .is_captured_storage(borrow, captures)
                    .then_some(borrow)
            })
            .filter(|region| matches!(region, Region::Bound { .. }))
    }

    fn bind_exported_output_target(
        &mut self,
        captures: &CapturedRegions,
        flow: Option<&mut OutputSources>,
        target: ExportTarget,
        (bounds, reference_bound): (&BorrowedOutputBounds<'_>, Option<(Region, Region)>),
        (contextual, source_context): (bool, bool),
        (incoming, input_sources, exported): (
            &mut Vec<Region>,
            &mut Vec<Region>,
            &mut ExportedOutputRegions,
        ),
    ) -> Result<()> {
        let from_static = incoming.contains(&Region::Static);
        incoming.retain(|region| *region != Region::Static);
        incoming.sort_unstable_by_key(|region| match *region {
            Region::Bound { index, .. } => index,
            _ => unreachable!(),
        });
        incoming.dedup();
        if let Some((Some(input), _)) = target.shared {
            self.bind_shared_output_input(
                captures,
                flow,
                (target.region, input, target.witness, target.storage),
                incoming,
                exported,
            )?;
            exported.has_storage |= target.storage;
            return Ok(());
        }
        // An inferred parameter can supply a lifetime of the returned
        // value, either alone or alongside a captured reference. Let
        // the caller choose their lifetimes and prove the outlives
        // edges. The input cannot introduce an independent universal.
        if target.shared.is_none()
            && (!incoming.is_empty() && (target.is_input || !input_sources.is_empty())
                || target.has_inferred_source)
        {
            self.bind_inferred_output_target(
                captures,
                (target.region, target.witness, target.is_input),
                incoming,
                input_sources,
                exported,
            );
            return Ok(());
        }
        let request = if source_context && target.shared.is_none() {
            bounds.requested
        } else {
            &[]
        };
        let caller_bound =
            contextual && self.caller_result_region(bounds.inferred, target.region, target.witness);
        let (bound, requested) = result_bound(
            captures,
            incoming,
            (target.region, target.witness),
            (request, reference_bound),
            from_static,
            (source_context || caller_bound) && target.shared.is_none(),
        );
        incoming.clear();
        exported.contextual_coercion |= requested;
        if !requested {
            self.require_predicate(target.witness, Predicate::Region(target.region, bound));
        }
        if target.shared.is_none() {
            exported.replacements.insert(target.region, bound);
        }
        Ok(())
    }

    fn export_borrowed_output(
        &mut self,
        output: Term,
        inputs: &mut [Term],
        (scope, captures, start): (&Scope, &CapturedRegions, &FactStart),
        (contextual, source_context, consuming): (bool, bool, bool),
        bounds: BorrowedOutputBounds<'_>,
        OutputBorrowFlow {
            inferred_inputs,
            mut flow,
            targets,
            mut shared_inputs,
        }: OutputBorrowFlow,
    ) -> Result<Term> {
        // An unconstrained closure may return a borrow through an exclusive
        // capture only if its other uses already make it consuming.
        let can_transfer = contextual
            || self
                .scratch
                .capture_uses
                .as_ref()
                .is_some_and(|uses| uses.moving && uses.consumes_capture());
        let mut exported = ExportedOutputRegions::default();
        let mut incoming = Vec::new();
        let mut bound_inputs = Vec::new();
        let mut input_sources = Vec::new();
        let mut seen_shared = HashSet::default();
        let mut dependent = Vec::new();
        shared_inputs.retain(|&(input, region, site)| {
            if self.is_result_input(input) {
                dependent.push((region, Some((Some(input), site))));
                return false;
            }
            true
        });
        let intermediate = self.intermediate_inputs(flow.as_mut(), &inferred_inputs, &targets)?;
        let reference_bound = bounds
            .contextual_reference
            .or_else(|| self.matched_result_bound(&intermediate, &targets, start.regions));
        let targets = dependent
            .into_iter()
            .chain(
                intermediate
                    .iter()
                    .copied()
                    .chain(targets)
                    .map(|region| (region, None)),
            )
            .chain(
                shared_inputs
                    .into_iter()
                    .map(|(_, region, site)| (region, Some((None, site)))),
            );
        for (target, shared) in targets {
            if shared.is_some() && !seen_shared.insert(target)
                || shared.is_none() && exported.replacements.contains_key(&target)
            {
                continue;
            }
            input_sources.clear();
            bound_inputs.clear();
            let storage = shared.and_then(|(input, _)| input).is_some_and(|input| {
                self.checker
                    .body_regions
                    .shared_closure_inputs
                    .as_deref()
                    .is_some_and(|inputs| inputs.is_storage(Region::Pending(input)))
            });
            let fixed = shared.is_none() && matches!(target, Region::Bound { .. });
            let mut witness = None;
            // An outer constructor can wrap a result-only argument,
            // such as Cow::Owned inside another enum. Follow its existing
            // outlives edges before choosing a caller lifetime below.
            let mut result_source = None;
            let mut collect = |region| {
                if result_source.is_none() && !bounds.result_arguments.is_empty() {
                    result_source = bounds.result_arguments.get(&region).copied();
                }
                if fixed && region == target {
                } else if shared.is_none()
                    && let Some(&bound) = exported.input_bounds.get(&region)
                {
                    incoming.push(bound);
                } else if scope.has_capture_origin(region, captures) {
                    incoming.push(region);
                } else if contextual
                    && shared.is_none()
                    && !fixed
                    && matches!(
                        region,
                        Region::Bound { depth: 0, index }
                            if (scope.imported()..captures.public_end()).contains(&index)
                    )
                {
                    if !bound_inputs.contains(&region) {
                        bound_inputs.push(region);
                    }
                } else {
                    if shared.is_none()
                        && region != target
                        && inferred_inputs.contains(&region)
                        && !input_sources.contains(&region)
                    {
                        input_sources.push(region);
                    }
                    let borrow = bounds.borrows.get(&region);
                    if let Some(borrow) = borrow {
                        witness.get_or_insert(borrow.site);
                    }
                    let exclusive = borrow.is_some_and(|borrow| borrow.mutable);
                    self.collect_captured_borrow_source(
                        region,
                        (scope, captures),
                        (
                            exclusive,
                            storage,
                            consuming,
                            shared.is_none(),
                            can_transfer,
                        ),
                        &mut incoming,
                    );
                }
            };
            if let Some(flow) = &mut flow {
                if !flow.visit(target, collect) {
                    return Err(self.checker.error(
                        self.regions.root,
                        "closure result region work budget exhausted",
                    ));
                }
            } else {
                collect(target);
            }
            if fixed {
                // The output names an enclosing lifetime. A captured place
                // can supply it if the forming body proves the outlives edge.
                let source = witness.unwrap_or(self.regions.root);
                if source_context {
                    for origin in incoming.drain(..) {
                        captures.storage_write(origin, target, source);
                    }
                } else {
                    incoming.clear();
                }
                self.bind_input_sources_to_target(
                    captures,
                    &mut exported,
                    &mut input_sources,
                    target,
                    source,
                );
                continue;
            }
            if incoming.is_empty()
                && input_sources.is_empty()
                && shared.is_none()
                && intermediate.contains(&target)
            {
                continue;
            }
            if shared.is_none() && !bound_inputs.is_empty() {
                // A quantified callback with an open result (such as an
                // unresolved projection under `for<'de>`) can return a
                // borrow derived from its own higher-ranked input binder.
                // Anchor the body's local lifetime to that binder without
                // exporting it as a caller capture join.
                if let &[bound] = bound_inputs.as_slice() {
                    let source = witness.unwrap_or(self.regions.root);
                    self.require_predicate(source, Predicate::Region(target, bound));
                    exported.contextual_coercion = true;
                    exported.replacements.insert(target, bound);
                }
                incoming.clear();
                continue;
            }
            if incoming.is_empty() {
                incoming.extend(Self::object_borrow_fallback(
                    scope,
                    captures,
                    &exported.replacements,
                    bounds.object_borrow,
                    target,
                ));
            }
            let is_input = inferred_inputs.contains(&target);
            if shared.is_none()
                && witness.is_none()
                && incoming.is_empty()
                && input_sources.is_empty()
                && !is_input
                && let Some(source) =
                    result_source.or_else(|| bounds.result_arguments.get(&target).copied())
            {
                // The call's result-only argument can use a region chosen
                // by the closure's caller. Its local proof still owes
                // the call's outlives requirements.
                let bound = captures.join(Vec::new());
                self.require_predicate(source, Predicate::Region(target, bound));
                exported.replacements.insert(target, bound);
                continue;
            }
            let has_inferred_source = shared.is_none()
                && !input_sources.is_empty()
                && reference_bound.is_none_or(|(local, _)| local != target);
            // A call can produce a borrowed value through one of the
            // captured or inferred inputs. Its outlives edges must reach
            // those inputs before they can supply the public result.
            let witness = witness
                .or(shared.map(|(_, site)| site))
                .or_else(|| bounds.inferred.get(&target).copied())
                .or_else(|| {
                    (!incoming.is_empty() || has_inferred_source).then_some(self.regions.root)
                });
            let Some(witness) = witness else {
                incoming.clear();
                continue;
            };
            self.bind_exported_output_target(
                captures,
                flow.as_mut(),
                ExportTarget {
                    region: target,
                    witness,
                    shared,
                    storage,
                    is_input,
                    has_inferred_source,
                },
                (&bounds, reference_bound),
                (contextual, source_context),
                (&mut incoming, &mut input_sources, &mut exported),
            )?;
        }
        if !exported.param_replacements.is_empty() {
            for input in inputs {
                self.scratch.substitutions.reset();
                *input = self.rewrite_output_signature(*input, &exported.param_replacements)?;
            }
        }
        self.rewrite_borrowed_output(
            output,
            &exported.replacements,
            exported.has_storage.then_some(start.regions),
            exported.contextual_coercion,
        )
    }

    fn rewrite_borrowed_output(
        &mut self,
        output: Term,
        replacements: &HashMap<Region, Region>,
        storage: Option<usize>,
        contextual_coercion: bool,
    ) -> Result<Term> {
        if replacements.is_empty() {
            return Ok(output);
        }
        if let Some(start) = storage {
            self.bind_output_storage_regions(start, replacements)?;
        }
        self.scratch.substitutions.reset();
        let exported = self.rewrite_output_signature(output, replacements)?;
        if contextual_coercion {
            // Apply the ordinary result variance, including equality for
            // invariant storage. The public callable still checks its
            // exact associated result type at the call.
            self.scratch.region_coercions.push((
                self.regions.root,
                output,
                exported,
                RegionCoercion::SameShape,
            ));
        }
        Ok(exported)
    }

    fn contextual_reference_result(
        &mut self,
        scope: &Scope,
        expected: Term,
        output: Term,
    ) -> Option<(Region, Region)> {
        // A static reference can use the ambient lifetime requested by the
        // caller. Only its outer borrow varies, not the referent's storage.
        let (_, Some(Shape::Reference(_, requested, _))) = self.shape(expected) else {
            return None;
        };
        if !scope.is_contextual_region(requested) {
            return None;
        }
        let (_, Some(Shape::Reference(_, local @ Region::Pending(_), _))) = self.shape(output)
        else {
            return None;
        };
        Some((local, requested))
    }

    fn bind_output_storage_regions(
        &mut self,
        start: usize,
        replacements: &HashMap<Region, Region>,
    ) -> FactResult<()> {
        // The stored field shares a lifetime with the assignment. Retain the
        // local variable's proof while binding the environment field to it.
        let inputs = self
            .checker
            .body_regions
            .shared_closure_inputs
            .as_deref()
            .ok_or(Missing("shared closure inputs"))?;
        for fact in &mut self.checker.typed.regions[start..] {
            if let RegionFact::ClosureArgument {
                body,
                shared,
                local,
            } = fact
                && *body == self.regions.root
                && inputs.is_storage(Region::Pending(*shared))
                && let Some(&bound) = replacements.get(&Region::Pending(*shared))
            {
                *local = RegionFact::pack_region(bound);
            }
        }
        Ok(())
    }

    fn borrowed_output_object(&mut self, output: Term) -> Option<(Region, Region)> {
        let (_, Some(Shape::Reference(_, borrow, referent))) = self.shape(output) else {
            return None;
        };
        let (_, Some(Shape::Object(object @ Region::Pending(_), _))) = self.shape(referent) else {
            return None;
        };
        Some((object, borrow))
    }

    fn anchor_contextual_requirements(
        &mut self,
        flow: &mut OutputSources,
        scope: &Scope,
        captures: &CapturedRegions,
        transfers: Option<&HashMap<Region, ResultBorrow>>,
    ) -> Result<()> {
        let source = self.regions.root;
        let uses = self
            .scratch
            .capture_uses
            .as_mut()
            .filter(|uses| !uses.moving);
        let mut borrows = uses.and_then(|uses| uses.borrows.as_mut());
        let mut anchors = HashSet::default();
        let mut paths = Vec::new();
        if (captures.has_inferred_origins() || scope.has_contextual_regions())
            && let Some(borrows) = &borrows
        {
            anchors.extend(borrows.anchors.values().copied());
        }
        flow.visit_enclosing_targets(|flow, target| {
            if target != Region::Static && !scope.is_captured_storage(target, captures) {
                return Ok(());
            }
            let inferred_target =
                captures.inferred_origin(target) || scope.is_contextual_region(target);
            if !flow.visit_while(target, |region| {
                if region != target && scope.is_captured_storage(region, captures) {
                    if inferred_target
                        || captures.inferred_origin(region)
                        || scope.is_contextual_region(region)
                        || scope.is_contextual_region(target)
                    {
                        // Check constraints on the enclosing inference
                        // variables in their owning body.
                        captures.storage_write(region, target, source);
                    }
                    return false;
                }
                if let Some(borrows) = &mut borrows {
                    // A consuming callback can forward an exclusive capture
                    // to a call with an enclosing lifetime even if it returns ().
                    let transfer = transfers
                        .and_then(|map| map.get(&region))
                        .is_some_and(|borrow| borrow.mutable);
                    if (inferred_target || transfer)
                        && let Some(&path) = borrows.origins.get(&region)
                    {
                        if transfer {
                            paths.push(path);
                        }
                        let anchor = *borrows
                            .anchors
                            .entry(path)
                            .or_insert_with(|| captures.reserve_borrow());
                        captures.storage_write(anchor, target, source);
                        // A reborrow also depends on its reference value.
                        // Prove the capture loan and the lifetime of the
                        // original reference in the forming body.
                        return matches!(region, Region::Pending(_));
                    }
                    if inferred_target && anchors.contains(&region) {
                        captures.storage_write(region, target, source);
                        return false;
                    }
                }
                true
            }) {
                return Err(self
                    .checker
                    .error(source, "closure result region work budget exhausted"));
            }
            Ok(())
        })?;
        if let Some(uses) = self.scratch.capture_uses.as_mut() {
            for path in paths {
                uses.transfer_scoped_loan(path);
            }
        }
        Ok(())
    }

    fn forward_finished_contextual_requirements(
        &self,
        scope: &Scope,
        captures: &CapturedRegions,
        flow: &mut OutputSources,
        nested: bool,
    ) -> Result<()> {
        let source = self.regions.root;
        // The parent chose each contextual lifetime. Prove bounds such
        // as T: 'scope there, just as for stored borrows.
        if flow.visit_contextual_parameters(
            &self.checker.typed,
            scope.lexical()..scope.imported(),
            |ty, target| captures.parameter_bound(ty, target, source),
        ) && captures.forward_finished_requirements(flow, scope, source, nested)
        {
            Ok(())
        } else {
            Err(self
                .checker
                .error(source, "closure result region work budget exhausted"))
        }
    }

    // A shared capture can be lent for an enclosing lifetime even when
    // the callback is invoked repeatedly. A child closure passed to a
    // scoped call carries this requirement in its environment type. Use
    // the loan at formation, leaving owned and exclusive captures subject
    // to the body's receiver and place checks.
    fn anchor_shared_captures(
        &mut self,
        flow: &mut OutputSources,
        scope: &Scope,
        captures: &CapturedRegions,
        targets: std::ops::Range<u32>,
    ) -> Result<()> {
        let source = self.regions.root;
        let uses = self
            .scratch
            .capture_uses
            .as_mut()
            .ok_or(Missing("closure capture uses"))?;
        let mut transfers = Vec::new();
        flow.visit_enclosing_targets(|flow, target| {
            if !matches!(target, Region::Bound { depth: 0, index } if targets.contains(&index)) {
                return Ok(());
            }
            let consuming_context = scope.consuming && scope.is_contextual_region(target);
            if !flow.visit_while(target, |region| {
                if region == target {
                    return true;
                }
                if let Some(&path) = uses.borrows.as_ref().and_then(|b| b.origins.get(&region)) {
                    let shared = uses.shared_capture(path);
                    if (shared || consuming_context)
                        && let Some(borrows) = &mut uses.borrows
                    {
                        if !shared {
                            transfers.push(path);
                        }
                        let anchor = *borrows
                            .anchors
                            .entry(path)
                            .or_insert_with(|| captures.reserve_borrow());
                        captures.storage_write(anchor, target, source);
                        return false;
                    }
                }
                matches!(region, Region::Pending(_))
            }) {
                return Err(self
                    .checker
                    .error(source, "closure input region work budget exhausted"));
            }
            Ok(())
        })?;
        for path in transfers {
            uses.transfer_scoped_loan(path);
        }
        Ok(())
    }

    fn anchor_input_borrows(
        &mut self,
        flow: &mut OutputSources,
        scope: &Scope,
        captures: &CapturedRegions,
        borrows: bool,
    ) -> Result<()> {
        let source = self.regions.root;
        let slots = scope.imported()..captures.public_end();
        let uses = self
            .scratch
            .capture_uses
            .as_mut()
            .ok_or(Missing("closure capture uses"))?;
        let mut anchors = uses
            .borrows
            .as_ref()
            .map(|borrows| borrows.anchors.values().copied().collect::<HashSet<_>>())
            .unwrap_or_default();
        // The local lifetime is chosen by the caller of this closure. An
        // input's implied upper bound supplies an enclosing lifetime against
        // which the forming body can prove the captured borrow.
        let complete = flow.visit_input_bounds(
            &self.checker.typed,
            slots,
            |ty, upper_bound| captures.parameter_bound(ty, upper_bound, source),
            |formal, upper_bound, region| {
                if region == formal {
                    return true;
                }
                if !borrows {
                    return matches!(region, Region::Pending(_));
                }
                if matches!(region, Region::Static | Region::Erased) {
                    return false;
                }
                if scope.is_captured_storage(region, captures) || anchors.contains(&region) {
                    if region != upper_bound {
                        captures.storage_write(region, upper_bound, source);
                    }
                    return false;
                }
                if !uses.moving
                    && let Some(borrows) = &mut uses.borrows
                    && let Some(&path) = borrows.origins.get(&region)
                {
                    let anchor = *borrows
                        .anchors
                        .entry(path)
                        .or_insert_with(|| captures.reserve_borrow());
                    anchors.insert(anchor);
                    captures.storage_write(anchor, upper_bound, source);
                    uses.transfer_scoped_loan(path);
                    return false;
                }
                matches!(region, Region::Pending(_))
            },
        );
        if !complete {
            return Err(self
                .checker
                .error(source, "closure input region work budget exhausted"));
        }
        Ok(())
    }

    pub(super) fn anchor_closure_inputs(
        &mut self,
        signature: Term,
        scope: &Scope,
        captures: &CapturedRegions,
        start: &FactStart,
        unfinished: bool,
    ) -> Result<Term> {
        if !self.checker.for_lowir {
            return Ok(signature);
        }
        let nested = self.closure_lexical.as_ref().is_some_and(|lexical| {
            lexical.enclosing.is_some() && (scope.lexical() != 0 || captures.has_imports())
        });
        // A nested closure can still have an open result when a call in
        // its body requires two inherited lifetimes to agree. Forward those
        // requirements while the creator's proof is still available.
        let forward = nested
            || !unfinished && (scope.has_contextual_regions() || captures.has_inferred_origins());
        let source = self.regions.root;
        let typed = &self.checker.typed;
        let uses = self.scratch.capture_uses.as_deref();
        let shared_targets = if nested && scope.lexical() != 0 {
            Some(0..scope.imported())
        } else if !unfinished && scope.has_contextual_regions() {
            Some(scope.lexical()..scope.imported())
        } else {
            None
        };
        let shared = shared_targets.is_some()
            && uses.is_some_and(|uses| {
                !uses.moving
                    && uses
                        .borrows
                        .as_ref()
                        .is_some_and(|borrows| !borrows.origins.is_empty())
            });
        let slots = scope.imported()..captures.public_end();
        let borrows = uses.is_some_and(|uses| uses.borrows.is_some())
            || captures.has_imports()
            || scope.lexical() != 0;
        let quantified = slots.start != 0 && !slots.is_empty() && uses.is_some()
            && (borrows || typed.contracts.uses[start.uses..].iter().any(|&(owner, _, predicate)| {
                owner == source && matches!(predicate, Predicate::Type(ty, _) if typed.types.has_parameters(ty))
            }));
        if !forward && !shared && !quantified {
            return Ok(signature);
        }
        let (
            root,
            Some(Shape::Function {
                binders,
                parameters,
                result,
                abi,
                unsafe_,
                variadic,
            }),
        ) = self.shape(signature)
        else {
            unreachable!()
        };
        let crate_data = &mut self.checker.typed;
        let terms = &mut self.scratch.terms;
        // Build the predecessor index once. Type bounds can require a
        // captured field to outlive a scope even without a borrow in the
        // result, as when passing a closure or casting to a trait object.
        let mut flow = OutputSources::new(
            crate_data,
            (source, binders),
            &crate_data.regions[start.regions..],
            &crate_data.contracts.uses[start.uses..],
            true,
        );
        if quantified {
            for index in 0..terms.list_len(&crate_data.types, root, parameters) {
                let input = terms.list_child(&crate_data.types, root, parameters, index);
                if let Some(input) =
                    terms
                        .finish_known(&mut crate_data.types, input)
                        .map_err(|failure| {
                            self.checker
                                .graph
                                .type_diagnostic(source, failure.message())
                        })?
                {
                    flow.assume_input(crate_data, input, source);
                }
            }
        }
        if unfinished {
            self.add_pending_capture_bounds(&mut flow);
            self.add_pending_region_coercions(&mut flow)?;
        }
        flow.index();
        if shared && let Some(targets) = shared_targets {
            self.anchor_shared_captures(&mut flow, scope, captures, targets)?;
        }
        if quantified {
            self.anchor_input_borrows(&mut flow, scope, captures, borrows)?;
        }
        if forward {
            self.forward_finished_contextual_requirements(scope, captures, &mut flow, nested)?;
        }
        let end = captures.end();
        if end == binders {
            return Ok(signature);
        }
        self.universal_slots = end;
        let store = &mut self.checker.typed.types;
        let terms = &mut self.scratch.terms;
        let inputs: Vec<_> = (0..terms.list_len(store, root, parameters))
            .map(|index| terms.list_child(store, root, parameters, index))
            .collect();
        Ok(terms.structure(
            store,
            Shape::Function {
                binders: end,
                parameters: List::EMPTY,
                result,
                abi,
                unsafe_,
                variadic,
            },
            &inputs,
        ))
    }

    fn add_pending_capture_bounds(&self, flow: &mut OutputSources) {
        let typed = &self.checker.typed;
        let terms = &self.scratch.terms;
        for &(site, item) in &self.scratch.generic_items {
            let item = terms.find_root(item);
            let Some(Shape::Item(def, _, arguments, _)) = terms.shape(&typed.types, item) else {
                continue;
            };
            let Some(predicates) = self.scratch.generic_predicates.get(&(site, def)) else {
                continue;
            };
            let arguments = terms.item_arguments(&typed.types, item, arguments);
            for &predicate in predicates {
                let Predicate::Type(subject, target) = predicate else {
                    continue;
                };
                let Shape::Parameter(parameter, _) = typed.types.get(subject) else {
                    continue;
                };
                let Some(Argument::Type(argument)) =
                    self.function_argument(def, arguments, parameter)
                else {
                    continue;
                };
                let Some(Shape::Closure(_, _, _, storage)) =
                    terms.shape(&typed.types, terms.find_root(argument))
                else {
                    continue;
                };
                let storage = terms.find_root(storage);
                let Some(Shape::Tuple(fields)) = terms.shape(&typed.types, storage) else {
                    continue;
                };
                // The region of a borrowed capture is known at formation,
                // even when the referent's type still belongs to the parent.
                for index in 0..terms.list_len(&typed.types, storage, fields) {
                    let field = terms.list_child(&typed.types, storage, fields, index);
                    if let Some(Shape::Reference(_, origin, _)) =
                        terms.shape(&typed.types, terms.find_root(field))
                    {
                        flow.require_region(site, origin, target);
                    }
                }
            }
        }
    }

    fn anchor_capture_writes(
        &mut self,
        flow: &mut OutputSources,
        (scope, captures): (&Scope, &CapturedRegions),
        sources: &HashMap<Region, ResultBorrow>,
        writes: Vec<(Region, Site)>,
    ) -> Result<()> {
        let Some(uses) = self.scratch.capture_uses.as_mut() else {
            return Ok(());
        };
        let mut targets = HashSet::default();
        let mut paths = Vec::new();
        for (target, site) in writes {
            if !targets.insert(target) {
                continue;
            }
            let borrows = uses.borrows.as_mut().ok_or(Missing("borrows"))?;
            if !flow.visit_while(target, |region| {
                // The forming body already owns this captured lifetime.
                // Its incoming requirements are proved where they arise.
                if region == target {
                    return true;
                }
                if scope.is_captured_storage(region, captures) {
                    captures.storage_write(region, target, site);
                    return false;
                }
                let Some(&path) = borrows.origins.get(&region) else {
                    return true;
                };
                let anchor = *borrows
                    .anchors
                    .entry(path)
                    .or_insert_with(|| captures.reserve_borrow());
                captures.storage_write(anchor, target, site);
                if sources.get(&region).is_some_and(|borrow| borrow.mutable) {
                    paths.push(path);
                }
                true
            }) {
                return Err(self
                    .checker
                    .error(site, "closure storage region work budget exhausted"));
            }
            for path in paths.drain(..) {
                uses.transfer_loan(path);
            }
        }
        Ok(())
    }

    fn collect_result_reborrows(
        &mut self,
        borrows: &mut HashMap<Region, ResultBorrow>,
        consuming: bool,
    ) {
        let Some(uses) = &mut self.scratch.capture_uses else {
            return;
        };
        let terms = &self.scratch.terms;
        let types = &self.checker.typed.types;
        for &(source, adjustment, _) in &self.scratch.adjustments {
            if let PendingAdjustment::Value(Adjustment::Reborrow(borrow, _)) = adjustment
                && let Some(Shape::Reference(mutable, region, _)) = terms.shape(types, borrow)
                && (!mutable || consuming)
                && let Some(path) = uses.reborrow_path(source)
            {
                uses.borrows
                    .get_or_insert_with(Box::default)
                    .origins
                    .insert(region, path);
                borrows.insert(
                    region,
                    ResultBorrow {
                        site: source,
                        mutable,
                    },
                );
            }
        }
    }

    pub(super) fn pending_signature_regions(&mut self, term: Term) -> Vec<Region> {
        self.signature_regions(term, |region| matches!(region, Region::Pending(_)))
    }

    fn output_signature_regions(
        &self,
        term: Term,
        includes: impl Fn(Region) -> bool,
    ) -> Result<Vec<Region>> {
        // Free lifetimes in a returned callable's signature also cross this
        // body boundary, even when they do not occur in its environment.
        let mut walk = Walk::signature_export();
        let mut found = Vec::new();
        visit_component_regions(
            &self.checker.typed,
            &self.scratch.terms,
            &mut walk,
            term,
            |region| {
                if includes(region) {
                    found.push(region);
                }
            },
        );
        if walk.exhausted {
            return Err(self.checker.error(
                self.regions.root,
                "closure result region work budget exhausted",
            ));
        }
        Ok(found)
    }

    pub(super) fn signature_regions(
        &mut self,
        term: Term,
        includes: impl Fn(Region) -> bool,
    ) -> Vec<Region> {
        let mut found = Vec::new();
        visit_component_regions(
            &self.checker.typed,
            &self.scratch.terms,
            &mut self.scratch.region_types,
            term,
            |region| {
                if includes(region) {
                    found.push(region);
                }
            },
        );
        found
    }

    // The caller can determine an argument of an opaque or nominal
    // result after a closure returns. Move known lifetimes across the
    // binder while keeping its inference variables shared.
    pub(super) fn rescope_closure_application(
        &mut self,
        result: Shape<Term>,
        regions: List,
        arguments: &[Argument],
    ) -> Term {
        let types = &mut self.checker.typed.types;
        let terms = &mut self.scratch.terms;
        match result {
            Shape::Aggregate(def, index, ..) => {
                terms.nominal(types, def, index, regions, arguments)
            }
            Shape::Opaque(owner, flags, ..) => {
                terms.opaque(types, owner, flags, regions, arguments)
            }
            _ => unreachable!(),
        }
    }

    pub(super) fn rewrite_deferred_regions(
        &mut self,
        term: Term,
        replacements: &HashMap<Region, Region>,
        rewritten: &mut HashMap<Term, Term>,
    ) -> Term {
        let (term, shape) = self.shape(term);
        if let Some(ty) = term.concrete() {
            return self
                .scratch
                .substitutions
                .rewrite(&mut self.checker.typed.types, ty, 0, &|region, depth| {
                    replacements
                        .get(&region)
                        .map_or(region, |&bound| shift(bound, depth))
                })
                .into();
        }
        if let Some(&mapped) = rewritten.get(&term) {
            return mapped;
        }
        let (shape, inputs) = match shape {
            Some(Shape::Reference(mutable, region, child)) => (
                Shape::Reference(
                    mutable,
                    replacements.get(&region).copied().unwrap_or(region),
                    self.rewrite_deferred_regions(child, replacements, rewritten),
                ),
                Vec::new(),
            ),
            Some(Shape::Tuple(list)) => {
                let types = &self.checker.typed.types;
                let mut inputs: Vec<_> = (0..self.scratch.terms.list_len(types, term, list))
                    .map(|index| self.scratch.terms.list_child(types, term, list, index))
                    .collect();
                for child in &mut inputs {
                    *child = self.rewrite_deferred_regions(*child, replacements, rewritten);
                }
                (Shape::Tuple(List::EMPTY), inputs)
            }
            Some(Shape::Array(child, length)) => (
                Shape::Array(
                    self.rewrite_deferred_regions(child, replacements, rewritten),
                    length,
                ),
                Vec::new(),
            ),
            Some(Shape::DependentArray(child, length)) => (
                Shape::DependentArray(
                    self.rewrite_deferred_regions(child, replacements, rewritten),
                    length,
                ),
                Vec::new(),
            ),
            Some(Shape::Closure(id, signature, arguments, storage)) => {
                // Map the captured storage in the enclosing scope. The
                // callable's pending signature has its own binder.
                let env = self.rewrite_deferred_regions(storage, replacements, rewritten);
                if env == storage {
                    return term;
                }
                (Shape::Closure(id, signature, arguments, env), Vec::new())
            }
            Some(
                result @ (Shape::Aggregate(_, _, regions, arguments)
                | Shape::Opaque(_, _, regions, arguments)),
            ) => {
                let mut regions = self.checker.typed.types.region_lists.get(regions).to_vec();
                for region in &mut regions {
                    if let Some(&bound) = replacements.get(region) {
                        *region = bound;
                    }
                }
                let mut arguments = self.scratch.terms.deferred_arguments(arguments).to_vec();
                for argument in &mut arguments {
                    if let Argument::Type(ty) = argument {
                        *ty = self.rewrite_deferred_regions(*ty, replacements, rewritten);
                    }
                }
                let regions = self.checker.typed.types.region_lists.intern(&regions);
                let mapped = self.rescope_closure_application(result, regions, &arguments);
                rewritten.insert(term, mapped);
                return mapped;
            }
            _ => return term,
        };
        let mapped = self
            .scratch
            .terms
            .structure(&mut self.checker.typed.types, shape, &inputs);
        rewritten.insert(term, mapped);
        mapped
    }

    fn borrow_result_flow(
        &mut self,
        start: &FactStart,
        binders: u32,
        borrows: &HashMap<Region, ResultBorrow>,
        (targets, names_enclosing, object_result): (&[Region], bool, bool),
    ) -> Result<Option<OutputSources>> {
        let pending_target = targets
            .iter()
            .any(|region| matches!(region, Region::Pending(_)));
        if (pending_target || names_enclosing) && self.has_open_callable_traits() {
            // An implementation header can equate a lifetime of the result
            // with one of its sources, as `impl<'a> Conv<&'a u8> for &'a [u8]`
            // does. Select the goals the body already determines, as rustc
            // does before it reads a closure's region constraints. When the
            // creator's declared type names the result's lifetime, the
            // creator proves the same equality. The receiver and borrow edges
            // that lead to it are gone once the body is finished.
            self.prepare_trait_assumptions()?;
            self.advance_callable_traits()?;
        }
        if self.checker.for_lowir
            && !self.checker.inspect_traits
            && self.checker.graph.has_source_sysroot()
            && pending_target
        {
            self.settle_output_projection_equations(targets)?;
        }
        let typed = &self.checker.typed;
        let facts = &typed.regions[start.regions..];
        let predicates = &typed.contracts.uses[start.uses..];
        let pattern_origins = self.scratch.selection.borrow_origins();
        let pattern_places = self.scratch.selection.borrow_places();
        if self.scratch.region_coercions.is_empty()
            && self.scratch.method_calls.is_empty()
            && predicates.is_empty()
            && pattern_origins.is_empty()
            && pattern_places.is_empty()
            && borrows.is_empty()
            && facts
                .iter()
                .all(|fact| matches!(fact, RegionFact::Variable { .. }))
        {
            return Ok(None);
        }
        let mut flow = OutputSources::new(
            typed,
            (self.regions.root, binders),
            facts,
            predicates,
            object_result,
        );
        for &(site, origin, borrow) in pattern_origins {
            flow.provenance(site, origin, borrow);
        }
        if !borrows.is_empty()
            || !pattern_places.is_empty()
            || self
                .scratch
                .method_calls
                .iter()
                .any(|call| call.receiver_borrow().is_some())
        {
            self.add_place_borrow_sources(facts, &mut flow);
        }
        self.add_pending_region_coercions(&mut flow)?;
        flow.index();
        Ok(Some(flow))
    }

    fn add_pending_region_coercions(&mut self, flow: &mut OutputSources) -> Result<()> {
        let graph = self.checker.graph;
        let typed = &mut self.checker.typed;
        for (site, actual, expected, kind) in self.scratch.region_coercions.iter().copied().chain(
            self.scratch
                .method_calls
                .iter()
                .filter_map(methods::PendingMethodCall::region_coercion),
        ) {
            let terms = &mut self.scratch.terms;
            let known = |terms: &mut Terms, types: &mut Types, term| {
                terms
                    .finish_known(types, term)
                    .map_err(|failure| graph.type_diagnostic(site, failure.message()))
            };
            let (known_actual, known_expected) = (
                known(terms, &mut typed.types, actual)?,
                known(terms, &mut typed.types, expected)?,
            );
            if let (Some(actual), Some(expected)) = (known_actual, known_expected) {
                flow.coercion(typed, self.regions.root, site, actual, expected, kind);
            } else {
                // Borrowed outputs can have known region-bearing structure
                // while an unrelated portion of their type is inferred later.
                flow.open_coercion(typed, terms, site, actual, expected, kind);
            }
        }
        Ok(())
    }

    fn add_place_borrow_sources(&self, facts: &[RegionFact], flow: &mut OutputSources) {
        // Output inference runs before the place proof builds the CFG.
        // Use the selected reference projections of each borrowed place.
        let dereferences: HashMap<_, _> = self
            .scratch
            .operations
            .iter()
            .filter_map(|(site, op)| {
                matches!(
                    op,
                    PendingOp::Known(
                        Operation::Dereference(..)
                            | Operation::DerefCall(..)
                            | Operation::FieldDeref(..)
                            | Operation::IndexDeref(..)
                            | Operation::MethodDeref(..)
                            | Operation::IndexCall(..)
                    )
                )
                .then_some((*site, op))
            })
            .collect();
        let types = &self.checker.typed.types;
        let terms = &self.scratch.terms;
        let explicit = facts.iter().filter_map(|&fact| {
            let RegionFact::Variable {
                body,
                source: site,
                region,
                origin: RegionOrigin::ExpressionBorrow,
            } = fact
            else {
                return None;
            };
            if body != self.regions.root {
                return None;
            }
            match self.checker.syntax(site) {
                Syntax::Unary(UnaryOp::Borrow | UnaryOp::BorrowMut, operand) => {
                    Some((site, region, site.child(operand), 0, None))
                }
                _ => None,
            }
        });
        let implicit = self.scratch.method_calls.iter().filter_map(|call| {
            let (site, borrow, count) = call.receiver_borrow()?;
            let chain = match dereferences.get(&site).copied() {
                Some(&PendingOp::Known(Operation::MethodDeref(_, first, steps))) => {
                    Some((first, steps))
                }
                None => None,
                _ => return None,
            };
            let Some(Shape::Reference(_, region, _)) = terms.shape(types, terms.find_root(borrow))
            else {
                return None;
            };
            match self.checker.syntax(site) {
                Syntax::MethodCall(operand, ..) | Syntax::GenericMethodCall(operand, ..) => {
                    Some((site, region, site.child(operand), count, chain))
                }
                _ => None,
            }
        });
        let pattern_places = self
            .scratch
            .selection
            .borrow_places()
            .iter()
            .map(|&(site, region, subject)| (site, region, subject, 0, None));
        let mut nodes = None::<HashMap<Site, Term>>;
        let mut sources = PlaceSources {
            types,
            terms,
            steps: &self.scratch.deref_steps,
            references: Vec::new(),
        };
        for (site, mut region, operand, count, chain) in
            explicit.chain(implicit).chain(pattern_places)
        {
            let mut place = self.transparent(operand);
            let mut ty_at = |site| {
                nodes
                    .get_or_insert_with(|| self.scratch.nodes.iter().copied().collect())
                    .get(&site)
                    .copied()
            };
            if let Some((first, steps)) = chain {
                // Match the selected method receiver: the overloaded
                // steps come before its trailing reference dereferences.
                let base = (sources.steps[first as usize].references() != 0)
                    .then(|| ty_at(place))
                    .flatten();
                let Some(input) =
                    sources.through_chain(flow, (site, site), region, base, (first, steps, count))
                else {
                    continue;
                };
                region = input;
            } else if count != 0
                && !sources.follow_references(flow, site, region, ty_at(place), count)
            {
                continue;
            }
            loop {
                let (base, unary) = match self.checker.syntax(place) {
                    Syntax::Unary(UnaryOp::Deref, base) => (base, true),
                    Syntax::Field(base, _) | Syntax::Index(base, _) => (base, false),
                    _ => break,
                };
                let base = self.transparent(place.child(base));
                let trailing = if unary {
                    0
                } else {
                    self.checker
                        .typed
                        .autoderefs
                        .get(&place)
                        .copied()
                        .unwrap_or(0)
                };
                match dereferences.get(&place).copied() {
                    Some(&PendingOp::Known(Operation::Dereference(ty))) if unary => {
                        if !sources.follow_references(flow, site, region, Some(ty), 1) {
                            break;
                        }
                    }
                    Some(&PendingOp::Known(op)) => {
                        let (first, count, index) = match op {
                            Operation::DerefCall(first) => (first, 1, None),
                            Operation::FieldDeref(_, first, count)
                            | Operation::IndexDeref(first, count, _) => (first, count, None),
                            Operation::IndexCall(_, signature, first, count) => {
                                (first, count, Some(signature))
                            }
                            _ => break,
                        };
                        if let Some(signature) = index {
                            let Some(input) = sources.through_trait(flow, place, signature, region)
                            else {
                                break;
                            };
                            region = input;
                        }
                        let needs_base = if count == 0 {
                            trailing != 0
                        } else {
                            sources.steps[first as usize].references() != 0
                        };
                        let Some(input) = sources.through_chain(
                            flow,
                            (site, place),
                            region,
                            if needs_base { ty_at(base) } else { None },
                            (first, count, trailing),
                        ) else {
                            break;
                        };
                        region = input;
                    }
                    None if !unary => {
                        if trailing != 0
                            && !sources.follow_references(flow, site, region, ty_at(base), trailing)
                        {
                            break;
                        }
                    }
                    _ => break,
                }
                place = base;
            }
        }
    }
}
