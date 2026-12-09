//! Header rows preserve required-body absence and full canonical input boundaries.
use super::{
    BodyRef, DeclarationRef, Input, Writer, address_read, address_write, g, id, option, range, s,
};
use crate::support::{bindings::LangItem, polarity::ImplPolarity};

pub(super) fn trait_write(out: &mut Writer, row: &s::TraitHeader) -> Result<(), &'static str> {
    for value in [
        row.declaration.0,
        row.scope.0,
        row.self_definition.0,
        row.self_type.0,
    ] {
        id(out, value)?;
    }
    out.u16(row.flags.bits())?;
    id(out, row.region_captures)?;
    range(out, row.region_bounds)?;
    range(out, row.inputs)?;
    for value in [
        row.canonical_inputs,
        row.declared_inputs,
        row.written_parameters,
    ] {
        id(out, value)?;
    }
    range(out, row.written_supertraits)?;
    range(out, row.members)
}
pub(super) fn trait_read(read: &mut Input<'_, '_>) -> Result<s::TraitHeader, &'static str> {
    Ok(s::TraitHeader {
        declaration: DeclarationRef(read.id()?),
        scope: DeclarationRef(read.id()?),
        self_definition: DeclarationRef(read.id()?),
        self_type: g::TypeRef(read.id()?),
        flags: {
            let flags = s::TraitFlags::from_bits(read.reader.u16()?)?;
            if flags.bits() & s::TraitFlags::MARKER != 0 && !read.profile.declaration_policies() {
                return Err(
                    "source marker trait requires the version-fourteen declaration profile",
                );
            }
            flags
        },
        region_captures: read.id()?,
        region_bounds: read.range()?,
        inputs: read.range()?,
        canonical_inputs: read.id()?,
        declared_inputs: read.id()?,
        written_parameters: read.id()?,
        written_supertraits: read.range()?,
        members: read.range()?,
    })
}
pub(super) fn implementation_write(
    out: &mut Writer,
    row: &s::ImplHeader,
) -> Result<(), &'static str> {
    for value in [row.self_definition.0, row.scope.0, row.self_type.0] {
        id(out, value)?;
    }
    option(out, row.trait_application.map(|r| r.0))?;
    let provenance = match row.provenance {
        s::ImplProvenance::Ordinary => 0,
        s::ImplProvenance::CorePrimitiveInherent => 2,
        s::ImplProvenance::BuiltinDerived => 4,
    };
    out.bytes(&[
        u8::from(row.unsafe_) | provenance,
        u8::from(row.constant),
        row.polarity as u8,
    ])?;
    id(out, row.region_captures)?;
    range(out, row.region_bounds)?;
    range(out, row.inputs)?;
    id(out, row.declared_inputs)?;
    range(out, row.members)
}
pub(super) fn implementation_read(read: &mut Input<'_, '_>) -> Result<s::ImplHeader, &'static str> {
    let self_definition = DeclarationRef(read.id()?);
    let scope = DeclarationRef(read.id()?);
    let self_type = g::TypeRef(read.id()?);
    let trait_application = read.option()?.map(s::TraitApplicationRef);
    let flags = read.reader.u8()?;
    let provenance = match flags {
        0 | 1 => s::ImplProvenance::Ordinary,
        2 if read.profile.declaration_policies() => s::ImplProvenance::CorePrimitiveInherent,
        4 | 5 if read.profile.declaration_policies() => s::ImplProvenance::BuiltinDerived,
        _ => return Err("invalid source implementation flags"),
    };
    Ok(s::ImplHeader {
        self_definition,
        scope,
        self_type,
        trait_application,
        unsafe_: flags & 1 != 0,
        provenance,
        constant: read.boolean()?,
        polarity: match read.reader.u8()? {
            0 => ImplPolarity::Positive,
            1 => ImplPolarity::Negative,
            2 if read.profile.declaration_policies() => ImplPolarity::Reservation,
            _ => return Err("invalid source boolean"),
        },
        region_captures: read.id()?,
        region_bounds: read.range()?,
        inputs: read.range()?,
        declared_inputs: read.id()?,
        members: read.range()?,
    })
}
const HAS_RECEIVER: u8 = 1;
const HAS_WRITTEN_SIGNATURE: u8 = 2;

