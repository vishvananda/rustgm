//! Genuine marker declarations and indexed const-call eligibility remain separate.
use super::{HeaderIndex, SourceRows};
use crate::support::{
    bindings::LangItem,
    constness::Constness,
    crates::{
        generics::{Work, source as s},
        owner_catalog::DeclarationRef,
    },
};
pub(super) fn destruct(
    rows: &SourceRows,
    headers: &HeaderIndex<'_>,
    header: &s::TraitHeader,
    pointee: DeclarationRef,
    carries_definition_policy: bool,
    work: &mut Work,
) -> Result<(), &'static str> {
    work.charge(12)?;
    let marker = s::TraitFlags::CONST | s::TraitFlags::DENY_IMPL;
    let canonical = marker | s::TraitFlags::DYN_INCOMPATIBLE;
    let flags = header.flags.bits();
    // V14 transports the declaration's own dyn policy. Older packets only
    // carry this role in the canonical form with a forced dyn restriction.
    let valid = flags == canonical || (carries_definition_policy && flags == marker);
    if !valid
        || header.region_captures != 0
        || !header.region_bounds.slice(&rows.region_bounds)?.is_empty()
        || header.written_parameters != 0
        || header.canonical_inputs != 1
        || header.declared_inputs != 2
        || !header.members.slice(&rows.members)?.is_empty()
        || headers.scopes().complete_slots(header.scope, work)? != 1
    {
        return Err("source Destruct requires its exact closed const marker declaration");
    }
    let [literal] = header.written_supertraits.slice(&rows.clause_indices)? else {
        return Err("source Destruct requires one actual PointeeSized supertrait");
    };
    let clause = rows
        .clauses
        .get(*literal as usize)
        .ok_or("source Destruct supertrait input is absent")?;
    let s::Requirement::Trait {
        application,
        effect: Constness::Ordinary,
    } = clause.requirement
    else {
        return Err("source Destruct supertrait changed its ordinary effect");
    };
    let actual = rows
        .trait_applications
        .get(application.0 as usize)
        .ok_or("source Destruct supertrait application is absent")?;
    if actual.declaration
        != (s::DeclarationAddress {
            artifact: s::ArtifactRef(0),
            declaration: pointee,
        })
        || actual.subject != header.self_type
        || !actual.arguments.slice(&rows.arguments)?.is_empty()
    {
        return Err(
            "source Destruct supertrait differs from its canonical Self/PointeeSized identity",
        );
    }
    let Some(s::Type::Parameter(slot)) = rows.types.get(header.self_type.0 as usize) else {
        return Err("source Destruct requires its actual Self slot");
    };
    let slot = rows
        .slots
        .get(slot.0 as usize)
        .ok_or("source Destruct Self slot is absent")?;
    if slot.owner != header.self_definition
        || slot.definition != Some(header.self_definition)
        || slot.ordinal != 0
        || slot.index != 0
        || !matches!(
            slot.kind,
            s::ParameterKind::Type {
                sized: s::TypeSizing::MaybeUnsized
            }
        )
    {
        return Err("source Destruct changed its unsized, unqualified Self parameter");
    }
    Ok(())
}

pub(super) fn freeze(
    rows: &SourceRows,
    headers: &HeaderIndex<'_>,
    header: &s::TraitHeader,
    work: &mut Work,
) -> Result<(), &'static str> {
    let exact = header.flags.bits() == (s::TraitFlags::UNSAFE | s::TraitFlags::AUTO);
    empty_auto(rows, headers, header, exact, &FREEZE, work)
}

/// A role-bound auto marker keeps its local role's exact unsafety
/// (`compiler_items::roles`), and is rejected by name when it changes it.
#[derive(Clone, Copy)]
pub(super) struct Marker {
    unsafe_: bool,
    message: &'static str,
}
/// Send, Sync, Unpin and `UnsafeUnpin`, in `Bindings::markers` order.
pub(super) const MARKERS: [Marker; 4] = [
    Marker {
        unsafe_: true,
        message: "source Send role requires its exact auto declaration flags",
    },
    Marker {
        unsafe_: true,
        message: "source Sync role requires its exact auto declaration flags",
    },
    Marker {
        unsafe_: false,
        message: "source Unpin role requires its exact auto declaration flags",
    },
    Marker {
        unsafe_: true,
        message: "source UnsafeUnpin role requires its exact auto declaration flags",
    },
];

/// Version thirteen: any auto trait, re-proved as rustc's empty auto
/// declaration (E0567, E0568, E0380): no written parameters, supertraits,
/// members, region captures or bounds, and its own unsized Self.
pub(super) fn automatic(
    rows: &SourceRows,
    headers: &HeaderIndex<'_>,
    header: &s::TraitHeader,
    marker: Option<Marker>,
    work: &mut Work,
) -> Result<(), &'static str> {
    let flags = header.flags.bits();
    let exact = flags & s::TraitFlags::AUTO != 0
        && flags & !(s::TraitFlags::UNSAFE | s::TraitFlags::AUTO) == 0;
    empty_auto(rows, headers, header, exact, &AUTOMATIC, work)?;
    match marker {
        Some(marker) if (flags & s::TraitFlags::UNSAFE != 0) != marker.unsafe_ => {
            Err(marker.message)
        }
        _ => Ok(()),
    }
}

