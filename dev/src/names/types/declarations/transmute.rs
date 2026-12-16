use super::super::layout::pointer::MetadataWord;
use super::{Abi, Checker, DefId, Result, Shape, Site, TypeId, TypedCrate, layout};
use crate::fasthash::HashSet;
use crate::syntax::items::GenericKind;

#[derive(Default)]
pub(in crate::names::types) struct TransmuteUses {
    pairs: HashSet<(TypeId, TypeId)>,
    sites: Vec<(Site, TypeId, TypeId)>,
}

impl TransmuteUses {
    pub(in crate::names::types) fn record(&mut self, site: Site, from: TypeId, to: TypeId) {
        if self.pairs.insert((from, to)) {
            self.sites.push((site, from, to));
        }
    }
}

impl Checker<'_> {
    pub(super) fn validate_transmute_declaration(
        &self,
        def: DefId,
        site: Site,
        signature: TypeId,
        const_bodyless: bool,
    ) -> Result<()> {
        let Shape::Function {
            binders,
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
        } = self.typed.types.get(signature)
        else {
            unreachable!();
        };
        let parameters = self.typed.types.lists.get(parameters);
        if !const_bodyless || parameters.len() != 1 {
            return Err(self.error(site, "source transmute requires two types and a const bodyless declaration without captured regions"));
        }
        if binders != 0 || variadic || abi != Abi::Rust || !unsafe_ {
            return Err(self.error(
                site,
                "source transmute requires an unsafe Rust signature without late regions",
            ));
        }
        let own = &self.generics.parameters[self.generics.range(def)];
        if let [from, to] = own
            && [from, to]
                .into_iter()
                .all(|param| matches!(param.kind, GenericKind::Type) && param.sized)
            && self.typed.definitions[from.def.index()] == Some(parameters[0])
            && self.typed.definitions[to.def.index()] == Some(result)
        {
            return Ok(());
        }
        Err(self.error(
            site,
            "source transmute requires its two own Sized type parameters",
        ))
    }

    pub(in crate::names::types) fn validate_transmute_sizes(&mut self) -> Result<()> {
        let Some(uses) = self.transmute_uses.take() else {
            return Ok(());
        };
        let mut work = layout::LayoutWork::default();
        let mut unavailable = Vec::new();
        for (site, from, to) in uses.sites {
            self.prepare_storage_use(from)?;
            self.prepare_storage_use(to)?;
            check_transmute_pair(self, &mut work, &mut unavailable, site, from, to)?;
        }
        Ok(())
    }
}

fn check_transmute_pair(
    checker: &mut Checker<'_>,
    work: &mut layout::LayoutWork,
    unavailable: &mut Vec<TypeId>,
    site: Site,
    from: TypeId,
    to: TypeId,
) -> Result<()> {
    if from == to {
        return Ok(());
    }
    let types = &checker.typed.types;
    let generic = [from, to]
        .into_iter()
        .any(|ty| types.has_parameters(ty) || types.contains_projection(ty));
    if generic {
        let source = checker.typed.transparent_storage(from);
        let target = checker.typed.transparent_storage(to);
        if source == target || pointer_storage_matches(&checker.typed, source, target) {
            return Ok(());
        }
    }
    let mut sizes =
        work.prepare_transmute_roots(&checker.typed, checker.graph, [from, to], unavailable)?;
    if sizes.is_none() && generic && checker.graph.has_source_sysroot() {
        let from = checker.require_invariant_storage(site, from)?;
        let to = checker.require_invariant_storage(site, to)?;
        sizes =
            work.prepare_transmute_roots(&checker.typed, checker.graph, [from, to], unavailable)?;
    }
    match sizes {
        Some((from, to)) if from == to => Ok(()),
        None if generic => Err(checker.error(
            site,
            "constant storage layout requires a closed normalized type",
        )),
        _ => Err(checker.error(
            site,
            "source transmute requires equal source and destination sizes",
        )),
    }
}

fn pointer_storage_matches(crate_data: &TypedCrate, from: TypeId, to: TypeId) -> bool {
    let types = &crate_data.types;
    let pointee = |ty| match types.get(ty) {
        Shape::Reference(_, _, pointee) | Shape::Pointer(_, pointee) => Some(pointee),
        _ => None,
    };
    pointee(from).zip(pointee(to)).is_some_and(|(from, to)| {
        from == to
            || matches!(
                (
                    crate_data.pointee_metadata_word(from),
                    crate_data.pointee_metadata_word(to)
                ),
                (Some(MetadataWord::Thin), Some(MetadataWord::Thin))
                    | (Some(MetadataWord::Length), Some(MetadataWord::Length)),
            )
    })
}
