//! Owned resumable bodies use the same precise capture paths as closures.
use super::{Checker, Error, NodeId, closures::Scheduler, nested::Payload};
use crate::{
    resolve::unit::NodeKey,
    sema::{
        bodies::closures::uses::{self, Captures},
        closures::{
            AccessKind, AdjustedAccess, Environment,
            captures::{Mode, PathId},
        },
        header_attributes::reserve_source_contracts,
        nested_outputs::BlockInput,
    },
    support::{hash::HashMap, retained::new_map},
    types::{Kind, TypeId, infer::Solved},
};

#[derive(Default)]
pub(super) struct CaptureState {
    inputs: Box<[BlockInput]>,
    pending: Option<Box<Captures>>,
    environment: Option<Box<Environment>>,
}

impl CaptureState {
    pub(super) fn new(inputs: Box<[BlockInput]>) -> Self {
        Self {
            inputs,
            ..Self::default()
        }
    }

    pub(super) fn finish(&mut self) -> (Box<[BlockInput]>, Option<Box<Environment>>) {
        let environment = self.environment.take();
        let inputs = if environment.is_some() {
            Box::default()
        } else {
            std::mem::take(&mut self.inputs)
        };
        (inputs, environment)
    }
}

impl Payload {
    fn resumable_captures(&mut self, node: NodeId) -> Option<(&mut CaptureState, NodeId)> {
        match self {
            Self::Generator(body) => {
                let root = body.capture_root(node);
                Some((&mut body.captures, root))
            }
            Self::Async(body) => Some((&mut body.captures, node)),
            _ => None,
        }
    }
}

impl Checker<'_> {
    pub(super) fn collect_resumable_captures(&mut self) -> Result<(), Error> {
        self.finish_field_calls()?;
        let node = self.state.body.node;
        let mut scheduler = self
            .state
            .closures
            .take()
            .ok_or_else(|| self.error(node, "missing resumable capture scheduler"))?;
        let result = self.select_resumable_captures(node, &mut scheduler);
        self.state.closures = Some(scheduler);
        result
    }

    fn select_resumable_captures(
        &mut self,
        node: NodeId,
        scheduler: &mut Scheduler,
    ) -> Result<(), Error> {
        let index = scheduler
            .active
            .ok_or_else(|| self.error(node, "missing resumable capture owner"))?;
        let (owners, descendants) = scheduler.entries.split_at_mut(index + 1);
        let children = uses::children(descendants, index + 1, &self.state.closure_children)
            .map_err(|e| self.error(node, e))?;
        let (captures, root) = owners[index]
            .payload
            .resumable_captures(node)
            .ok_or_else(|| self.error(node, "capture selection needs the actual resumable body"))?;
        let bindings = captures
            .inputs
            .iter()
            .map(|input| {
                let binding = input.binding;
                let term = self.state.locals[binding.0 as usize]
                    .ok_or_else(|| self.error(node, "missing resumable capture type"))?;
                Ok((binding, term))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        captures.pending = Some(Box::new(
            self.capture_uses(node, root, &bindings, children)?,
        ));
        Ok(())
    }

    fn capture_state(&mut self, node: NodeId) -> Option<&mut CaptureState> {
        let scheduler = self.state.closures.as_mut()?;
        let entry = scheduler.entries.get_mut(scheduler.active?)?;
        if entry.source != node {
            return None;
        }
        entry
            .payload
            .resumable_captures(node)
            .map(|(state, _)| state)
    }

    pub(super) fn seal_resumable_captures(
        &mut self,
        node: NodeId,
        solved: &Solved,
        scalar: bool,
    ) -> Result<(), Error> {
        let Some(state) = self.capture_state(node) else {
            return Err(self.error(node, "missing resumable capture owner"));
        };
        let Some(captures) = state.pending.take() else {
            return Ok(());
        };
        let binding_mutability: HashMap<_, _> = state
            .inputs
            .iter()
            .map(|input| (input.binding, input.mutable))
            .collect();
        let path_types = captures
            .types
            .iter()
            .map(|term| {
                solved
                    .types
                    .get(term.0 as usize)
                    .copied()
                    .ok_or_else(|| self.error(node, "missing solved resumable capture path"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let field_types = captures
            .plan
            .captures()
            .iter()
            .map(|capture| {
                let ty = path_types[capture.path.index()];
                if capture.mode != Mode::Value
                    || self.facts.types.is_sized(ty) != Some(true)
                    || self.facts.types.contains_regions(ty) != Some(false)
                {
                    return Err(self.error(node, "capture requires closed owned storage"));
                }
                if scalar && !matches!(self.facts.types.kind(ty), Some(Kind::Primitive(_))) {
                    return Err(self.error(node, "async capture requires checked scalar storage"));
                }
                Ok(ty)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let bytes = size_of::<Environment>()
            .saturating_add(captures.plan.retained_bytes())
            .saturating_add(
                (path_types.len() + field_types.len()).saturating_mul(2 * size_of::<TypeId>()),
            )
            .saturating_add(new_map::<NodeKey, PathId>(captures.accesses.len()))
            .saturating_add(new_map::<(NodeKey, AccessKind), AdjustedAccess>(
                captures.adjusted_accesses.len(),
            ))
            .saturating_add(new_map::<(NodeKey, PathId), PathId>(
                captures.nested_accesses.len(),
            ))
            .saturating_add(new_map::<crate::resolve::model::DefId, bool>(
                binding_mutability.len(),
            ))
            .saturating_add(captures.mentions.len().saturating_mul(size_of::<PathId>()));
        reserve_source_contracts(
            self.facts,
            captures.work.saturating_add(captures.plan.work),
            bytes,
        )?;
        let environment = Box::new(Environment {
            plan: captures.plan,
            formation_types: path_types.clone(),
            path_types,
            formation_fields: field_types.clone(),
            field_types,
            accesses: captures.accesses,
            adjusted_accesses: captures.adjusted_accesses,
            nested_accesses: captures.nested_accesses,
            mentions: captures.mentions,
            binding_mutability,
        });
        let Some(state) = self.capture_state(node) else {
            return Err(self.error(node, "missing resumable capture owner"));
        };
        state.environment = Some(environment);
        Ok(())
    }
}
