//! Suspension liveness belongs to an original after its ownership and loan checks.
use super::{BodyKey, Checked, Error, HashMap, Owner, Templates};
use crate::{
    body::{coroutines::PartialAwait, ir::Body},
    borrow::{
        liveness::suspension::{self, Await, YieldPoint},
        ownership::initialization::OriginalSuspensions,
    },
    types::{Kind, Store, TypeId, arena::Identity, opaque::OpaqueId},
};

#[derive(Default)]
pub(super) struct CheckedSuspensions {
    pub future_arena: Option<Identity>,
    awaits: HashMap<OpaqueId, Box<[Await]>>,
    generators: Option<Box<CheckedGenerators>>,
    suspension_owners: HashMap<BodyKey, Box<[TypeId]>>,
}

struct CheckedGenerators {
    arena: Identity,
    yields: HashMap<BodyKey, Box<[YieldPoint]>>,
}

pub(super) fn collect(
    types: &Store,
    templates: &Templates,
    anonymous: &HashMap<BodyKey, usize>,
    mut suspension_storage: HashMap<BodyKey, OriginalSuspensions>,
) -> Result<Option<Box<CheckedSuspensions>>, Error> {
    let mut families = None;
    let mut remaining = 32_000_000;
    for (&key, &index) in anonymous {
        if !matches!(key, BodyKey::AsyncBody(_) | BodyKey::GeneratorBody(_)) {
            continue;
        }
        let template = templates.get(index).ok_or_else(|| Error {
            moved: None,
            node: None,
            message: "checked suspension owner index is stale".into(),
        })?;
        let body = &template.body;
        let checked = families.get_or_insert_with(Box::<CheckedSuspensions>::default);
        let partial = if let Some(storage) = suspension_storage.remove(&key) {
            if let Some(owners) = storage.owners {
                checked.suspension_owners.insert(key, owners);
            }
            storage.partial
        } else {
            Box::default()
        };
        let result = match key {
            BodyKey::AsyncBody(identity) => {
                checked.future(types, body, identity, partial, &mut remaining)
            }
            BodyKey::GeneratorBody(_) => checked.generator(types, body, key, &mut remaining),
            _ => continue,
        };
        result.map_err(|message| Error {
            moved: None,
            node: Some(body.source.into()),
            message: message.into(),
        })?;
    }
    Ok(families)
}

impl CheckedSuspensions {
    fn future(
        &mut self,
        types: &Store,
        body: &Body,
        identity: OpaqueId,
        mut partial: Box<[PartialAwait]>,
        remaining: &mut usize,
    ) -> Result<(), &'static str> {
        let Owner::AsyncBody {
            identity: owner,
            future,
            ..
        } = body.owner
        else {
            return Err("checked future arena requires its actual original owner");
        };
        if identity != owner
            || !matches!(types.kind(future), Some(Kind::Future { identity: actual, .. }) if actual == identity)
        {
            return Err("checked future arena changed its actual owner/application");
        }
        if self.future_arena.is_none() {
            self.future_arena = Some(types.future_proof_arena(future)?);
        }
        let mut awaits = suspension::awaits(body, remaining)?;
        if !partial.is_empty() {
            for await_point in awaits.iter_mut() {
                if let Ok(row) =
                    partial.binary_search_by_key(&await_point.statement, |point| point.statement)
                {
                    await_point.partial = std::mem::take(&mut partial[row].storage);
                }
            }
        }
        if !awaits.is_empty() {
            self.awaits.insert(identity, awaits);
        }
        Ok(())
    }

    fn generator(
        &mut self,
        types: &Store,
        body: &Body,
        key: BodyKey,
        remaining: &mut usize,
    ) -> Result<(), &'static str> {
        let Owner::GeneratorBody { generator, .. } = body.owner else {
            return Err("checked yields require the actual authored generator body");
        };
        if body.key() != key || !matches!(types.kind(generator), Some(Kind::Opaque(..))) {
            return Err("checked yield sites changed their actual generator identity");
        }
        let generators = match &mut self.generators {
            Some(generators) => generators,
            slot => slot.insert(Box::new(CheckedGenerators {
                arena: types
                    .existing_arena_identity()
                    .ok_or("checked generator lost its actual type store")?
                    .clone(),
                yields: HashMap::default(),
            })),
        };
        let points = suspension::yields(body, remaining)?;
        generators.yields.insert(key, points);
        Ok(())
    }
}

impl Checked<'_> {
    pub(crate) fn suspension_owners(&self, key: BodyKey) -> Option<&[TypeId]> {
        self.state
            .suspensions
            .as_ref()?
            .suspension_owners
            .get(&key)
            .map(AsRef::as_ref)
    }

    /// Reachable await points in the checked original, with ordinary live storage.
    /// A checked body that never suspends has an empty slice.
    #[must_use]
    pub fn await_points(&self, identity: OpaqueId) -> Option<&[Await]> {
        if !self
            .state
            .anonymous
            .contains_key(&BodyKey::AsyncBody(identity))
        {
            return None;
        }
        Some(
            self.state
                .suspensions
                .as_ref()?
                .awaits
                .get(&identity)
                .map_or(&[], AsRef::as_ref),
        )
    }

    /// Reachable yields and ordinary live storage from this checked generator.
    ///
    /// # Errors
    /// Rejects a missing generator family or a different type store.
    pub fn yield_points(&self, types: &Store, key: BodyKey) -> Result<&[YieldPoint], &'static str> {
        let generators = self
            .state
            .suspensions
            .as_deref()
            .and_then(|suspensions| suspensions.generators.as_deref())
            .ok_or("checked generator family is absent")?;
        if !types.has_identity(&generators.arena) {
            return Err("checked generator family belongs to another actual type store");
        }
        generators
            .yields
            .get(&key)
            .map(AsRef::as_ref)
            .ok_or("checked generator lost its actual original yield sites")
    }
}
