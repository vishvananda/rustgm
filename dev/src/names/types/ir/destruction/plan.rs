use crate::fasthash::{HashMap, HashSet};
use crate::names::types::ir::table_index;
use std::collections::VecDeque;
use std::num::NonZeroU32;
use std::ops::Range;

use crate::names::source_bindings::Role;
use crate::names::types::{Graph, Result, TypedCrate, layout::Layouts, store::Shape};
use crate::syntax::BoundConst;

use super::super::{
    AwaitPoint, BlockId, Body, BodyKind, BorrowKind, DefId, Instruction, Local, LocalId, LocalRole,
    Model, NodeId, Place, Projection, ProjectionId, ReadKind, Rvalue, Statement, Terminator,
    TypeId, Value, ValueId,
    flow::{Paths, Root, Traversal},
};
use super::parts::{PartialDrop, Parts, Step};
use super::recipes::{Kind, RecipeId, Recipes};

mod frame;
mod states;
pub(in crate::names::types::ir) use frame::FrameCleanup;
use states::{BlockStates, Dropped};

const WORK: usize = 32_000_000;
pub(super) const EMISSION_WORK: usize = 32_000_000;
pub(super) const STORAGE: usize = 64_000_000;
const POINTS: usize = 4_000_000;
pub(super) const BUDGET: &str = "destruction plan budget exhausted";
const UNACCOUNTED: &str = "owned value has no checked transfer or cleanup";
pub(super) const EMPTY: u8 = 1;
pub(super) const FULL: u8 = 2;
pub(super) const MAYBE: u8 = EMPTY | FULL;

#[derive(Default)]
struct VariantEdges {
    exposed: HashSet<LocalId>,
    edges: HashMap<BlockId, (Range<usize>, Range<usize>)>,
}

impl VariantEdges {
    fn check_storage(&self) -> std::result::Result<(), &'static str> {
        let bytes = self.exposed.capacity() * (size_of::<LocalId>() + 1)
            + self.edges.capacity() * (size_of::<(BlockId, (Range<usize>, Range<usize>))>() + 1);
        (bytes <= STORAGE).then_some(()).ok_or(BUDGET)
    }
}

#[derive(Default)]
struct ConstCleanup {
    pending: Vec<RecipeId>,
    checked: HashSet<(RecipeId, bool)>,
    premises: HashSet<TypeId>,
    blocks: Vec<BlockId>,
    seen: Vec<bool>,
}

impl ConstCleanup {
    fn check(
        &mut self,
        typed: &TypedCrate,
        recipes: &Recipes,
        (body, destruct): (&Body, DefId),
        model: &Model,
        (first_op, first_part): (usize, usize),
        unwinding: bool,
    ) -> bool {
        let owner = body.def;
        let source = body.source;
        self.checked.clear();
        self.premises.clear();
        self.premises.extend(
            typed
                .const_call_scope(owner)
                .into_iter()
                .flat_map(|scope| {
                    let parent = typed.associated.method_predicate_owner(scope);
                    std::iter::once(scope)
                        .chain(parent)
                        .flat_map(|owner| typed.const_callable_bounds(owner))
                })
                .filter(|&(bound, qualifier)| {
                    bound.definition == destruct && qualifier != BoundConst::None
                })
                .map(|(bound, _)| bound.subject),
        );
        if let Some(proved) = typed
            .contracts
            .body_const_drops
            .as_ref()
            .and_then(|drops| drops.get(&source))
        {
            self.premises.extend(proved.iter().copied());
        }
        if unwinding {
            return self.check_normal_path(model, body, recipes);
        }
        let plans = &model.destruction;
        plans.operations[first_op..]
            .iter()
            .all(|op| self.check_recipes(recipes, op.ty, [op.recipe]))
            && plans.partials[first_part..].iter().all(|part| {
                // The remaining fields belong to this qualified storage.
                // An independent local of the same field type gets its own check.
                let steps = &plans.steps[part.start as usize..part.end as usize];
                self.check_recipes(
                    recipes,
                    part.ty,
                    steps.iter().filter_map(|step| step.recipe()),
                )
            })
    }

    fn check_normal_path(&mut self, model: &Model, body: &Body, recipes: &Recipes) -> bool {
        let blocks = model.blocks(body);
        self.blocks.clear();
        self.blocks.push(BlockId::new(0));
        self.seen.clear();
        self.seen.resize(blocks.len(), false);
        let plans = &model.destruction;
        while let Some(id) = self.blocks.pop() {
            if std::mem::replace(&mut self.seen[id.index()], true) {
                continue;
            }
            let block = &blocks[id.index()];
            for statement in model.statements(block) {
                let allowed = match statement.kind {
                    Instruction::Destroy(index) => {
                        let operation = plans.operations[index as usize];
                        self.check_recipes(recipes, operation.ty, [operation.recipe])
                    }
                    Instruction::DestroyParts(index) => {
                        let part = plans.partials[index as usize];
                        let steps = &plans.steps[part.start as usize..part.end as usize];
                        self.check_recipes(
                            recipes,
                            part.ty,
                            steps.iter().filter_map(|step| step.recipe()),
                        )
                    }
                    _ => true,
                };
                if !allowed {
                    return false;
                }
            }
            match block.terminator {
                Terminator::Invoke(_, normal, _)
                | Terminator::CheckBounds(_, normal, _)
                | Terminator::DropScope(normal, _)
                | Terminator::FalseEdge(normal, _) => self.blocks.push(normal),
                _ => self
                    .blocks
                    .extend(block.terminator.successors().into_iter().flatten()),
            }
        }
        true
    }

    fn check_recipes(
        &mut self,
        recipes: &Recipes,
        owner: TypeId,
        roots: impl IntoIterator<Item = RecipeId>,
    ) -> bool {
        let qualified = self.premises.contains(&owner);
        self.pending.clear();
        self.pending.extend(roots);
        while let Some(id) = self.pending.pop() {
            if !self.checked.insert((id, qualified)) {
                continue;
            }
            let recipe = recipes.get(id);
            if recipe.method.is_some() && !qualified || matches!(recipe.kind, Kind::Object) {
                return false;
            }
            if let Kind::Deferred(ty) = recipe.kind
                && !qualified
                && !self.premises.contains(&ty)
            {
                return false;
            }
            recipes.children(id, &mut self.pending);
        }
        true
    }
}

#[derive(Clone, Copy)]
pub(in crate::names::types::ir) struct DropOp {
    pub(in crate::names::types::ir) place: Place,
    pub(in crate::names::types::ir) ty: TypeId,
    pub(in crate::names::types::ir) recipe: RecipeId,
    pub(in crate::names::types::ir) flag: Option<NonZeroU32>,
}

