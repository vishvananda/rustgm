//! Relocate authored cleanup scopes and ordered storage events into the split CFG.
use super::{Places, number};
use crate::body::{
    drops::values::Release,
    ir::{BlockId, Body, Place, Temporary, ValueId},
    scopes::{Id, Lifetime},
    storage::{End, Location},
};
use crate::{
    sema::model::Declarations,
    types::{TypeId, destruction::NeedsDrop},
};

pub(super) fn return_needs_drop(facts: &Declarations, ty: TypeId) -> Result<bool, &'static str> {
    let implementations = facts.destructors.implementations();
    facts.charge_caller_inputs(implementations.len().saturating_add(1), 0)?;
    let mut needed = NeedsDrop::new(
        implementations
            .iter()
            .map(|implementation| implementation.item),
    );
    let result = needed.demand(&facts.types, &facts.aggregates, ty)?;
    facts.charge_caller_inputs(needed.steps, 0)?;
    Ok(result)
}

pub(super) fn return_owned(body: &mut Body, value: ValueId) -> Result<(), &'static str> {
    let exits_before = number(
        body.storage
            .as_ref()
            .ok_or("generator return lost its cleanup scopes")?
            .exits
            .len(),
    )?;
    let location = generated_point(body)?;
    let Location::At { block, before } = location else {
        return Err("generator return lost its actual statement position");
    };
    let source = body.root_site();
    let owned = body.owned.get_or_insert_with(Box::default);
    owned.insert(Temporary {
        value,
        source,
        lifetime: Lifetime::Scope(Id(0)),
        block,
        before,
        exits_before,
    })?;
    owned.returned.push(Release {
        value,
        location,
        exits_before,
    });
    Ok(())
}

pub(super) struct Relocation {
    statements: Vec<Option<Location>>,
    ends: Vec<Option<Location>>,
    remaining: usize,
}

impl Relocation {
    pub(super) fn new(
        facts: &Declarations,
        original: &Body,
        generated: &mut Body,
    ) -> Result<Self, &'static str> {
        if original
            .owned
            .as_ref()
            .is_some_and(|owned| !owned.returned.is_empty())
        {
            return Err("generator lexical cleanup requires checked owned return transfer");
        }
        generated.storage.clone_from(&original.storage);
        if generated.storage.is_none() {
            return Err("generator lost its authored scope inventory");
        }
        let slots = original
            .statements
            .len()
            .saturating_add(original.blocks.len());
        facts.charge_caller_inputs(slots, slots.saturating_mul(size_of::<Option<Location>>()))?;
        Ok(Self {
            statements: vec![None; original.statements.len()],
            ends: vec![None; original.blocks.len()],
            remaining: 1_000_000,
        })
    }

    pub(super) fn charge(&mut self) -> Result<(), &'static str> {
        self.remaining = self
            .remaining
            .checked_sub(1)
            .ok_or("generator storage relocation exceeded its source range budget")?;
        Ok(())
    }

    pub(super) fn statement(&mut self, source: u32, body: &Body) -> Result<(), &'static str> {
        self.statements[source as usize] = Some(generated_point(body)?);
        Ok(())
    }

    pub(super) fn end(&mut self, block: usize, body: &Body) -> Result<(), &'static str> {
        self.ends[block] = Some(generated_point(body)?);
        Ok(())
    }

    pub(super) fn relocate(
        &self,
        original: &Body,
        location: Location,
        target: impl Fn(BlockId) -> Result<BlockId, &'static str>,
    ) -> Result<Location, &'static str> {
        match location {
            Location::At { block, before } => {
                let source = original
                    .blocks
                    .get(block.0 as usize)
                    .ok_or("generator lexical event has no source block")?;
                let point = if before == source.end {
                    self.ends.get(block.0 as usize)
                } else {
                    self.statements.get(before as usize)
                };
                point
                    .copied()
                    .flatten()
                    .ok_or("generator lost an authored lexical point")
            }
            Location::Edge {
                block,
                target: successor,
            } => {
                let Some(Some(Location::At { block, .. })) = self.ends.get(block.0 as usize) else {
                    return Err("generator lexical edge has no relocated terminator");
                };
                Ok(Location::Edge {
                    block: *block,
                    target: target(successor)?,
                })
            }
        }
    }

    pub(super) fn finish(
        &self,
        original: &Body,
        generated: &mut Body,
        places: &Places,
        target: impl Fn(BlockId) -> Result<BlockId, &'static str>,
    ) -> Result<(), &'static str> {
        let temporary = |mut temporary: Temporary| {
            let location = Location::At {
                block: temporary.block,
                before: temporary.before,
            };
            let Location::At { block, before } = self.relocate(original, location, &target)? else {
                return Err("generator moved temporary storage onto a CFG edge");
            };
            temporary.block = block;
            temporary.before = before;
            Ok(temporary)
        };
        for &source in &original.temporaries {
            generated.temporaries.push(temporary(source)?);
        }
        if let Some(source) = &original.owned {
            let owned = generated.owned.get_or_insert_with(Box::default);
            for &source in &source.created {
                owned.insert(temporary(source)?)?;
            }
        }
        let source = original
            .storage
            .as_ref()
            .ok_or("generator lost original cleanup exits")?;
        let storage = generated
            .storage
            .as_mut()
            .ok_or("generator lost native cleanup exits")?;
        let exits = storage
            .exits
            .get_mut(..source.exits.len())
            .ok_or("generator lost copied cleanup coordinates")?;
        for exit in exits {
            exit.location = self.relocate(original, exit.location, &target)?;
            if let End::InterruptedResult(place) = &mut exit.end {
                let moved = places.relocate(*place)?;
                if !matches!(moved, Place::Local(_) | Place::Temporary(_)) {
                    return Err("generator cannot interrupt a result already in its frame");
                }
                *place = moved;
            }
        }
        Ok(())
    }
}

fn generated_point(body: &Body) -> Result<Location, &'static str> {
    Ok(Location::At {
        block: BlockId(number(body.blocks.len())?),
        before: number(body.statements.len())?,
    })
}
