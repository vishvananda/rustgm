//! Ownership storage for destructible rvalues, separate from borrowed-place uses.
use crate::body::{
    ir::{BlockId, Body, Temporary, ValueId},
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
    let number = |n| u32::try_from(n).map_err(|_| "generated return has too many storage events");
    let exits_before = if let Some(release) = release {
        release
    } else {
        number(
            body.storage
                .as_ref()
                .ok_or("generated return lost its cleanup scopes")?
                .exits
                .len(),
        )?
    };
    let block = BlockId(number(body.blocks.len())?);
    let before = number(body.statements.len())?;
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
        location: Location::At { block, before },
        exits_before,
    });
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
