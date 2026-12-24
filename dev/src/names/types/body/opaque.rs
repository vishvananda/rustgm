use super::{
    Adjustment, Body, CapabilityCause, Class, DefId, Missing, NonZeroU32, Predicate, Region,
    RegionCoercion, RegionFact, RegionOrigin, Relation, Result, Shape, Site, Syntax, Term, TypeId,
    UNIT, declarations, terms,
};
use crate::fasthash::{HashMap, HashSet};
use crate::names::types::FactResult;
use crate::names::types::store::{List, OpaqueId};
use crate::source::output_index;
use declarations::generics::Argument;
use declarations::generics::substitute::Substitute;
use declarations::traits::{Application, Goal, Outcome};
type OpaqueDestination = (Option<NonZeroU32>, Option<(Term, NonZeroU32)>);

type OverrideEvidence = (declarations::traits::Implementation, List, List);

#[derive(Default)]
pub(super) struct CompoundOpaques {
    work: Vec<(Term, bool)>,
    refined: HashMap<Term, Term>,
    children: Vec<Term>,
    arguments: Vec<Argument>,
}

#[derive(Default)]
pub(super) struct CaptureUses {
    calls: HashMap<Site, CaptureCall>,
    inputs: Vec<(u32, Option<NonZeroU32>)>,
    pub(super) arguments: Vec<Argument>,
    inherent_borrows: Option<Box<InherentCaptureBorrows>>,
    callable_producers: HashMap<OpaqueId, PendingOpaqueProducers>,
    capture_destinations: Vec<Site>,
    body_calls: Vec<PendingOpaqueCall>,
    refined_outputs: HashMap<Site, (Term, Term)>,
    pub(super) method_slots: Vec<u32>,
    pub(super) parent_dispatch: Vec<super::traits::ParentDispatch>,
    pub(super) parent_arguments: Option<super::call::ArgumentBorrows>,
    pub(super) compound_dispatch: Option<Box<super::traits::CompoundOpaqueDispatch>>,
    recursive_relations: Vec<RegionFact>,
}

#[derive(Default)]
struct CaptureCall {
    destination: Option<Term>,
    first_input: Option<NonZeroU32>,
    last_input: Option<NonZeroU32>,
    invocation: Option<(Term, Term, NonZeroU32)>,
}

impl CaptureUses {
    pub(super) fn clear(&mut self) {
        self.calls.clear();
        self.inputs.clear();
        self.arguments.clear();
        self.callable_producers.clear();
        self.capture_destinations.clear();
        self.body_calls.clear();
        self.refined_outputs.clear();
        self.method_slots.clear();
        self.parent_dispatch.clear();
        self.parent_arguments = None;
        if let Some(dispatch) = &mut self.compound_dispatch {
            dispatch.clear();
        }
        self.recursive_relations.clear();
        if let Some(borrows) = &mut self.inherent_borrows {
            borrows.by_result.clear();
            borrows.pending.clear();
        }
    }
}

#[derive(Default)]
struct InherentCaptureBorrows {
    by_result: HashMap<OpaqueId, (u32, u32)>,
    pending: Vec<Option<InherentCaptureBorrow>>,
}

#[derive(Clone, Copy)]
struct InherentCaptureBorrow {
    source: Site,
    base: Term,
    actual: Term,
    mutable: bool,
    arguments: Option<NonZeroU32>,
    next: Option<NonZeroU32>,
}

struct PendingOpaqueCall {
    source: Site,
    item: Term,
    signature: Term,
    arguments: Option<NonZeroU32>,
}

struct PendingOpaqueProducers {
    first: PendingOpaqueCall,
    rest: Vec<PendingOpaqueCall>,
}

impl Body<'_, '_> {
    pub(super) fn retain_opaque_capture_operand(
        &mut self,
        callee: Site,
        coercion: usize,
    ) -> FactResult<()> {
        let uses = self
            .scratch
            .opaque_capture_uses
            .get_or_insert_with(Box::default);
        let call = uses.calls.entry(callee).or_default();
        uses.inputs.push((output_index(coercion)?, None));
        let input = NonZeroU32::new(output_index(uses.inputs.len())?)
            .ok_or(Missing("representable nonzero slot"))?;
        if let Some(previous) = call.last_input.replace(input) {
            uses.inputs[previous.get() as usize - 1].1 = Some(input);
        } else {
            call.first_input = Some(input);
        }
        Ok(())
    }

    fn remember_opaque_capture_call(
        &mut self,
        source: Site,
        (item, signature): (Term, Term),
        borrows: NonZeroU32,
    ) {
        self.scratch
            .opaque_capture_uses
            .get_or_insert_with(Box::default)
            .calls
            .entry(source)
            .or_default()
            .invocation = Some((item, signature, borrows));
    }

    pub(super) fn retain_opaque_capture_destination(
        &mut self,
        source: Site,
        destination: Term,
    ) -> bool {
        let source = self.transparent(source);
        let callee = match self.checker.syntax(source) {
            Syntax::Call(callee, _) => self.transparent(source.child(callee)),
            Syntax::MethodCall(..) | Syntax::GenericMethodCall(..) => source,
            _ => return false,
        };
        if let Some(uses) = self.scratch.opaque_capture_uses.as_mut()
            && let Some(call) = uses.calls.get_mut(&callee)
        {
            let first = call.destination.replace(destination).is_none();
            if call.invocation.is_some() {
                if first && call.first_input.is_none() {
                    uses.capture_destinations.push(callee);
                }
                return true;
            }
        }
        false
    }

    fn publish_ready_opaque_destinations(&mut self) -> Result<()> {
        let Some(uses) = &mut self.scratch.opaque_capture_uses else {
            return Ok(());
        };
        // The receiver's contract can publish first. Earlier local calls
        // then publish in order before the new receiver's invocation.
        let mut destinations = std::mem::take(&mut uses.capture_destinations);
        for site in destinations.drain(..) {
            let Some(call) = self
                .scratch
                .opaque_capture_uses
                .as_ref()
                .ok_or(Missing("opaque capture uses"))?
                .calls
                .get(&site)
            else {
                continue;
            };
            let (item, signature, borrows) = call.invocation.ok_or(Missing("invocation"))?;
            if self
                .known_method_subject(site, call.destination.ok_or(Missing("call destination"))?)?
                .is_some()
                && self.known_method_subject(site, item)?.is_some()
                && self.known_method_subject(site, signature)?.is_some()
            {
                self.publish_call_argument_borrows(Some(borrows))?;
                self.scratch
                    .opaque_capture_uses
                    .as_mut()
                    .ok_or(Missing("opaque capture uses"))?
                    .calls
                    .remove(&site);
            }
        }
        self.scratch
            .opaque_capture_uses
            .as_mut()
            .ok_or(Missing("opaque capture uses"))?
            .capture_destinations = destinations;
        Ok(())
    }

    pub(super) fn finish_opaque_capture_destination(
        &mut self,
        site: Site,
    ) -> Result<OpaqueDestination> {
        let Some(call) = self
            .scratch
            .opaque_capture_uses
            .as_mut()
            .and_then(|uses| uses.calls.remove(&site))
        else {
            return Ok((None, None));
        };
        // The local's shape is formed from the call's inference terms. Once
        // they settle, retain the destination before the applied item.
        if let Some(destination) = call.destination {
            self.finish_term(destination)?;
        }
        self.finish_opaque_capture_inputs(call.first_input, |(_, _, inferred, _)| inferred)?;
        Ok((
            call.first_input,
            call.invocation
                .map(|(_, signature, borrows)| (signature, borrows)),
        ))
    }

    pub(super) fn finish_opaque_capture_operands(
        &mut self,
        (first, invocation): (Option<NonZeroU32>, Option<(Term, NonZeroU32)>),
    ) -> Result<()> {
        if let Some((signature, borrows)) = invocation {
            self.finish_term(signature)?;
            self.publish_call_argument_borrows(Some(borrows))?;
        }
        self.finish_opaque_capture_inputs(first, |(_, operand, _, _)| operand)
    }

    fn finish_opaque_capture_inputs(
        &mut self,
        mut present: Option<NonZeroU32>,
        input: impl Fn((Site, Term, Term, RegionCoercion)) -> Term,
    ) -> Result<()> {
        while let Some(index) = present {
            let (coercion, next) = self
                .scratch
                .opaque_capture_uses
                .as_ref()
                .ok_or(Missing("opaque capture uses"))?
                .inputs[index.get() as usize - 1];
            self.finish_term(input(self.scratch.region_coercions[coercion as usize]))?;
            present = next;
        }
        Ok(())
    }

    pub(super) fn has_trait_opaque_result(&self, method: DefId) -> bool {
        self.checker
            .typed
            .opaque_returns
            .as_ref()
            .is_some_and(|returns| {
                returns.has_trait_results
                    && returns.contains_owner(method)
                    && self
                        .checker
                        .typed
                        .traits
                        .method_traits
                        .contains_key(&method)
            })
    }

    pub(super) fn unresolved_trait_opaque_result(
        &self,
        left: Option<Shape<Term>>,
        right: Option<Shape<Term>>,
    ) -> bool {
        match (left, right) {
            (Some(Shape::Opaque(..)), Some(Shape::Opaque(..))) => false,
            (Some(Shape::Opaque(id, ..)), _) | (_, Some(Shape::Opaque(id, ..))) => {
                self.has_trait_opaque_result(id.owner)
            }
            _ => false,
        }
    }

