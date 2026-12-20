use crate::fasthash::HashMap;
use crate::names::types::ir::table_index;
use std::{num::NonZeroU32, ops::Range};

use super::super::{DefId, TypeId};
use super::{FrameCleanup, PartialStep};
use crate::names::types::{
    TypedCrate,
    layout::{Layout, Layouts, dependency},
    store::{Shape, array_length},
};

const LIMIT: usize = 1_000_000;
const STORAGE: usize = 64_000_000;
pub(super) const BUDGET: &str = "destructor recipe budget exhausted";

fn future_storage(typed: &TypedCrate, ty: TypeId) -> Option<TypeId> {
    matches!(typed.types.get(ty), Shape::Future(..))
        .then(|| typed.types.frame_storage(ty))
        .flatten()
}

fn future_drops(typed: &TypedCrate, ty: TypeId) -> &[(u32, u32)] {
    typed
        .future_drops
        .as_ref()
        .and_then(|frames| frames.get(&ty))
        .map_or(&[], Box::as_ref)
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(in crate::names::types) struct RecipeId(NonZeroU32);

impl RecipeId {
    fn new(index: usize) -> std::result::Result<Self, &'static str> {
        NonZeroU32::new(table_index(index + 1)?)
            .map(Self)
            .ok_or("invalid destruction recipe index")
    }

    pub(in crate::names::types::ir) fn index(self) -> usize {
        self.0.get() as usize - 1
    }
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(in crate::names::types::ir) struct Step {
    pub(in crate::names::types::ir) offset: u64,
    pub(in crate::names::types::ir) recipe: RecipeId,
}

#[derive(Clone)]
pub(in crate::names::types::ir) struct Recipe {
    pub(in crate::names::types::ir) method: Option<DefId>,
    pub(in crate::names::types::ir) method_type: Option<TypeId>,
    pub(in crate::names::types::ir) layout: Layout,
    pub(in crate::names::types::ir) kind: Kind,
}

#[derive(Clone)]
pub(in crate::names::types::ir) enum Kind {
    Deferred(TypeId),
    Future(TypeId, Range<u32>),
    // An unsized tail supplies the owner's metadata even when the tail
    // itself needs no drop glue.
    Product(Range<u32>, Option<TypeId>),
    Sum(TypeId, Range<u32>),
    Array(RecipeId, u64),
    Slice(Option<RecipeId>),
    Object,
    OwnedBox(TypeId, RecipeId, Option<RecipeId>),
}

#[derive(Default)]
pub(in crate::names::types::ir) struct Recipes {
    choices: HashMap<TypeId, RecipeId>,
    arrays: HashMap<(RecipeId, u64), RecipeId>,
    entries: Vec<Recipe>,
    steps: Vec<Step>,
    variants: Vec<(u32, Range<u32>)>,
    frame_parts: Option<Box<HashMap<TypeId, FrameParts>>>,
    frame_part_storage: usize,
    frame_part_work: usize,
    pending: Vec<(TypeId, u32)>,
    boxed_payloads: Vec<(RecipeId, TypeId)>,
    work: usize,
    order: Option<Box<ConstructionOrder>>,
}

pub(in crate::names::types::ir) struct FrameParts {
    pub(in crate::names::types::ir) fields: Box<[(u64, Range<u32>)]>,
    pub(in crate::names::types::ir) steps: Box<[PartialStep]>,
    pub(in crate::names::types::ir) flags: u32,
}

#[derive(Default)]
struct ConstructionOrder {
    next: u64,
    first_uses: Vec<u64>,
}

impl Recipes {
    pub(in crate::names::types::ir) fn start_body(&mut self, def: DefId) {
        self.start_uses((def.index() as u64) << 32);
    }

    pub(in crate::names::types::ir) fn start_table(&mut self) {
        self.start_uses((u64::from(u32::MAX - 1) << 32) + self.entries.len() as u64);
    }

    fn start_uses(&mut self, next: u64) {
        let order = self.order.get_or_insert_with(Box::default);
        order.next = next;
        order.first_uses.resize(self.entries.len(), u64::MAX);
    }

    pub(in crate::names::types::ir) fn finish(
        &mut self,
    ) -> std::result::Result<Vec<u32>, &'static str> {
        self.choices = HashMap::default();
        self.arrays = HashMap::default();
        self.pending = Vec::new();
        self.boxed_payloads = Vec::new();
        let Some(order) = self.order.take() else {
            return Ok(Vec::new());
        };
        // Demand finishes callees before their callers. Recipe identity in
        // the output follows ordinary body order and instance reservation.
        let mut roots: Vec<_> = order
            .first_uses
            .iter()
            .enumerate()
            .filter(|&(_, &at)| at != u64::MAX)
            .map(|(index, _)| RecipeId::new(index))
            .collect::<Result<_, _>>()?;
        roots.sort_unstable_by_key(|id| order.first_uses[id.index()]);
        let mut numbers = vec![u32::MAX; self.entries.len()];
        let mut children = Vec::new();
        let mut pending = Vec::new();
        let mut next = 0;
        for root in roots {
            pending.push((root, false));
            while let Some((id, ready)) = pending.pop() {
                if ready {
                    numbers[id.index()] = next;
                    next += 1;
                } else if numbers[id.index()] == u32::MAX {
                    // Box payload edges can lead back to an enclosing recipe.
                    numbers[id.index()] = u32::MAX - 1;
                    pending.push((id, true));
                    self.children(id, &mut children);
                    pending.extend(children.drain(..).rev().map(|id| (id, false)));
                }
            }
        }
        Ok(numbers)
    }

    fn record_use(&mut self, id: RecipeId) {
        if let Some(order) = &mut self.order {
            let first = &mut order.first_uses[id.index()];
            if order.next < *first {
                *first = order.next;
                order.next += 1;
            }
        }
    }

    pub(in crate::names::types::ir) fn children(&self, id: RecipeId, work: &mut Vec<RecipeId>) {
        match &self.get(id).kind {
            Kind::Product(fields, _) => {
                work.extend(self.steps(fields.clone()).iter().map(|field| field.recipe));
            }
            Kind::Future(frame, _) if let Some(parts) = self.frame_parts(*frame) => {
                work.extend(parts.steps.iter().filter_map(|step| step.recipe()));
            }
            Kind::Sum(_, variants) | Kind::Future(_, variants) => {
                for (_, fields) in self.variants(variants.clone()) {
                    work.extend(self.steps(fields.clone()).iter().map(|field| field.recipe));
                }
            }
            &Kind::Array(element, _) => work.push(element),
            &Kind::Slice(element) => work.extend(element),
            &Kind::OwnedBox(_, shell, payload) => {
                work.extend(payload);
                work.push(shell);
            }
            Kind::Deferred(_) | Kind::Object => {}
        }
    }
    pub(super) fn emission_work(&self) -> usize {
        self.steps.len() * 12
            + self.variants.len() * 6
            + self.frame_part_work
            + self
                .entries
                .iter()
                .map(|recipe| match recipe.kind {
                    Kind::Array(..) | Kind::Slice(Some(_)) => 30,
                    Kind::Sum(..) => 9,
                    Kind::Deferred(_) | Kind::Product(..) | Kind::Slice(None) => 4,
                    Kind::Future(..) => 16,
                    Kind::Object | Kind::OwnedBox(..) => 12,
                })
                .sum::<usize>()
    }

    pub(in crate::names::types::ir) fn get(&self, id: RecipeId) -> &Recipe {
        &self.entries[id.index()]
    }

    pub(in crate::names::types::ir) fn steps(&self, range: Range<u32>) -> &[Step] {
        &self.steps[range.start as usize..range.end as usize]
    }

    pub(in crate::names::types::ir) fn variants(&self, range: Range<u32>) -> &[(u32, Range<u32>)] {
        &self.variants[range.start as usize..range.end as usize]
    }

    pub(in crate::names::types::ir) fn frame_parts(&self, frame: TypeId) -> Option<&FrameParts> {
        self.frame_parts.as_ref()?.get(&frame)
    }

    pub(in crate::names::types::ir) fn select(
        &mut self,
        typed: &TypedCrate,
        layouts: &Layouts,
        ty: TypeId,
    ) -> Result<RecipeId, &'static str> {
        let id = self.build_recipe(typed, layouts, ty)?;
        self.record_use(id);
        Ok(id)
    }

    fn build_recipe(
        &mut self,
        typed: &TypedCrate,
        layouts: &Layouts,
        ty: TypeId,
    ) -> Result<RecipeId, &'static str> {
        let recipe_type = |ty| typed.aggregates.destruction_type(&typed.types, ty);
        let root = recipe_type(ty);
        if let Some(&id) = self.choices.get(&root) {
            return Ok(id);
        }
        self.pending.push((root, 0));
        self.complete_pending(typed, layouts)?;
        while let Some((wrapper, payload)) = self.boxed_payloads.pop() {
            let payload = recipe_type(payload);
            if !self.choices.contains_key(&payload) {
                self.pending.push((payload, 0));
                self.complete_pending(typed, layouts)?;
            }
            let Kind::OwnedBox(_, _, child) = &mut self.entries[wrapper.index()].kind else {
                unreachable!()
            };
            *child = Some(self.choices[&payload]);
        }
        Ok(self.choices[&root])
    }

    pub(super) fn select_box_shell(
        &mut self,
        typed: &TypedCrate,
        layouts: &Layouts,
        ty: TypeId,
    ) -> Result<RecipeId, &'static str> {
        let id = self.build_recipe(typed, layouts, ty)?;
        let id = match self.get(id).kind {
            Kind::OwnedBox(_, shell, _) => shell,
            _ => id,
        };
        self.record_use(id);
        Ok(id)
    }

    fn complete_pending(
        &mut self,
        typed: &TypedCrate,
        layouts: &Layouts,
    ) -> Result<(), &'static str> {
        while let Some((ty, cursor)) = self.pending.last_mut() {
            let owner = *ty;
            self.work += 1;
            if self.work > LIMIT {
                return Err(BUDGET);
            }
            let child = if let Some(cleanup) = typed
                .generator_body(owner)
                .and_then(|body| body.frame.cleanup.as_deref())
            {
                let next = &cleanup.steps[*cursor as usize..];
                if let Some((skip, recipe)) = next
                    .iter()
                    .enumerate()
                    .find_map(|(skip, &step)| step.recipe().map(|recipe| (skip, recipe)))
                {
                    *cursor = table_index(*cursor as usize + skip)?;
                    Some(recipe)
                } else {
                    None
                }
            } else if let Some(storage) = future_storage(typed, owner) {
                let Shape::Tuple(fields) = typed.types.get(storage) else {
                    unreachable!()
                };
                future_drops(typed, owner)
                    .get(*cursor as usize)
                    .map(|&(_, field)| typed.types.lists.get(fields)[field as usize])
            } else {
                dependency(&typed.types, &typed.aggregates, owner, *cursor as usize)
            };
            if !typed.aggregates.is_union(&typed.types, owner)
                && let Some(child) = child
            {
                *cursor += 1;
                if typed.types.storage_needs_drop(child) {
                    let child = typed.aggregates.destruction_type(&typed.types, child);
                    if !self.choices.contains_key(&child) {
                        self.pending.push((child, 0));
                    }
                }
                continue;
            }
            self.complete(typed, layouts, owner)?;
            self.pending.pop();
        }
        Ok(())
    }

    pub(in crate::names::types::ir) fn select_table_entry(
        &mut self,
        typed: &TypedCrate,
        layouts: &Layouts,
        ty: TypeId,
        table: bool,
    ) -> Result<RecipeId, &'static str> {
        let selected = self.select(typed, layouts, ty)?;
        let runtime = typed.types.object_runtime_concrete(ty);
        let distinct_owner = table
            && typed.aggregates.destruction_type(&typed.types, runtime)
                != typed.aggregates.destruction_type(&typed.types, ty);
        if !distinct_owner && !matches!(typed.types.get(ty), Shape::Closure(..)) {
            return Ok(selected);
        }
        // Use the checked storage plan for the erased entry. The field steps
        // and selected user destructor already carry the concrete layout.
        let recipe = self.get(selected).clone();
        let id = RecipeId::new(self.entries.len())?;
        self.entries.push(recipe);
        self.order
            .as_mut()
            .ok_or("missing recipe order")?
            .first_uses
            .push(u64::MAX);
        self.record_use(id);
        self.check_storage()?;
        Ok(id)
    }

    fn complete(
        &mut self,
        typed: &TypedCrate,
        layouts: &Layouts,
        ty: TypeId,
    ) -> Result<(), &'static str> {
        let abstract_layout = typed.types.has_parameters(ty);
        let layout = if abstract_layout {
            Layout::template()
        } else {
            match typed.types.get(ty) {
                Shape::Slice(element) => Layout::scalar(
                    layouts
                        .get(element)
                        .ok_or("slice destruction requires a sized element")?
                        .align(),
                ),
                Shape::Object(..) => Layout::template(),
                Shape::Aggregate(..) | Shape::Tuple(_) if !typed.types.sized(ty) => Layout::scalar(
                    layouts
                        .unsized_alignment(ty)
                        .ok_or("missing unsized prefix layout")?,
                ),
                _ => layouts
                    .get(ty)
                    .ok_or("owned destruction requires a sized type")?,
            }
        };
        let mut method = None;
        let mut method_type = None;
        let first = table_index(self.steps.len())?;
        let storage = match typed.types.get(ty) {
            Shape::Closure(_, _, _, env) => env,
            _ => ty,
        };
        let element_recipe = |child| {
            typed
                .types
                .storage_needs_drop(child)
                .then(|| self.choices[&typed.aggregates.destruction_type(&typed.types, child)])
        };
        let wide = !abstract_layout && !typed.types.thin_pointee(ty);
        let mut tail = None;
        let mut field_offset = |child, offset| {
            if wide && !typed.types.sized(child) {
                tail = Some(child);
                layouts.object_prefix_size(ty, offset)
            } else {
                offset
            }
        };
        let kind = match typed.types.get(storage) {
            // A rigid owner can require destruction. Its selected plan is
            // proof evidence until instantiation determines the recipe.
            Shape::Parameter(..) | Shape::Projection(..) | Shape::Opaque(..) => Kind::Deferred(ty),
            Shape::Future(..) if abstract_layout => Kind::Deferred(ty),
            Shape::Future(..) => {
                let start = table_index(self.variants.len())?;
                let storage = typed
                    .types
                    .frame_storage(ty)
                    .ok_or("missing generator frame storage")?;
                let Shape::Tuple(fields) = typed.types.get(storage) else {
                    unreachable!()
                };
                let fields = typed.types.lists.get(fields);
                if let Some(cleanup) = typed
                    .generator_body(ty)
                    .and_then(|body| body.frame.cleanup.as_deref())
                {
                    self.complete_frame_parts(typed, layouts, (ty, storage), cleanup)?;
                } else {
                    for group in future_drops(typed, ty).chunk_by(|a, b| a.0 == b.0) {
                        let first = table_index(self.steps.len())?;
                        for &(_, field) in group {
                            self.field(
                                typed,
                                fields[field as usize],
                                layouts.tuple_offset(storage, field),
                            );
                        }
                        self.variants
                            .push((group[0].0, first..table_index(self.steps.len())?));
                    }
                }
                Kind::Future(ty, start..table_index(self.variants.len())?)
            }
            Shape::Array(child, length) => {
                if let Some(child) = element_recipe(child) {
                    let length = array_length(length);
                    if let Some(&id) = self.arrays.get(&(child, length)) {
                        self.choices.insert(ty, id);
                        return self.check_storage();
                    }
                    Kind::Array(child, length)
                } else {
                    Kind::Product(first..first, None)
                }
            }
            Shape::DependentArray(child, _) => element_recipe(child)
                .map_or(Kind::Product(first..first, None), |child| {
                    Kind::Array(child, 1)
                }),
            // An explicit drop_in_place can require an entry point for a
            // trivial slice. Preserve its length argument even with no child glue.
            Shape::Slice(child) => Kind::Slice(element_recipe(child)),
            Shape::Object(..) => Kind::Object,
            Shape::Tuple(list) => {
                for (index, &child) in typed.types.lists.get(list).iter().enumerate() {
                    let offset = if abstract_layout {
                        0
                    } else {
                        field_offset(child, layouts.tuple_offset(ty, table_index(index)?))
                    };
                    self.field(typed, child, offset);
                }
                Kind::Product(first..table_index(self.steps.len())?, tail)
            }
            Shape::Aggregate(_, aggregate, _, _) => {
                let nominal = &typed.aggregates.nominals[aggregate as usize];
                method = typed.aggregates.destructors.get(&aggregate).copied();
                if typed.aggregates.drop_arguments.contains_key(&aggregate)
                    || method.is_some_and(|method| typed.templates.contains_key(&method))
                {
                    // Portable metadata may retain a destructor body even
                    // when its owner has only lifetime arguments.
                    method_type = Some(ty);
                }
                let start = table_index(self.variants.len())?;
                for variant in nominal.variants.clone().filter(|_| !nominal.is_union) {
                    let first = table_index(self.steps.len())?;
                    for field in typed.aggregates.variants[variant as usize].fields.clone() {
                        let child = typed.aggregates.field_type(ty, field);
                        let offset = if abstract_layout {
                            0
                        } else {
                            field_offset(child, layouts.field_offset(ty, field))
                        };
                        self.field(typed, child, offset);
                    }
                    if nominal.is_enum {
                        self.variants
                            .push((variant, first..table_index(self.steps.len())?));
                    }
                }
                if nominal.is_enum && self.steps.len() != first as usize {
                    Kind::Sum(ty, start..table_index(self.variants.len())?)
                } else {
                    self.variants.truncate(start as usize);
                    Kind::Product(first..table_index(self.steps.len())?, tail)
                }
            }
            _ => unreachable!("only owning types need destruction"),
        };
        let mut id = RecipeId::new(self.entries.len())?;
        if let Kind::Array(child, length) = kind {
            self.arrays.insert((child, length), id);
        }
        self.entries.push(Recipe {
            method,
            method_type,
            layout,
            kind,
        });
        if let Some(order) = &mut self.order {
            order.first_uses.push(u64::MAX);
        }
        if let Some((_, payload)) = typed.aggregates.box_storage(&typed.types, ty)
            && typed.types.storage_needs_drop(payload)
        {
            let shell = id;
            id = RecipeId::new(self.entries.len())?;
            self.entries.push(Recipe {
                method: None,
                method_type: None,
                layout,
                kind: Kind::OwnedBox(ty, shell, None),
            });
            self.boxed_payloads.push((id, payload));
            if let Some(order) = &mut self.order {
                order.first_uses.push(u64::MAX);
            }
        }
        self.choices.insert(ty, id);
        self.check_storage()
    }

    fn complete_frame_parts(
        &mut self,
        typed: &TypedCrate,
        layouts: &Layouts,
        (ty, storage): (TypeId, TypeId),
        cleanup: &FrameCleanup,
    ) -> std::result::Result<(), &'static str> {
        let steps: Box<[_]> = cleanup
            .steps
            .iter()
            .map(|&step| {
                step.resolve(|ty, shell| {
                    let recipe = self.choices[&typed.aggregates.destruction_type(&typed.types, ty)];
                    if shell && let Kind::OwnedBox(_, shell, _) = self.get(recipe).kind {
                        shell
                    } else {
                        recipe
                    }
                })
            })
            .collect();
        let mut fields = Vec::with_capacity(cleanup.actions.len());
        for group in cleanup.actions.chunk_by(|a, b| a.state == b.state) {
            let start = table_index(fields.len())?;
            fields.extend(group.iter().map(|action| {
                (
                    layouts.tuple_offset(storage, action.field),
                    action.steps.clone(),
                )
            }));
            self.variants
                .push((group[0].state, start..table_index(fields.len())?));
        }
        self.frame_part_storage += size_of::<(TypeId, FrameParts)>() * 2
            + fields.len() * size_of::<(u64, Range<u32>)>()
            + steps.len() * size_of::<PartialStep>();
        self.frame_part_work += fields.len() * 6 + steps.len() * 16;
        self.frame_parts.get_or_insert_with(Box::default).insert(
            ty,
            FrameParts {
                fields: fields.into_boxed_slice(),
                steps,
                flags: cleanup.flag_count(),
            },
        );
        Ok(())
    }

    fn check_storage(&self) -> Result<(), &'static str> {
        // Include open-addressing storage and arena elements in the bound.
        let bytes = self.choices.capacity() * 16
            + self.arrays.capacity() * 32
            + self.entries.capacity() * size_of::<Recipe>()
            + self.steps.capacity() * size_of::<Step>()
            + self.variants.capacity() * size_of::<(u32, Range<u32>)>()
            + self.frame_part_storage
            + self.pending.capacity() * size_of::<(TypeId, u32)>()
            + self.boxed_payloads.capacity() * size_of::<(RecipeId, TypeId)>()
            + self
                .order
                .as_ref()
                .map_or(0, |order| order.first_uses.capacity() * size_of::<u64>());
        (bytes <= STORAGE).then_some(()).ok_or(BUDGET)
    }

    fn field(&mut self, typed: &TypedCrate, child: TypeId, offset: u64) {
        if typed.types.storage_needs_drop(child) {
            let recipe = self.choices[&typed.aggregates.destruction_type(&typed.types, child)];
            self.steps.push(Step { offset, recipe });
        }
    }
}
