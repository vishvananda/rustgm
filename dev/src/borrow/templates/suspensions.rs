//! Suspension use liveness belongs to each verified deferred original.
use super::{BodyKey, Checked, Error, HashMap, Owner, Templates};
use crate::{
    borrow::liveness::suspension::{self, Await},
    types::{Kind, Store, arena::Identity, opaque::OpaqueId},
};

pub(super) struct CheckedFutures {
    pub arena: Identity,
    awaits: HashMap<OpaqueId, Box<[Await]>>,
}

pub(super) fn collect(
    types: &Store,
    templates: &Templates,
    anonymous: &HashMap<BodyKey, usize>,
) -> Result<Option<Box<CheckedFutures>>, Error> {
    let mut families = None;
    let mut remaining = 32_000_000;
    for (&key, &index) in anonymous {
        let BodyKey::AsyncBody(identity) = key else {
            continue;
        };
        let template = templates.get(index).ok_or_else(|| Error {
            moved: None,
            node: None,
            message: "checked future owner index is stale".into(),
        })?;
        let body = &template.body;
        let error = |message: &'static str| Error {
            moved: None,
            node: Some(body.source.into()),
            message: message.into(),
        };
        let Owner::AsyncBody {
            identity: owner,
            future,
            ..
        } = body.owner
        else {
            return Err(error(
                "checked future arena requires its actual original owner",
            ));
        };
        if identity != owner
            || !matches!(types.kind(future), Some(Kind::Future { identity: actual, .. }) if actual == identity)
        {
            return Err(error(
                "checked future arena changed its actual owner/application",
            ));
        }
        let families = match &mut families {
            Some(families) => families,
            slot => slot.insert(Box::new(CheckedFutures {
                arena: types.future_proof_arena(future).map_err(error)?,
                awaits: HashMap::default(),
            })),
        };
        let awaits = suspension::awaits(body, &mut remaining).map_err(error)?;
        if !awaits.is_empty() {
            families.awaits.insert(identity, awaits);
        }
    }
    Ok(families)
}

impl Checked<'_> {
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
                .futures
                .as_ref()?
                .awaits
                .get(&identity)
                .map_or(&[], AsRef::as_ref),
        )
    }
}
