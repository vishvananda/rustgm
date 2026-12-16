use super::{Argument, Checker, DefId, Region, Result, Role, Shape, Site, TypeId, store};
use store::List;

impl Checker<'_> {
    pub(super) fn check_await_conversion(
        &mut self,
        site: Site,
        (conversion_trait, conversion): (DefId, DefId),
    ) -> Result<()> {
        let typed = &self.typed;
        let invalid_conversion = || {
            self.error(
                site,
                "await requires the actual required safe by-value IntoFuture method",
            )
        };
        let Some((0, &[input], _)) = self.source_method_signature(conversion) else {
            return Err(invalid_conversion());
        };
        if !self.source_required_method(conversion)
            || typed
                .traits
                .identities
                .get(&conversion_trait)
                .is_none_or(|identity| {
                    identity.subject != input
                        || identity.arguments != List::EMPTY
                        || identity.lifetimes != List::EMPTY
                })
        {
            return Err(invalid_conversion());
        }
        self.typed.await_conversion_checked = true;
        Ok(())
    }

    pub(in crate::names::types) fn require_poll_contract(&mut self, site: Site) -> Result<()> {
        if self.typed.await_variants.is_none() {
            let poll = self.source_trait_method(
                site,
                Role::FuturePoll,
                (
                    "async body requires its source Future method",
                    "source poll method must belong to a trait",
                ),
            )?;
            self.check_poll_contract(site, poll)?;
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn check_poll_contract(
        &mut self,
        site: Site,
        (future, poll): (DefId, DefId),
    ) -> Result<()> {
        let typed = &self.typed;
        let graph = self.graph;
        let (Some(pin), Some(context), Some(state)) = (
            graph.role(Role::Pin),
            graph.role(Role::Context),
            graph.role(Role::Poll),
        ) else {
            return Err(self.error(
                site,
                "poll operation requires its actual completed nominal role",
            ));
        };
        let invalid_poll = || {
            self.error(site, "demanded poll requires its actual ordinary required member and three independent public binder slots")
        };
        let Some((3, &[receiver, context_ref], result)) = self.source_method_signature(poll) else {
            return Err(invalid_poll());
        };
        let Some(identity) = typed.traits.identities.get(&future) else {
            return Err(invalid_poll());
        };
        if Some(future) != graph.role(Role::Future)
            || !self.source_required_method(poll)
            || !self.poll_inputs([receiver, context_ref], [pin, context], identity.subject)
        {
            return Err(invalid_poll());
        }
        let invalid_output = || self.error(site, "poll result lost its actual Output projection");
        let (nominal, item) = self
            .source_payload(result, state)
            .ok_or_else(invalid_output)?;
        let Shape::Projection(member, subject, List::EMPTY, List::EMPTY) = typed.types.get(item)
        else {
            return Err(invalid_output());
        };
        if Some(member) != graph.role(Role::FutureOutput) || subject != identity.subject {
            return Err(invalid_output());
        }
        let (Some(ready), Some(pending)) =
            (graph.role(Role::PollReady), graph.role(Role::PollPending))
        else {
            return Err(self.error(site, "await requires source Ready and Pending"));
        };
        let variants = [ready, pending];
        let invalid = "poll result lost its two actual variants";
        self.check_payload_variants(site, nominal, variants, (invalid, invalid))?;
        self.typed.await_variants = Some(variants);
        Ok(())
    }

    fn poll_inputs(
        &self,
        [receiver, context_ref]: [TypeId; 2],
        [pin, context]: [DefId; 2],
        subject: TypeId,
    ) -> bool {
        let types = &self.typed.types;
        let Some(receiver_region) = self.pinned_self_region(receiver, pin, subject) else {
            return false;
        };
        let Shape::Reference(true, context_region, context_type) = types.get(context_ref) else {
            return false;
        };
        let Shape::Aggregate(context_definition, _, regions, List::EMPTY) = types.get(context_type)
        else {
            return false;
        };
        let &[inner_region] = types.region_lists.get(regions) else {
            return false;
        };
        let bound = |region| {
            matches!(
                region,
                Region::Bound {
                    depth: 0,
                    index: 0..=2
                }
            )
        };
        context_definition == context
            && [receiver_region, context_region, inner_region]
                .into_iter()
                .all(bound)
            && receiver_region != context_region
            && receiver_region != inner_region
            && context_region != inner_region
    }

    pub(super) fn pinned_self_region(
        &self,
        receiver: TypeId,
        pin: DefId,
        subject: TypeId,
    ) -> Option<Region> {
        let types = &self.typed.types;
        let Shape::Aggregate(pin_def, nominal, List::EMPTY, arguments) = types.get(receiver) else {
            return None;
        };
        let [Argument::Type(pointer)] = types.arguments.get(arguments) else {
            return None;
        };
        let pointer_type = pointer.concrete();
        if self.for_lowir {
            let aggregates = &self.typed.aggregates;
            let declared = &aggregates.nominals[nominal as usize];
            let [variant] = aggregates.variants(nominal) else {
                return None;
            };
            let Shape::Aggregate(_, _, _, formal_arguments) = types.get(declared.ty) else {
                return None;
            };
            let [Argument::Type(formal)] = types.arguments.get(formal_arguments) else {
                return None;
            };
            if !declared.repr.transparent
                || variant.fields.len() != 1
                || formal.concrete() != Some(aggregates.fields[variant.fields.start as usize].ty)
            {
                return None;
            }
        }
        let Some(Shape::Reference(true, receiver_region, target_type)) =
            pointer_type.map(|ty| types.get(ty))
        else {
            return None;
        };
        (pin_def == pin && target_type == subject).then_some(receiver_region)
    }
}