/// The diagnostics of one empty-auto-declaration check.
struct EmptyAuto {
    shape: &'static str,
    self_type: &'static str,
    slot: &'static str,
    parameter: &'static str,
}
const FREEZE: EmptyAuto = EmptyAuto {
    shape: "source Freeze requires its exact empty unsafe auto declaration",
    self_type: "source Freeze requires its actual Self slot",
    slot: "source Freeze Self slot is absent",
    parameter: "source Freeze changed its unsized, unqualified Self parameter",
};
const AUTOMATIC: EmptyAuto = EmptyAuto {
    shape: "source auto trait requires its exact empty auto declaration",
    self_type: "source auto trait requires its actual Self slot",
    slot: "source auto trait Self slot is absent",
    parameter: "source auto trait changed its unsized, unqualified Self parameter",
};
fn empty_auto(
    rows: &SourceRows,
    headers: &HeaderIndex<'_>,
    header: &s::TraitHeader,
    flags: bool,
    texts: &EmptyAuto,
    work: &mut Work,
) -> Result<(), &'static str> {
    work.charge(8)?;
    if !flags
        || header.region_captures != 0
        || !header.region_bounds.slice(&rows.region_bounds)?.is_empty()
        || header.written_parameters != 0
        || header.canonical_inputs != 0
        || header.declared_inputs != 1
        || !header.members.slice(&rows.members)?.is_empty()
        || !header
            .written_supertraits
            .slice(&rows.clause_indices)?
            .is_empty()
        || headers.scopes().complete_slots(header.scope, work)? != 1
    {
        return Err(texts.shape);
    }
    let Some(s::Type::Parameter(slot)) = rows.types.get(header.self_type.0 as usize) else {
        return Err(texts.self_type);
    };
    let slot = rows.slots.get(slot.0 as usize).ok_or(texts.slot)?;
    if slot.owner != header.self_definition
        || slot.definition != Some(header.self_definition)
        || slot.ordinal != 0
        || slot.index != 0
        || !matches!(
            slot.kind,
            s::ParameterKind::Type {
                sized: s::TypeSizing::MaybeUnsized
            }
        )
    {
        return Err(texts.parameter);
    }
    Ok(())
}

/// The currently admitted owners of a conditional default original.
#[derive(Clone, Copy)]
pub(super) struct DefaultTraits {
    pub(super) drop: Option<DeclarationRef>,
    pub(super) clone_from: Option<DeclarationRef>,
    pub(super) iterator_defaults:
        [Option<DeclarationRef>; LangItem::PROVIDED_ITERATOR_METHODS.len()],
    pub(super) comparisons: [Option<DeclarationRef>; LangItem::COMPARISON_TRAITS.len()],
    pub(super) general: bool,
}
impl DefaultTraits {
    pub(super) fn provided(
        self,
        rows: &SourceRows,
        headers: &HeaderIndex<'_>,
        header: &s::FunctionHeader,
        work: &mut Work,
    ) -> Result<bool, &'static str> {
        let Some(owner) = header.parent.filter(|_| {
            header.constness == Constness::Conditional
                && matches!(header.body, s::FunctionBody::Original(_))
        }) else {
            return Ok(false);
        };
        if self.general {
            return Ok(matches!(
                headers.header(owner, work)?,
                Some(s::HeaderRef::Trait(index))
                    if rows.traits[index as usize].flags.bits() & s::TraitFlags::CONST != 0
            ));
        }
        Ok(self.drop == Some(owner)
            || self.comparisons.contains(&Some(owner))
            || self.clone_from == Some(header.declaration)
            || self.iterator_defaults.contains(&Some(header.declaration)))
    }
}

