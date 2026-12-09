//! Deferred originals and generated entry ownership are distinct phase identities.
mod creation;
mod disposal;
mod framing;
mod generateddrop_template;
mod invalid_poll;
mod permit;
mod poll_segment;
mod resumption;
mod suspending_poll;
#[cfg(test)]
#[path = "../../tests/invariants/statepermit.rs"]
mod tests;
use crate::{
    body::ir::{BlockId, Body, FrameVacancyKind, LocalId, Owner, Place, ProjectionId, ValueId},
    resolve::model::DefId,
    sema::model::Declarations,
};
pub(crate) use creation::{Constructed, constructor};
pub(crate) use disposal::build as drop_entry;
pub(crate) use framing::{cleanup_projection, field, flag_slot, hole, transfer};
pub(crate) use generateddrop_template::template as compiler_adrop_template;
pub(crate) use permit::Permit;
pub(crate) use resumption::{build as poll_entry, uses_scalar_poll};
pub(crate) use suspending_poll::{
    build as cfg_poll_entry, compiled_drop::build as compiled_drop_poll, suspended_borrow_roots,
};

pub(super) use invalid_poll::trap;

pub(super) fn entry_contract(
    body: &Body,
    signature: crate::types::TypeId,
    universals: u32,
) -> super::regions::Contract {
    super::regions::Contract {
        key: body.key(),
        source: body.source,
        signature: Some(signature),
        universals,
        assumptions: Vec::new(),
        parameters: Vec::new(),
        type_assumptions: Vec::new(),
        obligations: Vec::new(),
        proofs: Vec::new(),
        builtins: None,
        output: None,
        require_result_formation: false,
    }
}

/// A reachable suspension, its converted child and the places used after resume.
#[derive(Debug)]
pub struct AwaitPoint {
    pub block: BlockId,
    pub statement: u32,
    pub result: ValueId,
    pub future: ValueId,
    /// Projection entries denote computed addresses, with metadata when wide.
    /// Drop-only storage and storage backing live addresses require ownership proofs.
    pub live_after: Box<[Place]>,
    pub(crate) partial: Box<[PartialStorage]>,
    pub(crate) cancellation: Box<[CancellationOwner]>,
    pub(crate) cleanup_only: Box<[Place]>,
}

/// The original initialization proof keeps cleanup-only roots independently
/// of ordinary resume uses. The child operand is consumed before this row.
#[derive(Clone, Copy, Debug)]
pub(crate) enum CancellationOwner {
    Whole(Place),
    Conditional(Place),
}
impl CancellationOwner {
    pub(crate) const fn place(self) -> Place {
        match self {
            Self::Whole(place) | Self::Conditional(place) => place,
        }
    }
}

pub(crate) struct CancellationAwait {
    pub statement: u32,
    pub owners: Box<[CancellationOwner]>,
}

/// A checked lexical local keeps one immutable physical frame coordinate.
#[derive(Clone, Copy)]
pub(crate) struct PinnedLocal {
    pub local: LocalId,
    pub field: ProjectionId,
}

/// An initialized local with fixed subplaces that need an initialization
/// correction at the suspension. The original ownership proof retains them.
#[derive(Debug)]
pub(crate) struct PartialStorage {
    pub local: LocalId,
    pub holes: Box<[FrameVacancy]>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct FrameVacancy {
    pub projection: ProjectionId,
    pub kind: FrameVacancyKind,
}

pub(crate) struct PartialAwait {
    pub statement: u32,
    pub storage: Box<[PartialStorage]>,
}
impl AwaitPoint {
    pub(crate) fn partial_local(&self, id: LocalId) -> Option<&PartialStorage> {
        let index = self
            .partial
            .binary_search_by_key(&id.0, |row| row.local.0)
            .ok()?;
        self.partial.get(index)
    }

    pub(crate) fn flag_count(&self) -> usize {
        self.partial
            .iter()
            .flat_map(|part| &part.holes)
            .filter(|hole| hole.kind == FrameVacancyKind::MaybeShallow)
            .count()
    }

    pub(crate) fn spill_values(&self) -> impl Iterator<Item = Place> + '_ {
        self.live_after.iter().chain(&self.cleanup_only).copied()
    }

