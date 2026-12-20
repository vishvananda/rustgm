use super::super::declarations::generics::Argument;
use super::super::store::{List, ObjectBound, ObjectInputs, Shape};
use super::{HashMap, NonZeroU32, Region, TypeId, Types};
use crate::names::types::FactResult;
use crate::names::types::declarations::traits::Application;

pub(in crate::names::types) struct Substitution<'a> {
    pub(in crate::names::types) arguments: &'a [Region],
    pub(in crate::names::types) captures: &'a [(u32, Region)],
    pub(in crate::names::types) remove_binder: bool,
}

impl Substitution<'_> {
    pub(in crate::names::types) fn region(&self, region: Region, nesting: u32) -> Region {
        match region {
            Region::Bound { depth, index } if depth == nesting => {
                shift(self.arguments[index as usize], nesting)
            }
            Region::Bound { depth, index } if depth > nesting => {
                if depth - nesting == 1
                    && let Ok(slot) = self.captures.binary_search_by_key(&index, |&(key, _)| key)
                {
                    let replacement = self.captures[slot].1;
                    return shift(replacement, nesting + u32::from(!self.remove_binder));
                }
                Region::Bound {
                    depth: depth - u32::from(self.remove_binder),
                    index,
                }
            }
            region => region,
        }
    }
}

pub(in crate::names::types) fn shift(region: Region, amount: u32) -> Region {
    match region {
        Region::Bound { depth, index } => Region::Bound {
            depth: depth + amount,
            index,
        },
        other => other,
    }
}

pub(in crate::names::types) fn is_identity(arguments: &[Region]) -> bool {
    arguments.iter().enumerate().all(
        |(slot, &region)| matches!(region, Region::Bound {depth:0,index} if index as usize == slot),
    )
}

#[derive(Default)]
pub(in crate::names::types) struct WitnessRebase {
    sources: HashMap<Region, Region>,
    substitute: Substituter,
    lifetimes: Vec<Region>,
    arguments: Vec<Argument>,
}

impl WitnessRebase {
    pub(in crate::names::types) fn prepare(
        &mut self,
        witness_base: NonZeroU32,
        equalities: impl IntoIterator<Item = (Region, Region)>,
    ) -> bool {
        let external = |region| !matches!(region, Region::Pending(id) if id >= witness_base);
        self.sources.clear();
        for (caller, witness) in equalities {
            if external(caller) && !external(witness) {
                // A written static receiver can fix the same witness as an
                // inferred trait argument. Keep that closed value capture.
                self.sources
                    .entry(witness)
                    .and_modify(|previous| {
                        if *previous != Region::Static {
                            *previous = caller;
                        }
                    })
                    .or_insert(caller);
            }
        }
        self.substitute.reset();
        !self.sources.is_empty()
    }

    pub(in crate::names::types) fn rewrite_type(
        &mut self,
        types: &mut Types,
        ty: TypeId,
    ) -> TypeId {
        self.rewrite_type_with(types, ty, &|region, _| region)
    }

    pub(in crate::names::types) fn rewrite_type_with(
        &mut self,
        types: &mut Types,
        ty: TypeId,
        map: &impl Fn(Region, u32) -> Region,
    ) -> TypeId {
        let sources = &self.sources;
        self.substitute.rewrite(types, ty, 0, &|region, nesting| {
            map(
                sources
                    .get(&region)
                    .map_or(region, |&caller| shift(caller, nesting)),
                nesting,
            )
        })
    }

    pub(in crate::names::types) fn captures(
        &mut self,
        types: &mut Types,
        witness_base: NonZeroU32,
        equalities: impl IntoIterator<Item = (Region, Region)>,
        arguments: List,
        lifetimes: List,
    ) -> (List, List) {
        if self.prepare(witness_base, equalities) {
            self.prepared_captures(types, arguments, lifetimes)
        } else {
            (arguments, lifetimes)
        }
    }

    pub(in crate::names::types) fn prepared_captures(
        &mut self,
        types: &mut Types,
        mut arguments: List,
        mut lifetimes: List,
    ) -> (List, List) {
        let source = |region| self.sources.get(&region).copied().unwrap_or(region);
        if lifetimes != List::EMPTY {
            self.lifetimes.clear();
            self.lifetimes.extend(
                types
                    .region_lists
                    .get(lifetimes)
                    .iter()
                    .copied()
                    .map(source),
            );
            lifetimes = types.region_lists.intern(&self.lifetimes);
        }
        let inputs = types.arguments.get(arguments);
        if inputs
            .iter()
            .any(|&argument| matches!(argument, Argument::Type(ty) if ty.may_have_regions(types)))
        {
            self.arguments.clear();
            self.arguments.extend_from_slice(inputs);
            for argument in &mut self.arguments {
                if let Argument::Type(ty) = *argument {
                    let sources = &self.sources;
                    *argument = self
                        .substitute
                        .rewrite(types, ty.canonical_type(), 0, &|region, nesting| {
                            sources
                                .get(&region)
                                .map_or(region, |&caller| shift(caller, nesting))
                        })
                        .into();
                }
            }
            arguments = types.arguments.intern(&self.arguments);
        }
        (arguments, lifetimes)
    }
}

