use super::{GenericKind, HashSet, Item, Names, NodeId, Span, Syntax, load};
use crate::syntax::TypeFlavor;

pub(super) fn collect(
    file: &load::File,
    item: &Item,
    names: &mut Names,
    fields: impl Iterator<Item = NodeId>,
) -> Vec<Span> {
    let arena = &file.arena;
    let generics = || {
        arena.children(item.generics).filter_map(|node| {
            let Syntax::Generic(id) = arena.node(file.unwrap(node)?).kind else {
                unreachable!()
            };
            let generic = &arena.items.generics[id as usize];
            matches!(generic.kind, GenericKind::Type).then_some(generic)
        })
    };
    if generics().next().is_none() {
        return Vec::new();
    }
    let mut parameters: Option<HashSet<_>> = None;
    let mut bounds = Vec::new();
    let mut seen = HashSet::default();
    for node in field_types(file, fields) {
        if let Syntax::Path(absolute, segments) = arena.node(node).kind {
            let mut parts = arena.children(segments);
            if !absolute
                && parts.len() > 1
                && let Some(head) = parts.next()
                && matches!(arena.node(head).kind, Syntax::Name)
                && parameters
                    .get_or_insert_with(|| {
                        generics()
                            .filter_map(|generic| {
                                names.find_spelling(file.source.spelling(generic.name))
                            })
                            .collect()
                    })
                    .contains(&file.name(head))
            {
                let span = file.span(node);
                if seen.insert(file.source.spelling(span)) {
                    bounds.push(span);
                }
            }
        }
    }
    bounds
}

// Both projection bounds and field validation must traverse nested
// type arguments without descending into constant expressions.
pub(super) fn field_types(
    file: &load::File,
    fields: impl Iterator<Item = NodeId>,
) -> impl Iterator<Item = NodeId> + '_ {
    let arena = &file.arena;
    let mut work: Vec<_> = fields.collect();
    work.reverse();
    std::iter::from_fn(move || {
        loop {
            let node = work.pop()?;
            let Some(node) = file.unwrap(node) else {
                continue;
            };
            match arena.node(node).kind {
                Syntax::Path(_, segments) => {
                    work.extend(arena.children(segments).rev());
                }
                Syntax::Type(TypeFlavor::Array | TypeFlavor::Pattern, parts) => {
                    work.extend(arena.children(parts).next());
                }
                Syntax::Type(_, parts) | Syntax::TraitType(_, parts) => {
                    work.extend(arena.children(parts).rev());
                }
                Syntax::Applied(base, arguments, result, _) => {
                    work.extend(result);
                    work.extend(arena.children(arguments).rev());
                    work.push(base);
                }
                Syntax::Qualified(ty, trait_path, member) => {
                    work.push(member);
                    work.extend(trait_path);
                    work.push(ty);
                }
                Syntax::Bound(_, _, path, _) | Syntax::Group(path) => work.push(path),
                Syntax::Constraint(path, ty, bounds) => {
                    work.extend(arena.children(bounds).rev());
                    work.extend(ty);
                    work.push(path);
                }
                Syntax::FunctionType(id) => {
                    let function = &arena.items.function_types[id as usize];
                    work.extend(function.result);
                    work.extend(arena.children(function.parameters).rev());
                }
                Syntax::Parameter(_, ty) => work.extend(ty),
                _ => {}
            }
            return Some(node);
        }
    })
}
