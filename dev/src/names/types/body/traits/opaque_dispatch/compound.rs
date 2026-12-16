use super::{
    Argument, Body, ConstArgument, Evidence, GoalOrigin, HashMap, List, Missing, NonZeroU32,
    Outcome, Region, Result, Shape, Site, Syntax, Term, TypeId, declarations,
};
use crate::names::types::FactResult;
use crate::names::types::regions::substitute::Substitution;

type Override = (declarations::traits::Implementation, List, List);

#[derive(Default)]
pub(in crate::names::types::body) struct CompoundOpaqueDispatch {
    active: Vec<ActiveCall>,
    leaves: Vec<Leaf>,
    publication: HashMap<Site, CompoundPublication>,
    arguments: Vec<Argument>,
    rigid_arguments: Vec<Argument>,
}

#[derive(Clone, Copy)]
struct Leaf {
    term: Term,
    captures: List,
    opened: List,
}

#[derive(Clone, Copy)]
struct ActiveCall {
    source: Site,
    item: Term,
    arguments: List,
    next_argument: usize,
    binders: u32,
    evidence: Override,
    first: usize,
    phase: CallPhase,
}

#[derive(Clone, Copy)]
enum CallPhase {
    Waiting,
    Reopened,
    Opened,
}

pub(in crate::names::types::body) enum QualifiedOpaqueCall {
    Ordinary,
    Inferred,
    Opened(Term),
}

#[derive(Clone, Copy)]
pub(in crate::names::types::body) struct CompoundPublication {
    signature: Term,
    borrows: Option<NonZeroU32>,
    destination: Option<Term>,
}

