//! Keep owned value scopes while the builder still has the selected syntax scope map.
use super::{Builder, Error, NodeId, ValueId};
use crate::body::{
    drops::values::Release,
    ir::{Action, BlockId, Body, ProofSite, Temporary, Terminator},
    scopes::{Id, Lifetime},
    storage::Location,
};

pub(super) fn finish(
    report: &crate::resolve::expansion::Report,
    facts: &crate::sema::model::Declarations,
    program: &mut crate::body::ir::Program,
    origin: Option<ProofSite>,
    query: Option<&mut crate::types::destruction::NeedsDrop>,
) -> Result<(), Error> {
    program.drops = crate::body::drops::collect(facts, program, origin, query)
        .map_err(|(source, message)| report.diagnostic(report.body_error(source, message)))?;
    Ok(())
}

/// One existing owner-index pass activates possible cleanup independently of Drop impls.
pub(super) fn origin(
    report: &crate::resolve::expansion::Report,
    facts: &crate::sema::model::Declarations,
) -> Result<Option<ProofSite>, Error> {
    if let Some(implementation) = facts.destructors.implementations().first() {
        return Ok(Some(implementation.source));
    }
    for (&owner, identities) in &facts.opaques.owners {
        let Some(&identity) = identities.last() else {
            continue;
        };
        if facts
            .types
            .authored_future_template(identity)
            .map_err(Error::unlocated)?
            .is_none()
        {
            continue;
        }
        let function = facts
            .function_indices
            .get(&owner)
            .and_then(|&index| facts.functions.get(index))
            .ok_or_else(|| Error::unlocated("future cleanup lost its actual function ordinal"))?;
        facts
            .charge_caller_inputs(1, 0)
            .map_err(|e| report.body_error(function.node, e))?;
        let body = facts
            .authored_async_body(function)
            .map_err(|e| report.body_error(function.node, e))?
            .ok_or_else(|| {
                report.body_error(
                    function.node,
                    "future cleanup lost its actual authored owner",
                )
            })?;
        if body.identity != identity {
            return Err(report.body_error(
                function.node,
                "future cleanup changed its actual primary ordinal",
            ));
        }
        return function.body.map(|body| Some(body.into())).ok_or_else(|| {
            report.body_error(function.node, "future cleanup lost its actual source body")
        });
    }
    Ok(None)
}

impl Builder<'_> {
    pub(super) fn create_owned(&mut self, node: NodeId, value: ValueId) -> Result<(), Error> {
        if !self.needs_drop(node, self.body.values[value.0 as usize].ty)? {
            return Ok(());
        }
        let block = self
            .current
            .ok_or_else(|| self.error(node, "owned value has no block"))?;
        let temporary = Temporary {
            value,
            source: node.into(),
            lifetime: self.owned_lifetime(node)?,
            block,
            before: self.index(node, self.body.statements.len())?,
            exits_before: self.index(node, self.scope_exits.len())?,
        };
        if self.unwinds()
            && let Lifetime::Scope(scope) = temporary.lifetime
        {
            self.mark_drop_scope(scope);
        }
        self.body
            .owned
            .get_or_insert_with(Box::default)
            .insert(temporary)
            .map_err(|message| self.error(node, message))
    }
    fn owned_lifetime(&self, node: NodeId) -> Result<Lifetime, Error> {
        self.scope_plan
            .node(node)
            .map(|info| info.temporary)
            .or_else(|| {
                self.facts
                    .node(super::NodeKey {
                        node,
                        ..self.source
                    })
                    .and_then(|facts| facts.binding)
                    .and_then(|binding| self.scope_plan.binding(binding))
                    .map(Lifetime::Scope)
            })
            .ok_or_else(|| self.error(node, "missing owned value scope"))
    }
    pub(super) fn forward_owned(&mut self, node: NodeId, value: ValueId) {
        if let Some(owned) = &mut self.body.owned
            && let Some(scope) = self.scope_plan.node(node)
            && owned.forward(value, scope.temporary)
            && let Lifetime::Scope(scope) = scope.temporary
            && self.unwinds()
        {
            self.mark_drop_scope(scope);
        }
    }

    pub(super) fn needs_drop(&mut self, node: NodeId, ty: super::TypeId) -> Result<bool, Error> {
        let Some(query) = self.drop_query.as_deref_mut() else {
            return Ok(false);
        };
        query
            .demand(&self.facts.types, &self.facts.aggregates, ty)
            .map_err(|message| self.error(node, message))
    }
    pub(super) fn release_return(&mut self, node: NodeId, value: ValueId) -> Result<(), Error> {
        if self
            .body
            .owned
            .as_ref()
            .and_then(|o| o.creation(value))
            .is_none()
        {
            return Ok(());
        }
        let location = Location::At {
            block: self
                .current
                .ok_or_else(|| self.error(node, "return has no block"))?,
            before: self.index(node, self.body.statements.len())?,
        };
        let exits_before = self.index(node, self.scope_exits.len())?;
        if let Some(owned) = &mut self.body.owned {
            owned.returned.push(Release {
                value,
                location,
                exits_before,
            });
        }
        Ok(())
    }
}