/// Exact defining mode comes from the original's actual declaration header.
pub(super) fn original_context(
    rows: &SourceRows,
    headers: &HeaderIndex<'_>,
    body: &s::Original,
    work: &mut Work,
    (constant_initializers, bootstrap): (bool, bool),
    runtime_format_bodies: [Option<DeclarationRef>; LangItem::RUNTIME_FORMAT_BODIES.len()],
    default_traits: DefaultTraits,
) -> Result<s::CallContext, &'static str> {
    let mut defining_default = None;
    let context = if constant_initializers
        && let Some(closures) = rows.closures()
        && let Some((_, header)) = closures.header_for_body(body.body)
    {
        if header.constant {
            s::CallContext::ConstDefinition
        } else {
            s::CallContext::Runtime
        }
    } else if constant_initializers
        && rows
            .closures()
            .and_then(|closures| closures.anonymous_for_body(body.body))
            .is_some()
    {
        s::CallContext::ClosedConst
    } else {
        match headers.header(body.declaration, work)? {
            Some(s::HeaderRef::Function(index)) => {
                let function = &rows.functions[index as usize];
                if default_traits.provided(rows, headers, function, work)? {
                    defining_default = function.parent;
                }
                let unchecked_const =
                    constant_initializers && rows.is_unchecked_const_body(body.declaration);
                if constant_initializers && rows.is_comptime(body.declaration) {
                    s::CallContext::ClosedConst
                } else if (function.constness == Constness::Const
                    && !unchecked_const
                    && !runtime_format_bodies.contains(&Some(body.declaration)))
                    || defining_default.is_some()
                {
                    s::CallContext::ConstDefinition
                } else {
                    s::CallContext::Runtime
                }
            }
            Some(s::HeaderRef::Constant(index))
                if constant_initializers
                    && rows.constants()[index as usize].body
                        == s::ConstantBody::Original(body.body) =>
            {
                s::CallContext::ClosedConst
            }
            _ => return Err("source original has no actual callable header"),
        }
    };
    if context != s::CallContext::Runtime {
        constant_calls(
            rows,
            headers,
            body,
            work,
            (constant_initializers, bootstrap),
            defining_default.map(|owner| (owner, default_traits.drop == Some(owner))),
        )?;
    }
    Ok(context)
}

/// Declared constness is data, never permission to call an ordinary target.
fn constant_calls(
    rows: &SourceRows,
    headers: &HeaderIndex<'_>,
    body: &s::Original,
    work: &mut Work,
    (constructors, bootstrap): (bool, bool),
    default: Option<(DeclarationRef, bool)>,
) -> Result<(), &'static str> {
    for request in &body.calls {
        work.charge(3)?;
        let application = rows
            .function_applications
            .get(request.target.0 as usize)
            .ok_or("source const call target application is absent")?;
        if application.declaration.artifact != s::ArtifactRef(0) {
            if bootstrap {
                // Graph admission checks the actual dependency header's constness.
                continue;
            }
            return Err("source const call requires its complete defining target artifact");
        }
        let declaration = application.declaration.declaration;
        match headers.header(declaration, work)? {
            Some(s::HeaderRef::Function(index)) => {
                let target = &rows.functions[index as usize];
                if target.constness != Constness::Const
                    && !conditional_default_call(rows, headers, target, request, default, work)?
                    && !(constructors
                        && conditional_trait_call(rows, headers, target, request, work)?)
                {
                    return Err("source const-definition call requires its actual const target");
                }
            }
            Some(s::HeaderRef::Constructor(_) | s::HeaderRef::Variant(_)) if constructors => {
                if s::Constructor::of((rows.enums(), &rows.declarations), declaration, |row| {
                    headers.header(row, work)
                })?
                .is_none()
                {
                    return Err("source const call target header is absent");
                }
            }
            _ => return Err("source const call target header is absent"),
        }
    }
    Ok(())
}

fn conditional_trait_call(
    rows: &SourceRows,
    headers: &HeaderIndex<'_>,
    target: &s::FunctionHeader,
    request: &s::CallRequest,
    work: &mut Work,
) -> Result<bool, &'static str> {
    let Some(owner) = target.parent.filter(|_| {
        target.constness == Constness::Conditional && request.effect != Constness::Ordinary
    }) else {
        return Ok(false);
    };
    Ok(matches!(
        headers.header(owner, work)?,
        Some(s::HeaderRef::Trait(index))
            if rows.traits[index as usize].flags.bits() & s::TraitFlags::CONST != 0
    ))
}

fn conditional_default_call(
    rows: &SourceRows,
    headers: &HeaderIndex<'_>,
    target: &s::FunctionHeader,
    request: &s::CallRequest,
    default: Option<(DeclarationRef, bool)>,
    work: &mut Work,
) -> Result<bool, &'static str> {
    let Some((owner, drop)) = default.filter(|&(owner, _)| target.parent == Some(owner)) else {
        return Ok(false);
    };
    work.charge(4)?;
    let Some(application) = request
        .method
        .and_then(|row| rows.trait_applications.get(row.0 as usize))
    else {
        return Ok(false);
    };
    let Some(s::HeaderRef::Trait(index)) = headers.header(owner, work)? else {
        return Err("source conditional default call lost its actual trait");
    };
    Ok(target.constness == Constness::Conditional
        && (!drop
            || rows
                .declarations
                .get(target.declaration.0 as usize)
                .is_some_and(|row| row.name.as_deref() == Some("pin_drop")))
        && application.declaration.artifact.0 == 0
        && application.declaration.declaration == owner
        && application.subject == rows.traits[index as usize].self_type
        && (!drop || application.arguments.start == application.arguments.end))
}
