use super::super::traits::{
    Application, Assumptions, DeclarationAliases, Goal, Outcome, ReceiverCandidateViews, TraitProof,
};
use super::{
    Checker, DefId, HashMap, Inventory, List, OwnerKind, ReceiverLayer, Result, Shape, Site, Terms,
    TypeId, receiver_type_step, regions,
};
use crate::names::source_bindings::Role;

pub(super) const RECEIVER_TARGET: &str =
    "receiver requires its actual implementation and Target chain to Self";

pub(super) struct LegacyReceiverProof {
    solver: TraitProof,
    assumptions: Assumptions,
    terms: Terms,
    regions: regions::Proof,
}

impl LegacyReceiverProof {
    pub(super) fn new(
        checker: &mut Checker<'_>,
        source: Site,
        (method, owner): (DefId, DefId),
        binders: u32,
    ) -> Result<Self> {
        let mut assumptions = Assumptions::default();
        assumptions.extend_impl_header(checker, owner, source)?;
        assumptions.extend(checker, method, source)?;
        let mut regions = regions::Proof::default();
        regions.start(binders, 0, &[]);
        for &(source, predicate) in &assumptions.implied {
            regions.predicate(&checker.typed, predicate, true, source);
        }
        Ok(Self {
            solver: TraitProof::default(),
            assumptions,
            terms: Terms::default(),
            regions,
        })
    }

    pub(super) fn target(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        subject: TypeId,
    ) -> Result<Option<TypeId>> {
        self.target_with_alias(checker, source, (subject, subject), None)
    }

