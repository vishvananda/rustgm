//! Ownership storage for destructible rvalues, separate from borrowed-place uses.
use crate::body::{
    ir::{BlockId, Body, Temporary, Terminator, ValueId},
    scopes::{Id, Lifetime},
    storage::Location,
};
use crate::support::hash::HashMap;
use crate::{
    sema::model::Declarations,
    types::{TypeId, destruction::NeedsDrop},
};

/// Returning transfers the result before the callee's local cleanup starts.
#[derive(Clone, Copy)]
pub struct Release {
    pub value: ValueId,
    pub location: Location,
    pub exits_before: u32,
}

/// A source return can transfer before cleanup and deliver only on its normal edge.
pub(in crate::body) fn direct_return(body: &Body, release: Release) -> Result<bool, &'static str> {
    let Location::At { block, before } = release.location else {
        return Err("owned return has no authored statement point");
    };
    let source = body
        .blocks
        .get(block.0 as usize)
        .filter(|source| (source.start..=source.end).contains(&before))
        .ok_or("owned return lies outside its authored block")?;
    if source.terminator == Terminator::Return(release.value) {
        return Ok(true);
    }
    // Scope exits and the subsequent StorageEnd can each have an
    // exceptional edge. No other kind of action can deliver this result.
    let mut terminator = source.terminator;
    for _ in 0..body.blocks.len() {
        let Terminator::UnwindCleanup { normal, .. } = terminator else {
            break;
        };
        terminator = body
            .blocks
            .get(normal.0 as usize)
            .ok_or("owned return lost its normal cleanup successor")?
            .terminator;
        if terminator == Terminator::Return(release.value) {
            return Ok(false);
        }
    }
    Err("owned return lost its actual cleanup or delivery edge")
}

pub(in crate::body) fn needs_output(
    facts: &Declarations,
    ty: TypeId,
) -> Result<bool, &'static str> {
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

/// A synthesized enclosing result transfers at its actual construction point.
pub(in crate::body) fn return_output(
    body: &mut Body,
    value: ValueId,
    release: Option<u32>,
) -> Result<(), &'static str> {
    let temporary = generated_birth(body, value, release)?;
    body.owned
        .as_mut()
        .ok_or("generated return lost its owned value")?
        .returned
        .push(Release {
            value,
            location: Location::At {
                block: temporary.block,
                before: temporary.before,
            },
            exits_before: temporary.exits_before,
        });
    Ok(())
}

/// The synthesized value begins owning its result only on successful evaluation.
pub(in crate::body) fn generated_birth(
    body: &mut Body,
    value: ValueId,
    exits_before: Option<u32>,
) -> Result<Temporary, &'static str> {
    let number = |n| u32::try_from(n).map_err(|_| "generated value has too many storage events");
    let exits_before = if let Some(exits_before) = exits_before {
        exits_before
    } else {
        number(
            body.storage
                .as_ref()
                .ok_or("generated value lost its cleanup scopes")?
                .exits
                .len(),
        )?
    };
    let temporary = Temporary {
        value,
        source: body.root_site(),
        lifetime: Lifetime::Scope(Id(0)),
        block: BlockId(number(body.blocks.len())?),
        before: number(body.statements.len())?,
        exits_before,
    };
    body.owned
        .get_or_insert_with(Box::default)
        .insert(temporary)?;
    Ok(temporary)
}
/// The checked child frame replaces a speculative opaque-template cleanup.
pub(crate) fn refine_generated_children(
    facts: &Declarations,
    body: &mut Body,
    needed: &mut NeedsDrop,
) -> Result<(), &'static str> {
    let Some(owned) = &mut body.owned else {
        return Ok(());
    };
    facts.charge_caller_inputs(owned.created.len().saturating_mul(2), 0)?;
    let mut keep = 0;
    for index in 0..owned.created.len() {
        let birth = owned.created[index];
        let ty = body
            .values
            .get(birth.value.0 as usize)
            .ok_or("generator cleanup lost an authored value")?
            .ty;
        if facts.generated_resumable(ty).is_some()
            && !needed.demand(&facts.types, &facts.aggregates, ty)?
        {
            continue;
        }
        owned.created[keep] = birth;
        keep += 1;
    }
    if keep != owned.created.len() {
        owned.created.truncate(keep);
        owned.index.clear();
        owned.index.extend(
            owned
                .created
                .iter()
                .enumerate()
                .map(|(index, birth)| (birth.value, index)),
        );
        owned
            .returned
            .retain(|release| owned.index.contains_key(&release.value));
    }
    Ok(())
}

#[derive(Clone, Default)]
pub struct Facts {
    pub created: Vec<Temporary>,
    pub returned: Vec<Release>,
    index: HashMap<ValueId, usize>,
}
impl Facts {
    pub(crate) fn allocation_bytes(&self) -> usize {
        use crate::support::retained::{map, sum, vector};
        sum([
            vector(&self.created),
            vector(&self.returned),
            map(&self.index),
        ])
    }
    pub(crate) fn has_exact_index(&self, steps: &mut usize) -> bool {
        *steps = steps.saturating_add(1);
        if self.index.len() != self.created.len() {
            return false;
        }
        self.created.iter().enumerate().all(|(index, value)| {
            *steps = steps.saturating_add(1);
            self.index.get(&value.value) == Some(&index)
        })
    }
    #[must_use]
    pub fn creation(&self, value: ValueId) -> Option<&Temporary> {
        self.index.get(&value).map(|&index| &self.created[index])
    }
    pub(in crate::body) fn creation_mut(&mut self, value: ValueId) -> Option<&mut Temporary> {
        self.index
            .get(&value)
            .and_then(|&index| self.created.get_mut(index))
    }

    pub(crate) fn insert(&mut self, temporary: Temporary) -> Result<(), &'static str> {
        if self
            .index
            .insert(temporary.value, self.created.len())
            .is_some()
        {
            return Err("duplicate owned value creation");
        }
        self.created.push(temporary);
        Ok(())
    }
    pub(crate) fn forward(&mut self, value: ValueId, lifetime: Lifetime) -> bool {
        let Some(&index) = self.index.get(&value) else {
            return false;
        };
        self.created[index].lifetime = lifetime;
        true
    }
}
