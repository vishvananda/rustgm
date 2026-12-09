//! Nested body states are parked in one flat scheduler with body-specific payloads.
mod completion;
mod incoming_fields;
pub(super) mod output;
mod ported_captures;
use super::{
    Checker, Dependency, Error, NodeId, State, Work, block_bodies, closures, generator_bodies,
    inline,
};
use crate::support::hash::HashMap;
use crate::{
    sema::traits::selection::Source,
    types::{
        closure::ClosureId,
        infer::{Solved, arguments::Argument, refinement::Refinement},
    },
};

enum Direction {
    Inward,
    Outward,
}
pub(super) struct InputRefresh {
    pub source: NodeId,
    pub pairs: Vec<(Argument, Argument)>,
    direction: Direction,
    prepared: bool,
}
impl InputRefresh {
    pub fn incoming(source: NodeId, pairs: Vec<(Argument, Argument)>) -> Self {
        Self {
            source,
            pairs,
            direction: Direction::Inward,
            prepared: false,
        }
    }
    pub fn outgoing(source: NodeId, pairs: Vec<(Argument, Argument)>) -> Self {
        Self {
            source,
            pairs,
            direction: Direction::Outward,
            prepared: true,
        }
    }
}

pub(super) enum Payload {
    Closure(closures::Metadata),
    Inline(inline::Metadata),
    Async(block_bodies::Metadata),
    Generator(Box<generator_bodies::Metadata>),
}

#[derive(Clone, Copy)]
enum Kind {
    Closure,
    Inline,
    Async,
    Generator,
}

impl Payload {
    fn lifetimes_mut(&mut self) -> &mut closures::universes::Interface {
        match self {
            Self::Closure(value) => &mut value.lifetimes,
            Self::Inline(value) => &mut value.lifetimes,
            Self::Async(value) => &mut value.lifetimes,
            Self::Generator(value) => &mut value.lifetimes,
        }
    }
    fn lifetimes(&self) -> &closures::universes::Interface {
        match self {
            Self::Closure(value) => &value.lifetimes,
            Self::Inline(value) => &value.lifetimes,
            Self::Async(value) => &value.lifetimes,
            Self::Generator(value) => &value.lifetimes,
        }
    }
    const fn kind(&self) -> Kind {
        match self {
            Self::Closure(_) => Kind::Closure,
            Self::Inline(_) => Kind::Inline,
            Self::Async(_) => Kind::Async,
            Self::Generator(_) => Kind::Generator,
        }
    }
    pub fn closure(&self) -> Result<&closures::Metadata, &'static str> {
        match self {
            Self::Closure(value) => Ok(value),
            _ => Err("nested body requested as a closure"),
        }
    }
    pub fn closure_mut(&mut self) -> Result<&mut closures::Metadata, &'static str> {
        match self {
            Self::Closure(value) => Ok(value),
            _ => Err("nested body requested as a closure"),
        }
    }
    pub fn inline(&self) -> Result<&inline::Metadata, &'static str> {
        match self {
            Self::Inline(value) => Ok(value),
            _ => Err("nested body requested as an inline constant"),
        }
    }
    pub fn inline_mut(&mut self) -> Result<&mut inline::Metadata, &'static str> {
        match self {
            Self::Inline(value) => Ok(value),
            _ => Err("nested body requested as an inline constant"),
        }
    }
}

/// A demanded child can return to the enclosing expression or finalization.
pub(super) enum ResumeParent {
    Work,
    Finalization(Option<HashMap<usize, Source>>),
}

/// Parked states never own their scheduler, so source nesting cannot create a
/// recursive ownership tree. The active state owns this one shared frontier.
pub(super) struct Scheduler<P> {
    pub entries: Vec<Entry<P>>,
    pub stack: Vec<(Option<usize>, Box<State>)>,
    pub active: Option<usize>,
    // A collected authored child's inference ports refer to its exact parked
    // parent. A call in another nested body cannot supply its incoming types.
    pub(super) lending_children: HashMap<ClosureId, (Option<usize>, usize)>,
    // A resumable already finished before the parent collects its capture
    // plan, so it does not enter the pending closure completion frontier.
    pub(super) resumable_children: HashMap<usize, Vec<usize>>,
    // Completed children publish once through the enclosing body's pattern batch.
    pub(super) patterns: Option<Box<super::pattern_constants::Pending>>,
}

/// Only the isolated interface is exchanged with the parent inference context.
/// Body-specific control, lifetimes and publication remain in the payload owner.
pub(super) struct Entry<P> {
    pub source: NodeId,
    pub inputs: Refinement,
    pub state: Option<Box<State>>,
    pub payload: P,
}

