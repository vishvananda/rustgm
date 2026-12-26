use super::{
    Argument, Body, CallTrait, CalleeAdjustment, CalleeDemand, Children, HashMap, Missing,
    NodeLink, NonZeroU32, Predicate, Region, RegionFact, RegionOrigin, Relation, Result, Shape,
    Site, Term, TypeId, Types, Value, declarations, store,
};
use crate::names::types::FactResult;
use crate::names::types::regions::quantified::Clause;
use crate::names::types::terms::Failure;
use declarations::traits::{Application, EquationMatchWork, Goal, Outcome};

#[derive(Default)]
pub(in crate::names::types::body) struct BoundCallWork {
    equation: EquationMatchWork,
    invocations: Vec<Invocation>,
    opaque: Vec<OpaqueCall>,
    inputs: Vec<Term>,
    alias_source: Option<Site>,
    comparing: bool,
    object_signatures: HashMap<TypeId, BoundCallable>,
}

impl BoundCallWork {
    pub(in crate::names::types::body) fn clear(&mut self) {
        self.invocations.clear();
        self.opaque.clear();
        self.alias_source = None;
        self.comparing = false;
        self.object_signatures.clear();
    }
}

#[derive(Clone, Copy)]
pub(super) struct BoundCallable {
    kind: CallTrait,
    signature: Shape<TypeId>,
    application: Application,
    rank: Option<NonZeroU32>,
    body_regions: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Opening {
    clause: Clause,
    input: store::List,
}

struct OpaqueCall {
    source: Site,
    subject: Term,
    signature: Term,
    kind: CallTrait,
    retained: bool,
}

struct Invocation {
    source: Site,
    signature: Term,
    borrow: Option<Term>,
    arguments: Option<NonZeroU32>,
    result_borrow: Option<Term>,
    opening: Opening,
    comparison: Option<store::List>,
}

pub(in crate::names::types::body) struct BoundCandidates {
    first: BoundCallable,
    others: Vec<BoundCallable>,
}

impl BoundCandidates {
    pub(in crate::names::types::body) fn signatures(
        &self,
    ) -> impl Iterator<Item = Shape<TypeId>> + '_ {
        std::iter::once(self.first.signature)
            .chain(self.others.iter().map(|candidate| candidate.signature))
    }
}

impl Body<'_, '_> {
    pub(super) fn call_operand_candidates(
        &mut self,
        site: Site,
        subject: TypeId,
        shape: Option<Shape<Term>>,
    ) -> Result<Option<(BoundCandidates, bool)>> {
        match shape {
            Some(Shape::Projection(member, ..)) => {
                self.prepare_local_result_contract(site, subject, member)?;
                Ok(self
                    .bound_call_signatures(site, subject)?
                    .map(|candidates| (candidates, false)))
            }
            Some(
                Shape::Parameter(..) | Shape::Reference(..) | Shape::Opaque(..) | Shape::Object(..),
            ) => Ok(self
                .bound_call_signatures(site, subject)?
                .map(|candidates| (candidates, false))),
            Some(Shape::Aggregate(..)) if self.checker.graph.has_source_sysroot() => Ok(self
                .boxed_call_signatures(site, subject.into())?
                .map(|candidates| (candidates, true))),
            _ => Ok(None),
        }
    }

    pub(super) fn boxed_call_signatures(
        &mut self,
        site: Site,
        owner: Term,
    ) -> Result<Option<BoundCandidates>> {
        let Some(payload) = self.box_payload(site, owner)? else {
            return Ok(None);
        };
        let (payload, shape) = self.shape(payload);
        let (Some(payload), Some(Shape::Object(..))) = (payload.concrete(), shape) else {
            return Ok(None);
        };
        self.prepare_object_contract(payload);
        self.bound_call_signatures(site, payload)
    }