#[derive(Default)]
pub(in crate::names::types::ir) struct Selected {
    pub(in crate::names::types::ir) operations: Vec<DropOp>,
    pub(in crate::names::types::ir) partials: Vec<PartialDrop>,
    pub(in crate::names::types::ir) steps: Vec<Step>,
    pub(in crate::names::types::ir) flags: HashMap<DefId, u32>,
    step_ranges: HashMap<u64, Range<u32>>,
    flag_writes: usize,
}

impl Selected {
    pub(in crate::names::types::ir) fn clear(&mut self) {
        self.operations.clear();
        self.partials.clear();
        self.steps.clear();
        self.step_ranges.clear();
        self.flags.clear();
        self.flag_writes = 0;
    }

    pub(in crate::names::types::ir) fn check_emission(
        &self,
        recipes: &Recipes,
    ) -> std::result::Result<(), &'static str> {
        // Charge a conservative bound on the LowIR records generated by
        // each selected action, including alignment copies and branch edges.
        let mut work = recipes.emission_work() + self.operations.len() * 16 + self.flag_writes;
        for part in &self.partials {
            let mut cost = 4;
            for step in &self.steps[part.start as usize..part.end as usize] {
                cost += match step {
                    // A moved field can keep its nonzero byte offset in the
                    // plan. Without a recipe or a flag, lowering only forms
                    // the base address and indexes it by that offset.
                    Step::Field(_, None, None) => 4,
                    Step::Field(..) => 16,
                    Step::Interval(..) => 32,
                    Step::Switch(..) => 10,
                    Step::Variant(..) => 6,
                    Step::OwnedBox { .. } => 24,
                };
            }
            work += cost * part.uses as usize;
        }
        (work <= EMISSION_WORK)
            .then_some(())
            .ok_or("destruction emission budget exhausted")
    }

    // Cleanup sites keep their own places, flags and uses. Share a slice
    // of selected actions only after comparing each offset, recipe,
    // conditional flag and jump across the complete plan.
    pub(super) fn share_steps(
        &mut self,
        start: u32,
    ) -> std::result::Result<Range<u32>, &'static str> {
        use std::hash::{Hash, Hasher};

        let tail = &self.steps[start as usize..];
        let end = table_index(self.steps.len())?;
        let mut hasher = crate::fasthash::FastHasher::default();
        for &step in tail {
            step.relative(start).hash(&mut hasher);
        }
        let key = hasher.finish();
        if let Some(previous) = self.step_ranges.get(&key)
            && previous.end - previous.start == end - start
            && self.steps[previous.start as usize..previous.end as usize]
                .iter()
                .zip(tail)
                .all(|(&left, &right)| left.relative(previous.start) == right.relative(start))
        {
            self.steps.truncate(start as usize);
            return Ok(previous.clone());
        }
        self.step_ranges.insert(key, start..end);
        Ok(start..end)
    }

    fn action_storage(&self) -> usize {
        self.operations.capacity() * size_of::<DropOp>()
            + self.partials.capacity() * size_of::<PartialDrop>()
            + self.steps.capacity() * size_of::<Step>()
            + self.step_ranges.capacity() * (size_of::<(u64, Range<u32>)>() + 1)
    }

    pub(in crate::names::types::ir) fn storage(&self) -> usize {
        self.action_storage() + self.flags.capacity() * 16
    }

    #[cold]
    fn reclaim_for_rewrite(
        &mut self,
        statements: &mut Vec<Statement>,
    ) -> std::result::Result<(), &'static str> {
        // The rewrite scratch and unused bodies' action tables can retain
        // unrelated peaks. Under pressure, reclaim only sparse allocations
        // so geometric growth cannot cause a resize at every block.
        fn reclaim<T>(buffer: &mut Vec<T>) {
            if buffer.len() <= buffer.capacity() / 2 {
                buffer.shrink_to_fit();
            }
        }

        reclaim(statements);
        reclaim(&mut self.operations);
        reclaim(&mut self.partials);
        reclaim(&mut self.steps);
        let bytes = self.action_storage() + statements.capacity() * size_of::<Statement>();
        (bytes <= STORAGE).then_some(()).ok_or(BUDGET)
    }
}

#[derive(Default)]
pub(in crate::names::types::ir) struct Planner {
    traversal: Traversal,
    order: Vec<BlockId>,
    emitted: Vec<BlockId>,
    real: Vec<bool>,
    queued: Vec<bool>,
    pending: VecDeque<BlockId>,
    states: BlockStates,
    current: Vec<u8>,
    /// Slots of `current` written since the last block entry.
    written: Vec<usize>,
    touched: Vec<u32>,
    cross_block: Vec<usize>,
    slot: Vec<Option<NonZeroU32>>,
    parts: Parts,
    projected: Vec<ProjectionId>,
    whole: usize,
    flag: Vec<Option<NonZeroU32>>,
    planned: Vec<bool>,
    consumed: Vec<u8>,
    rewritten: Vec<Statement>,
    blocks: Vec<(BlockId, u32, u32)>,
    ends: Vec<(BlockId, u32, ValueId)>,
    standalone_cleanup: bool,
    replacement_drop: bool,
    flag_writes: usize,
    work: usize,
    candidates: Vec<TypeId>,
    opaque_initializers: HashMap<LocalId, TypeId>,
    const_cleanup: Option<Box<ConstCleanup>>,
    variant_edges: Option<Box<VariantEdges>>,
}

