//! Pending destruction requirements; initialization and cleanup order are not proved here.
pub mod glue;
pub(crate) mod schedule;
pub mod values;
pub(crate) mod view;
use super::{
    ir::{Action, Body, LocalId, LocalKind, Place, Program, ProjectionId, ProofSite},
    storage::Location,
};
use crate::{
    resolve::model::DefId,
    sema::model::Declarations,
    types::{ItemId, Kind, TypeId, destruction::NeedsDrop},
};

pub struct Method {
    pub item: ItemId,
    pub function: DefId,
    pub target: TypeId,
    pub signature: TypeId,
    pub captures: u32,
    pub(crate) has_early_lifetimes: bool,
    pub source: ProofSite,
}
#[derive(Clone, Copy, Debug)]
pub enum Trigger {
    /// The persistent live-stack range, without copying its member locals.
    Locals {
        first: LocalId,
        last: LocalId,
    },
    /// A potential replacement: later initialization analysis selects old-value drops.
    Store(Place),
    Frame(ProjectionId),
    FrameFlag,
    /// Index into the body's retained scope/temporary exits.
    Exit(u32),
}
#[derive(Clone)]
pub struct Site {
    pub location: Location,
    pub trigger: Trigger,
}
#[derive(Clone)]
pub struct Requirements {
    pub locals: Vec<bool>,
    pub values: Vec<bool>,
    pub projections: Vec<bool>,
    pub sites: Vec<Site>,
}
impl Requirements {
    pub(crate) fn is_empty(&self) -> bool {
        !self.locals.contains(&true)
            && !self.values.contains(&true)
            && !self.projections.contains(&true)
            && self.sites.is_empty()
    }

    pub(crate) fn allocation_bytes(&self) -> usize {
        use crate::support::retained::{sum, vector};
        sum([
            vector(&self.locals),
            vector(&self.values),
            vector(&self.projections),
            vector(&self.sites),
        ])
    }
}
/// Retaining this value forbids completed borrow proofs and executable lowering.
/// These candidates still need move/init flags, destructor liveness and elaboration.
pub struct Pending {
    pub source: ProofSite,
    pub methods: Vec<Method>,
    pub bodies: Vec<Requirements>,
    pub query_steps: usize,
}
pub const PENDING_MESSAGE: &str = "Drop implementations require destructor elaboration";

pub(crate) fn collect(
    facts: &Declarations,
    program: &Program,
    origin: Option<ProofSite>,
    query: Option<&mut NeedsDrop>,
) -> Result<Option<Pending>, (crate::body::ir::ProofSite, &'static str)> {
    let Some(origin) = origin else {
        return Ok(None);
    };
    let mut methods = Vec::new();
    for implementation in facts.destructors.implementations() {
        methods.push(
            method(facts, implementation).map_err(|message| (implementation.source, message))?,
        );
    }
    let query = query.ok_or((origin, "missing destruction query"))?;
    let mut bodies = Vec::with_capacity(program.bodies.len());
    let mut deferred = None;
    for body in &program.bodies {
        let site = body.source.into();
        match requirements(facts, body, query) {
            Ok(found) => bodies.push(found),
            // The bring-up profile reports every body whose drop requirements
            // fail; the stage still fails with the last of them.
            Err(message)
                if crate::body::bringup::defer_site(
                    crate::support::bringup::Stage::Destruction,
                    Some(site),
                    message,
                ) =>
            {
                deferred = Some((site, message));
            }
            Err(message) => return Err((site, message)),
        }
    }
    if let Some(failure) = deferred {
        return Err(failure);
    }
    Ok(Some(Pending {
        source: origin,
        methods,
        bodies,
        query_steps: query.steps,
    }))
}
pub(crate) fn method(
    facts: &Declarations,
    implementation: &crate::sema::destructors::Implementation,
) -> Result<Method, &'static str> {
    let function = crate::sema::destructors::cleanup_method(
        facts,
        implementation.method,
        implementation.self_definition,
    )?;
    let Some(Kind::FunctionItem { signature, .. }) = facts
        .definitions
        .get(function.0 as usize)
        .copied()
        .flatten()
        .and_then(|ty| facts.types.kind(ty))
    else {
        return Err("missing destructor signature");
    };
    Ok(Method {
        item: implementation.item,
        function,
        target: implementation.target,
        signature,
        captures: implementation.parameters,
        has_early_lifetimes: facts
            .lifetimes
            .callables
            .get(ItemId(function.0))
            .is_some_and(|template| template.parameters != 0),
        source: implementation.source,
    })
}
fn classify(
    facts: &Declarations,
    body: &Body,
    query: &mut NeedsDrop,
) -> Result<Requirements, &'static str> {
    let mut needs = |ty| query.demand(&facts.types, &facts.aggregates, ty);
    let locals = body
        .locals
        .iter()
        .map(|local| {
            if matches!(local.kind, LocalKind::Guard(_)) {
                Ok(false)
            } else {
                needs(local.ty)
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    let values = body
        .values
        .iter()
        .map(|value| needs(value.ty))
        .collect::<Result<Vec<_>, _>>()?;
    for (index, &needed) in values.iter().enumerate() {
        let value = super::ir::ValueId(u32::try_from(index).map_err(|_| "too many owned values")?);
        let recorded = body
            .owned
            .as_ref()
            .and_then(|owned| owned.creation(value))
            .is_some();
        if needed != recorded {
            return Err("owned value lacks its destruction scope");
        }
    }
    let projections = body
        .projections
        .iter()
        .map(|p| needs(p.ty))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Requirements {
        locals,
        values,
        projections,
        sites: Vec::new(),
    })
}
pub(crate) fn settle_cleanup_free_children(
    facts: &Declarations,
    body: &Body,
    needed: &mut NeedsDrop,
) -> Result<(), &'static str> {
    let types = body
        .locals
        .iter()
        .map(|local| local.ty)
        .chain(body.values.iter().map(|value| value.ty))
        .chain(body.projections.iter().map(|projection| projection.ty));
    let count = body.locals.len() + body.values.len() + body.projections.len();
    facts.charge_caller_inputs(count, 0)?;
    let before = needed.steps;
    for ty in types {
        needed.settle_cleanup_free_child(&facts.types, &facts.aggregates, ty)?;
    }
    facts.charge_caller_inputs(needed.steps.saturating_sub(before), 0)
}

