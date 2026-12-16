use std::fmt;
use std::io::{self, Write};

use crate::source::Source;
use crate::syntax::items::{ItemId, ItemKind, Modifier, ModifierId, Visibility};
use crate::syntax::{Arena, Syntax};

use super::{List, Optional, quote};

pub(super) struct Visible(pub(super) Visibility);

impl fmt::Display for Visible {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Visibility::Private => f.write_str("private"),
            Visibility::Public => f.write_str("public"),
            Visibility::Restricted(path) => write!(f, "restricted:{path}"),
        }
    }
}

pub(super) fn write_item(
    out: &mut impl Write,
    source: &Source,
    arena: &Arena,
    id: ItemId,
    modifier: Option<ModifierId>,
) -> io::Result<()> {
    let item = &arena.items.records[id.0 as usize];
    let list = |children| List(arena, children);
    write!(out, "item {}", id.0)?;
    if let Some(modifier) = modifier {
        match arena.items.modifiers[(modifier.0.get() - 1) as usize] {
            Modifier::Final(span) => write!(out, " final {} {}", span.start, span.end)?,
            Modifier::Default(span) => write!(out, " default {} {}", span.start, span.end)?,
            Modifier::ImplRestriction(path) => write!(out, " impl-restricted:{path}")?,
        }
    }
    quote(out, source, item.name)?;
    write!(
        out,
        " {} {} {} ",
        Visible(item.visibility),
        list(item.generics),
        list(item.where_clause)
    )?;
    match &item.kind {
        ItemKind::Function {
            qualifiers,
            parameters,
            result,
            body,
        } => {
            write!(
                out,
                "function {} {} {} {} {} {} {} {}",
                qualifiers.constant,
                qualifiers.asynchronous,
                qualifiers.is_unsafe(),
                qualifiers.is_safe(),
                Optional(qualifiers.abi()),
                list(*parameters),
                Optional(*result),
                Optional(*body)
            )
        }
        ItemKind::Struct(shape, fields) => write!(out, "struct {shape:?} {}", list(*fields)),
        ItemKind::Enum(variants) => write!(out, "enum {}", list(*variants)),
        ItemKind::Union(fields) => write!(out, "union {}", list(*fields)),
        ItemKind::Trait {
            constant,
            unsafe_,
            auto,
            bounds,
            items,
        } => {
            if *constant {
                out.write_all(b"const ")?;
            }
            let prefix = if *auto { "auto trait" } else { "trait" };
            write!(out, "{prefix} {unsafe_} {} {}", list(*bounds), list(*items))
        }
        ItemKind::TraitAlias(bounds) => write!(out, "trait-alias {}", list(*bounds)),
        ItemKind::Impl {
            constant,
            unsafe_,
            negative,
            trait_path,
            target,
            items,
        } => {
            if *constant {
                out.write_all(b"const ")?;
            }
            write!(
                out,
                "impl {unsafe_} {negative} {} {target} {}",
                Optional(*trait_path),
                list(*items)
            )
        }
        ItemKind::Const(ty, value) => write!(out, "const {ty} {}", Optional(*value)),
        ItemKind::Static {
            mutable,
            unsafe_,
            safe,
            ty,
            value,
        } => {
            debug_assert!(!(*unsafe_ && *safe));
            write!(out, "static {mutable} {ty} {}", Optional(*value))
        }
        ItemKind::TypeAlias(bounds, ty) => {
            write!(out, "type-alias {} {}", list(*bounds), Optional(*ty))
        }
        ItemKind::ForeignType(keyword) => {
            debug_assert_eq!(source.spelling(*keyword), "type");
            out.write_all(b"foreign-type")
        }
        // The course text omits the module safety qualifier.
        ItemKind::Module(unsafe_, items) => {
            let _ = unsafe_;
            match items {
                Some(items) => write!(out, "module {}", list(*items)),
                None => out.write_all(b"module external"),
            }
        }
        ItemKind::Use(tree) => write!(out, "use {tree}"),
        ItemKind::ExternCrate(alias) => {
            out.write_all(b"extern-crate")?;
            quote(out, source, *alias)
        }
        ItemKind::ExternBlock(unsafe_, abi, declarations) => {
            write!(
                out,
                "extern-block {unsafe_} {} {}",
                Optional(*abi),
                list(*declarations)
            )
        }
        ItemKind::MacroRules(capture) => write!(out, "macro-rules {capture}"),
        ItemKind::MacroDeclaration(Some(matcher), body) => {
            write!(out, "macro {} {body}", matcher.get() - 1)
        }
        ItemKind::MacroDeclaration(None, body) => write!(out, "macro-arms {body}"),
        ItemKind::MacroInvocation(invocation) => write!(out, "macro-invocation {invocation}"),
    }?;
    out.write_all(b"\n")
}

pub(super) fn write_payload(
    out: &mut impl Write,
    source: &Source,
    arena: &Arena,
    kind: Syntax,
) -> io::Result<()> {
    let list = |children| List(arena, children);
    match kind {
        Syntax::Generic(id) => {
            let generic = &arena.items.generics[id as usize];
            write!(out, "generic {:?}", generic.kind)?;
            quote(out, source, Some(generic.name))?;
            write!(
                out,
                " {} {} {}",
                Optional(generic.ty),
                list(generic.bounds),
                Optional(generic.default)
            )
        }
        Syntax::FunctionType(id) => {
            let f = &arena.items.function_types[id as usize];
            debug_assert!(f.abi.is_none() || f.external);
            write!(
                out,
                "function-type {} {} {} {} {}",
                f.unsafe_,
                Optional(f.abi),
                list(f.binders.unwrap_or_default()),
                list(f.parameters),
                Optional(f.result)
            )
        }
        Syntax::Variant(id) => {
            let variant = &arena.items.variants[id as usize];
            out.write_all(b"variant")?;
            quote(out, source, Some(variant.name))?;
            write!(
                out,
                " {:?} {} {}",
                variant.shape,
                list(variant.fields),
                Optional(variant.discriminant)
            )
        }
        Syntax::UseTree(id) => {
            let tree = &arena.items.use_trees[id as usize];
            write!(
                out,
                "use-tree {} {} {}",
                Optional(tree.prefix),
                list(tree.children),
                tree.glob
            )?;
            quote(out, source, tree.alias.map(|id| arena.node(id).span))
        }
        _ => {
            let (name, vis, ty) = kind
                .field()
                .ok_or(crate::source::Missing("item payload syntax"))?;
            out.write_all(b"field-definition")?;
            quote(out, source, name)?;
            write!(out, " {} {ty}", Visible(vis))
        }
    }
}