impl Planner {
    // Most frames only need whole, definitely initialized owners.
    pub(in crate::names::types::ir) fn frame_owners(
        &mut self,
        model: &Model,
        body: &Body,
        paths: &Paths,
        owners: &[(LocalId, u32)],
        (awaits, pending_owners): (&[AwaitPoint], &[Option<LocalId>]),
        actions: &mut Vec<(u32, u32)>,
    ) -> std::result::Result<bool, &'static str> {
        self.work = WORK;
        self.order.clear();
        self.traversal
            .order(model.blocks(body), &mut self.order, false);
        self.parts.reset();
        if let Some(variants) = &mut self.variant_edges {
            variants.exposed.clear();
            variants.edges.clear();
        }
        let locals = model.locals(body);
        self.slot.clear();
        self.slot.resize(locals.len(), None);
        for (ordinal, &(local, _)) in owners.iter().enumerate() {
            self.slot[local.index()] = NonZeroU32::new(table_index(ordinal + 1)?);
        }
        let values = &model.values[body.values.indices()];
        let blocks = model.blocks(body);
        for &id in &self.order {
            let statements = model.statements(&blocks[id.index()]);
            self.work = self.work.checked_sub(statements.len()).ok_or(BUDGET)?;
            for statement in statements {
                if let Some((target, EMPTY)) = projected_change(&statement.kind, values)
                    && paths
                        .projected_local(target)
                        .is_some_and(|local| self.slot[local.index()].is_some())
                {
                    return Ok(false);
                }
            }
        }
        self.whole = owners.len();
        self.current.clear();
        self.current.resize(self.whole, EMPTY);
        self.cross_block.clear();
        self.cross_block.extend(0..self.whole);
        self.solve(model, body)?;
        for (index, point) in awaits.iter().enumerate() {
            self.enter(point.pending)?;
            let statements = model.statements(&blocks[point.pending.index()]);
            self.work = self.work.checked_sub(statements.len()).ok_or(BUDGET)?;
            for statement in statements {
                self.update(model, body, &statement.kind)?;
            }
            let mut owner = pending_owners[point.child.index()];
            while let Some(local) = owner {
                self.work = self.work.checked_sub(1).ok_or(BUDGET)?;
                if let Some(slot) = self.slot[local.index()] {
                    let slot = slot.get() as usize - 1;
                    match self.current[slot] {
                        FULL => actions.push((table_index(index + 3)?, owners[slot].1)),
                        EMPTY => {}
                        _ => return Ok(false),
                    }
                }
                owner = locals[local.index()]
                    .storage_parent
                    .and_then(|parent| pending_owners[parent.index()]);
            }
        }
        Ok(true)
    }

    pub(in crate::names::types::ir) fn prepare(
        &mut self,
        graph: &Graph,
        typed: &TypedCrate,
        layouts: &Layouts,
        model: &mut Model,
        recipes: &mut Recipes,
        paths: &Paths,
    ) -> Result<()> {
        let body = model.current_body()?;
        if !body.has(Body::DESTRUCTION) {
            return Ok(());
        }
        let (first_op, first_part) = (
            model.destruction.operations.len(),
            model.destruction.partials.len(),
        );
        self.parts.prune_empty = graph.has_source_sysroot();
        if graph.has_source_sysroot() {
            let variants = self.variant_edges.get_or_insert_with(Box::default);
            variants.exposed.clear();
            variants.edges.clear();
        }
        let source = body.source;
        self.select(graph, typed, layouts, model, recipes, paths)
            .map_err(|message| graph.type_diagnostic(source, message))?;
        let plans = &model.destruction;
        let emits_drop = first_op != plans.operations.len() || first_part != plans.partials.len();
        if emits_drop || !self.projected.is_empty() {
            let body = model.current_body()?;
            let initializer = matches!(body.kind, BodyKind::Initializer(_));
            let closure = typed.is_const_closure(body.def);
            let destruct = graph.role(Role::Destruct);
            if initializer
                || closure
                || typed.function_body(body.def).is_some_and(|function| {
                    graph.is_const_function(function.source)
                        || destruct.is_some()
                            && typed.can_eval_function(graph, body.def, function.source)
                })
            {
                // A parameter that lost a field still has a scope-end
                // drop in the source program. Unless precise live drops
                // are enabled, qualify the parameter before optimizing
                // away empty cleanup steps. Moving it whole clears FULL.
                let mut parameters = model
                    .locals(body)
                    .iter()
                    .enumerate()
                    .filter_map(|(index, local)| {
                        (matches!(local.role, LocalRole::Parameter(_))
                            && self.parts.contains(LocalId::new(index))
                            && self.slot[index]
                                .is_some_and(|slot| self.planned[slot.get() as usize - 1])
                            && model.storage_needs_drop(&typed.types, local.ty))
                        .then_some(local.ty)
                    })
                    .peekable();
                let check_parameters = !self.projected.is_empty()
                    && parameters.peek().is_some()
                    && !graph.requests_feature("const_precise_live_drops");
                if !emits_drop && !check_parameters {
                    return Ok(());
                }
                let allowed = !initializer
                    && destruct.is_some_and(|destruct| {
                        let cleanup = self.const_cleanup.get_or_insert_with(Box::default);
                        cleanup.check(
                            typed,
                            recipes,
                            (body, destruct),
                            model,
                            (first_op, first_part),
                            graph.source_options.unwind,
                        ) && (!check_parameters
                            || parameters.all(|ty| cleanup.premises.contains(&ty)))
                    });
                if !allowed {
                    return Err(graph.type_diagnostic(
                        body.source,
                        "constant evaluation cannot run destructors",
                    ));
                }
            }
        }
        Ok(())
    }

    pub(in crate::names::types::ir) fn reserve(
        &mut self,
        graph: &Graph,
        typed: &TypedCrate,
        layouts: &Layouts,
        model: &Model,
        recipes: &mut Recipes,
    ) -> Result<()> {
        let body = model.current_body()?;
        if !body.has(Body::DESTRUCTION) {
            return Ok(());
        }
        self.candidates.clear();
        self.candidates.extend(
            model
                .locals(body)
                .iter()
                .map(|local| local.ty)
                .chain(
                    model.values[body.values.indices()]
                        .iter()
                        .map(|value| value.ty),
                )
                .filter(|&ty| model.storage_needs_drop(&typed.types, ty)),
        );
        self.candidates.sort_unstable_by_key(|ty| ty.index());
        self.candidates.dedup();
        for &ty in &self.candidates {
            recipes
                .select(typed, layouts, ty)
                .map_err(|message| graph.type_diagnostic(body.source, message))?;
        }
        Ok(())
    }

    fn select(
        &mut self,
        graph: &Graph,
        typed: &TypedCrate,
        layouts: &Layouts,
        model: &mut Model,
        recipes: &mut Recipes,
        paths: &Paths,
    ) -> std::result::Result<(), &'static str> {
        let body = model
            .bodies
            .last()
            .ok_or("missing active destruction body")?;
        let blocks = model.blocks(body);
        if model.statements.len() - model.statement_start + blocks.len() > POINTS {
            return Err(BUDGET);
        }
        self.work = WORK;
        self.order.clear();
        self.traversal.order(blocks, &mut self.order, false);
        self.find_partial_and_temporary_uses(typed, model, body, paths)?;
        if self.consumed.contains(&1) {
            return Err(UNACCOUNTED);
        }
        self.slot.clear();
        let mut count = 0_u32;
        for (index, local) in model.locals(body).iter().enumerate() {
            // A non-Copy opaque result can keep a loan until this
            // binding is dropped. Use the public contract for liveness,
            // and the revealed storage for emitted destructor calls.
            let store = &typed.types;
            let borrowed_opaque = body.has(Body::BORROWS)
                && store.opaque_drop_borrows(local.ty)
                && !model.scoped_copies.contains(&local.ty);
            let tracks = (model.plan_destruction && model.storage_needs_drop(store, local.ty)
                || borrowed_opaque)
                && !matches!(local.role, LocalRole::GuardView(_));
            if tracks {
                count = count.checked_add(1).ok_or(BUDGET)?;
                self.slot.push(NonZeroU32::new(count));
                self.parts.add(
                    typed,
                    layouts,
                    paths,
                    LocalId::new(index),
                    local.ty,
                    &mut self.work,
                )?;
            } else {
                self.slot.push(None);
            }
        }
        if count == 0 && !self.standalone_cleanup {
            return Ok(());
        }
        for &id in &self.projected {
            if let Some(local) = paths.projected_local(id) {
                self.parts.project(local, id, paths);
            }
        }
        self.whole = count as usize;
        let count = self.whole + self.parts.count;
        self.current.clear();
        self.current.resize(count, EMPTY);
        self.flag.clear();
        self.flag.resize(count, None);
        self.planned.clear();
        self.planned.resize(count, false);
        self.rewritten.clear();
        self.blocks.clear();
        self.ends.clear();
        self.find_cross_block_slots(graph, typed, model, body, paths)?;
        self.solve(model, body)?;
        let flags = self.restore_frame_flags(model, body)?;
        self.pick_flags(model, body, flags)?;
        if flags == 0 && !self.standalone_cleanup && !self.planned.contains(&true) {
            return Ok(());
        }
        for temporary in [false, true] {
            for (index, (local, slot)) in model.locals(body).iter().zip(&self.slot).enumerate() {
                let id = LocalId::new(index);
                if temporary != matches!(local.role, LocalRole::Temporary(_)) {
                    continue;
                }
                if let Some(&initializer) = self.opaque_initializers.get(&id) {
                    // The binding owns its result application. Reserve the
                    // transferred value's source storage after that local.
                    recipes.select(typed, layouts, local.ty)?;
                    recipes.select(typed, layouts, initializer)?;
                } else if model.plan_destruction
                    && !self.parts.contains(id)
                    && slot.is_some_and(|slot| self.planned[slot.get() as usize - 1])
                    && model.storage_needs_drop(&typed.types, local.ty)
                {
                    recipes.select(typed, layouts, local.ty)?;
                }
            }
        }
        self.rewrite(typed, layouts, model, recipes)
    }

    fn find_partial_and_temporary_uses(
        &mut self,
        typed: &TypedCrate,
        model: &Model,
        body: &Body,
        paths: &Paths,
    ) -> std::result::Result<(), &'static str> {
        self.standalone_cleanup = false;
        self.replacement_drop = false;
        self.flag_writes = 0;
        self.parts.reset();
        self.projected.clear();
        self.opaque_initializers.clear();
        self.consumed.clear();
        // With only opaque borrows, construction emits local lifetimes
        // but no temporary transfers. A tuple of opaque results can
        // still have a conservative drop flag in its public type.
        if !model.plan_destruction {
            return Ok(());
        }
        self.consumed.resize(body.values.indices().len(), 0);
        let values = &model.values[body.values.indices()];
        for &block in &self.order {
            let block = &model.blocks(body)[block.index()];
            self.work = self
                .work
                .checked_sub(block.statements.len())
                .ok_or(BUDGET)?;
            for statement in model.statements(block) {
                let mark = |consumed: &mut [u8], id: ValueId| consumed[id.index()] = 2;
                match statement.kind {
                    Instruction::Eval(id) => {
                        if self.consumed[id.index()] == 0
                            && model.storage_needs_drop(&typed.types, values[id.index()].ty)
                            && !body.drop_free_scrutinee(typed, statement.source)
                            && !model
                                .promoted_temporaries
                                .contains_key(&(body.values.first() + id.index()))
                        {
                            self.consumed[id.index()] = 1;
                        }
                        match values[id.index()].kind {
                            Rvalue::Read(Place::Projection(projection), ReadKind::Move)
                                if model
                                    .storage_needs_drop(&typed.types, values[id.index()].ty) =>
                            {
                                self.parts.split_move(paths, projection);
                                self.projected.push(projection);
                            }
                            Rvalue::Read(Place::Temporary(value), ReadKind::Move)
                            | Rvalue::Constrain(value) => mark(&mut self.consumed, value),
                            Rvalue::Borrow(place, kind)
                                if (kind.mutable() || matches!(kind, BorrowKind::RawShared))
                                    && let Some(variants) = &mut self.variant_edges =>
                            {
                                let local = match place {
                                    Place::Local(local) => Some(local),
                                    Place::Projection(projection) => {
                                        paths.projected_local(projection)
                                    }
                                    _ => None,
                                };
                                if let Some(local) = local
                                    && model.storage_needs_drop(
                                        &typed.types,
                                        model.locals(body)[local.index()].ty,
                                    )
                                {
                                    variants.exposed.insert(local);
                                    variants.check_storage()?;
                                }
                            }
                            Rvalue::Repeat(value) => {
                                mark(&mut self.consumed, value);
                            }
                            Rvalue::Aggregate(index) => {
                                let fields = &model.aggregates[index as usize].fields;
                                self.work = self.work.checked_sub(fields.len()).ok_or(BUDGET)?;
                                for &(_, value) in
                                    &model.fields[fields.start as usize..fields.end as usize]
                                {
                                    mark(&mut self.consumed, value);
                                }
                            }
                            Rvalue::Call { callee, args, .. } => {
                                mark(&mut self.consumed, callee);
                                let inputs = model.call_operands(args);
                                self.work = self.work.checked_sub(inputs.len()).ok_or(BUDGET)?;
                                for &value in inputs {
                                    mark(&mut self.consumed, value);
                                }
                            }
                            _ => {}
                        }
                    }
                    Instruction::Store(place, value) => {
                        match place {
                            Place::Projection(id) => {
                                if model
                                    .storage_needs_drop(&typed.types, model.projection(body, id).ty)
                                {
                                    self.standalone_cleanup = true;
                                    self.projected.push(id);
                                }
                            }
                            Place::Static(_) => {
                                self.standalone_cleanup |= model
                                    .storage_needs_drop(&typed.types, model.value(body, value).ty);
                            }
                            Place::Local(id) if typed.types.opaque_storage.is_some() => {
                                if let Some(input) =
                                    Self::opaque_initializer(typed, model, body, (id, value))
                                {
                                    self.opaque_initializers.entry(id).or_insert(input);
                                }
                            }
                            _ => {}
                        }
                        mark(&mut self.consumed, value);
                    }
                    Instruction::EndTemporary(value) => {
                        self.standalone_cleanup = true;
                        mark(&mut self.consumed, value);
                    }
                    _ => {}
                }
            }
            if let Terminator::Return(id) | Terminator::Yield(id, _) = block.terminator {
                self.consumed[id.index()] = 2;
            }
        }
        Ok(())
    }

    fn opaque_initializer(
        crate_data: &TypedCrate,
        model: &Model,
        body: &Body,
        (id, value): (LocalId, ValueId),
    ) -> Option<TypeId> {
        let local = &model.locals(body)[id.index()];
        if matches!(local.role, LocalRole::Binding { .. })
            && let Rvalue::Constrain(input) = model.value(body, value).kind
        {
            let types = &crate_data.types;
            let input = model.value(body, input).ty;
            return (input != local.ty
                && model.storage_needs_drop(types, local.ty)
                && model.storage_needs_drop(types, input)
                && Self::opaque_storage_changed(crate_data, local.ty, input, true))
            .then_some(input);
        }
        None
    }

    fn opaque_storage_changed(
        crate_data: &TypedCrate,
        local: TypeId,
        input: TypeId,
        root: bool,
    ) -> bool {
        if local == input {
            return false;
        }
        let types = &crate_data.types;
        match (types.get(local), types.get(input)) {
            (Shape::Opaque(id, ..), Shape::Opaque(other, ..)) if id == other => {
                // An enclosing tuple or array is keyed by its own type.
                // At the root, recipes can share nominal storage.
                types.revealed(local).is_some()
                    && types.revealed(input).is_some()
                    && (!root
                        || crate_data.aggregates.destruction_type(types, local)
                            != crate_data.aggregates.destruction_type(types, input))
            }
            (Shape::Tuple(fields), Shape::Tuple(inputs)) => types
                .lists
                .get(fields)
                .iter()
                .zip(types.lists.get(inputs))
                .any(|(&field, &input)| {
                    Self::opaque_storage_changed(crate_data, field, input, false)
                }),
            (Shape::Array(field, length), Shape::Array(input, other)) if length == other => {
                Self::opaque_storage_changed(crate_data, field, input, false)
            }
            _ => false,
        }
    }

    fn find_cross_block_slots(
        &mut self,
        graph: &Graph,
        typed: &TypedCrate,
        model: &Model,
        body: &Body,
        paths: &Paths,
    ) -> std::result::Result<(), &'static str> {
        self.cross_block.clear();
        if self.current.is_empty() || self.order.len() == 1 {
            return Ok(());
        }

        // A slot defined and consumed within one block never participates in
        // a join. Its Live event resets it whenever that block is processed.
        self.touched.clear();
        self.touched.resize(self.slot.len(), 0);
        let values = &model.values[body.values.indices()];
        let unsafe_cell = graph.role(Role::UnsafeCell);
        let unsafe_pinned = graph.role(Role::UnsafePinned);
        for &block in &self.order {
            let key = block.ordinal() + 1;
            let row = &model.blocks(body)[block.index()];
            let statements = model.statements(row);
            if let Some(variants) = &mut self.variant_edges
                && let Terminator::Branch(test, _, _) = row.terminator
                && matches!(statements.last().map(|statement| statement.kind),
                    Some(Instruction::Eval(last)) if last == test)
                && let Rvalue::VariantTest(place, variant) = values[test.index()].kind
                && let Some((local, path)) = variant_test_path(paths, place)
                && !variants.exposed.contains(&local)
                && !projected_through_cell(typed, model, body, place, (unsafe_cell, unsafe_pinned))
                && let Some((all, active)) =
                    self.parts.variant_slots(path, variant, &mut self.work)?
            {
                let global = |range: Range<usize>| range.start + self.whole..range.end + self.whole;
                variants.edges.insert(block, (global(all), global(active)));
                variants.check_storage()?;
                touch(&mut self.touched[local.index()], key);
            }
            self.work = self.work.checked_sub(statements.len()).ok_or(BUDGET)?;
            for statement in statements {
                if let Some((local, _)) = Self::change(model, body, &statement.kind) {
                    touch(&mut self.touched[local.index()], key);
                } else if let Some((first, last)) = storage_range(&statement.kind) {
                    for local in storage(model, body, first, last) {
                        self.work = self.work.checked_sub(1).ok_or(BUDGET)?;
                        touch(&mut self.touched[local.index()], key);
                    }
                } else if let Some((id, _)) = projected_change(&statement.kind, values)
                    && !self.parts.effects(id).is_empty()
                    && let Some(local) = paths.projected_local(id)
                {
                    touch(&mut self.touched[local.index()], key);
                }
            }
        }
        for (&touched, &slot) in self.touched.iter().zip(&self.slot) {
            if touched == u32::MAX
                && let Some(slot) = slot
            {
                self.cross_block.push(slot.get() as usize - 1);
            }
        }
        for (local, &touched) in self.touched.iter().enumerate() {
            if touched == u32::MAX {
                let parts = self.parts.slots(LocalId::new(local));
                self.cross_block.extend(parts.map(|slot| self.whole + slot));
            }
        }
        Ok(())
    }

    fn solve(&mut self, model: &Model, body: &Body) -> std::result::Result<(), &'static str> {
        let blocks = model.blocks(body);
        self.queued.clear();
        self.queued.resize(blocks.len(), false);
        self.pending.clear();
        self.written.clear();
        self.states
            .reset(blocks.len(), self.current.len(), &self.cross_block);
        let Some(&entry) = self.order.first().filter(|_| !self.cross_block.is_empty()) else {
            return Ok(());
        };
        self.work = self.work.checked_sub(self.order.len()).ok_or(BUDGET)?;
        self.states.reach(entry);
        for &id in &self.order {
            self.queued[id.index()] = true;
        }
        self.pending.extend(self.order.iter().copied());
        while let Some(id) = self.pending.pop_front() {
            self.queued[id.index()] = false;
            if !self.states.reached(id) {
                continue;
            }
            self.work = self.work.checked_sub(1).ok_or(BUDGET)?;
            self.enter(id)?;
            let block = &blocks[id.index()];
            for statement in model.statements(block) {
                self.work = self.work.checked_sub(1).ok_or(BUDGET)?;
                self.update(model, body, &statement.kind)?;
            }
            self.states
                .leave(&self.current, &self.written, &mut self.work)?;
            let successors = match block.terminator {
                Terminator::FalseEdge(real, _) => [Some(real), None],
                _ => block.terminator.successors(),
            };
            let variants = self
                .variant_edges
                .as_ref()
                .and_then(|variants| variants.edges.get(&id));
            for (edge, next) in successors.into_iter().enumerate() {
                let Some(next) = next else { continue };
                // Inactive variants contribute no state at joins. A
                // moved field of the selected variant still contributes EMPTY.
                let dropped = variants
                    .map(|(all, active)| Dropped::new(all.clone(), active.clone(), edge == 0));
                if self.states.join(next, dropped.as_ref(), &mut self.work)?
                    && !std::mem::replace(&mut self.queued[next.index()], true)
                {
                    self.pending.push_back(next);
                }
            }
        }
        Ok(())
    }

    fn enter(&mut self, block: BlockId) -> std::result::Result<(), &'static str> {
        if self.order.len() == 1 {
            self.current.fill(EMPTY);
            self.written.clear();
        } else if self.cross_block.is_empty() {
            self.written.clear();
        } else {
            self.states
                .enter(block, &mut self.current, &mut self.written)?;
        }
        Ok(())
    }

    fn change(model: &Model, body: &Body, instruction: &Instruction) -> Option<(LocalId, u8)> {
        match *instruction {
            Instruction::Live(id) => {
                let is_parameter =
                    matches!(model.locals(body)[id.index()].role, LocalRole::Parameter(_));
                Some((id, if is_parameter { FULL } else { EMPTY }))
            }
            Instruction::Store(Place::Local(id), _) => Some((id, FULL)),
            Instruction::TransferTemporary(id) => Some((id, EMPTY)),
            Instruction::Eval(id) => {
                if let Rvalue::Read(Place::Local(local), ReadKind::Move) =
                    model.value(body, id).kind
                {
                    Some((local, EMPTY))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn update(
        &mut self,
        model: &Model,
        body: &Body,
        instruction: &Instruction,
    ) -> std::result::Result<(), &'static str> {
        if let Some((id, state)) = Self::change(model, body, instruction)
            && let Some(slot) = self.slot[id.index()]
        {
            let slot = slot.get() as usize - 1;
            self.current[slot] = state;
            self.written.push(slot);
            self.update_parts(id, state)?;
        }
        if let Some((id, state)) =
            projected_change(instruction, &model.values[body.values.indices()])
        {
            for &(_, slot) in self.parts.effects(id) {
                self.work = self.work.checked_sub(1).ok_or(BUDGET)?;
                self.current[self.whole + slot] = state;
                self.written.push(self.whole + slot);
            }
        }
        if let Some((first, last)) = storage_range(instruction) {
            for id in storage(model, body, first, last) {
                self.work = self.work.checked_sub(1).ok_or(BUDGET)?;
                if let Some(slot) = self.slot[id.index()] {
                    let slot = slot.get() as usize - 1;
                    self.current[slot] = EMPTY;
                    self.written.push(slot);
                    self.update_parts(id, EMPTY)?;
                }
            }
        }
        Ok(())
    }

    fn update_parts(&mut self, id: LocalId, state: u8) -> std::result::Result<(), &'static str> {
        let slots = self.parts.slots(id);
        self.work = self.work.checked_sub(slots.len()).ok_or(BUDGET)?;
        let slots = self.whole + slots.start..self.whole + slots.end;
        self.current[slots.clone()].fill(state);
        self.written.extend(slots);
        Ok(())
    }

    fn pick_flags(
        &mut self,
        model: &Model,
        body: &Body,
        mut flags: u32,
    ) -> std::result::Result<(), &'static str> {
        for index in 0..self.order.len() {
            let id = self.order[index];
            self.enter(id)?;
            for statement in model.statements(&model.blocks(body)[id.index()]) {
                self.work = self.work.checked_sub(1).ok_or(BUDGET)?;
                if let Some((first, last)) = storage_range(&statement.kind) {
                    for id in storage(model, body, first, last) {
                        self.work = self.work.checked_sub(1).ok_or(BUDGET)?;
                        self.require_flag(id, &mut flags)?;
                    }
                } else if let Instruction::Store(Place::Local(id), _) = statement.kind {
                    self.require_flag(id, &mut flags)?;
                } else if let Instruction::Store(Place::Projection(id), _) = statement.kind {
                    for &(_, slot) in self.parts.effects(id) {
                        require(
                            self.whole + slot,
                            &self.current,
                            &mut self.flag,
                            &mut self.planned,
                            &mut flags,
                        );
                    }
                }
                self.update(model, body, &statement.kind)?;
            }
        }
        Ok(())
    }

    fn require_flag(
        &mut self,
        id: LocalId,
        flags: &mut u32,
    ) -> std::result::Result<(), &'static str> {
        if self.parts.contains(id) {
            let slots = self.parts.slots(id);
            self.work = self.work.checked_sub(slots.len()).ok_or(BUDGET)?;
            for slot in slots {
                require(
                    self.whole + slot,
                    &self.current,
                    &mut self.flag,
                    &mut self.planned,
                    flags,
                );
            }
            if let Some(slot) = self.slot[id.index()] {
                // Keep the containing lifetime obligation even if every field moved.
                self.planned[slot.get() as usize - 1] |= self.state(id) & FULL != 0;
            }
        } else if let Some(slot) = self.slot[id.index()] {
            require(
                slot.get() as usize - 1,
                &self.current,
                &mut self.flag,
                &mut self.planned,
                flags,
            );
        }
        Ok(())
    }

    fn rewrite(
        &mut self,
        typed: &TypedCrate,
        layouts: &Layouts,
        model: &mut Model,
        recipes: &mut Recipes,
    ) -> std::result::Result<(), &'static str> {
        let body = model
            .bodies
            .last()
            .ok_or("missing active destruction body")?;
        let original = table_index(model.statement_start)?;
        let mut emitter = Emitter {
            typed,
            layouts,
            recipes,
            runtime: model.plan_destruction,
            copies: &model.scoped_copies,
            selected: &mut model.destruction,
        };
        // All reachable, non-emitting proof blocks still need their original
        // statements. Only the real CFG receives selected runtime cleanup.
        let blocks = &model.blocks[body.blocks.indices()];
        let statements = &model.statements;
        let locals = &model.locals[body.locals.indices()];
        let values = &model.values[body.values.indices()];
        let projections = &model.projections[body.projections.indices()];
        self.real.clear();
        self.real.resize(blocks.len(), false);
        for &id in &self.order {
            self.real[id.index()] = true;
        }
        let block_key = |id: BlockId| (blocks[id.index()].statements.start, id);
        let temporary_ends = &mut model.temporary_ends;
        if !temporary_ends.is_empty() {
            self.ends.extend(
                temporary_ends
                    .iter()
                    .map(|(&value, end)| (end.block, end.statement, value)),
            );
            self.ends
                .sort_unstable_by_key(|&(block, point, _)| (block_key(block), point));
        }
        let mut next_end = 0;
        self.emitted.clear();
        self.emitted.extend((0..blocks.len()).map(BlockId::new));
        self.emitted.sort_unstable_by_key(|&id| block_key(id));
        for index in 0..self.emitted.len() {
            let id = self.emitted[index];
            let block = &blocks[id.index()];
            if self.real[id.index()] {
                self.enter(id)?;
            }
            let start = table_index(self.rewritten.len() + original as usize)?;
            for point in block.statements.start..=block.statements.end {
                while let Some(&(block, old, value)) = self.ends.get(next_end)
                    && block == id
                    && point == old
                {
                    temporary_ends
                        .get_mut(&value)
                        .ok_or("missing temporary end")?
                        .statement = table_index(self.rewritten.len() + original as usize)?;
                    next_end += 1;
                }
                if point == block.statements.end {
                    break;
                }
                let statement = &statements[point as usize];
                if self.real[id.index()] {
                    self.emit_statement(locals, values, projections, statement, &mut emitter)?;
                } else {
                    self.rewritten.push(*statement);
                }
            }
            let end = table_index(self.rewritten.len() + original as usize)?;
            self.blocks.push((id, start, end));
            if self.rewritten.len() + self.blocks.len() > POINTS {
                return Err(BUDGET);
            }
            if emitter.selected.action_storage()
                + self.rewritten.capacity() * size_of::<Statement>()
                > STORAGE
            {
                emitter.selected.reclaim_for_rewrite(&mut self.rewritten)?;
            }
        }
        for &(block, start, end) in &self.blocks {
            model.blocks[body.blocks.first() + block.index()].statements = start..end;
        }
        debug_assert_eq!(next_end, self.ends.len());
        model.statements.truncate(original as usize);
        model.statements.append(&mut self.rewritten);
        let flags = table_index(self.flag.iter().flatten().count())?;
        if flags != 0 {
            model.destruction.flags.insert(body.def, flags);
            model.destruction.flag_writes += self.flag_writes + flags as usize * 2;
        }
        if model.destruction.storage() > STORAGE {
            return Err(BUDGET);
        }
        if self.replacement_drop {
            model
                .bodies
                .last_mut()
                .ok_or("missing active destruction body")?
                .flags |= Body::REPLACEMENT_DROP;
        }
        Ok(())
    }

    fn emit_statement(
        &mut self,
        locals: &[Local],
        values: &[Value],
        projections: &[Projection],
        statement: &Statement,
        emitter: &mut Emitter<'_>,
    ) -> std::result::Result<(), &'static str> {
        self.work = self.work.checked_sub(1).ok_or(BUDGET)?;
        let source = statement.source;
        if let Some((first, last)) = storage_range(&statement.kind) {
            let mut pending_end = None;
            for id in storage_chain(locals, first, last) {
                self.work = self.work.checked_sub(1).ok_or(BUDGET)?;
                if self.state(id) & FULL != 0 {
                    self.flush_ends(&mut pending_end, source);
                    self.drop_local(emitter, locals, id, source)?;
                }
                self.end_local(id, source)?;
                match &mut pending_end {
                    None => pending_end = Some((id, id)),
                    Some((first, _)) => *first = id,
                }
            }
            self.flush_ends(&mut pending_end, source);
            return Ok(());
        }
        match statement.kind {
            Instruction::EndTemporary(id) => {
                let ty = values[id.index()].ty;
                if emitter.storage_needs_drop(ty) {
                    emitter.destroy(&mut self.rewritten, Place::Temporary(id), ty, None, source)?;
                }
                return Ok(());
            }
            Instruction::Store(Place::Local(id), _) => {
                self.replacement_drop |= self.state(id) & FULL != 0
                    && emitter.typed.types.has_regions(locals[id.index()].ty);
                self.drop_local(emitter, locals, id, source)?;
                self.rewritten.push(*statement);
                self.set(id, FULL, source)?;
            }
            Instruction::Store(place @ Place::Static(_), value) => {
                let ty = values[value.index()].ty;
                if emitter.storage_needs_drop(ty) {
                    emitter.destroy(&mut self.rewritten, place, ty, None, source)?;
                }
                self.rewritten.push(*statement);
            }
            Instruction::Store(place @ Place::Projection(id), _) => {
                let ty = projections[id.index()].ty;
                if emitter.storage_needs_drop(ty) {
                    let effects = self.parts.effects(id);
                    if effects.len() == 1 {
                        let slot = self.whole + effects[0].1;
                        let state = self.current[slot];
                        if state & FULL != 0 {
                            let flag =
                                (state == MAYBE).then(|| self.drop_flag(slot)).transpose()?;
                            emitter.destroy(&mut self.rewritten, place, ty, flag, source)?;
                        }
                    } else if effects.is_empty() {
                        emitter.destroy(&mut self.rewritten, place, ty, None, source)?;
                    } else {
                        self.parts.replace(
                            emitter,
                            &self.current[self.whole..],
                            &self.flag[self.whole..],
                            id,
                            ty,
                            source,
                            &mut self.rewritten,
                            &mut self.work,
                        )?;
                    }
                }
                self.rewritten.push(*statement);
                self.set_projection(id, FULL, source)?;
            }
            Instruction::Live(id) => {
                self.rewritten.push(*statement);
                self.set(
                    id,
                    if matches!(locals[id.index()].role, LocalRole::Parameter(_)) {
                        FULL
                    } else {
                        EMPTY
                    },
                    source,
                )?;
            }
            Instruction::TransferTemporary(id) => {
                self.rewritten.push(*statement);
                self.set(id, EMPTY, source)?;
            }
            Instruction::Eval(id) => {
                self.rewritten.push(*statement);
                if let Rvalue::Read(Place::Local(local), ReadKind::Move) = values[id.index()].kind {
                    self.set(local, EMPTY, source)?;
                } else if let Rvalue::Read(Place::Projection(projection), ReadKind::Move) =
                    values[id.index()].kind
                {
                    self.set_projection(projection, EMPTY, source)?;
                }
            }
            _ => self.rewritten.push(*statement),
        }
        Ok(())
    }

    fn state(&self, id: LocalId) -> u8 {
        self.slot[id.index()].map_or(EMPTY, |index| self.current[index.get() as usize - 1])
    }

    fn set(
        &mut self,
        id: LocalId,
        value: u8,
        source: NodeId,
    ) -> std::result::Result<(), &'static str> {
        if let Some(slot) = self.slot[id.index()] {
            self.flag_writes += set_slot(
                (&mut self.current, &mut self.written),
                &self.flag,
                &mut self.rewritten,
                slot.get() as usize - 1,
                value,
                source,
            );
            let slots = self.parts.slots(id);
            self.work = self.work.checked_sub(slots.len()).ok_or(BUDGET)?;
            for slot in slots {
                self.flag_writes += set_slot(
                    (&mut self.current, &mut self.written),
                    &self.flag,
                    &mut self.rewritten,
                    self.whole + slot,
                    value,
                    source,
                );
            }
        }
        Ok(())
    }

    fn set_projection(
        &mut self,
        id: ProjectionId,
        value: u8,
        source: NodeId,
    ) -> std::result::Result<(), &'static str> {
        for &(_, slot) in self.parts.effects(id) {
            self.work = self.work.checked_sub(1).ok_or(BUDGET)?;
            self.flag_writes += set_slot(
                (&mut self.current, &mut self.written),
                &self.flag,
                &mut self.rewritten,
                self.whole + slot,
                value,
                source,
            );
        }
        Ok(())
    }

    fn end_local(&mut self, id: LocalId, source: NodeId) -> std::result::Result<(), &'static str> {
        let start = self.rewritten.len();
        self.set(id, EMPTY, source)?;
        let end = self.rewritten.len();
        // Scope exit retains the cleanup, deinitialization, and storage-end
        // resets in the canonical order. Apply the state change once.
        let repeats = 2 * (end - start);
        self.work = self.work.checked_sub(repeats).ok_or(BUDGET)?;
        self.flag_writes += repeats;
        self.rewritten.extend_from_within(start..end);
        self.rewritten.extend_from_within(start..end);
        Ok(())
    }

    fn drop_flag(&self, slot: usize) -> std::result::Result<NonZeroU32, &'static str> {
        self.flag[slot].ok_or("missing conditional drop flag")
    }

    fn drop_local(
        &mut self,
        emitter: &mut Emitter<'_>,
        locals: &[Local],
        id: LocalId,
        source: NodeId,
    ) -> std::result::Result<(), &'static str> {
        let state = self.state(id);
        if self.parts.contains(id) {
            let ty = locals[id.index()].ty;
            let before = self.rewritten.len();
            self.parts.select(
                emitter,
                &self.current[self.whole..],
                &self.flag[self.whole..],
                id,
                ty,
                source,
                &mut self.rewritten,
                &mut self.work,
            )?;
            if self.rewritten.len() == before
                && state & FULL != 0
                && emitter.typed.types.has_regions(ty)
            {
                self.rewritten.push(Statement {
                    source,
                    kind: Instruction::RequireDestruction(id),
                });
            }
        } else if state & FULL != 0 {
            if !emitter.storage_needs_drop(locals[id.index()].ty) {
                self.rewritten.push(Statement {
                    source,
                    kind: Instruction::RequireDestruction(id),
                });
                return Ok(());
            }
            let flag = if state == MAYBE {
                let slot = self.slot[id.index()].ok_or("missing conditional drop slot")?;
                Some(self.drop_flag(slot.get() as usize - 1)?)
            } else {
                None
            };
            emitter.destroy(
                &mut self.rewritten,
                Place::Local(id),
                locals[id.index()].ty,
                flag,
                source,
            )?;
        }
        Ok(())
    }

    fn flush_ends(&mut self, ends: &mut Option<(LocalId, LocalId)>, source: NodeId) {
        if let Some((first, last)) = ends.take() {
            self.rewritten.push(Statement {
                source,
                kind: if first == last {
                    Instruction::Dead(first)
                } else {
                    Instruction::EndStorage { first, last }
                },
            });
        }
    }
}