#[derive(Default)]
pub(in crate::names::types) struct Substituter {
    memo: HashMap<(TypeId, u32), TypeId>,
    children: Vec<TypeId>,
    regions: Vec<Region>,
    arguments: Vec<Argument>,
    reverse_tuples: bool,
    erase_callable_binders: bool,
    occurrence_budget: Option<NonZeroU32>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::names::types) enum SignatureOrder {
    Inputs,
    Result,
    ReverseInputs,
}

impl Substituter {
    pub(in crate::names::types) fn merge_callable_binder(
        &mut self,
        types: &mut Types,
        signature: TypeId,
        quantified: u32,
    ) -> TypeId {
        if quantified == 0 {
            return signature;
        }
        let shape = types.get(signature);
        let Shape::Function { binders, .. } = shape else {
            unreachable!()
        };
        self.map_signature(
            types,
            shape,
            binders + quantified,
            &|region, nesting| match region {
                Region::Bound { depth, index } if depth == nesting + 1 => Region::Bound {
                    depth: nesting,
                    index: binders + index,
                },
                Region::Bound { depth, index } if depth > nesting + 1 => Region::Bound {
                    depth: depth - 1,
                    index,
                },
                _ => region,
            },
            SignatureOrder::Inputs,
        )
    }

    pub(in crate::names::types) fn retain_static_callable_shape(
        &mut self,
        types: &mut Types,
        ty: TypeId,
        outer_binders: u32,
    ) -> TypeId {
        self.reset();
        let shape = self.with_erased_callable_binders(|work| {
            work.with_reversed_tuples(|work| {
                work.rewrite(types, ty, 0, &|region, depth| match region {
                    Region::Bound {
                        depth: owner,
                        index,
                    } if owner < depth || owner == depth && index < outer_binders => Region::Static,
                    _ => region,
                })
            })
        });
        self.reset();
        shape
    }

    pub(in crate::names::types) fn callable_comparison_shape(
        &mut self,
        types: &mut Types,
        ty: TypeId,
    ) -> TypeId {
        self.reset();
        let shape = self.with_erased_callable_binders(|work| {
            work.rewrite(types, ty, 0, &|_, _| Region::Static)
        });
        self.reset();
        shape
    }

    pub(in crate::names::types) fn with_erased_callable_binders<R>(
        &mut self,
        apply: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let previous = std::mem::replace(&mut self.erase_callable_binders, true);
        let result = apply(self);
        self.erase_callable_binders = previous;
        result
    }

    pub(in crate::names::types) fn with_reversed_tuples<R>(
        &mut self,
        apply: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let previous = std::mem::replace(&mut self.reverse_tuples, true);
        let result = apply(self);
        self.reverse_tuples = previous;
        result
    }

    pub(in crate::names::types) fn reset(&mut self) {
        self.memo.clear();
        self.children.clear();
    }

    pub(in crate::names::types) fn nominal(
        &mut self,
        types: &mut Types,
        ty: TypeId,
        arguments: &[Region],
    ) -> TypeId {
        if is_identity(arguments) {
            return ty;
        }
        self.reset();
        self.apply(
            types,
            ty,
            0,
            &Substitution {
                arguments,
                captures: &[],
                remove_binder: true,
            },
        )
    }

    pub(in crate::names::types) fn signature(
        &mut self,
        types: &mut Types,
        ty: TypeId,
        count: u32,
        env: &Substitution<'_>,
    ) -> TypeId {
        self.signature_shape(types, types.get(ty), count, env, SignatureOrder::Inputs)
    }

    pub(in crate::names::types) fn signature_shape(
        &mut self,
        types: &mut Types,
        shape: Shape<TypeId>,
        count: u32,
        env: &Substitution<'_>,
        order: SignatureOrder,
    ) -> TypeId {
        self.map_signature(
            types,
            shape,
            count,
            &|region, depth| env.region(region, depth),
            order,
        )
    }