pub(crate) fn requirements(
    facts: &Declarations,
    body: &Body,
    query: &mut NeedsDrop,
) -> Result<Requirements, &'static str> {
    let mut result = classify(facts, body, query)?;
    if !result.locals.contains(&true)
        && !result.values.contains(&true)
        && !result.projections.contains(&true)
    {
        return Ok(result);
    }
    let mut counts: Vec<u32> = Vec::with_capacity(body.locals.len());
    for (index, local) in body.locals.iter().enumerate() {
        let parent = local.storage_parent.map_or(Ok(0), |id| {
            counts
                .get(id.0 as usize)
                .copied()
                .ok_or("invalid destruction storage ancestry")
        })?;
        counts.push(
            parent
                .checked_add(u32::from(result.locals[index]))
                .ok_or("destruction storage count overflow")?,
        );
    }
    for (index, block) in body.blocks.iter().enumerate() {
        for before in block.start..block.end {
            let statement = body
                .statements
                .get(before as usize)
                .ok_or("invalid destruction statement range")?;
            let trigger = match statement.action {
                Action::StorageDead(local)
                    if result
                        .locals
                        .get(local.0 as usize)
                        .copied()
                        .ok_or("invalid destruction local")? =>
                {
                    Some(Trigger::Locals {
                        first: local,
                        last: local,
                    })
                }
                Action::StorageEnd { first, last }
                    if nonempty_range(body, &counts, first, last)? =>
                {
                    Some(Trigger::Locals { first, last })
                }
                Action::Store { place, .. } if place_needs(facts, &result, query, place)? => {
                    Some(Trigger::Store(place))
                }
                Action::FutureDrop(id) | Action::FutureDropIf { projection: id, .. } => {
                    Some(Trigger::Frame(id))
                }
                Action::FutureFlag { .. } => Some(Trigger::FrameFlag),
                _ => None,
            };
            if let Some(trigger) = trigger {
                let block = super::ir::BlockId(
                    u32::try_from(index).map_err(|_| "too many destruction blocks")?,
                );
                result.sites.push(Site {
                    location: Location::At { block, before },
                    trigger,
                });
            }
        }
    }
    if let Some(storage) = &body.storage {
        for (index, exit) in storage.exits.iter().enumerate() {
            result.sites.push(Site {
                location: exit.location,
                trigger: Trigger::Exit(
                    u32::try_from(index).map_err(|_| "too many destruction exits")?,
                ),
            });
        }
    }
    Ok(result)
}
fn nonempty_range(
    body: &Body,
    counts: &[u32],
    first: LocalId,
    last: LocalId,
) -> Result<bool, &'static str> {
    let first = body
        .locals
        .get(first.0 as usize)
        .ok_or("invalid destruction storage range")?;
    let before = first.storage_parent.map_or(Ok(0), |id| {
        counts
            .get(id.0 as usize)
            .copied()
            .ok_or("invalid destruction storage predecessor")
    })?;
    let after = counts
        .get(last.0 as usize)
        .copied()
        .ok_or("invalid destruction storage endpoint")?;
    Ok(after > before)
}
fn place_needs(
    facts: &Declarations,
    body: &Requirements,
    query: &mut NeedsDrop,
    place: Place,
) -> Result<bool, &'static str> {
    let value = match place {
        Place::Local(id) => body.locals.get(id.0 as usize),
        Place::Temporary(id) => body.values.get(id.0 as usize),
        Place::Projection(id) => body.projections.get(id.0 as usize),
        Place::Static(id) => {
            let ty = facts
                .definitions
                .get(id.0 as usize)
                .copied()
                .flatten()
                .ok_or("missing static destruction type")?;
            return query.demand(&facts.types, &facts.aggregates, ty);
        }
    };
    value.copied().ok_or("invalid destruction place")
}