pub(super) struct Emitter<'a> {
    pub(super) typed: &'a TypedCrate,
    pub(super) layouts: &'a Layouts,
    pub(super) recipes: &'a mut Recipes,
    runtime: bool,
    copies: &'a crate::fasthash::HashSet<TypeId>,
    pub(super) selected: &'a mut Selected,
}

impl Emitter<'_> {
    fn storage_needs_drop(&self, ty: TypeId) -> bool {
        self.runtime && self.typed.types.storage_needs_drop(ty) && !self.copies.contains(&ty)
    }

    fn destroy(
        &mut self,
        statements: &mut Vec<Statement>,
        place: Place,
        ty: TypeId,
        flag: Option<NonZeroU32>,
        source: NodeId,
    ) -> std::result::Result<(), &'static str> {
        if self.copies.contains(&ty) {
            return Ok(());
        }
        let recipe = self.recipes.select(self.typed, self.layouts, ty)?;
        let index = table_index(self.selected.operations.len())?;
        self.selected.operations.push(DropOp {
            place,
            ty,
            recipe,
            flag,
        });
        statements.push(Statement {
            source,
            kind: Instruction::Destroy(index),
        });
        Ok(())
    }
}

fn projected_change(instruction: &Instruction, values: &[Value]) -> Option<(ProjectionId, u8)> {
    match *instruction {
        Instruction::Store(Place::Projection(id), _) => Some((id, FULL)),
        Instruction::Eval(id) => match values[id.index()].kind {
            Rvalue::Read(Place::Projection(projection), ReadKind::Move) => {
                Some((projection, EMPTY))
            }
            _ => None,
        },
        _ => None,
    }
}