    pub(in crate::names::types) fn map_signature(
        &mut self,
        types: &mut Types,
        shape: Shape<TypeId>,
        count: u32,
        map: &impl Fn(Region, u32) -> Region,
        order: SignatureOrder,
    ) -> TypeId {
        let shape = self.map_signature_shape(types, shape, count, map, order);
        types.intern(shape)
    }

    pub(in crate::names::types) fn map_signature_shape(
        &mut self,
        types: &mut Types,
        shape: Shape<TypeId>,
        count: u32,
        map: &impl Fn(Region, u32) -> Region,
        order: SignatureOrder,
    ) -> Shape<TypeId> {
        let Shape::Function {
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
            ..
        } = shape
        else {
            unreachable!()
        };
        self.reset();
        let first = (order == SignatureOrder::Result).then(|| self.rewrite(types, result, 0, map));
        let parameters = self.rewrite_list(
            types,
            parameters,
            0,
            map,
            order == SignatureOrder::ReverseInputs,
        );
        let result = first.unwrap_or_else(|| self.rewrite(types, result, 0, map));
        Shape::Function {
            binders: count,
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
        }
    }

    pub(in crate::names::types) fn apply(
        &mut self,
        types: &mut Types,
        ty: TypeId,
        depth: u32,
        env: &Substitution<'_>,
    ) -> TypeId {
        self.rewrite(types, ty, depth, &|region, depth| env.region(region, depth))
    }

    // The shared traversal accepts an infallible map. Stop assigning slots on
    // the first error and discard the rewritten application in that case.
    pub(in crate::names::types) fn try_application(
        &mut self,
        types: &mut Types,
        goal: Application,
        map: &impl Fn(Region, u32) -> FactResult<Region>,
    ) -> FactResult<Application> {
        let failure = std::cell::RefCell::new(None);
        let result = self.application(types, goal, &|region, depth| {
            if failure.borrow().is_none() {
                match map(region, depth) {
                    Ok(mapped) => return mapped,
                    Err(error) => *failure.borrow_mut() = Some(error),
                }
            }
            region
        });
        failure.into_inner().map_or(Ok(result), Err)
    }

    pub(in crate::names::types) fn application(
        &mut self,
        types: &mut Types,
        goal: Application,
        map: &impl Fn(Region, u32) -> Region,
    ) -> Application {
        let subject = self.rewrite(types, goal.subject, 0, map);
        let lifetimes = self.regions(types, goal.lifetimes, 0, map);
        let arguments = self.arguments(types, goal.arguments, 0, map);
        Application {
            subject,
            lifetimes,
            arguments,
            ..goal
        }
    }

    pub(in crate::names::types) fn projection_shape(
        &mut self,
        types: &mut Types,
        shape: Shape<TypeId>,
        depth: u32,
        map: &impl Fn(Region, u32) -> Region,
    ) -> Shape<TypeId> {
        self.shared_projection_shape(types, shape, depth, map)
    }

    fn shared_projection_shape(
        &mut self,
        types: &mut Types,
        shape: Shape<TypeId>,
        depth: u32,
        map: &dyn Fn(Region, u32) -> Region,
    ) -> Shape<TypeId> {
        let Shape::Projection(def, subject, regions, inputs) = shape else {
            unreachable!()
        };
        let subject = self.shared_rewrite(types, subject, depth, map);
        let regions = self.shared_regions(types, regions, depth, map);
        let mut arguments = self.shared_arguments(types, inputs, depth, map);
        let (family_regions, family_args) = types.arguments.family_arguments(inputs);
        if (family_regions, family_args) != (List::EMPTY, List::EMPTY) {
            let family_regions = self.shared_regions(types, family_regions, depth, map);
            let family_args = self.shared_arguments(types, family_args, depth, map);
            arguments = types
                .arguments
                .with_family(arguments, (family_regions, family_args));
        }
        Shape::Projection(def, subject, regions, arguments)
    }

    /// Move a caller type under additional binders. Lifetimes introduced
    /// by the type's own nested binders keep their local indices.
    pub(in crate::names::types) fn lift_free_regions(
        &mut self,
        types: &mut Types,
        ty: TypeId,
        nesting: u32,
    ) -> TypeId {
        if nesting == 0 || !types.has_regions(ty) {
            return ty;
        }
        self.reset();
        self.rewrite(types, ty, 0, &|region, inner| match region {
            Region::Bound { depth, .. } if depth >= inner => shift(region, nesting),
            _ => region,
        })
    }

    pub(in crate::names::types) fn rewrite(
        &mut self,
        types: &mut Types,
        ty: TypeId,
        depth: u32,
        map: &impl Fn(Region, u32) -> Region,
    ) -> TypeId {
        self.shared_rewrite(types, ty, depth, map)
    }

