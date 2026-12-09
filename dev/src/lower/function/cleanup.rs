//! Execute proved cleanup events in body order, splitting only real cleanup edges.
use super::super::cleanup::unwind::Unwind;
use super::{Lower, ir};
use crate::support::hash::HashMap;
use crate::{
    body::storage::Location,
    borrow::destruction::{Effect, Plan, timeline::Index},
    lowir::{
        builder::Builder,
        program::{BlockId, Terminator},
        vocabulary::Type,
    },
};

pub(super) struct Pending<'a> {
    pub plan: &'a Plan,
    pub timeline: Index,
    pub state: super::super::cleanup::State,
    edges: HashMap<(ir::BlockId, ir::BlockId), BlockId>,
    lanes: Vec<(BlockId, ir::BlockId, std::ops::Range<usize>)>,
}
impl<'a> Pending<'a> {
    pub fn new(body: &ir::Body, plan: &'a Plan) -> Result<Self, &'static str> {
        Ok(Self {
            plan,
            timeline: Index::new(body, &plan.events)?,
            state: super::super::cleanup::State::default(),
            edges: HashMap::default(),
            lanes: Vec::new(),
        })
    }
    pub fn allocate(
        &mut self,
        builder: &mut Builder,
        body: &ir::Body,
        seen: &[bool],
    ) -> Result<(), &'static str> {
        self.state.allocate(builder, self.plan)?;
        let mut edges: Vec<_> = self
            .timeline
            .edges
            .iter()
            .map(|(&key, range)| (key, range.clone()))
            .collect();
        edges.sort_unstable_by_key(|&((a, b), _)| (a.0, b.0));
        for ((source, target), range) in edges {
            if !seen[source.0 as usize]
                || !real_edge(body.blocks[source.0 as usize].terminator, target)
            {
                continue;
            }
            if !self.plan.events[range.clone()]
                .iter()
                .any(|event| match event.effect {
                    Effect::Cleanup(id) => self.plan.cleanups[id as usize].node.is_some(),
                    Effect::Flags { .. } | Effect::FrameFlag { .. } => true,
                    _ => false,
                })
            {
                continue;
            }
            let block = builder.block()?;
            self.edges.insert((source, target), block);
            self.lanes.push((block, target, range));
        }
        Ok(())
    }
}
fn real_edge(terminator: ir::Terminator, target: ir::BlockId) -> bool {
    match terminator {
        ir::Terminator::Jump(next) | ir::Terminator::FalseEdge { real: next, .. } => next == target,
        ir::Terminator::Branch { yes, no, .. } => yes == target || no == target,
        ir::Terminator::Unwind { normal, cleanup }
        | ir::Terminator::UnwindCleanup {
            normal, cleanup, ..
        } => normal == target || cleanup == target,
        _ => false,
    }
}
impl Lower<'_, '_, '_> {
    pub(super) fn target(
        &self,
        source: usize,
        target: ir::BlockId,
    ) -> Result<BlockId, &'static str> {
        let source =
            ir::BlockId(u32::try_from(source).map_err(|_| "invalid cleanup branch source")?);
        Ok(self
            .cleanup
            .as_ref()
            .and_then(|p| p.edges.get(&(source, target)))
            .copied()
            .unwrap_or(self.blocks[target.0 as usize]))
    }
    pub(super) fn cleanup_events(
        &mut self,
        range: std::ops::Range<usize>,
        start_unwind: Option<u32>,
        unwind: &mut Option<Unwind>,
    ) -> Result<bool, &'static str> {
        let plan = self
            .cleanup
            .as_ref()
            .ok_or("missing cleanup schedule")?
            .plan;
        for event in &plan.events[range] {
            if let Location::At { block, before } = event.location {
                let block = &self.body.blocks[block.0 as usize];
                self.source = if before < block.end {
                    self.body.statements[before as usize].source
                } else {
                    block.source
                };
            }
            match event.effect {
                Effect::Statement => {
                    let Location::At { before, .. } = event.location else {
                        return Err("statement on cleanup edge");
                    };
                    if self
                        .statement(self.body.statements[before as usize].action, event.location)?
                    {
                        return Ok(true);
                    }
                }
                Effect::Cleanup(index) => {
                    let cleanup = &plan.cleanups[index as usize];
                    if let Some(node) = cleanup.node {
                        let protected = self.cleanup_unwinds(event.location, start_unwind);
                        if protected && unwind.is_none() {
                            let propagate = self.may_propagate_unwind();
                            *unwind = Some(Unwind::new(&mut self.builder, propagate)?);
                        }
                        let next = self.open_frame_cleanup_guard(event.location)?;
                        let ty = self.place_type(cleanup.candidate.place)?;
                        let address = self
                            .place(cleanup.candidate.place)?
                            .ok_or("destructor place lacks stable storage")?;
                        let state =
                            &mut self.cleanup.as_mut().ok_or("missing cleanup state")?.state;
                        super::super::cleanup::cleanup(
                            self.context,
                            &mut self.builder,
                            state,
                            plan,
                            (node, ty, address),
                            if protected { unwind.as_mut() } else { None },
                        )?;
                        if let Some(next) = next {
                            self.builder.terminate(Terminator::Jump(next))?;
                            self.builder.enter(next)?;
                        }
                    }
                }
                Effect::FrameFlag {
                    projection,
                    flag,
                    restore,
                } => {
                    let address = self
                        .place(ir::Place::Projection(projection))?
                        .ok_or("future flag has no actual frame storage")?;
                    self.cleanup
                        .as_ref()
                        .ok_or("missing cleanup flags")?
                        .state
                        .transfer_flag(&mut self.builder, flag, address.operand, restore)?;
                }
                Effect::Flags { range, initialized } => self
                    .cleanup
                    .as_mut()
                    .ok_or("missing cleanup flags")?
                    .state
                    .write(&mut self.builder, range, initialized)?,
                _ => {}
            }
        }
        Ok(false)
    }
    /// A proved future disposal owns a sequence of frame fields. A first panic
    /// starts unwinding only after the remaining fields have been destroyed.
    fn cleanup_unwinds(&self, location: Location, first: Option<u32>) -> bool {
        let (Location::At { before, .. }, Some(first)) = (location, first) else {
            return false;
        };
        before == first
            || (before > first
                && matches!(self.body.owner,
            ir::Owner::FutureEntry { key, .. } if key.operation == crate::types::future::Operation::Drop))
    }

    fn open_frame_cleanup_guard(
        &mut self,
        location: Location,
    ) -> Result<Option<BlockId>, &'static str> {
        let Location::At { before, .. } = location else {
            return Ok(None);
        };
        let Some(ir::Action::FutureDropIf { flag, .. }) = self
            .body
            .statements
            .get(before as usize)
            .map(|stmt| stmt.action)
        else {
            return Ok(None);
        };
        let address = self
            .place(ir::Place::Projection(flag))?
            .ok_or("missing occupied-frame flag")?;
        let flag = self.builder.load(Type::U8, address.operand)?;
        let drop = self.builder.block()?;
        let next = self.builder.block()?;
        self.builder.terminate(Terminator::Branch {
            condition: flag.operand,
            yes: drop,
            no: next,
        })?;
        self.builder.enter(drop)?;
        Ok(Some(next))
    }
    pub(super) fn cleanup_edges(&mut self) -> Result<(), &'static str> {
        let count = self.cleanup.as_ref().map_or(0, |p| p.lanes.len());
        for index in 0..count {
            let (block, target, range) =
                self.cleanup.as_ref().ok_or("missing cleanup edges")?.lanes[index].clone();
            self.builder.enter(block)?;
            let second_panic = if matches!(
                self.body.blocks[target.0 as usize].terminator,
                ir::Terminator::Resume
            ) {
                let landing = self.builder.block()?;
                self.builder.begin_exception_region(landing, false)?;
                Some(landing)
            } else {
                None
            };
            if !self.cleanup_events(range, None, &mut None)? {
                if second_panic.is_some() {
                    self.builder.end_exception_region()?;
                }
                self.builder
                    .terminate(Terminator::Jump(self.blocks[target.0 as usize]))?;
            }
            if let Some(landing) = second_panic {
                self.abort_cleanup_panic(landing)?;
            }
        }
        Ok(())
    }
}
