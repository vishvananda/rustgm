use super::*;
use crate::names::source_bindings::Role;
use declarations::receivers::receiver_step;

impl Body<'_, '_> {
    pub(super) fn retain_receiver_borrow_origin(
        &mut self,
        site: Site,
        mut operand: Term,
        adjusted: Term,
        (steps, count): (std::ops::Range<u32>, u8),
    ) -> Result<()> {
        let Some(Shape::Reference(_, borrow, _)) = self.shape(adjusted).1 else {
            return Ok(());
        };
        let mut origin = None;
        for index in steps {
            let step = self.scratch.deref_steps[index as usize];
            self.receiver_reference_origin(&mut operand, &mut origin, step.references());
            operand = match step {
                DerefStep::OwnedBox { owner, .. } => self.box_payload(site, owner)?.unwrap(),
                DerefStep::Trait { signature, .. } => {
                    let (
                        signature,
                        Some(Shape::Function {
                            parameters, result, ..
                        }),
                    ) = self.shape(signature)
                    else {
                        unreachable!()
                    };
                    let receiver = self.scratch.terms.list_child(
                        &self.checker.typed.types,
                        signature,
                        parameters,
                        0,
                    );
                    let Some(Shape::Reference(_, input, _)) = self.shape(receiver).1 else {
                        unreachable!()
                    };
                    let Some(Shape::Reference(_, output, target)) = self.shape(result).1 else {
                        unreachable!()
                    };
                    if let Some(origin) = origin {
                        self.require_predicate(site, Predicate::Region(origin, input));
                    }
                    origin = Some(output);
                    target
                }
            };
        }
        self.receiver_reference_origin(&mut operand, &mut origin, u32::from(count));
        if let Some(origin) = origin {
            // The closure result is inferred before the completed place proof.
            self.require_predicate(site, Predicate::Region(origin, borrow));
        }
        Ok(())
    }

    fn receiver_reference_origin(
        &mut self,
        operand: &mut Term,
        origin: &mut Option<Region>,
        count: u32,
    ) {
        for _ in 0..count {
            let Some(Shape::Reference(_, region, referent)) = self.shape(*operand).1 else {
                return;
            };
            *origin = Some(region);
            *operand = referent;
        }
    }

    // These layers discover Self while keeping the wrapper as the operand.
    pub(super) fn extend_wrapped_receiver(
        &mut self,
        site: Site,
        mut end: usize,
        layers: &mut [ReceiverLayer],
        referents: &mut [Term],
    ) -> Result<usize> {
        while let Some((layer, child)) = self.wrapped_receiver_step(site, referents[end])? {
            end += 1;
            let Some(slot) = layers.get_mut(end) else {
                return Err(self
                    .checker
                    .error(site, "method candidate work budget exhausted"));
            };
            *slot = layer;
            referents[end] = child;
        }
        Ok(end)
    }

    fn wrapped_receiver_step(
        &mut self,
        site: Site,
        subject: Term,
    ) -> Result<Option<(ReceiverLayer, Term)>> {
        let graph = self.checker.graph;
        let terms = &self.scratch.terms;
        let types = &self.checker.typed.types;
        let root = terms.find_root(subject);
        if let Some(step) = receiver_step(
            graph,
            root,
            |term| terms.shape(types, terms.find_root(term)),
            |owner, list| {
                let [Argument::Type(pointer), ..] =
                    terms.item_arguments(types, terms.find_root(owner), list)
                else {
                    return None;
                };
                Some(*pointer)
            },
        ) {
            return Ok(Some(step));
        }
        let (Some(Shape::Aggregate(head, ..)), Some(marker)) =
            (terms.shape(types, root), graph.role(Role::LegacyReceiver))
        else {
            return Ok(None);
        };
        if !self.checker.for_lowir || !graph.has_source_sysroot() {
            return Ok(None);
        }
        let assumptions = &self.scratch.trait_work.assumptions;
        let assumed = root.concrete().is_some_and(|subject| {
            assumptions
                .for_subject(subject)
                .iter()
                .any(|goal| goal.definition == marker)
        });
        if !assumed && !self.checker.has_legacy_receiver_impl(marker, head) {
            return Ok(None);
        }
        let Some(ty) = self.known_method_subject(site, root)? else {
            return Ok(None);
        };
        self.prepare_trait_assumptions()?;
        let lookup = self.scratch.deref_targets.get_or_insert_with(Box::default);
        Ok(lookup
            .target(
                self.checker,
                site,
                &self.scratch.trait_work.assumptions,
                Some(marker),
                ty,
            )?
            .map(|child| (ReceiverLayer::Legacy(head), child.into())))
    }

    pub(super) fn pick_wrapped_inherent(
        &mut self,
        site: Site,
        name: crate::names::NameId,
        layers: &[ReceiverLayer],
        referents: &[Term],
        prefix: usize,
    ) -> Result<Option<(DefId, Term)>> {
        for index in prefix..layers.len() {
            if layers[index] == ReceiverLayer::Pin {
                continue;
            }
            let subject = referents[index];
            let Some(head) = self.inherent_receiver_head(subject) else {
                continue;
            };
            self.checker.demand_inherent_member(site, head, name)?;
            let key = (head, name);
            if self.checker.inherent.names.contains_key(&key)
                && let (Some(method), _) =
                    self.pick_inherent(site, Some(subject), key, Some(&layers[..=index]), false)?
            {
                return Ok(Some((method, subject)));
            }
        }
        Ok(None)
    }
}