    // Erase the callback once so every mapper uses the same recursive traversal.
    fn shared_rewrite(
        &mut self,
        types: &mut Types,
        ty: TypeId,
        depth: u32,
        map: &dyn Fn(Region, u32) -> Region,
    ) -> TypeId {
        if !types.has_regions(ty) {
            return ty;
        }
        if let Some(budget) = &mut self.occurrence_budget {
            let Some(remaining) = NonZeroU32::new(budget.get() - 1) else {
                return ty;
            };
            *budget = remaining;
        }
        let original = types.get(ty);
        if let Shape::Reference(mutable, region, referent) = original
            && !types.has_regions(referent)
        {
            // Rewriting a single lifetime needs no graph traversal or memo.
            let applied = map(region, depth);
            return if applied == region {
                ty
            } else {
                types.intern(Shape::Reference(mutable, applied, referent))
            };
        }
        if self.occurrence_budget.is_none()
            && let Some(&ty) = self.memo.get(&(ty, depth))
        {
            return ty;
        }
        let shape = match original {
            Shape::Reference(mutable, region, referent) => {
                let referent = self.shared_rewrite(types, referent, depth, map);
                Shape::Reference(mutable, map(region, depth), referent)
            }
            Shape::Tuple(list) => {
                Shape::Tuple(self.rewrite_list(types, list, depth, map, self.reverse_tuples))
            }
            Shape::Generator(def, item, arguments) => Shape::Generator(
                def,
                self.shared_rewrite(types, item, depth, map),
                self.shared_arguments(types, arguments, depth, map),
            ),
            Shape::Array(child, len) => {
                Shape::Array(self.shared_rewrite(types, child, depth, map), len)
            }
            Shape::DependentArray(child, param) => {
                Shape::DependentArray(self.shared_rewrite(types, child, depth, map), param)
            }
            Shape::Pattern(base, constraint) => {
                Shape::Pattern(self.shared_rewrite(types, base, depth, map), constraint)
            }
            Shape::Slice(child) => Shape::Slice(self.shared_rewrite(types, child, depth, map)),
            Shape::Pointer(mutable, child) => {
                Shape::Pointer(mutable, self.shared_rewrite(types, child, depth, map))
            }
            Shape::Function {
                binders,
                parameters,
                result,
                unsafe_,
                abi,
                variadic,
            } => Shape::Function {
                binders: if self.erase_callable_binders {
                    0
                } else {
                    binders
                },
                parameters: self.list(types, parameters, depth + 1, map),
                result: self.shared_rewrite(types, result, depth + 1, map),
                unsafe_,
                abi,
                variadic,
            },
            Shape::Aggregate(def, index, regions, arguments) => {
                let regions = self.shared_regions(types, regions, depth, map);
                let arguments = self.shared_arguments(types, arguments, depth, map);
                Shape::Aggregate(def, index, regions, arguments)
            }
            // Per-occurrence freshening allows operand lifetimes to shorten.
            // Projection inputs are invariant. Replacing them would separate
            // the associated type from its proven outlives bounds.
            Shape::Projection(..) if self.occurrence_budget.is_some() => return ty,
            Shape::Projection(..) => self.shared_projection_shape(types, original, depth, map),
            Shape::Opaque(def, flags, regions, arguments) => {
                let regions = self.shared_regions(types, regions, depth, map);
                let arguments = self.shared_arguments(types, arguments, depth, map);
                Shape::Opaque(def, flags, regions, arguments)
            }
            Shape::Future(def, regions, arguments) => Shape::Future(
                def,
                self.shared_regions(types, regions, depth, map),
                self.shared_arguments(types, arguments, depth, map),
            ),
            Shape::Coroutine(def, arguments) => {
                Shape::Coroutine(def, self.shared_arguments(types, arguments, depth, map))
            }
            // An item stored in a returned tuple has one set of lifetimes
            // in its type arguments and a nested binder in its signature.
            // They must move together when the tuple crosses a binder.
            Shape::Item(def, signature, arguments, regions) if self.occurrence_budget.is_none() => {
                let signature = self.shared_rewrite(types, signature, depth, map);
                let arguments = self.shared_arguments(types, arguments, depth, map);
                let regions = self.shared_regions(types, regions, depth, map);
                Shape::Item(def, signature, arguments, regions)
            }
            Shape::Closure(id, signature, arguments, env) => {
                let env = self.shared_rewrite(types, env, depth, map);
                let signature = self.shared_rewrite(types, signature, depth, map);
                let arguments = self.shared_arguments(types, arguments, depth, map);
                Shape::Closure(id, signature, arguments, env)
            }
            Shape::Object(region, bounds) => {
                let mut applied = Vec::with_capacity(types.object_bound_list(bounds).len());
                for index in 0..types.object_bound_list(bounds).len() {
                    let bound = types.object_bound_list(bounds)[index];
                    let Some(inputs) = bound.inputs() else {
                        applied.push(match bound {
                            ObjectBound::SelfOutlives(region) => {
                                ObjectBound::SelfOutlives(map(region, depth))
                            }
                            _ => bound,
                        });
                        continue;
                    };
                    let child = depth + u32::from(inputs.binders != 0);
                    let inputs = ObjectInputs {
                        lifetimes: self.shared_regions(types, inputs.lifetimes, child, map),
                        arguments: self.shared_arguments(types, inputs.arguments, child, map),
                        ..inputs
                    };
                    applied.push(match bound {
                        ObjectBound::Principal(definition, _) => {
                            ObjectBound::Principal(definition, inputs)
                        }
                        ObjectBound::Supertrait(definition, _) => {
                            ObjectBound::Supertrait(definition, inputs)
                        }
                        ObjectBound::Equality(member, _, result) => ObjectBound::Equality(
                            member,
                            inputs,
                            self.shared_rewrite(types, result, child, map),
                        ),
                        _ => unreachable!(),
                    });
                }
                Shape::Object(map(region, depth), types.intern_object_bounds(&applied))
            }
            _ => return ty,
        };
        let result = types.intern(shape);
        if self.occurrence_budget.is_none() {
            self.memo.insert((ty, depth), result);
        }
        result
    }