    pub(super) fn refine_opaque_call(
        &mut self,
        source: Site,
        item: Term,
        signature: Term,
        dispatch: super::traits::OpaqueDispatch,
    ) -> Result<Option<(Term, Term)>> {
        let Some(Shape::Item(method, written, ..)) = self.shape(item).1 else {
            unreachable!()
        };
        let Some(Shape::Function { result, .. }) = self.shape(signature).1 else {
            unreachable!()
        };
        let Some(evidence) = self.prove_opaque_dispatch(source, dispatch)? else {
            self.retain_opaque_callable(source, item)?;
            return Ok(None);
        };
        let Some(selected) = self.select_call_opaques(source, method, result, evidence)? else {
            return Ok(None);
        };
        self.retain_refined_opaque_output(source, (result, selected))?;
        let signature = self.replace_call_result(signature, selected);
        if let Some(Shape::Function {
            result: item_result,
            ..
        }) = self.shape(written).1
        {
            let item_result = if item_result == result {
                Some(selected)
            } else {
                self.select_call_opaques(source, method, item_result, evidence)?
            };
            if let Some(item_result) = item_result {
                let written = self.replace_call_result(written, item_result);
                self.scratch.terms.select_item_signature(item, written);
            }
        }
        let family_producer = self.checker.inspect_generics
            && matches!(self.shape(selected).1, Some(Shape::Opaque(id, ..))
                if self.checker.typed.opaque_declaration(id)?.quantified_family);
        if !family_producer {
            // A quantified family consumer finishes its lookup before the
            // producer item is published with the body's other applications.
            self.retain_opaque_callable(source, item)?;
        }
        Ok(Some((signature, selected)))
    }

    pub(super) fn retain_opaque_callable(&mut self, site: Site, item: Term) -> Result<()> {
        if self.checker.inspect_generics {
            self.scratch
                .terms
                .finish_known(&mut self.checker.typed.types, item)
                .map_err(|failure| self.checker.error(site, failure.message()))?;
        }
        Ok(())
    }

    pub(super) fn quantified_opaque_receiver(
        &self,
        source: Site,
        id: OpaqueId,
    ) -> FactResult<bool> {
        let Some(context) = &self.direct_receiver else {
            return Ok(false);
        };
        let Some(name) = context.method else {
            return Ok(false);
        };
        if context.source != source {
            let Syntax::Call(callee, _) = self.checker.syntax(context.source) else {
                return Ok(false);
            };
            if self.direct_callee != Some(source)
                || self.transparent(context.source.child(callee)) != source
            {
                return Ok(false);
            }
        }
        let typed = &self.checker.typed;
        let declaration = typed.opaque_declaration(id)?;
        let [(_, Predicate::ForAll(clause))] = declaration.bounds.as_ref() else {
            return Ok(false);
        };
        let clause = typed.quantified(*clause);
        Ok(clause.regions != 0
            && matches!(clause.predicate, Predicate::Trait(goal)
            if typed.traits.method_names.contains_key(&(goal.definition, name))))
    }

    pub(super) fn retain_bound_opaque_callable(&mut self, source: Site, item: Term) -> Result<()> {
        if let Some(Shape::Item(_, signature, ..)) = self.shape(item).1
            && let Some(Shape::Function { result, .. }) = self.shape(signature).1
            && let Some(Shape::Opaque(id, ..)) = self.shape(result).1
            && self.quantified_opaque_receiver(source, id)?
        {
            return Ok(());
        }
        self.retain_opaque_callable(source, item)
    }

    pub(super) fn retain_opaque_receiver_callable(
        &mut self,
        (site, source): (Site, Site),
        item: Term,
        (signature, result): (Term, Term),
    ) -> Result<()> {
        let Some(Shape::Opaque(id, _, List::EMPTY, arguments)) = self.shape(result).1 else {
            return Ok(());
        };
        if arguments != List::EMPTY {
            if self.quantified_opaque_receiver(site, id)? {
                // Lookup opens the quantified trait member before applying
                // the producer item. Its result and signature are available now.
                self.finish_term(signature)?;
                self.remember_opaque_producer(source, (item, signature, result), None);
            } else {
                self.retain_opaque_callable(source, item)?;
            }
        }
        Ok(())
    }

    fn retain_refined_opaque_output(
        &mut self,
        source: Site,
        (opaque, selected): (Term, Term),
    ) -> Result<()> {
        if !self.checker.inspect_generics
            || !matches!(self.shape(opaque), (term, Some(Shape::Opaque(_, _, List::EMPTY, _))) if term.concrete().is_none())
        {
            return Ok(());
        }
        if !self.finish_refined_opaque_output(source, (opaque, selected))? {
            self.scratch
                .opaque_capture_uses
                .get_or_insert_with(Box::default)
                .refined_outputs
                .insert(source, (opaque, selected));
        }
        Ok(())
    }

    pub(super) fn finish_refined_opaque_item(&mut self, source: Site) -> Result<()> {
        if let Some(outputs) = self
            .scratch
            .opaque_capture_uses
            .as_mut()
            .and_then(|uses| uses.refined_outputs.remove(&source))
        {
            self.finish_refined_opaque_output(source, outputs)?;
        }
        Ok(())
    }

    fn finish_refined_opaque_output(
        &mut self,
        source: Site,
        (opaque, selected): (Term, Term),
    ) -> Result<bool> {
        // An opaque override has its own application. Form it after the
        // public application, with both sets of captured arguments resolved.
        let (first, second) = if matches!(self.shape(selected).1, Some(Shape::Opaque(..))) {
            (opaque, selected)
        } else {
            (selected, opaque)
        };
        let terms = &mut self.scratch.terms;
        let types = &mut self.checker.typed.types;
        let finished = terms.finish_known(types, first).and_then(|known| {
            if known.is_some() {
                terms.finish_known(types, second)
            } else {
                Ok(None)
            }
        });
        finished
            .map(|known| known.is_some())
            .map_err(|failure| self.checker.error(source, failure.message()))
    }

    pub(super) fn select_call_opaques(
        &mut self,
        site: Site,
        owner: DefId,
        root: Term,
        evidence: OverrideEvidence,
    ) -> Result<Option<Term>> {
        let (root, shape) = self.shape(root);
        if let Some(Shape::Opaque(id, ..)) = shape {
            return if id.owner == owner {
                self.apply_call_override(site, id, root, evidence)
            } else {
                Ok(None)
            };
        }
        let Some(root) = self
            .scratch
            .terms
            .finish_known(&mut self.checker.typed.types, root)
            .map_err(|failure| self.checker.error(site, failure.message()))?
        else {
            return self.rewrite_compound_opaques(site, owner, root, false, |body, id, ty| {
                body.apply_call_override(site, id, ty, evidence)
            });
        };
        let replacements = self.compound_call_overrides(site, owner, root, evidence)?;
        if replacements.is_empty() {
            return Ok(None);
        }
        let result = Substitute::new(
            &mut self.checker.typed.types,
            &mut self.scratch.terms,
            self.checker.graph,
            site,
            |_| None,
        )
        .with_opaque_results(&replacements)
        .apply_reusing(root, &mut self.scratch.call_substitution)?;
        Ok(Some(result))
    }

    pub(super) fn opaque_call_context(
        &mut self,
        site: Site,
        item: Option<Term>,
        result: Term,
    ) -> Result<Term> {
        if !self
            .checker
            .typed
            .opaque_returns
            .as_ref()
            .is_some_and(|returns| returns.has_trait_results)
            || !matches!(self.shape(result).1, Some(Shape::Aggregate(..)))
        {
            return Ok(result);
        }
        let Some(Shape::Item(owner, ..)) = item.and_then(|item| self.shape(item).1) else {
            return Ok(result);
        };
        if !self.has_trait_opaque_result(owner) {
            return Ok(result);
        }
        // Ordinary result positions can constrain arguments before dispatch.
        // The selected override supplies the types of existential positions.
        let masked = self.rewrite_compound_opaques(site, owner, result, false, |body, _, _| {
            Ok(Some(body.scratch.terms.variable(Class::Any)))
        })?;
        Ok(masked.unwrap_or(result))
    }