    pub(super) fn validate_boxed_call(
        &mut self,
        site: Site,
        subject: TypeId,
        selected: BoundCallable,
    ) -> Result<()> {
        let (role, _) = selected.kind.source_method();
        let definition = self
            .checker
            .graph
            .role(role)
            .ok_or(Missing("language item"))?;
        self.checker.require_trait_environment(definition)?;
        let goal = Goal::from_application(
            &self.checker.typed.types,
            Application {
                definition,
                subject,
                ..selected.application
            },
        );
        if !matches!(self.prove_body_trait(site, &goal)?, Outcome::Proven(_)) {
            return Err(self.checker.error(site, declarations::traits::UNSATISFIED));
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn bound_call_signatures(
        &mut self,
        site: Site,
        subject: TypeId,
    ) -> Result<Option<BoundCandidates>> {
        let object = matches!(self.checker.typed.types.get(subject), Shape::Object(..));
        if object
            && let Some(first) = self
                .scratch
                .bound_calls
                .as_ref()
                .and_then(|work| work.object_signatures.get(&subject))
                .copied()
        {
            return Ok(Some(BoundCandidates {
                first,
                others: Vec::new(),
            }));
        }
        let mut selected: Option<BoundCandidates> = None;
        let mut positions = None;
        let mut last_tuple = None;
        let assumptions = &self.scratch.trait_work.assumptions;
        let ordinary = assumptions
            .for_subject(subject)
            .iter()
            .map(|&goal| (goal, 0, 0));
        let quantified = assumptions
            .quantified_receivers(&self.checker.typed.types, subject)
            .map(|(goal, binders)| (goal, binders, 1));
        for (bound, binders, depth) in ordinary.chain(quantified) {
            let graph = self.checker.graph;
            let Some(kind) = graph
                .call_trait(bound.definition)
                .or_else(|| graph.source_call_kind(bound.definition))
                .or_else(|| graph.source_async_call_kind(bound.definition))
            else {
                continue;
            };
            let types = &self.checker.typed.types;
            let [Argument::Type(input)] = types.arguments.get(bound.arguments) else {
                unreachable!()
            };
            let input = input.resolved_type()?;
            let mut rank = None;
            let (signature, body_regions) = if let Shape::Tuple(parameters) = types.get(input) {
                let key = (
                    bound.subject,
                    bound.arguments,
                    binders,
                    depth,
                    graph.source_async_call_kind(bound.definition).is_some(),
                );
                let result = match last_tuple {
                    Some((previous, result)) if previous == key => result,
                    _ => {
                        let work = self.scratch.bound_calls.get_or_insert_with(Box::default);
                        let result = assumptions.call_bound_output(
                            self.checker,
                            site,
                            bound,
                            depth,
                            &mut work.equation,
                        )?;
                        last_tuple = Some((key, result));
                        result
                    }
                };
                if depth == 1 {
                    rank = NonZeroU32::new(binders);
                }
                (
                    Shape::Function {
                        binders,
                        parameters,
                        result,
                        unsafe_: false,
                        abi: store::Abi::Rust,
                        variadic: false,
                    },
                    depth == 0,
                )
            } else if matches!(types.get(input), Shape::Function { .. }) {
                let types = &mut self.checker.typed.types;
                let signature = self
                    .scratch
                    .substitutions
                    .merge_callable_binder(types, input, binders);
                (types.get(signature), false)
            } else {
                continue;
            };
            let candidate = BoundCallable {
                kind,
                signature,
                application: bound,
                rank,
                body_regions,
            };
            if let Some(selected) = &mut selected {
                let previous = if selected.first.signature == signature {
                    Some(&mut selected.first)
                } else {
                    let positions = positions.get_or_insert_with(HashMap::default);
                    match positions.entry(signature) {
                        std::collections::hash_map::Entry::Occupied(index) => {
                            Some(&mut selected.others[*index.get()])
                        }
                        std::collections::hash_map::Entry::Vacant(index) => {
                            index.insert(selected.others.len());
                            None
                        }
                    }
                };
                match previous {
                    Some(previous) if previous.kind > kind => *previous = candidate,
                    Some(_) => {}
                    None => selected.others.push(candidate),
                }
            } else {
                selected = Some(BoundCandidates {
                    first: candidate,
                    others: Vec::new(),
                });
            }
        }
        if object
            && let Some(selected) = selected.as_ref()
            && selected.others.is_empty()
            && selected.first.rank.is_none()
        {
            self.scratch
                .bound_calls
                .get_or_insert_with(Box::default)
                .object_signatures
                .insert(subject, selected.first);
        }
        Ok(selected)
    }

    pub(super) fn forwarded_callable_signature(
        &mut self,
        source: Site,
        parameter: TypeId,
    ) -> Result<Option<Term>> {
        self.prepare_trait_assumptions()?;
        let Some(candidates) = self.bound_call_signatures(source, parameter)? else {
            return Ok(None);
        };
        let bound = candidates.first;
        if !candidates.others.is_empty()
            || bound.rank.is_none()
            || !self
                .checker
                .graph
                .source_call_trait(bound.application.definition)
        {
            return Ok(None);
        }
        Ok(Some(
            self.checker.typed.types.intern(bound.signature).into(),
        ))
    }

    pub(super) fn select_bound_signature(
        &mut self,
        site: Site,
        candidates: &BoundCandidates,
        arguments: Children,
        mut reachable: bool,
    ) -> Result<(BoundCallable, Option<Box<[Value]>>)> {
        if candidates.others.is_empty() {
            return Ok((candidates.first, None));
        }
        let candidates =
            || std::iter::once(candidates.first).chain(candidates.others.iter().copied());
        let arguments: Vec<_> = self
            .checker
            .children(site, arguments)
            .filter(|&arg| self.checker.active(arg))
            .collect();
        let arity_matches = |types: &Types, candidate: BoundCallable| {
            let Shape::Function { parameters, .. } = candidate.signature else {
                unreachable!()
            };
            types.lists.get(parameters).len() == arguments.len()
        };
        let mut values = Vec::with_capacity(arguments.len());
        for (index, &argument) in arguments.iter().enumerate() {
            let types = &self.checker.typed.types;
            let mut inputs = candidates()
                .filter(|&candidate| arity_matches(types, candidate))
                .map(|candidate| match candidate.signature {
                    Shape::Function {
                        binders: 0,
                        parameters,
                        ..
                    } => Some(types.lists.get(parameters)[index]),
                    _ => None,
                });
            let hint = inputs
                .next()
                .flatten()
                .filter(|&first| inputs.all(|input| input == Some(first)));
            let value = self.expression(argument, hint.map(Term::from), reachable)?;
            reachable &= !value.diverges;
            values.push(value);
        }
        let terms = &mut self.scratch.terms;
        let types = &self.checker.typed.types;
        let mut selected = None;
        for candidate in candidates().filter(|&candidate| arity_matches(types, candidate)) {
            let Shape::Function { parameters, .. } = candidate.signature else {
                unreachable!()
            };
            let checkpoint = terms.checkpoint();
            let mut result = Ok(());
            for (&expected, actual) in types.lists.get(parameters).iter().zip(&values) {
                if !actual.diverges {
                    result =
                        terms.relate(types, actual.term, expected.into(), Relation::Coerce, true);
                    if result.is_err() {
                        break;
                    }
                }
            }
            terms.resolve_checkpoint(checkpoint, false);
            if matches!(result, Err(Failure::Budget)) {
                return Err(self.checker.error(site, Failure::Budget.message()));
            }
            if result.is_ok() && selected.replace(candidate).is_some() {
                return Err(self
                    .checker
                    .error(site, "multiple callable bounds apply to this value"));
            }
        }
        selected
            .map(|candidate| (candidate, Some(values.into_boxed_slice())))
            .ok_or_else(|| {
                self.checker
                    .error(site, "no callable bound accepts these arguments")
            })
    }

    // A call to an opaque producer can leave its captures open until
    // this invocation supplies an input or an expected output. Use only
    // the public synchronous signature, preserving the normal receiver
    // adjustments. Recheck the bound on the completed subject below.
    pub(super) fn open_opaque_operand(
        &mut self,
        site: Site,
        subject: Term,
        adjustment: &mut CalleeAdjustment,
    ) -> Result<Option<Term>> {
        let (subject, Some(Shape::Opaque(id, _, regions, arguments))) = self.shape(subject) else {
            return Ok(None);
        };
        let typed = &self.checker.typed;
        let graph = self.checker.graph;
        let synchronous = |&(_, predicate): &(Site, Predicate)| {
            let predicate = match predicate {
                Predicate::ForAll(id) => typed.quantified(id).predicate,
                predicate => predicate,
            };
            let Predicate::Trait(bound) = predicate else {
                return false;
            };
            (graph.call_trait(bound.definition).is_some()
                || graph.source_call_trait(bound.definition))
                && matches!(typed.types.get(bound.subject), Shape::Opaque(owner, ..) if owner == id)
        };
        if subject.concrete().is_some() || !typed.opaque_by_id(id).bounds.iter().any(synchronous) {
            return Ok(None);
        }
        let Some((signature, kind)) =
            self.infer_opaque_operand_signature(site, id, regions, arguments, false)?
        else {
            return Ok(None);
        };
        if kind != CallTrait::Once && (self.checker.flow.loans || self.checker.inspect_generics) {
            adjustment.borrow =
                Some(self.borrow_call_operand(site, subject, kind == CallTrait::Mutable));
        }
        let calls = &mut self
            .scratch
            .bound_calls
            .get_or_insert_with(Box::default)
            .opaque;
        adjustment.demand = CalleeDemand::OpenBound(u32::try_from(calls.len())?);
        calls.push(OpaqueCall {
            source: site,
            subject,
            signature,
            kind,
            retained: false,
        });
        Ok(Some(signature))
    }

    fn publish_bound_call(&mut self, site: Site, subject: TypeId) {
        if self.scratch.retain_template && self.checker.typed.types.has_parameters(subject) {
            // The subject can be an interior reference layer. Its identity
            // is a separate input to instance discovery.
            self.scratch.template_types.push(subject);
        }
        self.checker
            .typed
            .links
            .push((site, NodeLink::BoundCallable(subject)));
    }

    pub(super) fn retain_bound_call(
        &mut self,
        site: Site,
        demand: &CalleeDemand,
    ) -> FactResult<()> {
        match *demand {
            CalleeDemand::Bound(subject) => self.publish_bound_call(site, subject),
            CalleeDemand::OpenBound(index) => {
                self.scratch
                    .bound_calls
                    .as_mut()
                    .ok_or(Missing("bound calls"))?
                    .opaque[index as usize]
                    .retained = true;
            }
            _ => unreachable!(),
        }
        if crate::names::metadata::MetadataCapabilities::from_options(
            &self.checker.graph.source_options,
        )
        .resumable_bodies
            && let Some((frame, _)) = self.suspension.block_capture()
        {
            self.checker
                .typed
                .generated_bound_calls
                .get_or_insert_with(Box::default)
                .insert(site, frame);
        }
        Ok(())
    }

    fn finish_open_opaque_calls(&mut self) -> Result<()> {
        let Some(work) = self.scratch.bound_calls.as_mut() else {
            return Ok(());
        };
        if work.opaque.is_empty() {
            return Ok(());
        }
        let mut calls = std::mem::take(&mut work.opaque);
        for call in calls.drain(..) {
            let subject = self.finish_term(call.subject)?;
            let signature = self.finish_term(call.signature)?;
            self.prepare_opaque_contract(call.source, subject)?;
            let candidates = self.bound_call_signatures(call.source, subject)?;
            if !candidates.is_some_and(|choices| {
                choices.others.is_empty()
                    && choices.first.kind == call.kind
                    && choices.first.signature == self.checker.typed.types.get(signature)
            }) {
                return Err(self
                    .checker
                    .error(call.source, "call requires a known function signature"));
            }
            if call.retained {
                self.publish_bound_call(call.source, subject);
            }
        }
        self.scratch
            .bound_calls
            .as_mut()
            .ok_or(Missing("bound calls"))?
            .opaque = calls;
        Ok(())
    }

    pub(super) fn open_bound_call(
        &mut self,
        site: Site,
        subject: TypeId,
        selected: BoundCallable,
    ) -> Result<(Term, CalleeAdjustment)> {
        let mut adjustment = CalleeAdjustment {
            demand: CalleeDemand::Bound(subject),
            ..Default::default()
        };
        if self
            .checker
            .graph
            .source_async_call_kind(selected.application.definition)
            .is_some()
        {
            return self.open_async_bound_call(site, subject, selected, adjustment);
        }
        let inspect = self.checker.inspect_generics;
        let borrow = selected.kind != CallTrait::Once;
        if let Some(rank) = selected.rank.filter(|_| inspect) {
            let clause = Clause {
                regions: rank.get(),
                predicate: Predicate::Trait(selected.application),
            };
            let opening = self.assumed_call_opening(site, clause);
            if borrow {
                let region = self.region_var(site, RegionOrigin::ExpressionBorrow);
                let shape =
                    Shape::Reference(selected.kind == CallTrait::Mutable, region, subject.into());
                adjustment.borrow = Some(self.scratch.terms.defer_structure(shape, &[]));
            }
            if self.allocate_universal_aliases(site) {
                self.scratch
                    .bound_calls
                    .as_mut()
                    .ok_or(Missing("bound calls"))?
                    .alias_source = Some(site);
            }
            let applied = self.apply_assumed_call_opening(opening);
            let result = self.prove_assumed_call(site, applied, opening.input)?;
            adjustment.opened = Some(opening);
            let types = &self.checker.typed.types;
            let [Argument::Type(tuple)] = types.arguments.get(applied.arguments) else {
                unreachable!()
            };
            let Shape::Tuple(inputs) = types.get(tuple.resolved_type()?) else {
                unreachable!()
            };
            let work = self
                .scratch
                .bound_calls
                .as_mut()
                .ok_or(Missing("bound calls"))?;
            work.inputs.clear();
            work.inputs
                .extend(types.lists.get(inputs).iter().copied().map(Term::from));
            let signature = Shape::Function {
                binders: 0,
                parameters: store::List::EMPTY,
                result: result.into(),
                unsafe_: false,
                abi: store::Abi::Rust,
                variadic: false,
            };
            return Ok((
                self.scratch.terms.defer_structure(signature, &work.inputs),
                adjustment,
            ));
        }
        let types = &mut self.checker.typed.types;
        let Shape::Function {
            parameters, result, ..
        } = selected.signature
        else {
            unreachable!()
        };
        let signature = if selected.body_regions
            && (types.has_regions(result)
                || types
                    .lists
                    .get(parameters)
                    .iter()
                    .any(|&ty| types.has_regions(ty)))
        {
            use crate::names::types::regions::substitute::{SignatureOrder, shift};

            if self.checker.for_lowir
                && self.checker.graph.has_source_sysroot()
                && (self.execution.const_function
                    || self.const_query
                    || self.inline_parent.is_some()
                    || self.initializer.is_some())
            {
                // Constant eligibility checks the selected premise before
                // its input regions are opened at this call site.
                self.checker
                    .const_facts
                    .callable_premises
                    .get_or_insert_with(Box::default)
                    .insert(site, selected.application);
            }

            // Tuple premises use body-level regions. The synthetic callable
            // type stores captures outside its own binder, even at arity zero.
            self.scratch.substitutions.map_signature(
                types,
                selected.signature,
                0,
                &|region, nesting| match region {
                    Region::Bound { depth, .. } if depth >= nesting => shift(region, 1),
                    _ => region,
                },
                SignatureOrder::Inputs,
            )
        } else {
            types.intern(selected.signature)
        };
        if borrow && (self.checker.flow.loans || inspect) {
            adjustment.borrow = Some(self.borrow_call_operand(
                site,
                subject.into(),
                selected.kind == CallTrait::Mutable,
            ));
        }
        Ok((signature.into(), adjustment))
    }

    fn open_async_bound_call(
        &mut self,
        site: Site,
        subject: TypeId,
        selected: BoundCallable,
        mut adjustment: CalleeAdjustment,
    ) -> Result<(Term, CalleeAdjustment)> {
        let region = if selected.kind == CallTrait::Once {
            None
        } else {
            let borrow =
                self.borrow_call_operand(site, subject.into(), selected.kind == CallTrait::Mutable);
            let (_, Some(Shape::Reference(_, region, _))) = self.shape(borrow) else {
                unreachable!()
            };
            adjustment.borrow = Some(borrow);
            Some(region)
        };
        let application = selected.application;
        let result = self
            .async_bound_future(
                subject,
                (application.lifetimes, application.arguments),
                region,
            )
            .ok_or(Missing("async bound future"))?;
        let Shape::Function {
            parameters,
            binders,
            unsafe_,
            abi,
            variadic,
            ..
        } = selected.signature
        else {
            unreachable!()
        };
        let signature = self.checker.typed.types.intern(Shape::Function {
            parameters,
            binders,
            result,
            unsafe_,
            abi,
            variadic,
        });
        Ok((signature.into(), adjustment))
    }

    fn assumed_call_opening(&mut self, site: Site, clause: Clause) -> Opening {
        self.scratch.call_binders.clear();
        for _ in 0..clause.regions {
            let region = self.region_var(site, RegionOrigin::Inference);
            self.scratch.call_binders.push(region);
        }
        let input = self
            .checker
            .typed
            .types
            .region_lists
            .intern(&self.scratch.call_binders);
        Opening { clause, input }
    }

    fn apply_assumed_call_opening(&mut self, opening: Opening) -> Application {
        let types = &mut self.checker.typed.types;
        self.scratch.call_binders.clear();
        self.scratch
            .call_binders
            .extend_from_slice(types.region_lists.get(opening.input));
        let Predicate::Trait(application) = opening.clause.open(
            types,
            &mut self.scratch.substitutions,
            &self.scratch.call_binders,
        ) else {
            unreachable!()
        };
        application
    }

    fn prove_assumed_call(
        &mut self,
        site: Site,
        application: Application,
        input: store::List,
    ) -> Result<TypeId> {
        self.relate_assumed_call_slots(site, input, input);
        let work = &mut self.scratch.trait_work;
        let output = work.proof.open_assumed_call_output(
            self.checker,
            site,
            &work.assumptions,
            application,
            self.regions.next,
        )?;
        let facts = &mut self.checker.typed.regions;
        work.proof.publish_witnesses(site, &mut self.regions, facts);
        let body = self.regions.root;
        facts.extend(
            work.proof
                .equalities
                .drain(..)
                .map(|(left, right)| RegionFact::equality(body, site, left, right)),
        );
        let mut requirements = std::mem::take(&mut work.proof.requirements);
        for predicate in requirements.drain(..) {
            self.require_predicate(site, predicate);
        }
        self.scratch.trait_work.proof.requirements = requirements;
        Ok(output)
    }

    fn relate_assumed_call_slots(&mut self, source: Site, left: store::List, right: store::List) {
        let typed = &mut self.checker.typed;
        let lists = &typed.types.region_lists;
        let body = self.regions.root;
        typed.regions.extend(
            lists
                .get(left)
                .iter()
                .copied()
                .zip(lists.get(right).iter().copied())
                .map(|(left, right)| RegionFact::equality(body, source, left, right)),
        );
    }

    pub(super) fn remember_assumed_call(
        &mut self,
        source: Site,
        signature: Term,
        adjustment: &CalleeAdjustment,
        arguments: Option<NonZeroU32>,
    ) -> FactResult<()> {
        if let Some(opening) = adjustment.opened {
            self.scratch
                .bound_calls
                .as_mut()
                .ok_or(Missing("bound calls"))?
                .invocations
                .push(Invocation {
                    source,
                    signature,
                    borrow: adjustment.borrow,
                    arguments,
                    result_borrow: None,
                    opening,
                    comparison: None,
                });
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn assumed_call_result_borrow(
        &mut self,
        source: Site,
        shape: Shape<Term>,
    ) -> Option<Term> {
        let invocation = self.scratch.bound_calls.as_mut()?.invocations.last_mut()?;
        if invocation.source != source {
            return None;
        }
        let borrow = self.scratch.terms.defer_structure(shape, &[]);
        invocation.result_borrow = Some(borrow);
        Some(borrow)
    }

    pub(in crate::names::types::body) fn prepare_assumed_call_comparisons(&mut self) -> Result<()> {
        self.finish_open_opaque_calls()?;
        if self
            .scratch
            .bound_calls
            .as_ref()
            .is_none_or(|work| work.comparing || work.invocations.is_empty())
        {
            return Ok(());
        }
        let Some(mut work) = self.scratch.bound_calls.take() else {
            return Ok(());
        };
        work.comparing = true;
        for invocation in &mut work.invocations {
            if invocation.comparison.is_none() {
                let opening =
                    self.assumed_call_opening(invocation.source, invocation.opening.clause);
                self.apply_assumed_call_opening(opening);
                invocation.comparison = Some(opening.input);
            }
        }
        for invocation in &work.invocations {
            for term in std::iter::once(invocation.signature).chain(invocation.borrow) {
                self.finish_term(term)?;
            }
            self.publish_call_argument_borrows(invocation.arguments)?;
            if let Some(borrow) = invocation.result_borrow {
                self.finish_term(borrow)?;
            }
        }
        self.scratch.bound_calls = Some(work);
        Ok(())
    }

    pub(in crate::names::types::body) fn finish_assumed_call_comparisons(
        &mut self,
    ) -> FactResult<()> {
        let Some(mut work) = self.scratch.bound_calls.take() else {
            return Ok(());
        };
        for invocation in &work.invocations {
            let witness = self.assumed_call_opening(invocation.source, invocation.opening.clause);
            self.apply_assumed_call_opening(witness);
            self.relate_assumed_call_slots(
                invocation.source,
                invocation.comparison.ok_or(Missing("call comparison"))?,
                witness.input,
            );
        }
        if let Some(source) = work.alias_source.take() {
            self.bind_universal_aliases(source);
        }
        self.finish_opaque_result_aliases();
        for invocation in work.invocations.drain(..) {
            self.relate_assumed_call_slots(
                invocation.source,
                invocation.opening.input,
                invocation.comparison.ok_or(Missing("call comparison"))?,
            );
        }
        self.scratch.bound_calls = Some(work);
        Ok(())
    }
}