fn touch(block: &mut u32, key: u32) {
    if *block == 0 {
        *block = key;
    } else if *block != key {
        *block = u32::MAX;
    }
}

fn require(
    index: usize,
    state: &[u8],
    flags: &mut [Option<NonZeroU32>],
    planned: &mut [bool],
    count: &mut u32,
) {
    planned[index] |= state[index] & FULL != 0;
    if state[index] == MAYBE && flags[index].is_none() {
        *count += 1;
        flags[index] = NonZeroU32::new(*count);
    }
}

fn set_slot(
    (state, written): (&mut [u8], &mut Vec<usize>),
    flags: &[Option<NonZeroU32>],
    statements: &mut Vec<Statement>,
    index: usize,
    value: u8,
    source: NodeId,
) -> usize {
    state[index] = value;
    written.push(index);
    if let Some(flag) = flags[index] {
        statements.push(Statement {
            source,
            kind: Instruction::DropFlag(flag.get() - 1, value == FULL),
        });
        1
    } else {
        0
    }
}

fn storage_range(instruction: &Instruction) -> Option<(LocalId, LocalId)> {
    match *instruction {
        Instruction::Dead(id) => Some((id, id)),
        Instruction::EndStorage { first, last } => Some((first, last)),
        _ => None,
    }
}

