//! Distinct lexical declarations, generic slots, binders and executable owners.
use super::{Input, Writer, address_read, address_write, g, id, option, range, s};
use crate::support::crates::owner_catalog::{BodyKind, BodyOwner, BodyRef, DeclarationRef};

pub(super) fn declaration_write(
    out: &mut Writer,
    row: &s::Declaration,
) -> Result<(), &'static str> {
    out.u8(match row.definition.kind {
        s::DefinitionKind::Module => 0,
        s::DefinitionKind::Trait => 1,
        s::DefinitionKind::SelfType => 2,
        s::DefinitionKind::Function => 3,
        s::DefinitionKind::TypeParameter => 4,
        s::DefinitionKind::RegionParameter => 5,
        s::DefinitionKind::ValueParameter => 6,
        s::DefinitionKind::Local => 7,
        s::DefinitionKind::Struct => 8,
        s::DefinitionKind::AssociatedType => 9,
        s::DefinitionKind::Enum => 10,
        s::DefinitionKind::Variant => 11,
        s::DefinitionKind::ConstParameter => 12,
        s::DefinitionKind::Constant => 13,
        s::DefinitionKind::TypeAlias => 14,
        s::DefinitionKind::Static => 15,
        s::DefinitionKind::TraitAlias => 16,
        s::DefinitionKind::ForeignType => 17,
        s::DefinitionKind::Primitive => 18,
        s::DefinitionKind::AnonymousConstant => 19,
    })?;
    option(out, row.definition.parent.map(|r| r.0))?;
    id(out, row.ordinal)?;
    out.u8(u8::from(row.name.is_some()))?;
    if let Some(name) = &row.name {
        out.string(name)?;
    }
    out.u8(u8::from(row.public))?;
    id(out, row.sites)?;
    out.u8(u8::from(row.local.is_some()))?;
    if let Some(local) = row.local {
        for value in [local.body.0, local.scope, local.ordinal] {
            id(out, value)?;
        }
    }
    Ok(())
}
pub(super) fn declaration_read(read: &mut Input<'_, '_>) -> Result<s::Declaration, &'static str> {
    let kind = match read.reader.u8()? {
        0 => s::DefinitionKind::Module,
        1 => s::DefinitionKind::Trait,
        2 => s::DefinitionKind::SelfType,
        3 => s::DefinitionKind::Function,
        4 => s::DefinitionKind::TypeParameter,
        5 => s::DefinitionKind::RegionParameter,
        6 => s::DefinitionKind::ValueParameter,
        7 => s::DefinitionKind::Local,
        8 if read.profile.nominals() => s::DefinitionKind::Struct,
        9 if read.profile.compiler_operations() || read.profile.body_nodes() => {
            s::DefinitionKind::AssociatedType
        }
        10 if read.profile.body_nodes() => s::DefinitionKind::Enum,
        11 if read.profile.body_nodes() => s::DefinitionKind::Variant,
        12 if read.profile.body_nodes() => s::DefinitionKind::ConstParameter,
        13 if read.profile.body_nodes() => s::DefinitionKind::Constant,
        14 if read.profile.declaration_policies() => s::DefinitionKind::TypeAlias,
        15 if read.profile.declaration_policies() => s::DefinitionKind::Static,
        16 if read.profile.declaration_policies() => s::DefinitionKind::TraitAlias,
        17 if read.profile.declaration_policies() => s::DefinitionKind::ForeignType,
        18 if read.profile.declaration_policies() => s::DefinitionKind::Primitive,
        19 if read.profile.declaration_policies() => s::DefinitionKind::AnonymousConstant,
        _ => return Err("unknown source declaration kind"),
    };
    Ok(s::Declaration {
        definition: s::Definition {
            kind,
            parent: read.option()?.map(DeclarationRef),
        },
        ordinal: read.id()?,
        name: if read.boolean()? {
            Some(read.string()?)
        } else {
            None
        },
        public: read.boolean()?,
        sites: read.id()?,
        local: if read.boolean()? {
            Some(s::LocalDeclaration {
                body: BodyRef(read.id()?),
                scope: read.id()?,
                ordinal: read.id()?,
            })
        } else {
            None
        },
    })
}
pub(super) fn bodies_write(
    out: &mut Writer,
    rows: &[BodyOwner],
    profile: s::Profile,
) -> Result<(), &'static str> {
    out.u32(rows.len())?;
    for row in rows {
        body_write(out, row, profile)?;
    }
    Ok(())
}