impl<P> Default for Scheduler<P> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            stack: Vec::new(),
            active: None,
            lending_children: HashMap::default(),
            resumable_children: HashMap::default(),
            patterns: None,
        }
    }
}

impl Checker<'_> {
    pub(super) fn park_nested(&mut self, child: State, entry: Entry<Payload>) -> Result<(), Error> {
        let mut scheduler = self.state.closures.take().unwrap_or_default();
        if scheduler.entries.len() >= 1_000_000 {
            return Err(self.error(entry.source, "nested body work limit exceeded"));
        }
        // A nested body shares its parent's inference graph and region identities.
        self.facts
            .body_regions
            .nest(child.body, self.state.body)
            .map_err(|e| self.error(entry.source, e))?;
        let index = scheduler.entries.len();
        if matches!(entry.payload, Payload::Async(_) | Payload::Generator(_)) {
            if let Some(parent) = scheduler.active {
                scheduler
                    .resumable_children
                    .entry(parent)
                    .or_default()
                    .push(index);
            }
        } else {
            self.state.closure_children.push(index);
        }
        scheduler.entries.push(entry);
        self.state.retain_sparse();
        let parent = std::mem::replace(&mut self.state, child);
        scheduler.stack.push((scheduler.active, Box::new(parent)));
        scheduler.active = Some(index);
        self.state.closures = Some(scheduler);
        self.prepare_file(self.state.body.file);
        Ok(())
    }

    pub(super) fn finish_nested(
        &mut self,
        evidence: Option<HashMap<usize, Source>>,
    ) -> Result<Option<Dependency>, Error> {
        while let Some(&index) = self.state.closure_children.get(self.state.closure_cursor) {
            self.state.closure_cursor += 1;
            let entry = self
                .state
                .closures
                .as_ref()
                .and_then(|scheduler| scheduler.entries.get(index))
                .ok_or_else(|| {
                    self.error(self.state.body.node, "missing nested completion entry")
                })?;
            match entry.payload.kind() {
                Kind::Closure => {
                    let closure = entry
                        .payload
                        .closure()
                        .map_err(|e| self.error(entry.source, e))?;
                    if entry.state.is_none()
                        && self.facts.closures.identity(closure.identity()).is_some()
                    {
                        continue;
                    }
                    self.finish_closure_child(index, ResumeParent::Finalization(evidence))?;
                    return Ok(None);
                }
                Kind::Inline => return self.finish_inline_child(index, evidence),
                Kind::Async | Kind::Generator => {
                    return Err(
                        self.error(self.state.body.node, "resumable block was already typed")
                    );
                }
            }
        }
        match evidence {
            Some(evidence) => self.finish_inference(evidence),
            None => self.finish(self.state.body.node),
        }
    }

    fn active_nested_kind(&self) -> Option<Kind> {
        let scheduler = self.state.closures.as_ref()?;
        scheduler
            .active
            .and_then(|index| scheduler.entries.get(index))
            .map(|entry| entry.payload.kind())
    }

    pub(super) fn publish_nested_progress(&mut self) -> Result<(), Error> {
        let kind = self.active_nested_kind();
        let Some(mut scheduler) = self.state.closures.take() else {
            return Ok(());
        };
        if let Some(index) = scheduler.active {
            let parent = scheduler
                .stack
                .last()
                .map(|(_, parent)| parent.body)
                .ok_or_else(|| {
                    self.error(self.state.body.node, "missing output interface parent")
                })?;
            let payload = &mut scheduler.entries[index].payload;
            let (signature, captured) = payload.closure().map_or((None, Vec::new()), |closure| {
                (Some(closure.signature()), closure.captured_types())
            });
            self.prepare_nested_output(payload.lifetimes_mut(), parent, signature, &captured)?;
        }
        let result = match kind {
            Some(Kind::Closure) => self.export_closure_inputs(&mut scheduler),
            Some(Kind::Inline) => self.export_inline_inputs(&mut scheduler),
            Some(Kind::Async | Kind::Generator) | None => Ok(()),
        };
        self.state.closures = Some(scheduler);
        result
    }

    pub(super) fn publish_nested_body(&mut self, solved: &Solved) -> Result<(), Error> {
        match self.active_nested_kind() {
            Some(Kind::Closure) => self.publish_closure_body(solved),
            Some(Kind::Inline) => self.publish_inline_body(solved),
            Some(Kind::Async) => self.infer_async_block_output(solved),
            Some(Kind::Generator) => self.check_generator_output(solved),
            None => Ok(()),
        }?;
        self.publish_active_output()
    }
}
