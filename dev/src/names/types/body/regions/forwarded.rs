use super::{
    Body, DefId, Function, Predicate, Region, RegionFact, RegionOrigin, Shape, Site, Term, TypeId,
    shift,
};
use crate::names::types::FactResult;
use crate::names::types::declarations::traits::Goal;
use crate::names::types::regions::{quantified, scoped_proofs::Position};
use crate::names::types::store::List;
use crate::syntax::items::ItemKind;

#[derive(Clone, Copy)]
pub(in crate::names::types::body) enum Family {
    Result { parent: TypeId, selected: TypeId },
    Invocation(Call),
}

#[derive(Clone, Copy)]
pub(in crate::names::types::body) struct Call {
    pub(in crate::names::types::body) source: Site,
    pub(in crate::names::types::body) invocation: Site,
    pub(in crate::names::types::body) subject: TypeId,
    pub(in crate::names::types::body) lifetime: Region,
    destination: TypeId,
    slot: Region,
    mutable: bool,
    pub(in crate::names::types::body) checked: bool,
}

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn forwarded_family_invocation(&self) -> Option<Call> {
        let Some(Family::Invocation(call)) = self.forwarded_family else {
            return None;
        };
        Some(call)
    }

    pub(in crate::names::types::body) fn prepare_forwarded_family_call(
        &mut self,
        source: Site,
        declaration: DefId,
        goal: &Goal,
    ) -> FactResult<()> {
        let Some(Family::Result { parent, selected }) = self.forwarded_family else {
            return Ok(());
        };
        let Some((invocation, hint)) = self.constructor_hint else {
            return Ok(());
        };
        if hint.concrete() != Some(selected)
            || self.reborrow_source(self.regions.root) != invocation
            || goal.lifetimes != List::EMPTY
            || !goal.arguments.is_empty()
        {
            return Ok(());
        }
        let checker = &self.checker;
        let types = &checker.typed.types;
        let Some((formal, 1)) = checker.borrowed_family_result(declaration) else {
            return Ok(());
        };
        let Shape::Reference(_, capture, subject) = types.get(parent) else {
            unreachable!()
        };
        let Shape::Projection(member, selected_subject, trait_lifetimes, inputs) =
            types.get(selected)
        else {
            unreachable!()
        };
        let Shape::Projection(formal_member, _, _, formal_inputs) = types.get(formal) else {
            unreachable!()
        };
        let (lifetimes, arguments) = types.arguments.family_arguments(inputs);
        let (formal_lifetimes, formal_arguments) = types.arguments.family_arguments(formal_inputs);
        let [slot @ Region::Bound { depth: 0, index }] = *types.region_lists.get(lifetimes) else {
            return Ok(());
        };
        let universal_count = self.scratch.trait_work.universal_count;
        if member != formal_member
            || selected_subject != subject
            || goal.subject.concrete() != Some(subject)
            || trait_lifetimes != List::EMPTY
            || arguments != List::EMPTY
            || formal_arguments != List::EMPTY
            || types.region_lists.get(formal_lifetimes) != [Region::Bound { depth: 0, index: 0 }]
            || index >= universal_count
        {
            return Ok(());
        }
        let Some((receiver, 1)) = self.method_receiver_shape(declaration) else {
            return Ok(());
        };
        let Shape::Reference(mutable, Region::Bound { depth: 0, index: 0 }, _) =
            types.get(receiver)
        else {
            return Ok(());
        };
        let Some(item) = checker.typed.definitions[declaration.index()] else {
            return Ok(());
        };
        let Shape::Item(_, signature, ..) = types.get(item) else {
            return Ok(());
        };
        let Shape::Function { parameters, .. } = types.get(signature) else {
            return Ok(());
        };
        if types
            .lists
            .get(parameters)
            .iter()
            .any(|&ty| types.contains_projection(ty))
        {
            return Ok(());
        }
        // Keep the nominal capture proof at lookup. The invocation uses the
        // caller alias of the method slot supplied by the result context.
        self.open_dispatch_aliases(source);
        let lifetime = self.scratch.trait_work.universal_alias(slot);
        let position = Position::body(&self.checker.typed, self.regions.next.get())?;
        let witness = self.region_var(source, RegionOrigin::QuantifiedProof);
        self.checker.typed.regions.push(RegionFact::equality(
            self.regions.root,
            source,
            witness,
            capture,
        ));
        self.retain_forwarding_proof(source, position, 1)?;
        self.forwarded_family = Some(Family::Invocation(Call {
            source,
            invocation,
            subject,
            lifetime,
            destination: selected,
            slot,
            mutable,
            checked: false,
        }));

        Ok(())
    }

    pub(in crate::names::types::body) fn forwarded_family_call_lifetime(
        &mut self,
        site: Site,
    ) -> Option<Region> {
        let call = self
            .forwarded_family_invocation()
            .filter(|call| call.invocation == site)?;
        self.checker
            .typed
            .types
            .intern(Shape::Reference(call.mutable, call.slot, call.subject));
        Some(call.lifetime)
    }

    pub(in crate::names::types::body) fn retain_forwarding_proof(
        &mut self,
        source: Site,
        start: Position,
        binders: u32,
    ) -> FactResult<()> {
        let typed = &mut self.checker.typed;
        let proof = typed.contracts.dispatch_proofs.len();
        typed.retain_dispatch_proof(self.regions.root, source, start, self.regions.next.get())?;
        let scoped = typed
            .contracts
            .scoped_proofs
            .get_or_insert_with(Box::default);
        if binders == 0 {
            scoped.push(proof, 0, None)?;
        } else {
            scoped.push_explicit_binder(proof, binders)?;
        }

        Ok(())
    }

    pub(in crate::names::types::body) fn retain_forwarded_invocation_use(
        &mut self,
        source: Site,
        call: Call,
    ) {
        self.forwarded_family = Some(Family::Invocation(Call {
            checked: true,
            ..call
        }));
        // The invocation imports the scoped application into the body.
        self.retain_forwarded_family_use(source, call);
    }

    pub(in crate::names::types::body) fn retain_forwarded_return_uses(
        &mut self,
        source: Site,
        actual: Term,
        expected: Term,
    ) {
        let Some(call) = self
            .forwarded_family_invocation()
            .filter(|call| call.checked)
        else {
            return;
        };
        if source != self.regions.root || expected.concrete() != Some(call.destination) {
            return;
        }
        let types = &self.checker.typed.types;
        let Some(actual) = actual.concrete() else {
            return;
        };
        let Shape::Projection(declaration, _, _, _) = types.get(call.destination) else {
            unreachable!()
        };
        // Each side of the coercion contributes its projected type use.
        // Translate its written lifetime to the caller's checked alias.
        for ty in [actual, call.destination] {
            let types = &self.checker.typed.types;
            let Shape::Projection(member, subject, parent, inputs) = types.get(ty) else {
                continue;
            };
            let (slots, args) = types.arguments.family_arguments(inputs);
            if member == declaration
                && subject == call.subject
                && parent == List::EMPTY
                && args == List::EMPTY
                && let [slot] = types.region_lists.get(slots)
                && self.scratch.trait_work.universal_alias(*slot) == call.lifetime
            {
                self.retain_forwarded_family_use(source, call);
            }
        }
    }

    fn retain_forwarded_family_use(&mut self, source: Site, call: Call) {
        self.checker.typed.regions.push(RegionFact::equality(
            self.regions.root,
            source,
            call.lifetime,
            call.lifetime,
        ));
        self.require_predicate(source, Predicate::Type(call.subject, call.lifetime));
    }
}

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn retain_family_result_regions(
        &mut self,
        function: Function,
        selected: TypeId,
        binders: u32,
        requirements: usize,
    ) {
        let checker = &self.checker;
        let types = &checker.typed.types;
        if !checker.borrowed_family_projection(selected) {
            return;
        }
        let parent = checker
            .typed
            .normalized_node(function.source)
            .and_then(|(written, _)| {
                let Shape::Item(_, signature, ..) = types.get(written) else {
                    return None;
                };
                let Shape::Function { result, .. } = types.get(signature) else {
                    return None;
                };
                checker.reference_forwarded_family(result, selected)
            });
        if let Some(parent) = parent {
            self.forwarded_family = Some(Family::Result { parent, selected });
        }
        let ItemKind::Function {
            result: Some(source),
            ..
        } = checker.item(function.source).kind
        else {
            return;
        };
        let source = function.source.child(source);
        if parent.is_none() && checker.typed.normalized_node(source) != Some((selected, selected)) {
            return;
        }
        let written = &checker.typed.contracts.uses;
        let start = written[requirements..]
            .iter()
            .rposition(|&(_, site, _)| site != source)
            .map_or(requirements, |index| requirements + index + 1);
        if start == written.len() {
            return;
        }
        let crate_data = &mut self.checker.typed;
        let types = &crate_data.types;
        let Shape::Projection(_, subject, trait_regions, inputs) = types.get(selected) else {
            unreachable!()
        };
        let (family_regions, family_arguments) = types.arguments.family_arguments(inputs);
        let aliases = &mut self.scratch.call_binders;
        aliases.clear();
        aliases.extend((0..binders).map(|index| Region::Bound { depth: 0, index }));
        let mut open_slot = |facts: &mut Vec<RegionFact>, bound| {
            if let Region::Bound { depth: 0, index } = bound
                && aliases.get(index as usize) == Some(&bound)
            {
                let region = self
                    .regions
                    .fresh(facts, function.body, RegionOrigin::Inference);
                aliases[index as usize] = region;
                facts.push(RegionFact::equality(
                    function.body,
                    function.body,
                    region,
                    bound,
                ));
            }
        };
        let trait_regions = if parent.is_some() {
            List::EMPTY
        } else {
            trait_regions
        };
        for &bound in types
            .region_lists
            .get(trait_regions)
            .iter()
            .chain(types.region_lists.get(family_regions))
        {
            open_slot(&mut crate_data.regions, bound);
        }
        if parent.is_none() {
            use crate::names::types::declarations::generics::Argument;
            let type_inputs = types
                .arguments
                .get(inputs)
                .iter()
                .chain(types.arguments.get(family_arguments));
            // Summarize the canonical arguments, since different owners can
            // use the same capture shape behind different projection IDs.
            for ty in type_inputs
                .filter_map(|arg| match *arg {
                    Argument::Type(ty) => ty.concrete(),
                    Argument::Const(_) => None,
                })
                .chain([subject])
                .filter(|&ty| types.has_regions(ty))
            {
                for &bound in &self.scratch.region_types.summary(crate_data, ty).free {
                    open_slot(&mut crate_data.regions, bound);
                }
            }
        }
        let regions = &self.scratch.call_binders;
        let open = |region, nesting| match region {
            Region::Bound { depth, index } if depth == nesting => regions
                .get(index as usize)
                .map_or(region, |&value| shift(value, nesting)),
            _ => region,
        };
        let requirements = &mut crate_data.contracts.uses[start..];
        requirements.reverse();
        self.scratch.substitutions.reset();
        for (_, source, predicate) in requirements {
            *source = function.body;
            *predicate = quantified::rewrite(
                &mut crate_data.types,
                &mut self.scratch.substitutions,
                *predicate,
                &open,
            );
        }
    }
}