    pub(super) fn rewrite_compound_opaques(
        &mut self,
        site: Site,
        owner: DefId,
        root: Term,
        defer_tuples: bool,
        mut select: impl FnMut(&mut Self, OpaqueId, Term) -> Result<Option<Term>>,
    ) -> Result<Option<Term>> {
        let mut scratch = self.scratch.compound_opaques.take().unwrap_or_default();
        let CompoundOpaques {
            work,
            refined,
            children,
            arguments,
        } = scratch.as_mut();
        work.push((root, false));
        while let Some((term, finish)) = work.pop() {
            if refined.contains_key(&term) {
                continue;
            }
            let (current, Some(shape)) = self.shape(term) else {
                refined.insert(term, term);
                continue;
            };
            if finish {
                let selected = self.rebuild_opaque_result(
                    current,
                    shape,
                    refined,
                    (children, arguments),
                    defer_tuples,
                );
                refined.insert(term, selected);
                continue;
            }
            self.checker.spend_trait_work(site)?;
            if let Shape::Opaque(id, ..) = shape {
                let selected = if id.owner == owner {
                    select(self, id, current)?
                } else {
                    None
                };
                refined.insert(term, selected.unwrap_or(current));
                continue;
            }
            work.push((term, true));
            let types = &self.checker.typed.types;
            let terms = &self.scratch.terms;
            match shape {
                Shape::Tuple(list) => {
                    work.extend(
                        (0..terms.list_len(types, current, list))
                            .rev()
                            .map(|index| (terms.list_child(types, current, list, index), false)),
                    );
                }
                Shape::Aggregate(_, _, _, captures) => {
                    work.extend(
                        terms
                            .item_arguments(types, current, captures)
                            .iter()
                            .rev()
                            .filter_map(|argument| match *argument {
                                Argument::Type(child) => Some((child, false)),
                                Argument::Const(_) => None,
                            }),
                    );
                }
                _ => work.extend(opaque_result_element(shape).map(|child| (child, false))),
            }
        }
        let selected = refined[&root];
        refined.clear();
        self.scratch.compound_opaques = Some(scratch);
        Ok((selected != root).then_some(selected))
    }

    fn rebuild_opaque_result(
        &mut self,
        term: Term,
        shape: Shape<Term>,
        refined: &HashMap<Term, Term>,
        (children, arguments): (&mut Vec<Term>, &mut Vec<Argument>),
        defer_tuples: bool,
    ) -> Term {
        let types = &mut self.checker.typed.types;
        let terms = &mut self.scratch.terms;
        match shape {
            Shape::Tuple(list) => {
                children.clear();
                let original = (0..terms.list_len(types, term, list))
                    .map(|index| terms.list_child(types, term, list, index));
                children.extend(original.clone().map(|child| refined[&child]));
                if original.eq(children.iter().copied()) {
                    return term;
                }
                if defer_tuples {
                    terms.defer_structure(Shape::Tuple(List::EMPTY), children)
                } else {
                    terms.structure(types, Shape::Tuple(List::EMPTY), children)
                }
            }
            Shape::Aggregate(def, index, regions, captures) => {
                arguments.clear();
                let original = terms.item_arguments(types, term, captures);
                arguments.extend(original.iter().map(|&argument| match argument {
                    Argument::Type(child) => Argument::Type(refined[&child]),
                    other @ Argument::Const(_) => other,
                }));
                if original == arguments {
                    return term;
                }
                terms.nominal(types, def, index, regions, arguments)
            }
            _ if opaque_result_element(shape).is_some_and(|child| child != refined[&child]) => {
                terms.structure(
                    types,
                    shape.map(|child| refined[&child], |_| List::EMPTY),
                    &[],
                )
            }
            _ => term,
        }
    }

    fn compound_call_overrides(
        &mut self,
        site: Site,
        owner: DefId,
        root: TypeId,
        evidence: OverrideEvidence,
    ) -> Result<Vec<(u32, Term)>> {
        let mut replacements = Vec::new();
        let mut pending = vec![root];
        let mut seen = HashSet::default();
        while let Some(ty) = pending.pop() {
            if !seen.insert(ty) {
                continue;
            }
            self.checker.spend_trait_work(site)?;
            let types = &self.checker.typed.types;
            match types.get(ty) {
                Shape::Opaque(id, ..) if id.owner == owner => {
                    if let Some(ty) = self.apply_call_override(site, id, ty.into(), evidence)? {
                        replacements.push((id.index, ty));
                    }
                }
                Shape::Tuple(fields) => pending.extend(types.lists.get(fields)),
                Shape::Aggregate(_, _, _, arguments) => {
                    pending.extend(
                        types
                            .arguments
                            .get(arguments)
                            .iter()
                            .filter_map(|&argument| {
                                let Argument::Type(ty) = argument else {
                                    return None;
                                };
                                ty.concrete()
                            }),
                    );
                }
                Shape::Array(child, _)
                | Shape::DependentArray(child, _)
                | Shape::Pattern(child, _)
                | Shape::Slice(child)
                | Shape::Pointer(_, child)
                | Shape::Reference(_, _, child) => pending.push(child),
                _ => {}
            }
        }
        replacements.sort_unstable_by_key(|&(index, _)| index);
        Ok(replacements)
    }

    pub(super) fn apply_call_override(
        &mut self,
        site: Site,
        id: OpaqueId,
        opaque: Term,
        evidence: OverrideEvidence,
    ) -> Result<Option<Term>> {
        self.checker.apply_opaque_override(
            site,
            id,
            opaque,
            evidence,
            (
                &mut self.scratch.terms,
                &mut self.scratch.call_substitution,
                declarations::traits::OpaqueOverrideMode::Signature,
            ),
        )
    }

    pub(super) fn replace_call_result(&mut self, signature: Term, selected: Term) -> Term {
        let (signature, shape) = self.shape(signature);
        let Some(Shape::Function {
            binders,
            parameters,
            unsafe_,
            abi,
            variadic,
            ..
        }) = shape
        else {
            unreachable!()
        };
        if let (Some(_), Some(selected)) = (signature.concrete(), selected.concrete()) {
            return self
                .checker
                .typed
                .types
                .intern(Shape::Function {
                    binders,
                    parameters,
                    result: selected,
                    unsafe_,
                    abi,
                    variadic,
                })
                .into();
        }
        let types = &self.checker.typed.types;
        let terms = &mut self.scratch.terms;
        let parameters = (0..terms.list_len(types, signature, parameters))
            .map(|index| terms.list_child(types, signature, parameters, index))
            .collect::<Vec<_>>();
        terms.structure(
            &mut self.checker.typed.types,
            Shape::Function {
                binders,
                parameters: List::EMPTY,
                result: selected,
                unsafe_,
                abi,
                variadic,
            },
            &parameters,
        )
    }

    pub(super) fn prepare_opaque_contract(&mut self, site: Site, ty: TypeId) -> Result<()> {
        if let Shape::Opaque(id, ..) = self.checker.typed.types.get(ty) {
            if matches!(
                self.checker.syntax(site),
                Syntax::MethodCall(..) | Syntax::GenericMethodCall(..)
            ) && self.inspected_opaque_output_captures(ty).is_some()
            {
                self.retain_opaque_receiver_static_view(ty);
            }
            self.scratch
                .trait_work
                .assumptions
                .extend_opaque_contract(self.checker, site, ty)?;
            self.finish_opaque_receiver_borrows(id)?;
        }
        Ok(())
    }

    pub(super) fn method_returns_borrowed_opaque(&self, method: DefId) -> bool {
        let typed = &self.checker.typed;
        let Some(Shape::Item(_, signature, ..)) =
            typed.definitions[method.index()].map(|ty| typed.types.get(ty))
        else {
            return false;
        };
        let Shape::Function { result, .. } = typed.types.get(signature) else {
            return false;
        };
        self.inspected_opaque_output_captures(result).is_some()
    }

    pub(super) fn retains_opaque_call_arguments(&mut self, site: Site, result: Term) -> bool {
        if !self.checker.inspect_generics {
            return false;
        }
        let Some(Shape::Opaque(id, _, regions, arguments)) = self.shape(result).1 else {
            return false;
        };
        regions == List::EMPTY
            || arguments == List::EMPTY && self.inspects_receiver_call(site)
            || self.mixed_borrowed_opaque_capture(id, regions, arguments)
    }

    pub(super) fn mixed_borrowed_opaque_capture(
        &self,
        id: OpaqueId,
        regions: List,
        arguments: List,
    ) -> bool {
        regions != List::EMPTY
            && arguments != List::EMPTY
            && self.checker.borrowed_opaque_result_bound(id).is_some()
    }

    pub(super) fn retain_opaque_call(
        &mut self,
        (site, source): (Site, Site),
        callable: Option<Term>,
        (signature, result): (Term, Term),
        borrows: NonZeroU32,
    ) -> Result<()> {
        let shape = self.shape(result).1;
        let mixed = matches!(shape, Some(Shape::Opaque(id, _, regions, arguments))
            if self.mixed_borrowed_opaque_capture(id, regions, arguments));
        if self.inspects_receiver_call(site) {
            // The receiver's applied contract precedes the producer item and
            // the producer's operand adjustments precede the lookup borrow.
            let result = if mixed {
                let Some(result) = self.known_method_subject(site, result)? else {
                    return self.publish_call_argument_borrows(Some(borrows));
                };
                result
            } else {
                self.finish_term(result)?
            };
            self.retain_opaque_receiver_static_view(result);
            if let Some(item) = callable.filter(|_| mixed) {
                self.scratch.trait_work.assumptions.extend_opaque_contract(
                    self.checker,
                    site,
                    result,
                )?;
                self.publish_ready_opaque_destinations()?;
                self.retain_opaque_callable(source, item)?;
                self.finish_term(signature)?;
            }
            if self.owned_opaque_constructor(site)
                || self.retains_opaque_receiver_borrows(result)?
            {
                self.direct_receiver
                    .as_mut()
                    .ok_or(Missing("direct receiver"))?
                    .argument_borrows = Some(borrows);
                return Ok(());
            }
        } else if mixed
            && let Some(item) =
                callable.filter(|item| self.scratch.template_signatures.contains_key(item))
        {
            self.remember_opaque_capture_call(source, (item, signature), borrows);
            return Ok(());
        } else {
            if let Some(item) = callable
                && matches!(shape, Some(Shape::Opaque(_, _, _, arguments)) if arguments != List::EMPTY)
            {
                self.retain_opaque_callable(source, item)?;
            }
            self.scratch
                .terms
                .finish_known(&mut self.checker.typed.types, signature)
                .map_err(|failure| self.checker.error(site, failure.message()))?;
        }
        self.publish_call_argument_borrows(Some(borrows))
    }