fn storage<'a>(
    model: &'a Model,
    body: &Body,
    first: LocalId,
    last: LocalId,
) -> impl Iterator<Item = LocalId> + 'a {
    storage_chain(model.locals(body), first, last)
}

fn variant_test_path(paths: &Paths, place: Place) -> Option<(LocalId, u32)> {
    match place {
        Place::Local(local) => Some((local, paths.root_path(Root::Local(local))?)),
        Place::Projection(id) => Some((paths.projected_local(id)?, paths.projected_path(id)?)),
        Place::Static(_) | Place::Temporary(_) => None,
    }
}

fn projected_through_cell(
    typed: &TypedCrate,
    model: &Model,
    body: &Body,
    mut place: Place,
    (unsafe_cell, unsafe_pinned): (Option<DefId>, Option<DefId>),
) -> bool {
    if unsafe_cell.is_none() && unsafe_pinned.is_none() {
        return false;
    }
    while let Place::Projection(id) = place {
        let base = model.projection(body, id).base;
        let ty = match base {
            Place::Local(local) => model.locals(body)[local.index()].ty,
            Place::Projection(parent) => model.projection(body, parent).ty,
            Place::Static(_) | Place::Temporary(_) => return true,
        };
        let resolved = typed.types.revealed(ty).unwrap_or(ty);
        if let Shape::Aggregate(def, ..) = typed.types.get(resolved)
            && (Some(def) == unsafe_cell || Some(def) == unsafe_pinned)
        {
            return true;
        }
        place = base;
    }
    false
}

pub(in crate::names::types::ir) fn storage_chain(
    locals: &[Local],
    first: LocalId,
    last: LocalId,
) -> impl Iterator<Item = LocalId> + '_ {
    std::iter::successors(Some(last), move |id| {
        if *id == first {
            None
        } else {
            locals[id.index()].storage_parent
        }
    })
}
