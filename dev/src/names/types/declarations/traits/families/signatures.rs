use super::{Application, Argument, Checker, DefId, Region, Shape, TypeId, TypedCrate, regions};
use regions::substitute::{SignatureOrder, Substituter};

#[derive(Default)]
pub(super) struct Slots {
    inspected: Option<(DefId, TypeId)>,
    early: Vec<u32>,
    family_only: Vec<bool>,
    arguments: Vec<Region>,
    regions: regions::types::Walk,
    substitute: Substituter,
}

impl Checker<'_> {
    pub(in crate::names::types::declarations) fn retain_unconstrained_family_inputs(
        &mut self,
        method: DefId,
        signature: TypeId,
    ) {
        let types = &self.typed.types;
        if !types.has_regions(signature)
            || !types.contains_projection(signature)
            || self.static_family_signature(signature).is_some()
        {
            return;
        }
        let Some(&(owner, _)) = self.typed.traits.method_traits.get(&method) else {
            return;
        };
        let early = self
            .typed
            .contracts
            .signatures
            .get(&method)
            .map_or(&[][..], |contract| &contract.early);
        let families = self
            .typed
            .traits
            .results
            .as_ref()
            .unwrap()
            .families
            .as_ref();
        if families
            .and_then(|families| families.signature_slots.as_ref())
            .is_some_and(|work| {
                work.inspected == Some((owner, signature))
                    && work
                        .early
                        .iter()
                        .copied()
                        .eq(early.iter().map(|slot| slot.index))
            })
        {
            return;
        }
        let identity = self.typed.traits.identities[&owner];
        let shape = types.get(signature);
        let Shape::Function {
            binders: 1..,
            parameters,
            ..
        } = shape
        else {
            return;
        };
        let is_direct_family = |ty| {
            matches!(types.get(ty), Shape::Projection(member, subject, ..)
            if subject == identity.subject && types.declaring_trait(member) == owner
                && self.family(member).is_some() && self.borrowed_family_projection(ty))
        };
        if !types
            .lists
            .get(parameters)
            .iter()
            .copied()
            .any(is_direct_family)
        {
            return;
        }
        let mut work = self
            .typed
            .traits
            .results
            .as_mut()
            .unwrap()
            .families
            .as_mut()
            .unwrap()
            .signature_slots
            .take()
            .unwrap_or_default();
        work.inspected = Some((owner, signature));
        work.early.clear();
        work.early.extend(
            self.typed
                .contracts
                .signatures
                .get(&method)
                .into_iter()
                .flat_map(|contract| contract.early.iter().map(|slot| slot.index)),
        );
        work.retain(self, identity, shape);
        self.note_header_type_publication();
        self.typed
            .traits
            .results
            .as_mut()
            .unwrap()
            .families
            .as_mut()
            .unwrap()
            .signature_slots = Some(work);
    }
}

impl Slots {
    fn retain(&mut self, checker: &mut Checker<'_>, identity: Application, shape: Shape<TypeId>) {
        let Shape::Function {
            binders,
            parameters,
            result,
            ..
        } = shape
        else {
            unreachable!()
        };
        let crate_data = &checker.typed;
        let types = &crate_data.types;
        let inputs = types.lists.get(parameters);
        let direct = |input| match types.get(input) {
            Shape::Projection(member, subject, parent, arguments)
                if subject == identity.subject
                    && types.declaring_trait(member) == identity.definition
                    && checker.family(member).is_some() =>
            {
                Some((
                    parent,
                    arguments,
                    types.arguments.family_arguments(arguments),
                ))
            }
            _ => None,
        };
        self.family_only.clear();
        self.family_only.resize(binders as usize, false);
        for &input in inputs {
            if let Some((_, _, (regions, _))) = direct(input) {
                for &region in types.region_lists.get(regions) {
                    if let Some(index) = signature_slot(region, binders) {
                        self.family_only[index] = true;
                    }
                }
            }
        }
        // A nominal use, a result, or an explicit requirement fixes the
        // lifetime independently of the family application in the input.
        for &index in &self.early {
            if let Some(slot) = self.family_only.get_mut(index as usize) {
                *slot = false;
            }
        }
        for &input in inputs {
            if let Some((parent, arguments, (_, family))) = direct(input) {
                for &region in types.region_lists.get(parent) {
                    if let Some(index) = signature_slot(region, binders) {
                        self.family_only[index] = false;
                    }
                }
                for &argument in types
                    .arguments
                    .get(arguments)
                    .iter()
                    .chain(types.arguments.get(family))
                {
                    if let Argument::Type(ty) = argument {
                        self.anchor(crate_data, ty.concrete().unwrap(), binders);
                    }
                }
            } else {
                self.anchor(crate_data, input, binders);
            }
        }
        self.anchor(crate_data, result, binders);
        self.regions.clear();
        if !self.family_only.contains(&true) {
            return;
        }
        // Keep the declaration polymorphic. This additional view supplies
        // the fallback for input slots with no independent lifetime input.
        let mut next = 0;
        self.arguments.clear();
        self.arguments
            .extend(self.family_only.iter().map(|&unconstrained| {
                if unconstrained {
                    Region::Static
                } else {
                    let index = next;
                    next += 1;
                    Region::Bound { depth: 0, index }
                }
            }));
        self.substitute.signature_shape(
            &mut checker.typed.types,
            shape,
            next,
            &regions::substitute::Substitution {
                arguments: &self.arguments,
                captures: &[],
                remove_binder: false,
            },
            SignatureOrder::Inputs,
        );
    }

    fn anchor(&mut self, crate_data: &TypedCrate, ty: TypeId, binders: u32) {
        let types = &crate_data.types;
        if !types.has_regions(ty) {
            return;
        }
        let region;
        let free = if let Shape::Reference(_, lifetime, referent) = types.get(ty)
            && !types.has_regions(referent)
        {
            region = lifetime;
            std::slice::from_ref(&region)
        } else {
            &self.regions.summary(crate_data, ty).free
        };
        for &region in free {
            if let Some(index) = signature_slot(region, binders) {
                self.family_only[index] = false;
            }
        }
    }
}

fn signature_slot(region: Region, binders: u32) -> Option<usize> {
    match region {
        Region::Bound { depth: 0, index } if index < binders => Some(index as usize),
        _ => None,
    }
}