fn body_write(out: &mut Writer, row: &BodyOwner, profile: s::Profile) -> Result<(), &'static str> {
    id(out, row.declaration.0)?;
    option(out, row.parent.map(|r| r.0))?;
    out.u8(match row.kind {
        BodyKind::Function => 0,
        BodyKind::Constant => 1,
        BodyKind::Static => 2,
        BodyKind::Closure => 3,
        BodyKind::Anonymous => 4,
        BodyKind::Async if profile.generated_bodies() => 5,
        BodyKind::Generator if profile.generated_bodies() => 6,
        BodyKind::Coroutine if profile.generated_bodies() => 7,
        BodyKind::Async | BodyKind::Generator | BodyKind::Coroutine => {
            return Err("generated body owners require their complete transport profile");
        }
    })?;
    id(out, row.ordinal)
}
pub(super) fn body_read(read: &mut Input<'_, '_>) -> Result<BodyOwner, &'static str> {
    let declaration = DeclarationRef(read.id()?);
    let parent = read.option()?.map(BodyRef);
    let kind = match read.reader.u8()? {
        0 => BodyKind::Function,
        1 => BodyKind::Constant,
        2 => BodyKind::Static,
        3 => BodyKind::Closure,
        4 => BodyKind::Anonymous,
        5 if read.profile.generated_bodies() => BodyKind::Async,
        6 if read.profile.generated_bodies() => BodyKind::Generator,
        7 if read.profile.generated_bodies() => BodyKind::Coroutine,
        _ => return Err("unknown source body owner kind"),
    };
    Ok(BodyOwner {
        declaration,
        parent,
        kind,
        ordinal: read.id()?,
    })
}
pub(super) fn slot_write(out: &mut Writer, row: &s::ParameterSlot) -> Result<(), &'static str> {
    for value in [row.owner.0, row.ordinal, row.index] {
        id(out, value)?;
    }
    option(out, row.definition.map(|r| r.0))?;
    match row.kind {
        s::ParameterKind::Type { sized } => {
            // Tag 2 is version thirteen's defaulted type slot; tag 0 keeps its bytes.
            out.u8(if row.default.is_some() { 2 } else { 0 })?;
            match sized {
                s::TypeSizing::MaybeUnsized => out.u8(0)?,
                s::TypeSizing::Source(address) => {
                    out.u8(1)?;
                    address_write(out, address)?;
                }
                s::TypeSizing::Bootstrap => out.u8(2)?,
            }
            if let Some(default) = row.default {
                id(out, default.0)?;
            }
        }
        s::ParameterKind::Region if row.default.is_none() => out.u8(1)?,
        s::ParameterKind::Region => return Err("source region slot cannot declare a type default"),
        // Tag 3 is version thirteen's const slot: its type and nothing else.
        s::ParameterKind::Const { ty } if row.default.is_none() => {
            out.u8(3)?;
            id(out, ty.0)?;
        }
        s::ParameterKind::Const { .. } => return Err("source const parameter slot has a default"),
    }
    Ok(())
}
pub(super) fn slot_read(read: &mut Input<'_, '_>) -> Result<s::ParameterSlot, &'static str> {
    let owner = DeclarationRef(read.id()?);
    let ordinal = read.id()?;
    let index = read.id()?;
    let definition = read.option()?.map(DeclarationRef);
    let tag = read.reader.u8()?;
    let kind = match tag {
        0 | 2 if tag == 0 || read.profile.body_nodes() => s::ParameterKind::Type {
            sized: match read.reader.u8()? {
                0 => s::TypeSizing::MaybeUnsized,
                1 => s::TypeSizing::Source(address_read(read)?),
                2 if read.profile.bootstrap_bindings() => s::TypeSizing::Bootstrap,
                _ => return Err("invalid source boolean"),
            },
        },
        1 => s::ParameterKind::Region,
        3 if read.profile.body_nodes() => s::ParameterKind::Const {
            ty: g::TypeRef(read.id()?),
        },
        _ => return Err("unknown source parameter kind"),
    };
    let default = if tag == 2 {
        Some(g::TypeRef(read.id()?))
    } else {
        None
    };
    Ok(s::ParameterSlot {
        owner,
        ordinal,
        index,
        definition,
        kind,
        default,
    })
}
pub(super) fn scope_write(out: &mut Writer, row: &s::ParameterScope) -> Result<(), &'static str> {
    id(out, row.owner.0)?;
    option(out, row.parent.map(|r| r.0))?;
    range(out, row.declared)?;
    id(out, row.captures)
}
pub(super) fn scope_read(read: &mut Input<'_, '_>) -> Result<s::ParameterScope, &'static str> {
    Ok(s::ParameterScope {
        owner: DeclarationRef(read.id()?),
        parent: read.option()?.map(DeclarationRef),
        declared: read.range()?,
        captures: read.id()?,
    })
}
pub(super) fn binder_write(out: &mut Writer, row: &s::Binder) -> Result<(), &'static str> {
    id(out, row.owner.0)?;
    option(out, row.parent.map(|r| r.0))?;
    out.u8(match row.kind {
        s::BinderKind::DeclarationHeader => 0,
        s::BinderKind::OriginalFunction => 1,
        s::BinderKind::PublicFunction => 2,
        s::BinderKind::Clause => 3,
        s::BinderKind::CallableType => 4,
        s::BinderKind::CallSignature { .. } => 5,
        s::BinderKind::DynamicType => 6,
        s::BinderKind::ClosureOriginal { .. } => 7,
        s::BinderKind::AnonymousOriginal { .. } => 8,
    })?;
    if let s::BinderKind::CallSignature { body, value } = row.kind {
        id(out, body.0)?;
        id(out, value)?;
    } else if let s::BinderKind::ClosureOriginal { body }
    | s::BinderKind::AnonymousOriginal { body } = row.kind
    {
        id(out, body.0)?;
    }
    id(out, row.count)
}
pub(super) fn binder_read(read: &mut Input<'_, '_>) -> Result<s::Binder, &'static str> {
    let owner = DeclarationRef(read.id()?);
    let parent = read.option()?.map(g::BinderRef);
    let kind = match read.reader.u8()? {
        0 => s::BinderKind::DeclarationHeader,
        1 => s::BinderKind::OriginalFunction,
        2 => s::BinderKind::PublicFunction,
        3 => s::BinderKind::Clause,
        4 => s::BinderKind::CallableType,
        5 => {
            read.require_calls("unsupported source binder kind")?;
            s::BinderKind::CallSignature {
                body: BodyRef(read.id()?),
                value: read.id()?,
            }
        }
        6 if read.profile.declaration_policies() => s::BinderKind::DynamicType,
        7 if read.profile.declaration_policies() => s::BinderKind::ClosureOriginal {
            body: BodyRef(read.id()?),
        },
        8 if read.profile.declaration_policies() => s::BinderKind::AnonymousOriginal {
            body: BodyRef(read.id()?),
        },
        _ => return Err("unsupported source binder kind"),
    };
    Ok(s::Binder {
        owner,
        parent,
        kind,
        count: read.id()?,
    })
}
pub(super) fn slot_ref_write(out: &mut Writer, row: s::SlotRef) -> Result<(), &'static str> {
    id(out, row.0)
}
pub(super) fn slot_ref_read(read: &mut Input<'_, '_>) -> Result<s::SlotRef, &'static str> {
    Ok(s::SlotRef(read.id()?))
}
pub(super) fn declaration_ref_write(
    out: &mut Writer,
    row: DeclarationRef,
) -> Result<(), &'static str> {
    id(out, row.0)
}
pub(super) fn declaration_ref_read(
    read: &mut Input<'_, '_>,
) -> Result<DeclarationRef, &'static str> {
    Ok(DeclarationRef(read.id()?))
}