    pub(super) fn inspects_callable_opaque_return(&self, def: DefId) -> bool {
        self.checker.inspect_generics
            && self.checker.owner_has_call_output(def)
            && self.method_returns_borrowed_opaque(def)
    }

    pub(super) fn remember_opaque_producer(
        &mut self,
        source: Site,
        (item, signature, result): (Term, Term, Term),
        arguments: Option<NonZeroU32>,
    ) {
        let Some(Shape::Opaque(id, ..)) = self.shape(result).1 else {
            return;
        };
        let calls = self
            .scratch
            .opaque_capture_uses
            .get_or_insert_with(Box::default);
        let producer = PendingOpaqueCall {
            source,
            item,
            signature,
            arguments,
        };
        match calls.callable_producers.entry(id) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(PendingOpaqueProducers {
                    first: producer,
                    rest: Vec::new(),
                });
            }
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                entry.get_mut().rest.push(producer);
            }
        }
    }

    pub(super) fn remember_opaque_body_call(
        &mut self,
        source: Site,
        item: Term,
        signature: Term,
        arguments: Option<NonZeroU32>,
    ) {
        self.scratch
            .opaque_capture_uses
            .get_or_insert_with(Box::default)
            .body_calls
            .push(PendingOpaqueCall {
                source,
                item,
                signature,
                arguments,
            });
    }

    fn finish_opaque_body_calls(&mut self) -> Result<()> {
        let Some(uses) = &mut self.scratch.opaque_capture_uses else {
            return Ok(());
        };
        let mut calls = std::mem::take(&mut uses.body_calls);
        for call in calls.drain(..) {
            self.retain_opaque_callable(call.source, call.item)?;
            self.finish_term(call.signature)?;
            self.publish_call_argument_borrows(call.arguments)?;
        }
        self.scratch
            .opaque_capture_uses
            .as_mut()
            .ok_or(Missing("opaque capture uses"))?
            .body_calls = calls;
        Ok(())
    }

    pub(super) fn has_pending_opaque_producer(&mut self, result: Term) -> bool {
        if self
            .scratch
            .opaque_capture_uses
            .as_ref()
            .is_none_or(|uses| uses.callable_producers.is_empty())
        {
            return false;
        }
        let Some(Shape::Opaque(id, ..)) = self.shape(result).1 else {
            return false;
        };
        self.scratch
            .opaque_capture_uses
            .as_ref()
            .is_some_and(|uses| uses.callable_producers.contains_key(&id))
    }

    pub(super) fn finish_opaque_producer(&mut self, result: Term) -> Result<()> {
        let Some(Shape::Opaque(id, ..)) = self.shape(result).1 else {
            return Ok(());
        };
        let Some(producers) = self
            .scratch
            .opaque_capture_uses
            .as_mut()
            .and_then(|uses| uses.callable_producers.remove(&id))
        else {
            return Ok(());
        };
        for producer in std::iter::once(producers.first).chain(producers.rest) {
            self.prove_retained_callable_conditions(producer.source, producer.item)?;
            self.finish_term(producer.item)?;
            self.finish_term(producer.signature)?;
            self.publish_call_argument_borrows(producer.arguments)?;
        }
        Ok(())
    }

    pub(super) fn remember_opaque_receiver_borrow(
        &mut self,
        source: Site,
        result: Term,
        receiver: super::methods::SelectedReceiver,
        method: usize,
        arguments: Option<NonZeroU32>,
    ) -> FactResult<()> {
        let Some(Shape::Opaque(id, ..)) = self.shape(result).1 else {
            return Ok(());
        };
        let calls = self
            .scratch
            .opaque_capture_uses
            .get_or_insert_with(Box::default);
        let borrows = calls.inherent_borrows.get_or_insert_with(Box::default);
        let index = output_index(borrows.pending.len())?;
        if let Some((_, tail)) = borrows.by_result.get_mut(&id) {
            let next = index.checked_add(1).ok_or(Missing("opaque borrow index"))?;
            let last = borrows.pending[*tail as usize]
                .as_mut()
                .ok_or(Missing("pending opaque borrow"))?;
            last.next = NonZeroU32::new(next);
            *tail = index;
        } else {
            borrows.by_result.insert(id, (index, index));
        }
        borrows.pending.push(Some(InherentCaptureBorrow {
            source,
            base: receiver.base,
            actual: self.scratch.method_calls[method].actual,
            mutable: receiver.borrow.ok_or(Missing("receiver borrow"))?,
            arguments,
            next: None,
        }));
        Ok(())
    }

    fn finish_opaque_receiver_borrows(&mut self, id: OpaqueId) -> Result<()> {
        let mut next = self
            .scratch
            .opaque_capture_uses
            .as_mut()
            .and_then(|uses| uses.inherent_borrows.as_mut())
            .and_then(|uses| uses.by_result.remove(&id))
            .map(|(first, _)| first as usize);
        while let Some(index) = next {
            let uses = self
                .scratch
                .opaque_capture_uses
                .as_mut()
                .ok_or(Missing("opaque capture uses"))?;
            let borrow = uses
                .inherent_borrows
                .as_mut()
                .ok_or(Missing("inherent borrows"))?
                .pending[index]
                .take()
                .ok_or(Missing("inherent borrows entry"))?;
            next = borrow.next.map(|index| index.get() as usize - 1);
            self.publish_opaque_receiver_borrow(borrow)?;
        }
        Ok(())
    }

    pub(super) fn has_pending_opaque_receiver(&self, id: OpaqueId) -> bool {
        self.scratch
            .opaque_capture_uses
            .as_ref()
            .and_then(|uses| uses.inherent_borrows.as_ref())
            .is_some_and(|uses| uses.by_result.contains_key(&id))
    }

    pub(super) fn finish_unused_opaque_receiver_borrows(&mut self) -> Result<()> {
        let Some(mut borrows) = self
            .scratch
            .opaque_capture_uses
            .as_mut()
            .and_then(|uses| uses.inherent_borrows.take())
        else {
            return Ok(());
        };
        for borrow in borrows.pending.drain(..).flatten() {
            self.publish_opaque_receiver_borrow(borrow)?;
        }
        borrows.by_result.clear();
        self.scratch
            .opaque_capture_uses
            .as_mut()
            .ok_or(Missing("opaque capture uses"))?
            .inherent_borrows = Some(borrows);
        Ok(())
    }

    fn publish_opaque_receiver_borrow(&mut self, borrow: InherentCaptureBorrow) -> Result<()> {
        let base = self.scratch.terms.root(borrow.base);
        self.retain_receiver_shape(base, borrow.mutable);
        self.scratch
            .terms
            .finish_known(&mut self.checker.typed.types, borrow.actual)
            .map_err(|failure| self.checker.error(borrow.source, failure.message()))?;
        self.publish_call_argument_borrows(borrow.arguments)
    }

    fn inspected_opaque_output_captures(&self, ty: TypeId) -> Option<List> {
        let Shape::Opaque(id, _, regions, _) = self.checker.typed.types.get(ty) else {
            return None;
        };
        (self.checker.inspect_generics
            && regions != List::EMPTY
            && self.checker.borrowed_opaque_result_bound(id).is_some())
        .then_some(regions)
    }

    pub(super) fn retain_opaque_dispatch_captures(&mut self, site: Site, subject: TypeId) -> bool {
        let Some(captures) = self.inspected_opaque_output_captures(subject) else {
            return false;
        };
        let typed = &mut self.checker.typed;
        let root = self.regions.root;
        typed.regions.extend(
            typed
                .types
                .region_lists
                .get(captures)
                .iter()
                .copied()
                .map(|region| RegionFact::equality(root, site, region, region)),
        );
        true
    }

    pub(super) fn retain_opaque_receiver_static_view(&mut self, ty: TypeId) {
        let types = &mut self.checker.typed.types;
        if matches!(types.get(ty), Shape::Opaque(..)) && types.has_regions(ty) {
            let substitute = &mut self.scratch.substitutions;
            substitute.reset();
            declarations::traits::retain_condition_shape(types, substitute, ty);
        }
    }

    pub(super) fn return_expectation(&mut self, owner: DefId, declared: TypeId) -> Result<Term> {
        self.return_expectation_excluding(owner, declared, None)
    }

    pub(super) fn async_return_expectation(
        &mut self,
        owner: DefId,
        outer: OpaqueId,
        output: TypeId,
    ) -> Result<Term> {
        self.return_expectation_excluding(owner, output, Some(outer.index))
    }

    fn return_expectation_excluding(
        &mut self,
        owner: DefId,
        declared: TypeId,
        exclude: Option<u32>,
    ) -> Result<Term> {
        let Some(returns) = &self.checker.typed.opaque_returns else {
            return Ok(self
                .open_named_opaque_result(owner, declared)?
                .unwrap_or(declared.into()));
        };
        let indices = returns
            .indices(owner)
            .filter(|&index| Some(index) != exclude);
        self.scratch
            .opaque_results
            .extend(indices.map(|index| (index, self.scratch.terms.variable(Class::Any))));
        if self.scratch.opaque_results.is_empty() {
            return Ok(self
                .open_named_opaque_result(owner, declared)?
                .unwrap_or(declared.into()));
        }
        self.scratch.opaque_results.reverse();
        self.opaque_return = Some((owner, declared));
        if self.checker.inspect_generics && self.scratch.trait_work.universal_count != 0 {
            if let Shape::Opaque(id, _, regions, _) = self.checker.typed.types.get(declared) {
                self.retain_opaque_result_aliases(id, declared, regions)?;
            } else {
                for index in 0..self.scratch.opaque_results.len() {
                    let id = OpaqueId {
                        owner,
                        index: self.scratch.opaque_results[index].0,
                    };
                    let application = self
                        .checker
                        .typed
                        .opaque_returns
                        .as_ref()
                        .ok_or(Missing("opaque return table"))?
                        .get(id)
                        .application;
                    if self.checker.typed.types.has_regions(application) {
                        if !self.scratch.trait_work.has_universal_aliases() {
                            self.open_opaque_result_aliases(self.regions.root);
                        }
                        self.retain_opaque_application_aliases(application);
                    }
                }
            }
        }
        let expected = if let Some(term) = self.open_named_opaque_result(owner, declared)? {
            term
        } else if self.scratch.opaque_results.len() == 1
            && matches!(self.checker.typed.types.get(declared), Shape::Opaque(..))
        {
            self.scratch.opaque_results[0].1
        } else {
            self.substitute_opaque_result(declared)?
        };
        self.return_type = Some(expected);
        Ok(expected)
    }

    fn retain_opaque_result_aliases(
        &mut self,
        id: OpaqueId,
        declared: TypeId,
        regions: List,
    ) -> FactResult<()> {
        let root = self.regions.root;
        if regions == List::EMPTY {
            return Ok(());
        }
        let bounds = &self
            .checker
            .typed
            .opaque_returns
            .as_ref()
            .ok_or(Missing("opaque return table"))?
            .get(id)
            .bounds;
        if bounds
            .iter()
            .any(|&(_, bound)| matches!(bound, Predicate::Trait(_)))
            && !bounds
                .iter()
                .any(|&(_, bound)| matches!(bound, Predicate::ForAll(_)))
        {
            self.open_opaque_result_aliases(root);
        } else {
            self.retain_universal_aliases(root);
        }
        self.retain_opaque_application_aliases(declared);
        Ok(())
    }

    fn retain_opaque_application_aliases(&mut self, declared: TypeId) -> TypeId {
        let work = &self.scratch.trait_work;
        self.scratch.substitutions.reset();
        self.scratch.substitutions.rewrite(
            &mut self.checker.typed.types,
            declared,
            0,
            &|region, depth| match region {
                Region::Bound {
                    depth: binder,
                    index,
                } if binder == depth => {
                    let alias = work.universal_alias(Region::Bound { depth: 0, index });
                    super::super::regions::substitute::shift(alias, depth)
                }
                _ => region,
            },
        )
    }

    fn has_opaque_trait_bound(&self, id: OpaqueId) -> bool {
        let typed = &self.checker.typed;
        let Some(returns) = typed.opaque_returns.as_ref() else {
            return false;
        };
        returns.get(id).bounds.iter().any(|&(_, predicate)| {
            let predicate = match predicate {
                Predicate::ForAll(id) => typed.quantified(id).predicate,
                predicate => predicate,
            };
            matches!(predicate, Predicate::Trait(_))
        })
    }

    fn substitute_opaque_result(&mut self, declared: TypeId) -> Result<Term> {
        Substitute::new(
            &mut self.checker.typed.types,
            &mut self.scratch.terms,
            self.checker.graph,
            self.regions.root,
            |_| None,
        )
        .with_opaque_results(&self.scratch.opaque_results)
        .apply_reusing(declared, &mut self.scratch.call_substitution)
    }

    pub(super) fn uses_defining_result_context(
        &mut self,
        hint: Term,
        callable: Option<Term>,
    ) -> bool {
        let Some((owner, _)) = self.opaque_return else {
            return false;
        };
        self.return_type == Some(hint)
            && callable.is_some_and(|callable| {
                matches!(self.shape(callable).1, Some(Shape::Item(def, ..)) if def == owner)
            })
    }

    pub(super) fn coerce_opaque_branch(
        &mut self,
        (branch, join): (Site, Site),
        actual: Term,
        expected: Term,
        hint: Option<Term>,
    ) -> Result<()> {
        if actual != expected
            && self.opaque_return.is_some()
            && hint != self.return_type
            && self.relate_defining_opaque_values(join, actual, expected)?
        {
            self.record_shape_coercion(branch, actual, expected);
            Ok(())
        } else {
            self.coerce(actual, expected, branch, join)
        }
    }

    fn relate_defining_opaque_values(
        &mut self,
        source: Site,
        left: Term,
        right: Term,
    ) -> Result<bool> {
        let Some((owner, _)) = self.opaque_return else {
            return Ok(false);
        };
        let crate_data = &mut self.checker.typed;
        let terms = &mut self.scratch.terms;
        let returns = crate_data
            .opaque_returns
            .as_ref()
            .ok_or(Missing("opaque return table"))?;
        let mut replacements: Vec<_> = self
            .scratch
            .opaque_results
            .iter()
            .filter_map(|&(index, term)| {
                let ty = returns.get(OpaqueId { owner, index }).application;
                matches!(
                    crate_data.types.get(ty),
                    Shape::Opaque(_, _, List::EMPTY, _)
                )
                .then_some((ty, term))
            })
            .collect();
        if replacements.is_empty() {
            return Ok(false);
        }
        let mut roots = [left, right];
        for root in &mut roots {
            let Some(ty) = terms
                .finish_known(&mut crate_data.types, *root)
                .map_err(|failure| {
                    self.checker
                        .graph
                        .type_diagnostic(source, failure.message())
                })?
            else {
                return Ok(false);
            };
            if crate_data.types.has_regions(ty) {
                return Ok(false);
            }
            *root = ty.into();
        }
        // The defining body can use the same captured application in a local
        // value comparison. The declared result still owns the hidden type.
        replacements.sort_unstable_by_key(|&(ty, _)| ty.index());
        let bindings = terms.checkpoint();
        let types = crate_data.types.checkpoint();
        let compared = (|| {
            let substitute = Substitute::new(
                &mut crate_data.types,
                terms,
                self.checker.graph,
                source,
                |_| None,
            )
            .with_defining_opaque_applications(&replacements);
            let selected = substitute.reuse(&mut self.scratch.call_substitution, |walk| {
                Ok([
                    walk.apply(roots[0].resolved_type()?)?,
                    walk.apply(roots[1].resolved_type()?)?,
                ])
            })?;
            if selected == roots {
                return Ok(false);
            }
            match terms.relate(
                &crate_data.types,
                selected[0],
                selected[1],
                Relation::Coerce,
                self.checker.flow.regions,
            ) {
                Ok(()) => Ok(true),
                Err(terms::Failure::Mismatch | terms::Failure::OpaqueProjection) => Ok(false),
                Err(failure) => Err(self
                    .checker
                    .graph
                    .type_diagnostic(source, failure.message())),
            }
        })();
        let matched = matches!(compared, Ok(true));
        terms.resolve_checkpoint(bindings, matched);
        if !matched {
            crate_data.types.rewind(types);
        }
        compared
    }

    pub(super) fn recursive_result(
        &mut self,
        site: Site,
        value: Term,
        expected: Term,
    ) -> Result<Option<Term>> {
        let Some((owner, declared)) = self.opaque_return else {
            return Ok(None);
        };
        let id = match self.shape(value).1 {
            Some(Shape::Opaque(id, ..)) if id.owner == owner => id,
            Some(Shape::Opaque(..)) => return Ok(None),
            _ if self.return_type == Some(expected)
                && !matches!(self.checker.typed.types.get(declared), Shape::Opaque(..))
                && matches!(
                    self.checker.syntax(site),
                    Syntax::Call(..) | Syntax::MethodCall(..) | Syntax::GenericMethodCall(..)
                ) =>
            {
                return self.recursive_compound_result(site, value, expected, declared);
            }
            _ => return Ok(None),
        };
        let replacements = &self.scratch.opaque_results;
        if !replacements
            .binary_search_by_key(&id.index, |&(index, _)| index)
            .is_ok_and(|position| replacements[position].1 == expected)
        {
            return Ok(None);
        }
        let Some(ty) = self
            .scratch
            .terms
            .finish_known(&mut self.checker.typed.types, value)
            .map_err(|err| self.checker.error(site, err.message()))?
        else {
            return Ok(None);
        };
        let Some((actual, written)) = self.recursive_application(id, ty) else {
            return Ok(None);
        };
        let count = self.checker.typed.types.region_lists.get(actual).len();
        for index in 0..count {
            let lists = &self.checker.typed.types.region_lists;
            let (actual, written) = (lists.get(actual)[index], lists.get(written)[index]);
            self.record_recursive_relation(site, actual, written);
        }
        self.adjust_recursive_result(site, expected);
        self.scratch.recursive_opaques.insert(id.index);
        Ok(Some(expected))
    }

    fn recursive_compound_result(
        &mut self,
        site: Site,
        value: Term,
        expected: Term,
        declared: TypeId,
    ) -> Result<Option<Term>> {
        let graph = self.checker.graph;
        let types = &mut self.checker.typed.types;
        let terms = &mut self.scratch.terms;
        let Some(ty) = terms
            .finish_known(types, value)
            .map_err(|err| graph.type_diagnostic(site, err.message()))?
        else {
            return Ok(None);
        };
        // Both types are canonical. Matching the written result checks every
        // opaque identity and capture without unifying call-site type holes.
        match terms.relate(
            types,
            ty.into(),
            declared.into(),
            Relation::TraitEqual,
            true,
        ) {
            Ok(()) => {}
            Err(terms::Failure::Mismatch | terms::Failure::OpaqueProjection) => return Ok(None),
            Err(err) => return Err(self.checker.error(site, err.message())),
        }
        let mut relations = std::mem::take(&mut terms.region_pairs);
        for (actual, written) in relations.drain(..) {
            self.record_recursive_relation(site, actual, written);
        }
        self.scratch.terms.region_pairs = relations;
        self.adjust_recursive_result(site, expected);
        self.scratch
            .recursive_opaques
            .extend(self.scratch.opaque_results.iter().map(|&(index, _)| index));
        Ok(Some(expected))
    }

    fn recursive_application(&self, id: OpaqueId, ty: TypeId) -> Option<(List, List)> {
        let types = &self.checker.typed.types;
        let defining = self
            .checker
            .typed
            .opaque_returns
            .as_ref()?
            .get(id)
            .application;
        let Shape::Opaque(_, _, written_regions, written_args) = types.get(defining) else {
            unreachable!();
        };
        let Shape::Opaque(_, _, actual_regions, actual_args) = types.get(ty) else {
            unreachable!();
        };
        (actual_args == written_args).then_some((actual_regions, written_regions))
    }

    fn record_recursive_relation(&mut self, site: Site, actual: Region, written: Region) {
        if self.checker.inspect_generics {
            let written = self.scratch.trait_work.universal_alias(written);
            let equality = RegionFact::equality(self.regions.root, site, actual, written);
            self.scratch
                .opaque_capture_uses
                .get_or_insert_with(Box::default)
                .recursive_relations
                .push(equality);
        } else {
            self.require_predicate(site, Predicate::Region(actual, written));
            self.require_predicate(site, Predicate::Region(written, actual));
        }
    }

    pub(super) fn inspected_recursive_reference_join(
        &mut self,
        source: Site,
        branches: [(Site, Term, Option<Shape<Term>>); 2],
        hint: Option<Term>,
    ) -> Result<Option<Term>> {
        if !self.checker.inspect_generics || self.scratch.recursive_opaques.is_empty() {
            return Ok(None);
        }
        let Some(hint) = hint.filter(|&hint| self.return_type == Some(hint)) else {
            return Ok(None);
        };
        let Some((_, declared)) = self.opaque_return else {
            return Ok(None);
        };
        let Shape::Opaque(id, _, regions, _) = self.checker.typed.types.get(declared) else {
            return Ok(None);
        };
        if regions == List::EMPTY || !self.scratch.recursive_opaques.contains(&id.index) {
            return Ok(None);
        }
        let anchor = match branches {
            [(_, term, Some(Shape::Reference(..))), (_, other, None)]
            | [(_, other, None), (_, term, Some(Shape::Reference(..)))]
                if other == self.scratch.terms.root(hint) =>
            {
                term
            }
            _ => return Ok(None),
        };
        self.coerce(anchor, hint, source, source)?;
        let Some(Shape::Reference(mutable, _, referent)) = self.shape(anchor).1 else {
            unreachable!()
        };
        let region = self.region_var(source, RegionOrigin::Inference);
        let join = self.scratch.terms.structure(
            &mut self.checker.typed.types,
            Shape::Reference(mutable, region, referent),
            &[],
        );
        for (branch, _, _) in branches {
            self.record_shape_coercion(branch, anchor, join);
        }
        self.record_shape_coercion(self.regions.root, join, anchor);
        Ok(Some(anchor))
    }

    fn adjust_recursive_result(&mut self, site: Site, expected: Term) {
        if self.checker.requests.bodies {
            self.adjusted(site, Adjustment::Equality, expected);
        }
    }

    fn infer_opaque_result_arguments(
        &mut self,
        id: OpaqueId,
        subject: Term,
        prove_bound: bool,
    ) -> Result<()> {
        let count = self.checker.typed.opaque_declaration(id)?.bounds.len();
        for row in 0..count {
            let typed = &self.checker.typed;
            let declaration = typed.opaque_by_id(id);
            let Predicate::Trait(bound) = declaration.bounds[row].1 else {
                continue;
            };
            if bound.subject != declaration.application
                || !prove_bound && bound.arguments == List::EMPTY
                || bound.lifetimes != List::EMPTY
            {
                continue;
            }
            let source = declaration.source;
            let mut goal = Goal::from_application(&typed.types, bound);
            goal.subject = subject;
            if prove_bound {
                // A public bound can constrain the signature of a callback
                // or the type parameters of its adapter. Infer those inputs
                // before checking the body's pending requirements.
                self.prove_body_trait(source, &goal)?;
            } else {
                // A forwarded opaque result exposes its public bounds.
                // Final return checking still proves each complete bound.
                declarations::traits::TraitProof::infer_opaque_inputs(
                    self.checker,
                    source,
                    &mut self.scratch.terms,
                    &goal,
                    subject,
                )?;
            }
        }
        Ok(())
    }

    // An unsuffixed literal may be the hidden type itself. Select its
    // direct bounds before numeric fallback, including bounds with early
    // lifetime arguments. Final checking still proves every bound.
    fn infer_numeric_opaque_result(&mut self, id: OpaqueId, subject: Term) -> Result<()> {
        let count = self.checker.typed.opaque_declaration(id)?.bounds.len();
        for row in 0..count {
            let typed = &self.checker.typed;
            let declaration = typed.opaque_by_id(id);
            let Predicate::Trait(bound) = declaration.bounds[row].1 else {
                continue;
            };
            if bound.subject != declaration.application {
                continue;
            }
            let source = declaration.source;
            let mut goal = Goal::from_application(&typed.types, bound);
            goal.subject = subject;
            self.prove_body_trait(source, &goal)?;
            if self.scratch.terms.find_root(subject).concrete().is_some() {
                break;
            }
        }
        Ok(())
    }

    pub(super) fn infer_opaque_output_equalities(&mut self) -> Result<()> {
        let Some((owner, _)) = self.opaque_return else {
            return Ok(());
        };
        let mut dependencies = Vec::new();
        for position in 0..self.scratch.opaque_results.len() {
            let (index, term) = self.scratch.opaque_results[position];
            let id = OpaqueId { owner, index };
            let (subject, shape) = self.shape(term);
            if subject.concrete().is_some() {
                continue;
            }
            if shape.is_none() {
                if matches!(
                    self.scratch.terms.variable_class(subject),
                    Some(Class::Integer | Class::Float)
                ) {
                    self.infer_numeric_opaque_result(id, subject)?;
                }
                continue;
            }
            if matches!(shape, Some(Shape::Opaque(..))) {
                self.infer_opaque_result_arguments(id, subject, false)?;
            }
            let typed = &self.checker.typed;
            let declaration = typed.opaque_declaration(id)?;
            let source = declaration.source;
            let prove_bound = matches!(shape, Some(Shape::Item(..) | Shape::Closure(..)))
                || self.checker.for_lowir && matches!(shape, Some(Shape::Aggregate(..)));
            let projection = declaration
                .bounds
                .iter()
                .any(|&(_, predicate)| matches!(predicate, Predicate::ProjectionEq(..)));
            if !prove_bound && !projection {
                continue;
            }
            // The body determines the hidden type's shape. Once its
            // projection parent can be selected, the associated definition
            // can constrain the remaining arguments of that shape.
            dependencies.clear();
            self.scratch
                .terms
                .dependencies(
                    &typed.types,
                    std::iter::once(Argument::Type(subject)),
                    &mut dependencies,
                )
                .map_err(|failure| self.checker.error(source, failure.message()))?;
            if dependencies.is_empty() {
                continue;
            }
            let count = declaration.bounds.len();
            if prove_bound {
                self.infer_opaque_result_arguments(id, subject, true)?;
                if !projection {
                    continue;
                }
            }
            self.prepare_trait_assumptions()?;
            for row in 0..count {
                let typed = &self.checker.typed;
                let declaration = typed
                    .opaque_returns
                    .as_ref()
                    .ok_or(Missing("opaque return table"))?
                    .get(id);
                let Predicate::ProjectionEq(left, right) = declaration.bounds[row].1 else {
                    continue;
                };
                if matches!(typed.types.get(left), Shape::Projection(_, base, ..)
                    if base == declaration.application)
                    && let Some(goal) = self.scratch.local_projections.infer_opaque_output(
                        self.checker,
                        &mut self.scratch.terms,
                        &self.scratch.trait_work.assumptions,
                        source,
                        subject,
                        (left, right),
                    )?
                {
                    // Parent premises can constrain a method item or a
                    // projected argument needed by an earlier body goal.
                    self.prove_body_trait(source, &goal)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn finish_opaque_return(&mut self) -> Result<()> {
        let Some((owner, declared)) = self.opaque_return else {
            return Ok(());
        };
        let compound = self.inspects_compound_opaque_return();
        if compound && self.scratch.recursive_opaques.is_empty() {
            // Settle all opaque members before forming tuple shells, even
            // when a tuple field encloses one of those members.
            for index in 0..self.scratch.opaque_results.len() {
                self.finish_term(self.scratch.opaque_results[index].1)?;
            }
            self.finish_term(self.return_type.ok_or(Missing("return type"))?)?;
            self.finish_selected_argument_borrows(true)?;
        }
        let mut shortened = false;
        for position in 0..self.scratch.opaque_results.len() {
            let (index, term) = self.scratch.opaque_results[position];
            let id = OpaqueId { owner, index };
            let root = self.scratch.terms.root(term);
            if self.scratch.recursive_opaques.contains(&index)
                && self.scratch.terms.variable_class(root) == Some(Class::Any)
            {
                self.unify(term, UNIT.into(), self.regions.root)?;
            }
            let reference = if compound {
                None
            } else {
                self.early_opaque_body_reference(term)
            };
            let hidden = self.finish_term(term)?;
            let checked = self.prove_opaque_result(id, None, hidden, (reference, compound))?;
            shortened |= checked != hidden;
            self.scratch.opaque_results[position].1 = checked.into();
        }
        let async_fn = matches!(self.suspension, super::resumable::Suspension::AsyncFunction);
        if async_fn {
            let hidden = if shortened
                || matches!(self.checker.typed.types.get(declared), Shape::Opaque(..))
            {
                self.substitute_opaque_result(declared)?.resolved_type()?
            } else {
                self.finish_term(self.return_type.ok_or(Missing("return type"))?)?
            };
            self.return_type = Some(hidden.into());
        } else if !matches!(self.checker.typed.types.get(declared), Shape::Opaque(..)) {
            let hidden = if shortened {
                self.substitute_opaque_result(declared)?.resolved_type()?
            } else {
                self.finish_term(self.return_type.ok_or(Missing("return type"))?)?
            };
            self.checker
                .typed
                .opaque_returns
                .as_mut()
                .ok_or(Missing("opaque return table"))?
                .record_body_result(owner, hidden)?;
        }
        self.finish_assumed_call_comparisons()?;
        self.finish_opaque_result_aliases();
        if let Some(uses) = &mut self.scratch.opaque_capture_uses {
            self.checker.typed.regions.extend(
                uses.recursive_relations
                    .drain(..)
                    .flat_map(|fact| [fact, fact]),
            );
        }
        self.scratch.opaque_results.clear();
        self.scratch.recursive_opaques.clear();
        Ok(())
    }

    fn early_opaque_body_reference(&mut self, term: Term) -> Option<TypeId> {
        if !self.inspects_opaque_result_context(Some(term)) {
            return None;
        }
        let (root, shape) = self.shape(term);
        let Some(Shape::Reference(mutable, region, referent)) = shape else {
            return None;
        };
        if region != Region::Static
            && (root.concrete().is_some() || !matches!(region, Region::Pending(_)))
        {
            return None;
        }
        let referent = self.scratch.terms.root(referent).concrete()?;
        if self.checker.typed.types.has_regions(referent) {
            return None;
        }
        let region = self.region_var(self.regions.root, RegionOrigin::Inference);
        Some(
            self.checker
                .typed
                .types
                .intern(Shape::Reference(mutable, region, referent)),
        )
    }

    pub(super) fn prove_opaque_result(
        &mut self,
        id: OpaqueId,
        application: Option<TypeId>,
        actual: TypeId,
        (reference, compound): (Option<TypeId>, bool),
    ) -> Result<TypeId> {
        let declaration = self
            .checker
            .typed
            .opaque_returns
            .as_ref()
            .ok_or(Missing("opaque return table"))?
            .get(id);
        let (source, opaque) = (
            declaration.source,
            application.unwrap_or(declaration.application),
        );
        if self.checker.inspect_generics
            && self.scratch.trait_work.universal_count != 0
            && !self.scratch.trait_work.has_universal_aliases()
            && matches!(
                self.checker.typed.types.get(opaque),
                Shape::Opaque(_, _, List::EMPTY, _)
            )
            && self.has_opaque_trait_bound(id)
        {
            self.open_opaque_result_aliases(source);
        }
        let hidden = if application.is_some() {
            actual
        } else {
            self.check_hidden_lifetime_captures(id, source, actual)?
        };
        let recursive = self.scratch.recursive_opaques.contains(&id.index);
        let inferred = if recursive {
            None
        } else {
            reference.or_else(|| self.infer_inspected_opaque_body_result(opaque, hidden))
        };
        if let Some(result) = inferred {
            self.record_shape_coercion(self.regions.root, actual.into(), result.into());
        }
        let hidden = inferred.unwrap_or(hidden);
        self.finish_opaque_body_calls()?;
        self.prepare_assumed_call_comparisons()?;
        self.finish_selected_argument_borrows(true)?;
        let parent = inferred.and_then(|_| self.borrowed_opaque_result_parent(id, hidden));
        if let Some(parent) = parent {
            self.prove_opaque_parent(source, parent)?;
        }
        let predicates = self.checker.opaque_predicates(source, opaque, hidden)?;
        if self
            .checker
            .typed
            .traits
            .const_qualifications
            .as_ref()
            .is_some_and(|qualifications| qualifications.bounds.contains_key(&id.owner))
        {
            let cache = self
                .scratch
                .const_bound_work
                .get_or_insert_with(Box::default);
            self.checker.check_opaque_const_bounds(
                source,
                id.owner,
                opaque,
                &predicates,
                (&mut cache.proof, &mut cache.terms),
            )?;
        }
        let mut next = usize::from(parent.is_some());
        let mut group_index = 0;
        while next < predicates.len() {
            let (_, predicate) = predicates[next];
            next += 1;
            match predicate {
                Predicate::ForAll(quantifier) => {
                    let group = self
                        .checker
                        .typed
                        .opaque_returns
                        .as_ref()
                        .ok_or(Missing("opaque return table"))?
                        .quantified_group(id, group_index)?;
                    debug_assert_eq!(next, group.start + 1);
                    next = group.end;
                    group_index += 1;
                    if self.checker.inspect_generics
                        && group.len() == 1
                        && matches!(self.checker.typed.types.get(hidden), Shape::Opaque(..))
                    {
                        let clause = self.checker.typed.quantified(quantifier);
                        if clause.regions != 0
                            && matches!(clause.predicate, Predicate::Trait(goal)
                            if !goal.contains_projection(&self.checker.typed.types))
                        {
                            self.prove_quantified(source, clause)?;
                            continue;
                        }
                    }
                    self.prove_sourced_quantified_group(
                        source,
                        Some(self.regions.root),
                        predicates[group].iter().map(|&(_, predicate)| {
                            let Predicate::ForAll(id) = predicate else {
                                unreachable!()
                            };
                            id
                        }),
                    )?;
                }
                Predicate::Trait(mut application) => {
                    if recursive && self.checker.inspect_generics {
                        application.subject =
                            self.retain_opaque_application_aliases(application.subject);
                    }
                    self.prove_opaque_parent(source, application)?;
                }
                Predicate::ProjectionEq(left, right) => {
                    if parent.is_some() {
                        self.prove_borrowed_opaque_equation(source, left, right)?;
                    } else {
                        self.queue_projection_equality(source, left, right);
                    }
                }
                Predicate::Capability(ty, capability, _) => {
                    self.require_capability(source, ty, capability, CapabilityCause::OpaqueResult)?;
                }
                Predicate::Type(ty, _) => {
                    let cause = self.opaque_outlives_source(source, ty);
                    self.require_predicate(cause, predicate);
                }
                _ => self.require_predicate(self.regions.root, predicate),
            }
        }
        let compound_inferred = compound
            && self
                .scratch
                .region_types
                .any_free_region(&self.checker.typed, hidden, |region| {
                    matches!(region, Region::Pending(_))
                });
        if application.is_some() {
            return Ok(hidden);
        }
        let returns = self
            .checker
            .typed
            .opaque_returns
            .as_mut()
            .ok_or(Missing("opaque return table"))?;
        if inferred.is_some()
            && !matches!(self.suspension, super::resumable::Suspension::AsyncFunction)
        {
            // The body has an inferred result. Its storage template still
            // depends on the completed lifetime proof.
            returns.record_body_result(id.owner, hidden)?;
        } else if !compound_inferred {
            returns.get_mut(id).hidden = Some(hidden);
        }
        Ok(hidden)
    }

    fn borrowed_opaque_result_parent(&self, id: OpaqueId, hidden: TypeId) -> Option<Application> {
        let typed = &self.checker.typed;
        if !self.checker.inspect_generics
            || !matches!(typed.types.get(hidden),
            Shape::Aggregate(_, _, regions, _) if regions != List::EMPTY)
        {
            return None;
        }
        let parent = self.checker.borrowed_opaque_result_bound(id)?;
        Some(Application {
            subject: hidden,
            ..parent
        })
    }

    fn prove_opaque_parent(&mut self, source: Site, application: Application) -> Result<()> {
        let goal = Goal::from_application(&self.checker.typed.types, application);
        if matches!(self.prove_body_trait(source, &goal)?, Outcome::Proven(_)) {
            Ok(())
        } else if self
            .checker
            .graph
            .call_trait(application.definition)
            .is_some()
            && matches!(
                self.checker.typed.types.get(application.subject),
                Shape::Closure(..)
            )
        {
            Err(self.callable_proof_failure(
                source,
                "quantified body requirement needs a matching assumption or implementation",
            ))
        } else {
            Err(self.checker.error(
                source,
                "user trait obligation requires a matching assumption or implementation",
            ))
        }
    }

    fn prove_borrowed_opaque_equation(
        &mut self,
        source: Site,
        left: TypeId,
        right: TypeId,
    ) -> Result<()> {
        let work = &mut self.scratch.trait_work;
        if !work.proof.check_opaque_result_equation(
            self.checker,
            source,
            &work.assumptions,
            (left, right),
            self.regions.next,
        )? {
            return Err(self.checker.error(source, "incompatible types"));
        }
        let facts = &mut self.checker.typed.regions;
        work.proof
            .publish_witnesses(source, &mut self.regions, facts);
        facts.extend(
            work.proof
                .equalities
                .drain(..)
                .map(|(left, right)| RegionFact::equality(self.regions.root, source, left, right)),
        );
        let mut requirements = std::mem::take(&mut work.proof.requirements);
        for predicate in requirements.drain(..) {
            self.require_predicate(source, predicate);
        }
        self.scratch.trait_work.proof.requirements = requirements;
        Ok(())
    }

    fn infer_inspected_opaque_body_result(
        &mut self,
        opaque: TypeId,
        hidden: TypeId,
    ) -> Option<TypeId> {
        let typed = &self.checker.typed;
        if !self.checker.inspect_generics
            || !self
                .opaque_return
                .is_some_and(|(_, declared)| declared == opaque)
            || !self.scratch.trait_work.has_universal_aliases()
            || !typed.types.has_regions(hidden)
        {
            return None;
        }
        let site = self.regions.root;
        let regions = self
            .scratch
            .region_types
            .summary(typed, hidden)
            .free
            .as_slice();
        let mut captures = regions
            .iter()
            .copied()
            .filter(|region| matches!(region, Region::Bound { depth: 0, .. } | Region::Pending(_)));
        let first = captures.next()?;
        let result = if let Some(second) = captures.next() {
            let unit = &mut self.checker.typed.regions;
            let facts = &mut self.regions;
            let captures = std::iter::once(first)
                .chain(std::iter::once(second))
                .chain(captures)
                .map(|region| (region, facts.fresh(unit, site, RegionOrigin::Inference)));
            let bindings: HashMap<_, _> = captures.collect();
            self.rewrite_region_type(hidden, |region| bindings.get(&region).copied())
        } else {
            let inferred = self.region_var(site, RegionOrigin::Inference);
            self.rewrite_region_type(hidden, |region| (region == first).then_some(inferred))
        };
        Some(result)
    }

    pub(super) fn inspects_opaque_result_context(&self, hint: Option<Term>) -> bool {
        self.checker.inspect_generics
            && hint.is_some_and(|hint| {
                // The hidden-result variables are reserved contiguously in
                // reverse declaration order before substituting the result.
                self.scratch.opaque_results.last().is_some_and(|&(_, first)| {
                    hint.in_local_run(first, self.scratch.opaque_results.len())
                })
            })
            && (self.scratch.trait_work.has_universal_aliases()
                || self.inspects_compound_opaque_return()
                || self.scratch.trait_work.universal_count != 0 && self.opaque_return.is_some_and(|(_, ty)| {
                    matches!(self.checker.typed.types.get(ty), Shape::Opaque(id, _, List::EMPTY, _)
                        if self.has_opaque_trait_bound(id))
                }))
    }

    fn inspects_compound_opaque_return(&self) -> bool {
        self.checker.inspect_generics
            && self.opaque_return.is_some_and(|(_, ty)| {
                !matches!(self.checker.typed.types.get(ty), Shape::Opaque(..))
            })
    }

    pub(super) fn infer_opaque_result_member(
        &mut self,
        site: Site,
        expected: Term,
        (actual, shape): (Term, Option<Shape<Term>>),
    ) -> Option<Term> {
        if !self.inspects_compound_opaque_return()
            || !self.inspects_opaque_result_context(Some(expected))
        {
            return None;
        }
        let shape = match shape? {
            Shape::Reference(mutable, _, referent) => {
                let region = self.region_var(site, RegionOrigin::Inference);
                Shape::Reference(mutable, region, referent)
            }
            Shape::Aggregate(def, index, regions, List::EMPTY) if regions != List::EMPTY => {
                let regions = self.fresh_opaque_capture_regions(site, regions);
                Shape::Aggregate(def, index, regions, List::EMPTY)
            }
            _ => return None,
        };
        if actual.concrete().is_none() {
            self.scratch
                .opaque_result_borrows
                .ensure()
                .push(u32::try_from(self.scratch.region_coercions.len()).ok()?);
        }
        Some(self.scratch.terms.defer_structure(shape, &[]))
    }

    fn opaque_outlives_source(&self, declaration: Site, hidden: TypeId) -> Site {
        let types = &self.checker.typed.types;
        let abstract_result = match types.get(hidden) {
            Shape::Parameter(..) | Shape::Projection(..) => true,
            Shape::Opaque(..) => types.has_parameters(hidden),
            _ => false,
        };
        // A symbolic result must prove its outlives promise at the
        // declaration. For concrete values, keep the body's coercion site.
        if self.checker.inspect_generics || self.checker.for_lowir && abstract_result {
            declaration
        } else {
            self.regions.root
        }
    }

    fn check_hidden_lifetime_captures(
        &mut self,
        id: OpaqueId,
        source: Site,
        hidden: TypeId,
    ) -> Result<TypeId> {
        let checker = &self.checker;
        let typed = &checker.typed;
        let Some(map) = typed
            .opaque_returns
            .as_ref()
            .ok_or(Missing("opaque return table"))?
            .get(id)
            .region_map
            .as_deref()
        else {
            return Ok(hidden);
        };
        if !typed.types.has_regions(hidden) {
            return Ok(hidden);
        }
        let excluded = |region| declarations::opaque::excludes_region(map, region, 0);
        let has_excluded_capture = self
            .scratch
            .region_types
            .any_free_region(typed, hidden, excluded);
        if self.scratch.region_types.exhausted {
            return Err(checker.error(source, "opaque capture proof work budget exhausted"));
        }
        if !has_excluded_capture {
            return Ok(hidden);
        }
        // A reference's own lifetime is covariant even when its referent is
        // mutable. Captures elsewhere require relations for the entire type.
        if let Shape::Reference(mutable, region, referent) = typed.types.get(hidden)
            && excluded(region)
            && !self
                .scratch
                .region_types
                .any_free_region(typed, referent, excluded)
        {
            let captured = (0_u32..output_index(map.len())?)
                .zip(map.iter())
                .filter_map(|(index, slot)| {
                    slot.is_some().then_some(Region::Bound { depth: 0, index })
                });
            if let Some(shorter) = crate::names::types::regions::capture::shorter_region(
                checker.owner_predicates(id.owner),
                region,
                captured,
            ) {
                return Ok(self
                    .checker
                    .typed
                    .types
                    .intern(Shape::Reference(mutable, shorter, referent)));
            }
        }
        if self.checker.flow.regions {
            // Expose a choice for each excluded region and let ordinary
            // subtyping determine its upper and lower bounds. The body
            // region proof still checks every invariant occurrence.
            let excluded: Vec<_> = self
                .scratch
                .region_types
                .summary(typed, hidden)
                .free
                .iter()
                .copied()
                .filter(|&region| excluded(region))
                .collect();
            let replacements: HashMap<_, _> = excluded
                .into_iter()
                .map(|region| (region, self.region_var(source, RegionOrigin::Inference)))
                .collect();
            let typed = &mut self.checker.typed;
            self.scratch.substitutions.reset();
            let expected = self.scratch.substitutions.rewrite(
                &mut typed.types,
                hidden,
                0,
                &|region, nesting| match region {
                    Region::Bound { depth, index } if depth == nesting => replacements
                        .get(&Region::Bound { depth: 0, index })
                        .copied()
                        .unwrap_or(region),
                    region => region,
                },
            );
            typed.regions.push(RegionFact::Coercion {
                body: self.regions.root,
                source,
                actual: hidden,
                expected,
                kind: RegionCoercion::SameShape,
            });
            return Ok(expected);
        }
        Err(checker.error(source, "hidden lifetime has no unique permitted choice"))
    }
}

fn opaque_result_element(shape: Shape<Term>) -> Option<Term> {
    match shape {
        Shape::Array(child, _)
        | Shape::DependentArray(child, _)
        | Shape::Pattern(child, _)
        | Shape::Slice(child)
        | Shape::Pointer(_, child)
        | Shape::Reference(_, _, child) => Some(child),
        _ => None,
    }
}
