use super::{
    AwaitPoint, BUDGET, Body, EMPTY, FULL, Graph, LocalId, MAYBE, Model, NonZeroU32, Paths,
    Planner, Range, Result, STORAGE, Step, TypeId, TypedCrate, WORK,
};
use crate::names::types::ir::table_index;
use crate::names::types::layout::LayoutWork;

#[derive(Clone, Copy)]
struct FrameFlag {
    local: LocalId,
    part: Option<u32>,
}

pub(in crate::names::types::ir) struct FrameCleanup {
    pub(in crate::names::types::ir) actions: Box<[FrameAction]>,
    pub(in crate::names::types::ir) steps: Box<[Step<TypeId>]>,
    flags: Box<[FrameFlag]>,
    flag_count: u32,
}

pub(in crate::names::types::ir) struct FrameAction {
    pub(in crate::names::types::ir) state: u32,
    pub(in crate::names::types::ir) field: u32,
    pub(in crate::names::types::ir) steps: Range<u32>,
}

impl FrameCleanup {
    pub(in crate::names::types::ir) fn flag_count(&self) -> u32 {
        self.flag_count
    }
}

impl Planner {
    pub(in crate::names::types::ir) fn frame_parts(
        &mut self,
        (graph, typed): (&Graph, &TypedCrate),
        (model, body, paths): (&Model, &Body, &Paths),
        owners: &[(LocalId, u32)],
        (awaits, pending_owners): (&[AwaitPoint], &[Option<LocalId>]),
        fresh: usize,
        layout: &mut Option<Box<LayoutWork>>,
    ) -> Result<FrameCleanup> {
        let error = |message| graph.type_diagnostic(body.source, message);
        self.work = WORK;
        self.parts.prune_empty = graph.has_source_sysroot();
        if graph.has_source_sysroot() {
            let variants = self.variant_edges.get_or_insert_with(Box::default);
            variants.exposed.clear();
            variants.edges.clear();
        }
        self.find_partial_and_temporary_uses(typed, model, body, paths)
            .map_err(error)?;
        let locals = model.locals(body);
        let split = |local| self.parts.split_root(paths, local);
        if owners.iter().any(|&(local, _)| split(local)) {
            let layout = layout.get_or_insert_with(Box::default);
            let roots = owners
                .iter()
                .filter(|&&(local, _)| split(local))
                .map(|&(local, _)| locals[local.index()].ty);
            layout.prepare_destruction_roots(typed, graph, roots)?;
            for &(local, _) in owners {
                self.parts
                    .add(
                        typed,
                        &layout.layouts,
                        paths,
                        local,
                        locals[local.index()].ty,
                        &mut self.work,
                    )
                    .map_err(error)?;
            }
        }
        for &id in &self.projected {
            if let Some(local) = paths.projected_local(id) {
                self.parts.project(local, id, paths);
            }
        }
        self.whole = owners.len();
        let slots = self.whole + self.parts.count;
        self.current.clear();
        self.current.resize(slots, EMPTY);
        self.flag.clear();
        self.flag.resize(slots, None);
        self.find_cross_block_slots(graph, typed, model, body, paths)
            .map_err(error)?;
        self.cross_block.clear();
        self.cross_block.extend(0..slots);
        self.solve(model, body).map_err(error)?;
        let mut actions = Vec::new();
        let mut flags = Vec::new();
        let mut steps = Vec::new();
        for &(local, field) in &owners[..fresh] {
            let first = u32::try_from(steps.len())?;
            steps.push(Step::Field(0, Some(locals[local.index()].ty), None));
            actions.push(FrameAction {
                state: 0,
                field,
                steps: first..first + 1,
            });
        }
        let blocks = model.blocks(body);
        for (index, point) in awaits.iter().enumerate() {
            self.enter(point.pending).map_err(error)?;
            for statement in model.statements(&blocks[point.pending.index()]) {
                self.update(model, body, &statement.kind).map_err(error)?;
            }
            let mut owner = pending_owners[point.child.index()];
            while let Some(local) = owner {
                self.work = self.work.checked_sub(1).ok_or_else(|| error(BUDGET))?;
                if let Some(slot) = self.slot[local.index()] {
                    let slot = slot.get() as usize - 1;
                    let first = u32::try_from(steps.len())?;
                    if self.parts.contains(local) {
                        let parts = self.parts.slots(local);
                        let start = self.whole + parts.start;
                        for (part, cell) in (start..self.whole + parts.end).enumerate() {
                            self.frame_flag(cell, local, Some(u32::try_from(part)?), &mut flags)?;
                        }
                        self.parts
                            .frame_steps(
                                local,
                                &self.current[self.whole..],
                                &self.flag[self.whole..],
                                &mut steps,
                                &mut self.work,
                            )
                            .map_err(error)?;
                    } else if self.current[slot] & FULL != 0 {
                        let flag = self.frame_flag(slot, local, None, &mut flags)?;
                        steps.push(Step::Field(0, Some(locals[local.index()].ty), flag));
                    }
                    let end = u32::try_from(steps.len())?;
                    if first != end {
                        actions.push(FrameAction {
                            state: u32::try_from(index)? + 3,
                            field: owners[slot].1,
                            steps: first..end,
                        });
                    }
                }
                owner = locals[local.index()]
                    .storage_parent
                    .and_then(|parent| pending_owners[parent.index()]);
            }
        }
        let bytes = actions.len() * size_of::<FrameAction>()
            + steps.len() * size_of::<Step<TypeId>>()
            + flags.len() * size_of::<FrameFlag>();
        if bytes > STORAGE {
            return Err(error(BUDGET));
        }
        Ok(FrameCleanup {
            actions: actions.into_boxed_slice(),
            steps: steps.into_boxed_slice(),
            flag_count: u32::try_from(flags.len())?,
            flags: flags.into_boxed_slice(),
        })
    }

    fn frame_flag(
        &mut self,
        slot: usize,
        local: LocalId,
        part: Option<u32>,
        flags: &mut Vec<FrameFlag>,
    ) -> Result<Option<NonZeroU32>> {
        if self.current[slot] != MAYBE {
            return Ok(None);
        }
        if self.flag[slot].is_none() {
            flags.push(FrameFlag { local, part });
            self.flag[slot] = NonZeroU32::new(u32::try_from(flags.len())?);
        }
        Ok(self.flag[slot])
    }

    pub(super) fn restore_frame_flags(
        &mut self,
        model: &Model,
        body: &Body,
    ) -> std::result::Result<u32, &'static str> {
        let Some(cleanup) = model
            .generator_frames
            .as_ref()
            .and_then(|frames| frames.get(&body.def))
            .and_then(|frame| frame.cleanup.as_deref())
        else {
            return Ok(0);
        };
        for (index, &FrameFlag { local, part }) in cleanup.flags.iter().enumerate() {
            let slot = if let Some(part) = part {
                let slots = self.parts.slots(local);
                let slot = slots.start + part as usize;
                if slot >= slots.end {
                    return Err("future cleanup flag has no corresponding move path");
                }
                self.whole + slot
            } else {
                self.slot[local.index()]
                    .ok_or("future cleanup flag has no corresponding local")?
                    .get() as usize
                    - 1
            };
            self.flag[slot] = NonZeroU32::new(table_index(index + 1)?);
        }
        Ok(cleanup.flag_count())
    }
}
