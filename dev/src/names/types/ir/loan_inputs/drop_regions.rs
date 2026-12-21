use crate::fasthash::{HashMap, HashSet};
use crate::names::types::ir::table_index;
use std::ops::Range;

use super::{Budget, Check, Region, Shape, TypeId, TypedCrate, Walk};
use crate::names::types::declarations::generics::Argument;
use crate::names::types::layout::dependency;
use crate::names::types::store::{List, Lists};

#[derive(Default)]
pub(in crate::names::types::ir) struct DropRegions {
    ranges: HashMap<TypeId, Range<u32>>,
    regions: Vec<Region>,
    pending: Vec<(TypeId, usize)>,
    inputs: Vec<Region>,
    ordinary: Walk,
    ownership: Option<Box<Ownership>>,
}

#[derive(Default)]
struct Ownership {
    pending: Vec<(TypeId, List)>,
    seen: HashSet<(TypeId, List)>,
    substitutions: Lists<Region>,
    arguments: Vec<Region>,
}

impl DropRegions {
    pub(in crate::names::types::ir) fn reset(&mut self) {
        self.ranges.clear();
        self.regions.clear();
        self.pending.clear();
        self.inputs.clear();
    }

    pub(in crate::names::types::ir) fn required(
        &mut self,
        typed: &TypedCrate,
        ty: TypeId,
        budget: &mut Budget,
    ) -> Check<&[Region]> {
        if !typed.types.has_regions(ty) || !typed.types.needs_drop(ty) {
            return Ok(&[]);
        }
        self.pending.push((ty, 0));
        while let Some((current, cursor)) = self.pending.last_mut() {
            budget.charge(1)?;
            let owner = *current;
            if self.ranges.contains_key(&owner) {
                self.pending.pop();
                continue;
            }
            // A block's resume storage uses the declaration's region
            // slots. Its caller only knows the lifetimes carried by the
            // future. Reading the storage here would interpret unrelated
            // slots with the same numbers in the caller's proof.
            let remapped_block = matches!(typed.types.get(owner), Shape::Future(..))
                && typed
                    .types
                    .captured_block(owner)
                    .is_some_and(|frame| frame != owner);
            // The public opaque type can use each captured lifetime
            // during destruction. Its hidden fields are not part of the
            // caller's contract, even when the backend can see them.
            let custom = remapped_block
                || matches!(typed.types.get(owner), Shape::Opaque(..))
                || typed.custom_drop(owner).is_some();
            if !custom
                && let Some(field) = dependency(&typed.types, &typed.aggregates, owner, *cursor)
            {
                *cursor += 1;
                // Once an aggregate needs destruction, drop checking
                // visits its opaque fields even inside a Copy tuple.
                // Follow owned fields only. A standalone Copy value
                // never enters this traversal.
                if typed.types.has_regions(field) && !self.ranges.contains_key(&field) {
                    self.pending.push((field, 0));
                }
                continue;
            }
            let children = *cursor;
            self.pending.pop();
            self.complete(typed, owner, custom, children, budget)?;
        }
        let range = self.ranges[&ty].clone();
        Ok(&self.regions[range.start as usize..range.end as usize])
    }

    fn complete(
        &mut self,
        typed: &TypedCrate,
        ty: TypeId,
        custom: bool,
        children: usize,
        budget: &mut Budget,
    ) -> Check<()> {
        let first = table_index(self.regions.len())?;
        if custom {
            if matches!(typed.types.get(ty), Shape::Aggregate(_, nominal, ..)
                if typed.aggregates.may_dangle(nominal).is_some())
            {
                self.inputs.clear();
                self.ownership.get_or_insert_with(Box::default).required(
                    typed,
                    ty,
                    &mut self.ordinary,
                    &mut self.inputs,
                    budget,
                )?;
                sort_regions(&mut self.inputs);
                self.regions.extend_from_slice(&self.inputs);
            } else {
                let free = &self.ordinary.summary(typed, ty).free;
                budget.charge(free.len())?;
                self.regions.extend_from_slice(free);
            }
            if self.ordinary.exhausted {
                return Err("destructor region type walk budget exhausted");
            }
        } else {
            self.inputs.clear();
            let arguments = match typed.types.get(ty) {
                Shape::Aggregate(_, _, args, crate::names::types::store::List::EMPTY) => {
                    Some(typed.types.region_lists.get(args))
                }
                _ => None,
            };
            for index in 0..children {
                budget.charge(1)?;
                let child = dependency(&typed.types, &typed.aggregates, ty, index)
                    .ok_or("missing drop region dependency")?;
                if let Some(range) = self.ranges.get(&child) {
                    budget.charge(range.len())?;
                    self.inputs.extend(
                        self.regions[range.start as usize..range.end as usize]
                            .iter()
                            .map(|&region| {
                                if let (Some(arguments), Region::Bound { depth: 0, index }) =
                                    (arguments, region)
                                {
                                    arguments[index as usize]
                                } else {
                                    region
                                }
                            }),
                    );
                }
            }
            sort_regions(&mut self.inputs);
            self.regions.extend_from_slice(&self.inputs);
        }
        if self.regions.len() > 1_000_000 {
            return Err("destructor region type walk budget exhausted");
        }
        self.ranges
            .insert(ty, first..table_index(self.regions.len())?);
        Ok(())
    }
}