/// Cold cleanup coordinate requests borrow actual member identities.
#[derive(Clone, Copy)]
pub enum MemberQuery {
    Field(super::ir::Selection),
    Variant(super::ir::VariantId),
    Constructor(super::ir::VariantId),
    ConstructorCall(TypeId),
}
#[derive(Clone, Copy)]
pub enum MemberPosition {
    NotConstructor,
    Field { variant: u32, field: u32 },
    Variant(u32),
}

/// Read an actual nominal member coordinate without granting cleanup or body permission.
/// # Errors
/// Rejects non-nominal types, foreign/missing members and variants without their enum owner.
pub fn nominal_position(
    facts: &Declarations,
    ty: TypeId,
    query: MemberQuery,
) -> Result<MemberPosition, &'static str> {
    member_position(&facts.types, &facts.aggregates, &facts.members, ty, query)
}

pub(crate) fn member_position(
    types: &crate::types::Store,
    definitions: &crate::types::aggregate::Definitions,
    members: &crate::sema::members::Members,
    ty: TypeId,
    query: MemberQuery,
) -> Result<MemberPosition, &'static str> {
    if let MemberQuery::ConstructorCall(callee) = query {
        let Some(Kind::FunctionItem { item, .. }) = types.kind(callee) else {
            return Ok(MemberPosition::NotConstructor);
        };
        let Some(variant) = members.constructor(DefId(item.0)) else {
            return Ok(MemberPosition::NotConstructor);
        };
        return member_position(
            types,
            definitions,
            members,
            ty,
            MemberQuery::Constructor(variant),
        );
    }
    let Some(Kind::Adt(item, _)) = types.kind(ty) else {
        return Err("invalid instance cleanup nominal owner");
    };
    if matches!(query, MemberQuery::Variant(_))
        && definitions
            .get(item)
            .is_none_or(|d| d.kind != crate::types::aggregate::Kind::Enum)
    {
        return Err("cleanup variant requires its actual enum owner");
    }
    let id = match query {
        MemberQuery::Field(super::ir::Selection::Nominal(field)) => members
            .variant(field)
            .ok_or("missing instance cleanup variant")?,
        MemberQuery::Variant(variant) | MemberQuery::Constructor(variant) => variant,
        MemberQuery::ConstructorCall(_) | MemberQuery::Field(_) => {
            return Err("invalid instance cleanup field selection");
        }
    };
    let variant = members
        .variants
        .get(id.0 as usize)
        .ok_or("missing instance cleanup variant")?;
    if variant.owner != item {
        return Err("instance cleanup member belongs to another type");
    }
    if matches!(query, MemberQuery::Constructor(_)) {
        validate_constructor_inventory(types, definitions, members, item)?;
        if members.variants(item).get(variant.ordinal as usize) != Some(&id) {
            return Err("cleanup constructor is not in its actual nominal inventory");
        }
    }
    match query {
        MemberQuery::Field(super::ir::Selection::Nominal(field)) => Ok(MemberPosition::Field {
            variant: variant.ordinal,
            field: members
                .ordinal(field)
                .ok_or("missing instance cleanup field")?,
        }),
        MemberQuery::Variant(_) | MemberQuery::Constructor(_) => {
            Ok(MemberPosition::Variant(variant.ordinal))
        }
        MemberQuery::ConstructorCall(_) | MemberQuery::Field(_) => {
            Err("invalid instance cleanup field selection")
        }
    }
}

fn validate_constructor_inventory(
    types: &crate::types::Store,
    definitions: &crate::types::aggregate::Definitions,
    members: &crate::sema::members::Members,
    item: crate::types::ItemId,
) -> Result<(), &'static str> {
    let definition = definitions
        .get(item)
        .ok_or("cleanup constructor nominal is pending")?;
    let variants = definitions.variants(definition);
    let actual = members.variants(item);
    if actual.len() != variants.len() {
        return Err("cleanup constructor has incomplete nominal variant inventory");
    }
    for (ordinal, (&id, declared)) in actual.iter().zip(variants).enumerate() {
        let variant = members
            .variants
            .get(id.0 as usize)
            .ok_or("cleanup constructor variant is missing")?;
        let fields = types
            .list(declared.fields)
            .ok_or("cleanup constructor fields are pending")?;
        if variant.owner != item
            || variant.ordinal as usize != ordinal
            || variant.end.checked_sub(variant.start).map(|n| n as usize) != Some(fields.len())
        {
            return Err(
                "cleanup constructor inventory changed its actual owner, ordinal or fields",
            );
        }
    }
    Ok(())
}