    pub(crate) fn spill_count(&self) -> usize {
        self.live_after.len() + self.cleanup_only.len()
    }

    pub(crate) fn movable_frame_values<'a>(
        &'a self,
        pinned: &'a [LocalId],
    ) -> impl Iterator<Item = Place> + 'a {
        std::iter::once(Place::Temporary(self.future)).chain(self.movable_spill_values(pinned))
    }

    pub(crate) fn movable_spill_values<'a>(
        &'a self,
        pinned: &'a [LocalId],
    ) -> impl Iterator<Item = Place> + 'a {
        self.spill_values().filter(move |place| {
            !matches!(place, Place::Local(id) if pinned.binary_search_by_key(&id.0, |local| local.0).is_ok())
        })
    }
}

/// A reachable authored yield and the storage used after resumption.
pub struct YieldPoint {
    pub block: BlockId,
    pub statement: u32,
    pub result: ValueId,
    pub item: ValueId,
    pub live_after: Box<[Place]>,
}

/// Ordinary proof cannot publish an entry whose generated factory is absent.
pub(crate) fn require_ordinary_body(body: &Body) -> Result<(), &'static str> {
    if matches!(body.owner, Owner::GeneratorBody { .. }) {
        return Err("authored generator body requires its checked state machine");
    }
    if matches!(body.owner, Owner::FutureEntry { .. }) {
        return Err("future entry requires its actual checked generated factory proof");
    }
    Ok(())
}

/// A declaration's deferred original cannot service its constructor demand.
pub(crate) fn require_ordinary_original(
    facts: &Declarations,
    definition: DefId,
) -> Result<(), &'static str> {
    if facts.authored_async_family(definition)?.is_some() {
        return Err("async constructor requires its checked generated future family");
    }
    Ok(())
}

/// Authenticate the actual source body; this supplies no constructor or native permit.
pub(crate) fn original(facts: &Declarations, body: &Body) -> Result<DefId, &'static str> {
    let Owner::AsyncBody {
        identity,
        future,
        signature,
    } = body.owner
    else {
        return Err("deferred original requires its actual AsyncBody owner");
    };
    let definition = facts
        .opaques
        .declarations
        .get(&identity)
        .ok_or("deferred original lost its actual opaque owner")?
        .owner;
    let expected = facts
        .authored_async_family(definition)?
        .ok_or("deferred original lacks its actual authored input contract")?;
    if expected.identity != identity
        || expected.future != future
        || expected.signature != signature
        || body.result != expected.output
        || body.instance.is_some()
        || body.const_context
        || expected.origin != body.source
    {
        return Err("deferred original changed its owner, capture frame, Output or body");
    }
    if facts.compiler_async_drop_owner(definition) {
        generateddrop_template::validate(facts, body, &expected)?;
    }
    Ok(definition)
}

/// Borrowed original proof inputs share the actual source body's signature/frame.
pub(crate) fn original_contract(
    facts: &Declarations,
    body: &Body,
    contract: &super::regions::Contract,
) -> Result<DefId, &'static str> {
    let definition = original(facts, body)?;
    let header = facts
        .function_header(definition)?
        .ok_or("deferred original lost its actual callable contract")?;
    let expected = body.source.source().and_then(|source| {
        facts
            .nested_outputs
            .as_deref()
            .and_then(|rows| rows.get(&source))
    });
    let same_output = match (&contract.output, expected) {
        (Some(actual), Some(expected)) => std::sync::Arc::ptr_eq(actual, expected),
        (None, None) => true,
        _ => false,
    };
    if contract.key != body.key()
        || contract.source != body.source
        || contract.signature != body.owner.signatures().map(|(_, signature)| signature)
        || contract.universals != header.universals
        || !same_output
    {
        return Err("deferred original changed its actual signature, binder or output link");
    }
    Ok(definition)
}

pub(crate) fn original_template(
    facts: &Declarations,
    template: &super::templates::Template,
    contract: &super::regions::Contract,
) -> Result<DefId, &'static str> {
    let definition = original_contract(facts, &template.body, contract)?;
    if let Some(environment) = facts
        .function_header(definition)?
        .and_then(|header| header.environment)
        && !std::sync::Arc::ptr_eq(environment, &template.environment)
    {
        return Err("deferred original changed its actual declaration environment");
    }
    Ok(definition)
}