impl Ownership {
    fn required(
        &mut self,
        crate_data: &TypedCrate,
        root: TypeId,
        walk: &mut Walk,
        output: &mut Vec<Region>,
        budget: &mut Budget,
    ) -> Check<()> {
        self.pending.clear();
        self.seen.clear();
        self.substitutions.clear();
        self.pending.push((root, List::EMPTY));
        let types = &crate_data.types;
        let aggregates = &crate_data.aggregates;
        while let Some((ty, mapping)) = self.pending.pop() {
            budget.charge(1)?;
            if !types.has_regions(ty) || !self.seen.insert((ty, mapping)) {
                continue;
            }
            let regions = self.substitutions.get(mapping);
            let fields = match types.get(ty) {
                Shape::Aggregate(def, nominal, lifetimes, arguments) => {
                    if aggregates
                        .manually_drop_nominal
                        .is_some_and(|id| id.get() == nominal + 1)
                    {
                        continue;
                    }
                    let arguments = types.arguments.get(arguments);
                    if aggregates.phantom_data == Some(def) {
                        if let Some(Argument::Type(payload)) = arguments.first() {
                            self.pending.push((
                                payload.concrete().ok_or("missing concrete drop payload")?,
                                mapping,
                            ));
                        }
                        continue;
                    }
                    let lifetimes = types.region_lists.get(lifetimes);
                    if let Some(dangles) = aggregates.may_dangle(nominal) {
                        for (index, &region) in lifetimes.iter().enumerate() {
                            budget.charge(1)?;
                            if dangles.binary_search(&table_index(index)?).is_err() {
                                output.push(remap(region, regions));
                            }
                        }
                        for (index, argument) in arguments.iter().enumerate() {
                            budget.charge(1)?;
                            if let Argument::Type(argument) = argument
                                && dangles
                                    .binary_search(&table_index(lifetimes.len() + index)?)
                                    .is_err()
                            {
                                extend_free(
                                    crate_data,
                                    argument
                                        .concrete()
                                        .ok_or("missing concrete drop argument")?,
                                    regions,
                                    walk,
                                    output,
                                    budget,
                                )?;
                            }
                        }
                    } else if aggregates.destructors.contains_key(&nominal) {
                        extend_free(crate_data, ty, regions, walk, output, budget)?;
                        continue;
                    }
                    if !lifetimes.is_empty() && !aggregates.has_applied_fields(ty) {
                        budget.charge(lifetimes.len())?;
                        self.arguments.clear();
                        self.arguments
                            .extend(lifetimes.iter().map(|&region| remap(region, regions)));
                        self.substitutions.intern(&self.arguments)
                    } else {
                        mapping
                    }
                }
                Shape::Object(..) | Shape::Projection(..) => {
                    extend_free(crate_data, ty, regions, walk, output, budget)?;
                    continue;
                }
                Shape::Array(_, [0, 0]) => continue,
                _ => mapping,
            };
            // Include PhantomData even when it generates no drop glue. The
            // marker can own a type whose cleanup still needs its lifetimes.
            let mut index = 0;
            while let Some(child) = dependency(types, aggregates, ty, index) {
                budget.charge(1)?;
                self.pending.push((child, fields));
                index += 1;
            }
        }
        Ok(())
    }
}

fn extend_free(
    typed: &TypedCrate,
    ty: TypeId,
    mapping: &[Region],
    walk: &mut Walk,
    output: &mut Vec<Region>,
    budget: &mut Budget,
) -> Check<()> {
    let regions = &walk.summary(typed, ty).free;
    budget.charge(regions.len())?;
    output.extend(regions.iter().map(|&region| remap(region, mapping)));
    Ok(())
}

fn remap(region: Region, mapping: &[Region]) -> Region {
    match region {
        Region::Bound { depth: 0, index } => mapping.get(index as usize).copied().unwrap_or(region),
        _ => region,
    }
}

fn sort_regions(regions: &mut Vec<Region>) {
    regions.sort_unstable_by_key(|&region| match region {
        Region::Static => (0, 0, 0),
        Region::Erased => (0, 0, 1),
        Region::Bound { depth, index } => (1, depth, index),
        Region::Pending(id) => (2, 0, id.get()),
    });
    regions.dedup();
}
