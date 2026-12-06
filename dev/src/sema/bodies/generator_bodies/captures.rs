//! Owned generator fields use the same precise capture paths as closures.
use super::{Checker, Error, NodeId, Payload, Solved};
use crate::{
    resolve::unit::NodeKey,
    sema::{
        bodies::closures::{Scheduler, uses},
        closures::{
            AccessKind, AdjustedAccess, Environment,
            captures::{Mode, PathId},
        },
        header_attributes::reserve_source_contracts,
    },
    support::{hash::HashMap, retained::new_map},
    types::TypeId,
};

impl Checker<'_> {
    pub(in crate::sema::bodies) fn collect_generator_captures(&mut self) -> Result<(), Error> {
        self.finish_field_calls()?;
        let node = self.state.body.node;
        let mut scheduler = self
            .state
            .closures
            .take()
            .ok_or_else(|| self.error(node, "missing generator capture scheduler"))?;
        let result = self.select_generator_captures(node, &mut scheduler);
        self.state.closures = Some(scheduler);
        result
    }

    fn select_generator_captures(
        &mut self,
        node: NodeId,
        scheduler: &mut Scheduler,
    ) -> Result<(), Error> {
        let index = scheduler
            .active
            .ok_or_else(|| self.error(node, "missing generator capture owner"))?;
        let (owners, descendants) = scheduler.entries.split_at_mut(index + 1);
        let children = uses::children(descendants, index + 1, &self.state.closure_children)
            .map_err(|e| self.error(node, e))?;
        let Payload::Generator(block) = &mut owners[index].payload else {
            return Err(self.error(node, "capture selection requires an authored generator"));
        };
        let bindings = block
            .captures
            .iter()
            .map(|input| {
                let binding = input.binding;
                let term = self.state.locals[binding.0 as usize]
                    .ok_or_else(|| self.error(node, "missing generator capture type"))?;
                Ok((binding, term))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let root = block
            .coroutine
            .as_ref()
            .map_or(node, |body| body.source_body);
        block.pending_captures = Some(Box::new(
            self.capture_uses(node, root, &bindings, children)?,
        ));
        Ok(())
    }

    pub(super) fn seal_generator_captures(
        &mut self,
        node: NodeId,
        solved: &Solved,
    ) -> Result<Option<Box<Environment>>, Error> {
        let Some(block) = self.current_generator_mut() else {
            return Err(self.error(node, "missing generator capture owner"));
        };
        let Some(captures) = block.pending_captures.take() else {
            return Ok(None);
        };
        let binding_mutability: HashMap<_, _> = block
            .captures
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
                    .ok_or_else(|| self.error(node, "missing solved generator capture path"))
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
                    return Err(self.error(node, "generator capture requires closed owned storage"));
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
        Ok(Some(Box::new(Environment {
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
        })))
    }
}