    fn target_with_alias(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        receiver: (TypeId, TypeId),
        views: Option<&mut ReceiverCandidateViews>,
    ) -> Result<Option<TypeId>> {
        let target = self.solver.legacy_receiver_target(
            checker,
            source,
            receiver,
            (&mut self.terms, &self.assumptions, &mut self.regions),
            views,
        )?;
        if target.is_some()
            && self
                .regions
                .prove_capabilities(&checker.typed, checker.graph, source, [])
                .is_ok()
            && self
                .regions
                .check_outlives(checker.graph, source, "receiver type does not match Self")
                .is_ok()
        {
            return Ok(target);
        }
        Ok(None)
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn check_source_resumable_receivers(&mut self) -> Result<()> {
        if !self.inspect_source_types() {
            return Ok(());
        }
        let mut views = ReceiverCandidateViews::default();
        for role in [Role::FuturePoll, Role::CoroutineResume] {
            let Some(method) = self.graph.role(role) else {
                continue;
            };
            let Some(&(trait_def, _)) = self.typed.traits.method_traits.get(&method) else {
                continue;
            };
            let identity = self.typed.traits.identities[&trait_def];
            self.check_source_resume_receiver(method, trait_def, identity.subject, &mut views)?;
        }
        self.check_wrapped_deref_inputs()?;
        for role in [Role::FuturePoll, Role::CoroutineResume] {
            let Some(method) = self.graph.role(role) else {
                continue;
            };
            let Some(&(trait_def, _)) = self.typed.traits.method_traits.get(&method) else {
                continue;
            };
            for index in 0..self.typed.traits.implementations.len() {
                let implementation = self.typed.traits.implementations[index];
                if implementation.application.definition != trait_def {
                    continue;
                }
                for index in implementation.methods.0..implementation.methods.1 {
                    let dispatch = self.typed.traits.methods[index as usize];
                    if dispatch.declaration == method && dispatch.selected != method {
                        self.check_source_resume_receiver(
                            dispatch.selected,
                            implementation.owner,
                            implementation.application.subject,
                            &mut views,
                        )?;
                    }
                }
            }
        }
        self.check_inspected_wrapped_receivers(&mut views)
    }

    fn check_wrapped_deref_inputs(&mut self) -> Result<()> {
        let Some(deref) = self.graph.role(Role::Deref) else {
            return Ok(());
        };
        let mut proof = regions::Proof::default();
        let mut aliases = DeclarationAliases::default();
        let mut static_input = regions::substitute::Substituter::default();
        for &implementation in &self.typed.traits.implementations {
            if implementation.application.definition != deref {
                continue;
            }
            let Some(source) = self.graph.def(implementation.owner).site else {
                continue;
            };
            let Some(pointer) = self.legacy_reference_input(implementation.application.subject)
            else {
                continue;
            };
            let binders = implementation.universals;
            proof.start(binders, 0, &[]);
            aliases.open(self, &mut proof, binders, source)?;
            let (opened, _) = aliases.equation(&mut self.typed.types, (pointer, pointer));
            static_input.reset();
            super::super::traits::retain_condition_shape(
                &mut self.typed.types,
                &mut static_input,
                opened,
            );
            proof.well_formed(&self.typed, pointer, true, source);
            proof.well_formed(&self.typed, opened, false, source);
            proof.check(self.graph, source)?;
        }
        Ok(())
    }

    fn check_source_resume_receiver(
        &mut self,
        method: DefId,
        owner: DefId,
        subject: TypeId,
        views: &mut ReceiverCandidateViews,
    ) -> Result<()> {
        let Some(source) = self.graph.def(method).site else {
            return Ok(());
        };
        let Some(item) = self.typed.definitions[method.index()] else {
            return Ok(());
        };
        let Shape::Item(_, signature, ..) = self.typed.types.get(item) else {
            return Ok(());
        };
        let Shape::Function {
            parameters,
            binders,
            ..
        } = self.typed.types.get(signature)
        else {
            unreachable!()
        };
        let Some(&receiver) = self.typed.types.lists.get(parameters).first() else {
            return Ok(());
        };
        let Shape::Aggregate(def, ..) = self.typed.types.get(receiver) else {
            return Ok(());
        };
        if self.graph.role(Role::Pin) != Some(def) {
            return Ok(());
        }
        let Some((source, ..)) = self.method_receiver(source, self.item(source), subject)? else {
            return Ok(());
        };
        if self.graph.role(Role::LegacyReceiver).is_none() {
            return Err(self.error(
                source,
                "receiver lacks its completed actual LegacyReceiver trait",
            ));
        }
        self.check_source_wrapped_receiver(
            (method, owner),
            source,
            (receiver, subject),
            binders,
            Some((views, receiver)),
        )
    }

    fn check_inspected_wrapped_receivers(
        &mut self,
        views: &mut ReceiverCandidateViews,
    ) -> Result<()> {
        let graph = self.graph;
        let resumable = [Role::Future, Role::Coroutine].map(|role| graph.role(role));
        let mut last_unconditional = None;
        for index in 0..self.typed.associated.members.len() {
            let member = self.typed.associated.members[index];
            let Some((mut receiver, depth)) = member.receiver else {
                continue;
            };
            if depth == 0 {
                continue;
            }
            let written = receiver;
            let owner = self.typed.associated.owners[member.owner as usize];
            let predicate_owner = match owner.kind {
                OwnerKind::Trait(def) | OwnerKind::TraitImpl(def)
                    if resumable.contains(&Some(def)) =>
                {
                    continue;
                }
                OwnerKind::Trait(def) => def,
                _ => owner.self_def,
            };
            let typed = &self.typed;
            let subject = typed.definition_type(owner.self_def)?;
            for _ in 0..depth {
                let Shape::Reference(_, _, child) = typed.types.get(receiver) else {
                    break;
                };
                receiver = child;
            }
            let method = member.def;
            let Some(item) = graph.def(method).site else {
                continue;
            };
            if receiver == subject || self.legacy_reference_input(receiver).is_none() {
                continue;
            }
            let Shape::Item(_, sig, ..) = typed.types.get(typed.definition_type(method)?) else {
                unreachable!()
            };
            let Shape::Function { binders, .. } = typed.types.get(sig) else {
                unreachable!()
            };
            // Methods in the same impl can share the receiver proof when
            // their signatures agree and neither adds local premises.
            let unconditional = owner.kind == OwnerKind::Inherent
                && !self.parameterized(method)
                && self.owner_predicates(method).is_empty()
                && typed
                    .contracts
                    .signatures
                    .get(&method)
                    .is_none_or(|contract| contract.predicates.is_empty());
            let key = (predicate_owner, sig);
            if unconditional && last_unconditional == Some(key) {
                continue;
            }
            let Some((source, ..)) = self.method_receiver(item, self.item(item), subject)? else {
                continue;
            };
            if self
                .receiver_identity(method, source, receiver, subject, binders)
                .is_ok()
            {
                continue;
            }
            self.check_source_wrapped_receiver(
                (method, predicate_owner),
                source,
                (receiver, subject),
                binders,
                Some((views, written)),
            )?;
            if unconditional {
                last_unconditional = Some(key);
            }
        }
        Ok(())
    }

    pub(super) fn check_source_wrapped_receiver(
        &mut self,
        (method, owner): (DefId, DefId),
        source: Site,
        (receiver, subject): (TypeId, TypeId),
        binders: u32,
        inspected: Option<(&mut ReceiverCandidateViews, TypeId)>,
    ) -> Result<()> {
        let mut work = LegacyReceiverProof::new(self, source, (method, owner), binders)?;
        work.regions
            .well_formed(&self.typed, receiver, true, source);
        let Some((views, mut written)) = inspected else {
            let target = work.target(self, source, receiver)?;
            return self.prove_receiver_target(
                source,
                (method, binders),
                (target, subject),
                &mut work,
            );
        };
        let mut aliases = DeclarationAliases::default();
        aliases.open(self, &mut work.regions, binders, source)?;
        let (opened, subject) = aliases.equation(&mut self.typed.types, (receiver, subject));
        let mut static_input = regions::substitute::Substituter::default();
        super::super::traits::retain_condition_shape(
            &mut self.typed.types,
            &mut static_input,
            opened,
        );
        work.regions.well_formed(&self.typed, opened, true, source);
        let target = work.target_with_alias(self, source, (receiver, opened), Some(views))?;
        self.prove_receiver_target(source, (method, binders), (target, subject), &mut work)?;
        while let Shape::Reference(_, region, child) = self.typed.types.get(written) {
            work.regions
                .alias_declaration_region(&self.typed, source, region);
            written = child;
        }
        if let Some(pointer) = self.legacy_reference_input(opened)
            && let Shape::Reference(mutable, lifetime, pointee) = self.typed.types.get(pointer)
        {
            let lifetime = work
                .regions
                .alias_declaration_region(&self.typed, source, lifetime);
            let view = self
                .typed
                .types
                .intern(Shape::Reference(mutable, lifetime, pointee));
            work.regions.well_formed(&self.typed, pointer, true, source);
            work.regions.well_formed(&self.typed, view, false, source);
            work.regions.check(self.graph, source)?;
        }
        Ok(())
    }

    fn prove_receiver_target(
        &mut self,
        source: Site,
        (method, binders): (DefId, u32),
        (mut target, subject): (Option<TypeId>, TypeId),
        work: &mut LegacyReceiverProof,
    ) -> Result<()> {
        for _ in 0..128 {
            let Some(ty) = target else { break };
            if self
                .receiver_identity(method, source, ty, subject, binders)
                .is_ok()
            {
                return Ok(());
            }
            target = match self.typed.types.get(ty) {
                Shape::Reference(_, _, referent) => Some(referent),
                Shape::Aggregate(..) => work.target(self, source, ty)?,
                _ => None,
            };
        }
        Err(self.error(source, RECEIVER_TARGET))
    }
}

impl Inventory {
    pub(super) fn record_legacy_receiver_tail(
        &mut self,
        method: DefId,
        layers: Vec<ReceiverLayer>,
    ) {
        if !layers.is_empty() {
            self.legacy_receiver_tails
                .get_or_insert_with(Box::default)
                .insert(method, layers.into_boxed_slice());
        }
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn has_legacy_receiver_impl(
        &self,
        marker: DefId,
        head: DefId,
    ) -> bool {
        self.typed.traits.has_nominal_impl(marker, head)
            || self.has_imported_nominal_impl(marker, head)
    }

    pub(in crate::names::types) fn matches_legacy_receiver_tail(
        &mut self,
        source: Site,
        method: DefId,
        base: TypeId,
        layers: &[ReceiverLayer],
    ) -> Result<bool> {
        if let Some(tail) = self
            .typed
            .associated
            .legacy_receiver_tails
            .as_ref()
            .and_then(|tails| tails.get(&method))
        {
            return Ok(**tail == *layers);
        }
        let Some(define) = self.typed.definitions[method.index()] else {
            return Ok(false);
        };
        let crate_data = &self.typed;
        let Shape::Item(_, signature, ..) = crate_data.types.get(define) else {
            return Ok(false);
        };
        let Shape::Function { binders, .. } = crate_data.types.get(signature) else {
            return Ok(false);
        };
        let Some(owner) = crate_data.associated.method_predicate_owner(method) else {
            return Ok(false);
        };
        // Imported metadata supplies the receiver type and depth. Rebuild its
        // uncommon suffix from the same declaration proof on the first use.
        let mut proof = LegacyReceiverProof::new(self, source, (method, owner), binders)?;
        let mut tail = Vec::with_capacity(layers.len());
        let mut ty = base;
        for _ in layers {
            let types = &self.typed.types;
            if let Some((layer, child)) = receiver_type_step(self.graph, types, ty) {
                tail.push(layer);
                ty = child;
                continue;
            }
            let Shape::Aggregate(head, ..) = types.get(ty) else {
                return Ok(false);
            };
            let Some(child) = proof.target(self, source, ty)? else {
                return Ok(false);
            };
            if child == ty {
                return Ok(false);
            }
            tail.push(ReceiverLayer::Legacy(head));
            ty = child;
        }
        let matches = tail == layers;
        self.typed
            .associated
            .record_legacy_receiver_tail(method, tail);
        Ok(matches)
    }
}

#[derive(Default)]
pub(in crate::names::types) struct DerefTargetLookup {
    proof: TraitProof,
    terms: Terms,
    targets: HashMap<(TypeId, Option<DefId>), TypeId>,
}

impl DerefTargetLookup {
    pub(in crate::names::types) fn clear(&mut self) {
        self.proof.start_body();
        self.targets.clear();
    }

