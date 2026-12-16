use super::{
    Application, Checker, DefId, HashMap, HashSet, List, NonZeroU32, Predicate, Region, Shape,
    Term, TypeId, regions,
};
use crate::names::types::FactResult;
use crate::names::types::regions::Capability;
use crate::source::Missing;
use crate::source::output_index;

#[derive(Default)]
pub(super) struct HeaderReceivers {
    signatures: HashMap<DefId, (TypeId, u32)>,
    formal: Vec<TypeId>,
    members: HashSet<DefId>,
    inherited: Option<Box<HashMap<DefId, (TypeId, u32)>>>,
}

impl Checker<'_> {
    pub(in crate::names::types::declarations) fn retain_inherited_header_input(
        &mut self,
        owner: DefId,
        method: DefId,
        binders: u32,
        inputs: &[Term],
        fields: &[Term],
    ) -> FactResult<()> {
        let Some(&(definition, _)) = self.typed.traits.method_traits.get(&method) else {
            return Ok(());
        };
        let Some(ty) = fields.first().and_then(|field| field.concrete()) else {
            return Ok(());
        };
        let types = &self.typed.types;
        let Shape::Projection(_, subject, lifetimes, List::EMPTY) = types.get(ty) else {
            return Ok(());
        };
        let mut matching_inputs = inputs
            .iter()
            .enumerate()
            .filter(|&(_, input)| *input == ty.into());
        let Some((index, _)) = matching_inputs.next() else {
            return Ok(());
        };
        if binders == 0
            || !fields.iter().all(|field| field.concrete() == Some(ty))
            || matching_inputs.next().is_some()
            || self.typed.traits.schemas[&definition].lifetimes != binders
            || inputs.iter().any(|input| input.concrete()
                .is_some_and(|other| other != ty
                    && (types.has_regions(other) || types.contains_projection(other))))
            || self.typed.traits.identities[&definition].subject != subject
            || !self.owner_predicates(owner).iter().any(|&(_, row)| {
                matches!(row, Predicate::Capability(result, Capability::Copy, _) if result == ty)
            })
        {
            return Ok(());
        }
        let (_, parent) = self.projection_goal(ty);
        let slots = types.region_lists.get(lifetimes);
        if slots.len() != binders as usize
            || !regions::substitute::is_identity(slots)
            || !self
                .typed
                .traits
                .supertraits
                .get(&definition)
                .is_some_and(|parents| parents.iter().any(|&(_, goal)| goal == parent))
        {
            return Ok(());
        }
        // The body's aliases, parameter and returned aggregate each open the
        // full application inherited by the receiver.
        let mut base = NonZeroU32::MIN;
        for _ in 0..3 {
            self.open_header_receiver(ty, base)?;
            base = base
                .checked_add(binders)
                .ok_or(Missing("representable lifetime slot"))?;
        }
        self.typed
            .traits
            .results_mut()?
            .projections
            .header_receivers
            .get_or_insert_with(Box::default)
            .inherited
            .get_or_insert_with(Box::default)
            .insert(method, (ty, output_index(index)?));
        Ok(())
    }

    pub(in crate::names::types) fn inherited_header_input(
        &self,
        method: DefId,
    ) -> Option<(TypeId, u32)> {
        self.inherited_header_inputs()?.get(&method).copied()
    }

    pub(in crate::names::types) fn inherited_header_inputs(
        &self,
    ) -> Option<&HashMap<DefId, (TypeId, u32)>> {
        self.typed
            .traits
            .results
            .as_ref()?
            .projections
            .header_receivers
            .as_ref()?
            .inherited
            .as_deref()
    }

    pub(in crate::names::types) fn header_trait_receiver(
        &self,
        ty: TypeId,
        requirement: Option<DefId>,
    ) -> Option<(DefId, Application)> {
        let types = &self.typed.types;
        let Shape::Projection(member, subject, lifetimes, List::EMPTY) = types.get(ty) else {
            return None;
        };
        if lifetimes == List::EMPTY || !matches!(types.get(subject), Shape::Parameter(..)) {
            return None;
        }
        self.has_header_receiver_trait(member, requirement)
            .then(|| self.projection_goal(ty))
    }

    pub(in crate::names::types) fn has_header_receiver_trait(
        &self,
        member: DefId,
        requirement: Option<DefId>,
    ) -> bool {
        let Some(result) = self.typed.definitions[member.index()] else {
            return false;
        };
        self.typed.traits.results.as_ref().is_some_and(|results| {
            results.proof_where_contract(member).any(|(_, predicate)| {
                matches!(predicate, Predicate::Trait(app) if app.subject == result
                    && app.arguments == List::EMPTY && app.lifetimes == List::EMPTY
                    && requirement.is_none_or(|definition| app.definition == definition))
            })
        })
    }

    pub(in crate::names::types) fn header_receiver_input(
        &self,
        owner: DefId,
    ) -> Option<(TypeId, u32)> {
        self.typed
            .traits
            .results
            .as_ref()?
            .projections
            .header_receivers
            .as_ref()?
            .signatures
            .get(&owner)
            .copied()
    }

    pub(super) fn has_scoped_header_receiver(&self, member: DefId) -> bool {
        self.typed
            .traits
            .results
            .as_ref()
            .and_then(|results| results.projections.header_receivers.as_deref())
            .is_some_and(|work| work.members.contains(&member))
    }

    pub(in crate::names::types::declarations) fn retain_header_receiver_signature(
        &mut self,
        owner: DefId,
        signature: Shape<TypeId>,
    ) -> FactResult<()> {
        let Shape::Function {
            binders,
            parameters,
            result,
            ..
        } = signature
        else {
            return Ok(());
        };
        let types = &self.typed.types;
        if binders == 0 || types.contains_projection(result) {
            return Ok(());
        }
        let mut inputs = types
            .lists
            .get(parameters)
            .iter()
            .copied()
            .enumerate()
            .filter_map(|(index, ty)| {
                self.header_trait_receiver(ty, None)
                    .map(|(member, _)| (index, ty, member))
            });
        let Some((index, ty, member)) = inputs.next() else {
            return Ok(());
        };
        if inputs.next().is_some() {
            return Ok(());
        }
        let (_, receiver) = self.projection_goal(ty);
        let lifetimes = types.region_lists.get(receiver.lifetimes);
        if lifetimes.len() != binders as usize || !regions::substitute::is_identity(lifetimes) {
            // Each retained scope opens the complete binder of the input.
            // A receiver that captures only part uses ordinary formation.
            return Ok(());
        }
        self.open_header_receiver(ty, NonZeroU32::MIN)?;
        let formal = self.typed.definition_type(member)?;
        let work = self
            .typed
            .traits
            .results_mut()?
            .projections
            .header_receivers
            .get_or_insert_with(Box::default);
        work.signatures.insert(owner, (ty, output_index(index)?));
        if work.members.insert(member) && formal != ty {
            work.formal.push(formal);
        }
        Ok(())
    }

    pub(in crate::names::types::declarations) fn retain_formal_header_receivers(
        &mut self,
    ) -> FactResult<()> {
        let Some(work) = self
            .typed
            .traits
            .results
            .as_mut()
            .and_then(|results| results.projections.header_receivers.as_deref_mut())
        else {
            return Ok(());
        };
        for formal in std::mem::take(&mut work.formal) {
            self.open_header_receiver(formal, NonZeroU32::MIN)?;
        }
        Ok(())
    }

    pub(in crate::names::types) fn open_header_receiver(
        &mut self,
        ty: TypeId,
        base: NonZeroU32,
    ) -> FactResult<TypeId> {
        let types = &mut self.typed.types;
        let Shape::Projection(member, subject, lifetimes, args) = types.get(ty) else {
            unreachable!();
        };
        let written = types.region_lists.get(lifetimes);
        let mut inline = [Region::Static; 4];
        let mut overflow;
        let regions = if let Some(slots) = inline.get_mut(..written.len()) {
            slots
        } else {
            overflow = vec![Region::Static; written.len()];
            &mut overflow
        };
        for (slot, &region) in regions.iter_mut().zip(written) {
            *slot = match region {
                Region::Bound { depth: 0, index } => Region::Pending(
                    base.checked_add(index)
                        .ok_or(Missing("representable lifetime slot"))?,
                ),
                other => other,
            };
        }
        let lifetimes = types.region_lists.intern(regions);
        Ok(types.intern(Shape::Projection(member, subject, lifetimes, args)))
    }

    pub(in crate::names::types) fn retain_closed_header_receiver(&mut self, ty: TypeId) {
        let (member, goal) = self.projection_goal(ty);
        if goal.subject == self.typed.traits.identities[&goal.definition].subject {
            return;
        }
        let types = &mut self.typed.types;
        let count = types.region_lists.get(goal.lifetimes).len();
        let inline = [Region::Static; 4];
        let lifetimes = if let Some(regions) = inline.get(..count) {
            types.region_lists.intern(regions)
        } else {
            types.region_lists.intern(&vec![Region::Static; count])
        };
        types.intern(Shape::Projection(
            member,
            goal.subject,
            lifetimes,
            goal.arguments,
        ));
    }

    pub(in crate::names::types) fn retain_header_receiver_result_types(
        &mut self,
        member: DefId,
        definition: DefId,
        from: NonZeroU32,
        to: NonZeroU32,
    ) -> FactResult<()> {
        let typed = &self.typed;
        let results = typed.traits.results()?;
        let &[index] = results.projection_impls(definition) else {
            return Ok(());
        };
        let implementation = typed.traits.implementations[index as usize];
        let Some(selected) = results.find_definition(implementation.owner, member) else {
            return Ok(());
        };
        let Some(result) = typed.definitions[selected.index()] else {
            return Ok(());
        };
        let Shape::Reference(mutable, Region::Bound { depth: 0, index }, referent) =
            typed.types.get(result)
        else {
            return Ok(());
        };
        for base in [from, to] {
            let region = Region::Pending(
                base.checked_add(index)
                    .ok_or(Missing("representable lifetime slot"))?,
            );
            self.typed
                .types
                .intern(Shape::Reference(mutable, region, referent));
        }
        Ok(())
    }
}