    pub(in crate::names::types) fn rewrite_occurrences(
        &mut self,
        types: &mut Types,
        ty: TypeId,
        depth: u32,
        map: &impl Fn(Region, u32) -> Region,
    ) -> Option<TypeId> {
        self.reset();
        self.occurrence_budget = NonZeroU32::new(u32::try_from(super::LIMIT).ok()? + 1);
        let result = self.rewrite(types, ty, depth, map);
        (self.occurrence_budget.take()? != NonZeroU32::MIN).then_some(result)
    }

    pub(in crate::names::types) fn regions(
        &mut self,
        types: &mut Types,
        list: List,
        depth: u32,
        map: &impl Fn(Region, u32) -> Region,
    ) -> List {
        self.shared_regions(types, list, depth, map)
    }

    fn shared_regions(
        &mut self,
        types: &mut Types,
        list: List,
        depth: u32,
        map: &dyn Fn(Region, u32) -> Region,
    ) -> List {
        self.regions.clear();
        self.regions
            .extend(types.region_lists.get(list).iter().map(|&r| map(r, depth)));
        types.region_lists.intern(&self.regions)
    }

    pub(in crate::names::types) fn arguments(
        &mut self,
        types: &mut Types,
        list: List,
        depth: u32,
        map: &impl Fn(Region, u32) -> Region,
    ) -> List {
        self.shared_arguments(types, list, depth, map)
    }

    fn shared_arguments(
        &mut self,
        types: &mut Types,
        list: List,
        depth: u32,
        map: &dyn Fn(Region, u32) -> Region,
    ) -> List {
        let start = self.arguments.len();
        for index in 0..types.arguments.get(list).len() {
            let argument = match types.arguments.get(list)[index] {
                Argument::Type(ty) => self
                    .shared_rewrite(types, ty.canonical_type(), depth, map)
                    .into(),
                argument @ Argument::Const(_) => argument,
            };
            self.arguments.push(argument);
        }
        let result = types.arguments.intern(&self.arguments[start..]);
        self.arguments.truncate(start);
        result
    }

    fn list(
        &mut self,
        types: &mut Types,
        list: List,
        depth: u32,
        map: &dyn Fn(Region, u32) -> Region,
    ) -> List {
        self.rewrite_list(types, list, depth, map, false)
    }

    fn rewrite_list(
        &mut self,
        types: &mut Types,
        list: List,
        depth: u32,
        map: &dyn Fn(Region, u32) -> Region,
        reverse: bool,
    ) -> List {
        let start = self.children.len();
        let count = types.lists.get(list).len();
        for position in 0..count {
            let index = if reverse {
                count - 1 - position
            } else {
                position
            };
            let child = self.shared_rewrite(types, types.lists.get(list)[index], depth, map);
            self.children.push(child);
        }
        if reverse {
            self.children[start..].reverse();
        }
        let list = types.lists.intern(&self.children[start..]);
        self.children.truncate(start);
        list
    }
}
