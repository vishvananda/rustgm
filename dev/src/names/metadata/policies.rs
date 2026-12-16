//! The source library repeats stability and const feature records across many
//! items. Pool by the exact wire representation, in first declaration order.
//! A graph borrows the pool through an Arc even when several guests use it.
use super::{Arc, DefId, HashMap, Reader, WireResult, Writer, api_policy};
use crate::names::metadata::wire_index;
use api_policy::Policy;

#[derive(Default)]
pub(in crate::names) struct Imports(Vec<(usize, Arc<Pool>)>);

impl Imports {
    pub(super) fn add(&mut self, base: usize, pool: &Arc<Pool>) {
        self.0.push((base, Arc::clone(pool)));
    }

    pub(in crate::names) fn get(&self, def: DefId) -> Option<&Policy> {
        let index = self.0.partition_point(|(base, _)| *base <= def.index());
        let (base, pool) = self.0.get(index.checked_sub(1)?)?;
        let id = pool.by_owner.get(def.index() - base)?.checked_sub(1)?;
        pool.unique.get(id as usize)
    }

    pub(in crate::names) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(in crate::names) fn values(&self) -> impl Iterator<Item = &Policy> {
        self.0.iter().flat_map(|(_, pool)| pool.unique.iter())
    }
}

pub(super) struct Pool {
    unique: Vec<Policy>,
    by_owner: Vec<u32>,
}

impl Pool {
    pub(super) fn read(input: &mut Reader<'_>, definitions: usize) -> WireResult<Self> {
        let count = input.count(5)?;
        if count > definitions {
            return Err("too many distinct metadata policies");
        }
        let mut unique = Vec::new();
        for _ in 0..count {
            unique.push(Policy::read(input)?);
        }
        let mut by_owner = vec![0; definitions];
        let mut next = 0usize;
        let mut seen = 0;
        for _ in 0..input.count(2)? {
            let owner = next
                .checked_add(input.compact_word()? as usize)
                .filter(|&owner| owner < definitions)
                .ok_or("invalid metadata policy owner")?;
            next = owner + 1;
            let id = input.compact_word()? as usize;
            if id >= count || id > seen {
                return Err("invalid metadata policy index");
            }
            seen = seen.max(id + 1);
            by_owner[owner] = wire_index(id)? + 1;
        }
        if seen != count {
            return Err("unused metadata policy");
        }
        Ok(Self { unique, by_owner })
    }

    pub(super) fn owners(&self) -> impl Iterator<Item = (usize, &Policy)> {
        self.by_owner
            .iter()
            .enumerate()
            .filter_map(|(ordinal, &id)| {
                id.checked_sub(1)
                    .map(|index| (ordinal, &self.unique[index as usize]))
            })
    }
}

pub(super) fn write(policies: &[(u32, &Policy)], out: &mut Writer) -> WireResult<()> {
    let mut ids = HashMap::default();
    let mut bytes = Writer::default();
    let mut owners = Writer::default();
    let count = out.0.len();
    out.word(0);
    let mut next = 0u32;
    for &(ordinal, policy) in policies {
        bytes.0.clear();
        policy.write(&mut bytes)?;
        let id = if let Some(&id) = ids.get(bytes.0.as_slice()) {
            id
        } else {
            let id = wire_index(ids.len())?;
            out.0.extend_from_slice(&bytes.0);
            ids.insert(bytes.0.clone(), id);
            id
        };
        owners.compact_word(ordinal - next);
        owners.compact_word(id);
        next = ordinal + 1;
    }
    out.0[count..count + 4].copy_from_slice(&wire_index(ids.len())?.to_le_bytes());
    out.count(policies.len())?;
    out.0.extend_from_slice(&owners.0);
    Ok(())
}