    pub(in crate::names::types) fn target(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        marker: Option<DefId>,
        subject: TypeId,
    ) -> Result<Option<TypeId>> {
        let key = (subject, marker);
        if let Some(&target) = self.targets.get(&key) {
            return Ok(Some(target));
        }
        let (Some(deref), Some(member)) = (
            checker.graph.role(Role::Deref),
            checker.graph.role(Role::DerefTarget),
        ) else {
            return Ok(None);
        };
        let application = |definition| Application {
            definition,
            subject,
            lifetimes: List::EMPTY,
            arguments: List::EMPTY,
        };
        let mut select = |checker: &mut Checker<'_>, application| {
            self.terms.reset();
            let goal = Goal::from_application(&checker.typed.types, application);
            self.proof
                .prove(checker, source, &mut self.terms, assumptions, &goal, None)
        };
        if let Some(marker) = marker
            && !matches!(select(checker, application(marker))?, Outcome::Proven(_))
        {
            return Ok(None);
        }
        let deref = application(deref);
        let Outcome::Proven(evidence) = select(checker, deref)? else {
            return Ok(None);
        };
        // Lookup only finds Self. The selected call checks its complete
        // receiver type and predicates with the caller's actual regions.
        let target = TraitProof::legacy_receiver_result(
            checker,
            source,
            assumptions,
            member,
            deref,
            evidence,
        )?
        .filter(|&target| target != subject);
        if let Some(target) = target {
            self.targets.insert(key, target);
        }
        Ok(target)
    }
}