impl CompoundOpaqueDispatch {
    pub(in crate::names::types::body) fn clear(&mut self) {
        self.active.clear();
        self.leaves.clear();
        self.publication.clear();
        self.arguments.clear();
        self.rigid_arguments.clear();
    }
}

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn prepare_scoped_opaque_call(
        &mut self,
        site: Site,
        source: Site,
        item: Term,
        shape: Option<Shape<Term>>,
    ) -> Result<QualifiedOpaqueCall> {
        if !self.checker.inspect_generics
            || self.const_query
            || !matches!(
                self.checker.syntax(source),
                Syntax::Path(..) | Syntax::Qualified(_, Some(_), _)
            )
        {
            return Ok(QualifiedOpaqueCall::Ordinary);
        }
        let Some(Shape::Item(method, signature, item_arguments, List::EMPTY)) = shape else {
            return Ok(QualifiedOpaqueCall::Ordinary);
        };
        if !self.has_trait_opaque_result(method) {
            return Ok(QualifiedOpaqueCall::Ordinary);
        }
        let Some(Shape::Function {
            binders, result, ..
        }) = self.shape(signature).1
        else {
            return Ok(QualifiedOpaqueCall::Ordinary);
        };
        if binders == 0
            || !match self.shape(result).1 {
                Some(Shape::Tuple(..)) => true,
                Some(Shape::Opaque(_, _, captures, _)) => captures != List::EMPTY,
                _ => false,
            }
        {
            return Ok(QualifiedOpaqueCall::Ordinary);
        }
        let types = &self.checker.typed.types;
        let inferred = self
            .scratch
            .terms
            .item_arguments(types, item, item_arguments)
            .iter()
            .any(|arg| match *arg {
                Argument::Type(ty) => ty.concrete().is_none(),
                Argument::Const(value) => matches!(value, ConstArgument::Infer(_)),
            });
        let Some((pending_site, goal)) = self.scratch.trait_work.pending.last() else {
            return Ok(QualifiedOpaqueCall::Ordinary);
        };
        if *pending_site != source
            || goal.assumption_only
            || goal.lifetimes != List::EMPTY
            || !matches!(goal.origin, Some(GoalOrigin::Dispatch { .. }))
            || self
                .checker
                .typed
                .traits
                .supertraits
                .contains_key(&goal.definition)
        {
            return Ok(QualifiedOpaqueCall::Ordinary);
        }
        let Some(application) = goal
            .resolve(&mut self.checker.typed.types, &mut self.scratch.terms)
            .map_err(|failure| self.checker.error(source, failure.message()))?
            .filter(|&application| self.checker.closed_trait(application))
        else {
            return Ok(QualifiedOpaqueCall::Ordinary);
        };
        // Check the selected header before taking ownership of the pending
        // goal. General dispatch can have operand-dependent premises.
        let Some((candidate, arguments)) = self
            .checker
            .select_trait_implementation(source, application)?
        else {
            return Ok(QualifiedOpaqueCall::Ordinary);
        };
        if candidate.universals != 0
            || !arguments.is_empty()
            || !self.checker.owner_predicates(candidate.owner).is_empty()
        {
            return Ok(QualifiedOpaqueCall::Ordinary);
        }
        let returns = self
            .checker
            .typed
            .opaque_returns
            .as_ref()
            .ok_or(Missing("opaque return table"))?;
        if !returns.indices(method).all(|id| {
            returns
                .overrides
                .get(&(candidate.owner, id))
                .is_some_and(|override_| {
                    matches!(
                        self.checker.typed.types.get(override_.template),
                        Shape::Opaque(..)
                    )
                })
        }) {
            return Ok(QualifiedOpaqueCall::Ordinary);
        }
        let pending = self
            .scratch
            .trait_work
            .pending
            .pop()
            .ok_or(Missing("pending trait obligation"))?;
        let Outcome::Proven(Evidence::Implemented {
            implementation,
            arguments,
            lifetimes,
        }) = self.prove_body_trait(source, &pending.1)?
        else {
            self.scratch.trait_work.pending.push(pending);
            return Ok(QualifiedOpaqueCall::Ordinary);
        };
        debug_assert_eq!(implementation.owner, candidate.owner);
        let evidence = (implementation, arguments, lifetimes);
        let mut work = self
            .scratch
            .opaque_capture_uses
            .get_or_insert_with(Box::default)
            .compound_dispatch
            .take()
            .unwrap_or_default();
        work.rigid_arguments.clear();
        if inferred {
            for argument in self.checker.rigid_argument_iter(method) {
                work.rigid_arguments.push(argument?);
            }
        }
        let first = work.leaves.len();
        let selected =
            self.rewrite_compound_opaques(source, method, result, true, |body, id, term| {
                let Some(Shape::Opaque(_, flags, captures, arguments)) = body.shape(term).1 else {
                    unreachable!()
                };
                let opened = body.open_compound_leaf(source, binders, captures)?;
                if inferred {
                    work.leaves.push(Leaf {
                        term,
                        captures,
                        opened,
                    });
                }
                let types = &body.checker.typed.types;
                let terms = &mut body.scratch.terms;
                work.arguments.clear();
                work.arguments
                    .extend_from_slice(terms.item_arguments(types, term, arguments));
                for (arg, &formal) in work.arguments.iter_mut().zip(&work.rigid_arguments) {
                    *arg = match *arg {
                        Argument::Type(ty) => terms
                            .root(ty)
                            .concrete()
                            .map_or(formal, std::convert::Into::into),
                        Argument::Const(value) => match terms.const_root(value) {
                            ConstArgument::Infer(_) => formal,
                            value => Argument::Const(value),
                        },
                    };
                }
                let view = terms.defer_opaque(id, flags, opened, &work.arguments);
                body.apply_call_override(source, id, view, evidence)?;
                if inferred {
                    Ok(None)
                } else {
                    body.apply_call_override(source, id, term, evidence)
                }
            })?;
        let phase = if inferred {
            CallPhase::Waiting
        } else {
            CallPhase::Opened
        };
        work.active.push(ActiveCall {
            source,
            item,
            arguments: item_arguments,
            next_argument: 0,
            binders,
            evidence,
            first,
            phase,
        });
        self.scratch
            .opaque_capture_uses
            .as_mut()
            .ok_or(Missing("opaque capture uses"))?
            .compound_dispatch = Some(work);
        if inferred {
            return Ok(QualifiedOpaqueCall::Inferred);
        }
        let written = self.replace_call_result(signature, selected.unwrap_or(result));
        self.scratch.terms.select_item_signature(item, written);
        self.publish_compound_inputs(written)?;
        let written = self.finish_term(written)?;
        self.open_call_binders(site, binders);
        let env = Substitution {
            arguments: &self.scratch.call_binders,
            captures: &[],
            remove_binder: true,
        };
        let opened = self
            .scratch
            .substitutions
            .with_reversed_tuples(|substitute| {
                substitute.signature(&mut self.checker.typed.types, written, 0, &env)
            });
        Ok(QualifiedOpaqueCall::Opened(opened.into()))
    }

    fn open_compound_leaf(
        &mut self,
        source: Site,
        binders: u32,
        captures: List,
    ) -> FactResult<List> {
        let start = self
            .dispatch_proof_position()?
            .ok_or(Missing("dispatch proof position"))?;
        self.retain_opaque_method_binder(source, start, binders, captures)?;
        let slots = &self
            .scratch
            .opaque_capture_uses
            .as_ref()
            .ok_or(Missing("opaque captures"))?
            .method_slots;
        let types = &mut self.checker.typed.types;
        let opened = &mut self.scratch.call_binders;
        opened.clear();
        for &region in types.region_lists.get(captures) {
            if let Region::Bound { depth: 0, index } = region
                && let Ok(position) = slots.binary_search(&index)
            {
                let ordinal = start
                    .region
                    .checked_add(crate::source::output_index(position)?)
                    .and_then(NonZeroU32::new)
                    .ok_or(Missing("compound proof region"))?;
                opened.push(Region::Pending(ordinal));
            } else {
                opened.push(region);
            }
        }
        Ok(types.region_lists.intern(opened))
    }

    pub(in crate::names::types::body) fn has_scoped_opaque_call(&self, source: Site) -> bool {
        self.scratch
            .opaque_capture_uses
            .as_ref()
            .and_then(|uses| uses.compound_dispatch.as_ref()?.active.last())
            .is_some_and(|call| call.source == source)
    }

    pub(in crate::names::types::body) fn reopen_scoped_opaque_call(
        &mut self,
        source: Site,
        force: bool,
    ) -> FactResult<()> {
        let Some(work) = self
            .scratch
            .opaque_capture_uses
            .as_mut()
            .and_then(|uses| uses.compound_dispatch.as_mut())
        else {
            return Ok(());
        };
        let Some(call) = work
            .active
            .last_mut()
            .filter(|call| call.source == source && matches!(call.phase, CallPhase::Waiting))
        else {
            return Ok(());
        };
        if !force {
            let terms = &mut self.scratch.terms;
            // Inspect only the unresolved suffix. Earlier operands can bind
            // arguments without opening the proof for the completed call.
            while let Some(argument) = terms
                .item_arguments(&self.checker.typed.types, call.item, call.arguments)
                .get(call.next_argument)
                .copied()
            {
                let ready = match argument {
                    Argument::Type(ty) => terms.root(ty).concrete().is_some(),
                    Argument::Const(value) => {
                        !matches!(terms.const_root(value), ConstArgument::Infer(_))
                    }
                };
                if !ready {
                    return Ok(());
                }
                call.next_argument += 1;
            }
        }
        let mut work = self
            .scratch
            .opaque_capture_uses
            .as_mut()
            .ok_or(Missing("opaque capture uses"))?
            .compound_dispatch
            .take()
            .ok_or(Missing("compound dispatch"))?;
        let call = work
            .active
            .last_mut()
            .ok_or(Missing("active opaque call"))?;
        for leaf in &mut work.leaves[call.first..] {
            leaf.opened = self.open_compound_leaf(source, call.binders, leaf.captures)?;
        }
        call.phase = CallPhase::Reopened;
        self.scratch
            .opaque_capture_uses
            .as_mut()
            .ok_or(Missing("opaque capture uses"))?
            .compound_dispatch = Some(work);
        Ok(())
    }

    pub(in crate::names::types::body) fn finish_scoped_opaque_call(
        &mut self,
        source: Site,
        item: Term,
        signature: Term,
        borrows: Option<NonZeroU32>,
    ) -> Result<Option<(Term, Term)>> {
        if !self.has_scoped_opaque_call(source) {
            return Ok(None);
        }
        self.reopen_scoped_opaque_call(source, true)?;
        let mut work = self
            .scratch
            .opaque_capture_uses
            .as_mut()
            .ok_or(Missing("opaque capture uses"))?
            .compound_dispatch
            .take()
            .ok_or(Missing("opaque capture uses entry"))?;
        let call = work.active.pop().ok_or(Missing("active query"))?;
        if matches!(call.phase, CallPhase::Opened) {
            work.publication.insert(
                source,
                CompoundPublication {
                    signature,
                    borrows,
                    destination: None,
                },
            );
            self.scratch
                .opaque_capture_uses
                .as_mut()
                .ok_or(Missing("opaque capture uses"))?
                .compound_dispatch = Some(work);
            return Ok(None);
        }
        let Some(Shape::Item(method, written, ..)) = self.shape(item).1 else {
            unreachable!()
        };
        let Some(Shape::Function { result: public, .. }) = self.shape(written).1 else {
            unreachable!()
        };
        let Some(Shape::Function {
            result: applied, ..
        }) = self.shape(signature).1
        else {
            unreachable!()
        };
        let mut leaves = work.leaves.drain(call.first..);
        let selected = self
            .rewrite_compound_opaques(source, method, public, true, |body, id, term| {
                let leaf = leaves.next().ok_or(Missing("compound opaque leaf"))?;
                debug_assert_eq!(leaf.term, term);
                let Some(Shape::Opaque(_, flags, ..)) = body.shape(term).1 else {
                    unreachable!()
                };
                // An ordinary result field can still determine a method
                // argument. Keep that inference term in the selected view.
                body.scratch
                    .terms
                    .finish_known(&mut body.checker.typed.types, term)
                    .map_err(|failure| body.checker.error(source, failure.message()))?;
                let terms = &mut body.scratch.terms;
                let term = terms.root(term);
                let Some(Shape::Opaque(_, _, _, arguments)) =
                    terms.shape(&body.checker.typed.types, term)
                else {
                    unreachable!()
                };
                work.arguments.clear();
                work.arguments.extend_from_slice(terms.item_arguments(
                    &body.checker.typed.types,
                    term,
                    arguments,
                ));
                let view = terms.defer_opaque(id, flags, leaf.opened, &work.arguments);
                body.apply_call_override(source, id, view, call.evidence)?;
                body.apply_call_override(source, id, term, call.evidence)
            })?
            .unwrap_or(public);
        drop(leaves);
        let written = self.replace_call_result(written, selected);
        self.scratch.terms.select_item_signature(item, written);
        let result = self
            .rewrite_compound_opaques(source, method, applied, true, |body, id, term| {
                body.checker.apply_opaque_override(
                    source,
                    id,
                    term,
                    call.evidence,
                    (
                        &mut body.scratch.terms,
                        &mut body.scratch.call_substitution,
                        declarations::traits::OpaqueOverrideMode::ScopedInvocation,
                    ),
                )
            })?
            .unwrap_or(applied);
        let signature = self.replace_call_result(signature, result);
        work.publication.insert(
            source,
            CompoundPublication {
                signature,
                borrows,
                destination: None,
            },
        );
        self.scratch
            .opaque_capture_uses
            .as_mut()
            .ok_or(Missing("opaque capture uses"))?
            .compound_dispatch = Some(work);
        Ok(Some((signature, result)))
    }

    pub(in crate::names::types::body) fn scoped_opaque_destination(
        &self,
        site: Site,
    ) -> Option<Site> {
        let work = self
            .scratch
            .opaque_capture_uses
            .as_ref()?
            .compound_dispatch
            .as_ref()?;
        if work.publication.is_empty() {
            return None;
        }
        let site = self.transparent(site);
        let Syntax::Call(callee, _) = self.checker.syntax(site) else {
            return None;
        };
        let source = self.transparent(site.child(callee));
        work.publication.contains_key(&source).then_some(source)
    }

    pub(in crate::names::types::body) fn retain_scoped_opaque_destination(
        &mut self,
        source: Site,
        destination: Term,
    ) -> FactResult<()> {
        let work = self
            .scratch
            .opaque_capture_uses
            .as_mut()
            .ok_or(Missing("opaque capture uses"))?
            .compound_dispatch
            .as_mut()
            .ok_or(Missing("compound dispatch"))?;
        work.publication
            .get_mut(&source)
            .ok_or(Missing("opaque call publication"))?
            .destination = Some(destination);
        Ok(())
    }

    pub(in crate::names::types::body) fn take_scoped_opaque_item(
        &mut self,
        source: Site,
    ) -> Option<CompoundPublication> {
        self.scratch
            .opaque_capture_uses
            .as_mut()?
            .compound_dispatch
            .as_mut()?
            .publication
            .remove(&source)
    }

    pub(in crate::names::types::body) fn publish_scoped_opaque_item(
        &mut self,
        item: Term,
        call: CompoundPublication,
    ) -> Result<TypeId> {
        if let Some(destination) = call.destination {
            self.finish_term(destination)?;
        }
        let Some(Shape::Item(_, written, ..)) = self.shape(item).1 else {
            unreachable!()
        };
        self.publish_compound_inputs(written)?;
        let item = self.finish_term(item)?;
        self.publish_compound_inputs(call.signature)?;
        self.finish_term(call.signature)?;
        self.publish_call_argument_borrows(call.borrows)?;
        Ok(item)
    }

    fn publish_compound_inputs(&mut self, signature: Term) -> Result<()> {
        let (signature, Some(Shape::Function { parameters, .. })) = self.shape(signature) else {
            unreachable!()
        };
        let len = self
            .scratch
            .terms
            .list_len(&self.checker.typed.types, signature, parameters);
        for index in 0..len {
            let parameter = self.scratch.terms.list_child(
                &self.checker.typed.types,
                signature,
                parameters,
                index,
            );
            self.finish_term(parameter)?;
        }
        Ok(())
    }
}