pub(super) fn constructor(
    facts: &crate::sema::model::Declarations,
    body: &mut Body,
    query: &mut crate::types::destruction::NeedsDrop,
) -> Result<(), &'static str> {
    if !matches!(
        body.blocks.first().map(|block| block.terminator),
        Some(Terminator::Return(_))
    ) {
        return Err("missing constructor return");
    }
    factory_values(facts, body, query)
}

/// Register typed factory rvalues and return transfers using their actual CFG cleanup exits.
pub(in crate::body) fn factory_values(
    facts: &crate::sema::model::Declarations,
    body: &mut Body,
    query: &mut crate::types::destruction::NeedsDrop,
) -> Result<(), &'static str> {
    let exits = &body
        .storage
        .as_ref()
        .ok_or("missing factory storage")?
        .exits;
    let mut cursor = 0;
    for (ordinal, block) in body.blocks.iter().enumerate() {
        let block_id = BlockId(u32::try_from(ordinal).map_err(|_| "too many factory blocks")?);
        let first = cursor;
        for index in block.start..block.end {
            let statement = &body.statements[index as usize];
            let Action::Evaluate(value) = statement.action else {
                continue;
            };
            while let Some(exit) = exits.get(cursor) {
                let Location::At { block, before } = exit.location else {
                    return Err("factory cleanup is not a statement location");
                };
                if block.0 > block_id.0 || block == block_id && before > index {
                    break;
                }
                cursor += 1;
            }
            if query.demand(
                &facts.types,
                &facts.aggregates,
                body.values[value.0 as usize].ty,
            )? {
                body.owned
                    .get_or_insert_with(Box::default)
                    .insert(Temporary {
                        value,
                        source: statement.source,
                        lifetime: Lifetime::Scope(Id(0)),
                        block: block_id,
                        before: index + 1,
                        exits_before: u32::try_from(cursor)
                            .map_err(|_| "too many factory cleanups")?,
                    })?;
            }
        }
        if let Terminator::Return(value) = block.terminator
            && let Some(owned) = &mut body.owned
            && owned.creation(value).is_some()
        {
            let location = exits
                .get(first)
                .ok_or("missing factory return cleanup")?
                .location;
            if !matches!(location,Location::At{block,..} if block==block_id) {
                return Err("factory return cleanup belongs to another block");
            }
            owned.returned.push(Release {
                value,
                location,
                exits_before: u32::try_from(first).map_err(|_| "too many factory cleanups")?,
            });
        }
        while let Some(exit) = exits.get(cursor) {
            let Location::At { block, .. } = exit.location else {
                return Err("factory cleanup is not a statement location");
            };
            if block.0 > block_id.0 {
                break;
            }
            cursor += 1;
        }
    }
    Ok(())
}
