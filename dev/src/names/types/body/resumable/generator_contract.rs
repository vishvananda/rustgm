use super::{Checker, DefId, GeneratorContract, Region, Result, Role, Shape, Site, store};
use store::List;

impl Checker<'_> {
    pub(in crate::names::types) fn require_generator_contract(&mut self, site: Site) -> Result<()> {
        if self.typed.generator_contract.is_none() {
            self.typed.generator_contract = Some(self.check_generator_contract(site)?);
        }
        Ok(())
    }

    fn check_generator_contract(&mut self, site: Site) -> Result<GeneratorContract> {
        let graph = self.graph;
        let (Some(iterator), Some(fused)) =
            (graph.role(Role::Iterator), graph.role(Role::FusedIterator))
        else {
            return Err(self.error(
                site,
                "generator block requires actual Iterator and FusedIterator declarations",
            ));
        };
        let missing = "source iteration requires its actual tagged declarations";
        let (owner, next) =
            self.source_trait_method(site, Role::IteratorNext, (missing, missing))?;
        let (Some(option), Some(some), Some(none)) = (
            graph.role(Role::Option),
            graph.role(Role::OptionSome),
            graph.role(Role::OptionNone),
        ) else {
            return Err(self.error(site, missing));
        };
        if iterator != owner {
            return Err(self.error(site, missing));
        }
        let Some((binders, &[receiver], result)) = self.source_method_signature(next) else {
            return Err(self.error(
                site,
                "source iteration requires an actual safe single-input Rust method",
            ));
        };
        let typed = &self.typed;
        let identity = typed.traits.identities[&iterator];
        if binders != 1 {
            return Err(self.error(site, "iteration method changed its actual lifetime binder"));
        }
        if !matches!(
            typed.types.get(receiver),
            Shape::Reference(true, Region::Bound { depth: 0, index: 0 }, subject)
                if subject == identity.subject
        ) {
            return Err(self.error(site, "Iterator::next requires its mutable Self receiver"));
        }
        let invalid = || {
            self.error(
                site,
                "iteration requires its actual associated type projection",
            )
        };
        let (nominal, item) = self.source_payload(result, option).ok_or_else(invalid)?;
        let Shape::Projection(member, subject, List::EMPTY, List::EMPTY) = typed.types.get(item)
        else {
            return Err(invalid());
        };
        if subject != identity.subject || typed.types.declaring_trait(member) != iterator {
            return Err(invalid());
        }
        let declaration = &typed.aggregates.nominals[nominal as usize];
        let option_source = if graph.def(option).site.is_some() {
            declaration.source
        } else {
            site
        };
        self.check_payload_variants(
            option_source,
            nominal,
            [some, none],
            (
                "source Option physical profile requires two implicit variants",
                "source Option field differs from its actual type formal",
            ),
        )?;
        if !self.fused_refines_iterator(site, fused, iterator)? {
            return Err(self.error(site, "FusedIterator must refine the actual Iterator trait"));
        }
        let typed = &self.typed;
        Ok(GeneratorContract {
            item: member,
            option: typed.definition_type(option)?,
            variants: [some, none].map(|variant| typed.aggregates.constructors[&variant].1),
        })
    }

    fn fused_refines_iterator(
        &mut self,
        site: Site,
        fused: DefId,
        iterator: DefId,
    ) -> Result<bool> {
        let mut pending = vec![fused];
        let mut visited = crate::fasthash::HashSet::default();
        while let Some(definition) = pending.pop() {
            if definition == iterator {
                return Ok(true);
            }
            if !visited.insert(definition) {
                continue;
            }
            if !self.typed.traits.identities.contains_key(&definition) {
                self.demand_imported_declaration(definition, site)?;
            }
            self.require_trait_environment(definition)?;
            let traits = &self.typed.traits;
            let Some(identity) = traits.identities.get(&definition) else {
                continue;
            };
            if let Some(bounds) = traits.supertraits.get(&definition) {
                pending.extend(
                    bounds
                        .iter()
                        .filter(|(_, bound)| bound.subject == identity.subject)
                        .map(|(_, bound)| bound.definition),
                );
            }
        }
        Ok(false)
    }
}