#[derive(Default)]
pub(super) struct FunctionExtras {
    pub intrinsics: Vec<s::DeclaredIntrinsic>,
    pub policies: Vec<s::FunctionPolicy>,
    pub written: Vec<s::WrittenSignature>,
}

pub(super) fn functions_write(
    out: &mut Writer,
    rows: &[s::FunctionHeader],
    cold: &s::ColdColumns,
) -> Result<(), &'static str> {
    out.u32(rows.len())?;
    let mut intrinsics = cold.declared_intrinsics.iter().peekable();
    let mut policies = cold.function_policies.iter().peekable();
    let mut written = cold.written_signatures.iter().peekable();
    for row in rows {
        let intrinsic = intrinsics
            .next_if(|entry| entry.declaration == row.declaration)
            .copied();
        let policy = policies
            .next_if(|entry| entry.declaration == row.declaration)
            .map(|entry| entry.kind);
        let signature = written
            .next_if(|entry| entry.declaration == row.declaration)
            .map(|entry| entry.signature);
        function_write(out, row, intrinsic, policy, signature)?;
    }
    if intrinsics.next().is_some() {
        return Err("source declared intrinsic has no function header in order");
    }
    if policies.next().is_some() {
        return Err("source function policy declaration has no function header in order");
    }
    if written.next().is_some() {
        return Err("source written signature has no function header in order");
    }
    Ok(())
}
fn function_write(
    out: &mut Writer,
    row: &s::FunctionHeader,
    intrinsic: Option<s::DeclaredIntrinsic>,
    policy: Option<s::FunctionPolicyKind>,
    written: Option<g::Signature>,
) -> Result<(), &'static str> {
    id(out, row.declaration.0)?;
    id(out, row.scope.0)?;
    option(out, row.parent.map(|r| r.0))?;
    super::recipe_columns::signature_write(out, row.callable)?;
    super::recipe_columns::signature_write(out, row.original)?;
    id(out, row.regions.total)?;
    id(out, row.regions.captures)?;
    for bounds in [
        row.regions.early,
        row.regions.late,
        row.regions.bounds,
        row.inputs,
    ] {
        range(out, bounds)?;
    }
    id(out, row.declared_inputs)?;
    range(out, row.formals)?;
    let flags = (u8::from(row.receiver.is_some()) * HAS_RECEIVER)
        | (u8::from(written.is_some()) * HAS_WRITTEN_SIGNATURE);
    out.u8(flags)?;
    if let Some(receiver) = row.receiver {
        for value in [receiver.formal, receiver.base.0, receiver.references] {
            id(out, value)?;
        }
        out.u8(u8::from(receiver.mutable_binding))?;
    }
    if let Some(written) = written {
        super::recipe_columns::signature_write(out, written)?;
    }
    match policy {
        Some(s::FunctionPolicyKind::Comptime) => {
            if row.constness != crate::support::constness::Constness::Const {
                return Err("source comptime declaration requires const effect");
            }
            out.u8(3)?;
        }
        Some(s::FunctionPolicyKind::UncheckedConstBody) => {
            if row.constness != crate::support::constness::Constness::Const
                || !matches!(row.body, s::FunctionBody::Original(_))
            {
                return Err(
                    "source unchecked const-body policy requires a const function with an original body",
                );
            }
            out.u8(4)?;
        }
        None => super::recipe_columns::effect_write(out, row.constness)?,
    }
    if let Some(intrinsic) = intrinsic {
        return match row.body {
            s::FunctionBody::Absent if !intrinsic.source_fallback => out.u8(9),
            s::FunctionBody::Original(body) => {
                out.u8(if intrinsic.source_fallback { 11 } else { 10 })?;
                id(out, body.0)
            }
            _ => Err("source declared intrinsic changed its body kind"),
        };
    }
    match row.body {
        s::FunctionBody::CompilerOperation(reference) => {
            out.u8(2)?;
            id(out, reference.0)
        }
        s::FunctionBody::Absent => out.u8(0),
        s::FunctionBody::Intrinsic(operation) => out.u8(3 + operation as u8),
        s::FunctionBody::Original(body) => {
            out.u8(1)?;
            id(out, body.0)
        }
        s::FunctionBody::GeneratedAsync(body) => {
            out.u8(12)?;
            id(out, body.0)
        }
        s::FunctionBody::GeneratedResumable { body, kind } => {
            out.u8(match kind {
                s::ResumableKind::Iterator => 13,
                s::ResumableKind::Coroutine => 14,
            })?;
            id(out, body.0)
        }
    }
}
pub(super) fn function_read(
    read: &mut Input<'_, '_>,
    extras: &mut FunctionExtras,
) -> Result<s::FunctionHeader, &'static str> {
    let declaration = DeclarationRef(read.id()?);
    let scope = DeclarationRef(read.id()?);
    let parent = read.option()?.map(DeclarationRef);
    let callable = super::recipe_columns::signature_read(read)?;
    let original = super::recipe_columns::signature_read(read)?;
    let regions = s::RegionScheme {
        total: read.id()?,
        captures: read.id()?,
        early: read.range()?,
        late: read.range()?,
        bounds: read.range()?,
    };
    let inputs = read.range()?;
    let declared_inputs = read.id()?;
    let formals = read.range()?;
    let flags = read.reader.u8()?;
    let admitted = if read.profile.declaration_policies() {
        HAS_RECEIVER | HAS_WRITTEN_SIGNATURE
    } else {
        HAS_RECEIVER
    };
    if flags & !admitted != 0 {
        return Err("invalid source function header flags");
    }
    let receiver = if flags & HAS_RECEIVER != 0 {
        Some(s::Receiver {
            formal: read.id()?,
            base: g::TypeRef(read.id()?),
            references: read.id()?,
            mutable_binding: read.boolean()?,
        })
    } else {
        None
    };
    if flags & HAS_WRITTEN_SIGNATURE != 0 {
        let signature = super::recipe_columns::signature_read(read)?;
        read.reserve(size_of::<s::WrittenSignature>())?;
        extras.written.push(s::WrittenSignature {
            declaration,
            signature,
        });
    }
    let (constness, policy) = super::recipe_columns::function_effect_read(
        read,
        "source callable effect requires a wider source profile",
    )?;
    if let Some(kind) = policy {
        read.reserve(size_of::<s::FunctionPolicy>())?;
        extras
            .policies
            .push(s::FunctionPolicy { declaration, kind });
    }
    let body = function_body_read(read, extras, declaration)?;
    Ok(s::FunctionHeader {
        declaration,
        scope,
        parent,
        callable,
        original,
        regions,
        inputs,
        declared_inputs,
        formals,
        receiver,
        constness,
        body,
    })
}
fn function_body_read(
    read: &mut Input<'_, '_>,
    extras: &mut FunctionExtras,
    declaration: DeclarationRef,
) -> Result<s::FunctionBody, &'static str> {
    Ok(match read.reader.u8()? {
        2 if read.profile.compiler_operations() => {
            s::FunctionBody::CompilerOperation(s::CompilerOperationRef(read.id()?))
        }
        0 => s::FunctionBody::Absent,
        1 => s::FunctionBody::Original(BodyRef(read.id()?)),
        tag @ 3..=8 if read.profile.declaration_policies() => {
            s::FunctionBody::Intrinsic(s::BodylessIntrinsic::ALL[usize::from(tag - 3)])
        }
        9 if read.profile.declaration_policies() => {
            read.reserve(size_of::<s::DeclaredIntrinsic>())?;
            extras.intrinsics.push(s::DeclaredIntrinsic {
                declaration,
                source_fallback: false,
            });
            s::FunctionBody::Absent
        }
        tag @ (10 | 11) if read.profile.declaration_policies() => {
            let body = BodyRef(read.id()?);
            read.reserve(size_of::<s::DeclaredIntrinsic>())?;
            extras.intrinsics.push(s::DeclaredIntrinsic {
                declaration,
                source_fallback: tag == 11,
            });
            s::FunctionBody::Original(body)
        }
        12 if read.profile.generated_bodies() => {
            s::FunctionBody::GeneratedAsync(BodyRef(read.id()?))
        }
        tag @ (13 | 14) if read.profile.generated_bodies() => s::FunctionBody::GeneratedResumable {
            body: BodyRef(read.id()?),
            kind: if tag == 13 {
                s::ResumableKind::Iterator
            } else {
                s::ResumableKind::Coroutine
            },
        },
        _ => return Err("invalid source required/provided body tag"),
    })
}
pub(super) fn formal_write(out: &mut Writer, row: &s::Formal) -> Result<(), &'static str> {
    option(out, row.declaration.map(|r| r.0))?;
    id(out, row.ordinal)
}
pub(super) fn formal_read(read: &mut Input<'_, '_>) -> Result<s::Formal, &'static str> {
    Ok(s::Formal {
        declaration: read.option()?.map(DeclarationRef),
        ordinal: read.id()?,
    })
}
pub(super) fn member_write(out: &mut Writer, row: &s::MemberLink) -> Result<(), &'static str> {
    out.u8(u8::from(row.trait_member.is_some()))?;
    if let Some(member) = row.trait_member {
        address_write(out, member)?;
    }
    option(out, row.implementation.map(|r| r.0))
}
pub(super) fn member_read(read: &mut Input<'_, '_>) -> Result<s::MemberLink, &'static str> {
    Ok(s::MemberLink {
        trait_member: if read.boolean()? {
            Some(address_read(read)?)
        } else {
            None
        },
        implementation: read.option()?.map(DeclarationRef),
    })
}
pub(super) fn conversion_role_write(
    out: &mut Writer,
    row: &s::RoleBinding,
) -> Result<(), &'static str> {
    if matches!(
        row.role,
        LangItem::Future
            | LangItem::FutureOutput
            | LangItem::FuturePoll
            | LangItem::AsyncDropInPlace
    ) {
        out.u8(match row.role {
            LangItem::Future => 10,
            LangItem::FutureOutput => 11,
            LangItem::FuturePoll => 12,
            _ => 13,
        })?;
        address_write(out, row.declaration)
    } else if row.role == LangItem::From {
        out.u8(9)?;
        address_write(out, row.declaration)
    } else {
        role_write(out, row)
    }
}
/// Profile-local compact IDs, independent of the compiler's `LangItem` order.
const fn ordinary_id(role: LangItem) -> Option<u8> {
    match role {
        LangItem::Sized => Some(0),
        LangItem::MetaSized => Some(1),
        LangItem::PointeeSized => Some(2),
        LangItem::LegacyReceiver => Some(3),
        LangItem::Clone => Some(4),
        LangItem::CloneFn => Some(5),
        LangItem::Copy => Some(6),
        LangItem::Destruct => Some(7),
        LangItem::Freeze => Some(8),
        _ => None,
    }
}
/// Version thirteen's escape tag: the pinned `lang` spelling follows.
const SPELLED_ROLE: u8 = 255;
/// A format bound on one spelling, not a ledger: the longest pinned name is 38 bytes.
const MAX_ROLE_SPELLING: usize = 64;
pub(super) fn role_write(out: &mut Writer, row: &s::RoleBinding) -> Result<(), &'static str> {
    out.u8(ordinary_id(row.role).ok_or("source role requires a wider source profile")?)?;
    address_write(out, row.declaration)
}
/// Version thirteen keeps the version-ten compact IDs byte-for-byte and spells
/// every other role; a compact role is never spelled.
fn language_role_write(out: &mut Writer, row: &s::RoleBinding) -> Result<(), &'static str> {
    match ordinary_id(row.role) {
        Some(id) => out.u8(id)?,
        None if row.role == LangItem::From => out.u8(9)?,
        None => {
            out.u8(SPELLED_ROLE)?;
            out.string(
                row.role
                    .spelling()
                    .ok_or("source role has no stable language spelling")?,
            )?;
        }
    }
    address_write(out, row.declaration)
}
fn spelled_role(read: &mut Input<'_, '_>) -> Result<LangItem, &'static str> {
    let role = LangItem::from_name(read.reader.text(MAX_ROLE_SPELLING)?)
        .ok_or("unknown source language role spelling")?;
    if ordinary_id(role).is_some() || role == LangItem::From {
        return Err("source language role spelling replaces its compact role ID");
    }
    Ok(role)
}
/// Version thirteen's diagnostic identity tag: the closed table's spelling
/// follows. Only the role table of a language profile carries it.
const SPELLED_DIAGNOSTIC: u8 = 254;
/// A format bound on one diagnostic spelling.
const MAX_DIAGNOSTIC_SPELLING: usize = 64;
/// Version thirteen's role table: every language row, then each diagnostic
/// identity row. Without a diagnostic row the bytes are the earlier table's.
pub(super) fn language_roles_write(
    out: &mut Writer,
    roles: &[s::RoleBinding],
    diagnostics: &[s::DiagnosticBinding],
) -> Result<(), &'static str> {
    out.u32(
        roles
            .len()
            .checked_add(diagnostics.len())
            .ok_or("source role table overflow")?,
    )?;
    for row in roles {
        language_role_write(out, row)?;
    }
    for row in diagnostics {
        out.u8(SPELLED_DIAGNOSTIC)?;
        out.string(row.role.spelling())?;
        address_write(out, row.declaration)?;
    }
    Ok(())
}
/// The language rows of a version-thirteen role table; its diagnostic rows,
/// which must follow every language row, are appended to `diagnostics`.
pub(super) fn language_roles_read(
    read: &mut Input<'_, '_>,
    diagnostics: &mut Vec<s::DiagnosticBinding>,
) -> Result<Vec<s::RoleBinding>, &'static str> {
    let count = read
        .reader
        .count(crate::support::crates::MAX_COMPONENTS, 9)?;
    read.reader.atoms(count)?;
    read.reserve(count.saturating_mul(size_of::<s::RoleBinding>()))?;
    let mut roles = Vec::with_capacity(count);
    for _ in 0..count {
        let tag = read.reader.u8()?;
        if tag == SPELLED_DIAGNOSTIC {
            let role = s::DiagnosticRole::from_spelling(read.reader.text(MAX_DIAGNOSTIC_SPELLING)?)
                .ok_or("unknown source diagnostic identity spelling")?;
            if role.pointer_arity().is_some() && !read.profile.checked_calls() {
                return Err(
                    "pointer diagnostic identities require checked calls version seventeen",
                );
            }
            read.reserve(size_of::<s::DiagnosticBinding>())?;
            diagnostics.push(s::DiagnosticBinding {
                role,
                declaration: address_read(read)?,
            });
        } else if !diagnostics.is_empty() {
            return Err("source language role follows a diagnostic identity");
        } else {
            roles.push(tagged_role_read(read, tag)?);
        }
    }
    Ok(roles)
}
pub(super) fn role_read(read: &mut Input<'_, '_>) -> Result<s::RoleBinding, &'static str> {
    let tag = read.reader.u8()?;
    tagged_role_read(read, tag)
}
fn tagged_role_read(read: &mut Input<'_, '_>, tag: u8) -> Result<s::RoleBinding, &'static str> {
    let role = match tag {
        0 => LangItem::Sized,
        1 => LangItem::MetaSized,
        2 => LangItem::PointeeSized,
        3 => LangItem::LegacyReceiver,
        4 => LangItem::Clone,
        5 => LangItem::CloneFn,
        6 => LangItem::Copy,
        tag @ (7 | 8) => {
            if !read.profile.unconditional_callables() {
                read.require_provided("unknown source function role ID")?;
            }
            if tag == 7 {
                LangItem::Destruct
            } else {
                LangItem::Freeze
            }
        }
        9 if read.profile.conversion_roles() => LangItem::From,
        10 if read.profile.compiler_operations() => LangItem::Future,
        11 if read.profile.compiler_operations() => LangItem::FutureOutput,
        12 if read.profile.compiler_operations() => LangItem::FuturePoll,
        13 if read.profile.compiler_operations() => LangItem::AsyncDropInPlace,
        SPELLED_ROLE if read.profile.body_nodes() => spelled_role(read)?,
        _ => return Err("unknown source function role ID"),
    };
    Ok(s::RoleBinding {
        role,
        declaration: address_read(read)?,
    })
}

#[cfg(test)]
#[path = "../../../../../tests/invariants/converted_roles.rs"]
mod tests;
