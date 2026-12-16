use super::{Argument, Checker, DefId, Result, Shape, Site, TypeId, store};
use crate::syntax::items::Shape as Form;
use store::List;

impl Checker<'_> {
    // Read the payload of a checked source enum application.
    pub(super) fn source_payload(&self, result: TypeId, expected: DefId) -> Option<(u32, TypeId)> {
        let types = &self.typed.types;
        let Shape::Aggregate(def, nominal, List::EMPTY, arguments) = types.get(result) else {
            return None;
        };
        if def != expected {
            return None;
        }
        let [Argument::Type(item)] = types.arguments.get(arguments) else {
            return None;
        };
        Some((nominal, item.concrete()?))
    }

    pub(super) fn check_payload_variants(
        &mut self,
        site: Site,
        nominal: u32,
        variants: [DefId; 2],
        (wrong_shape, wrong_field): (&'static str, &'static str),
    ) -> Result<()> {
        for def in variants {
            if !self.typed.aggregates.constructors.contains_key(&def) {
                self.demand_imported_declaration(def, site)?;
            }
        }
        let typed = &self.typed;
        let aggregates = &typed.aggregates;
        let declaration = &aggregates.nominals[nominal as usize];
        let invalid = || self.error(site, wrong_shape);
        let Shape::Aggregate(def, ..) = typed.types.get(declaration.ty) else {
            unreachable!()
        };
        let (_, formal) = self
            .source_payload(declaration.ty, def)
            .ok_or_else(invalid)?;
        if !declaration.is_enum || declaration.variants.len() != 2 {
            return Err(invalid());
        }
        for (def, has_payload) in variants.into_iter().zip([true, false]) {
            let &(_, index) = aggregates.constructors.get(&def).ok_or_else(invalid)?;
            let variant = &aggregates.variants[index as usize];
            if variant.owner != nominal || variant.expression.is_some() {
                return Err(invalid());
            }
            let fields =
                &aggregates.fields[variant.fields.start as usize..variant.fields.end as usize];
            let valid = match (has_payload, variant.form, fields) {
                (true, Form::Tuple, [field]) => field.ty == formal,
                (false, Form::Unit, []) => true,
                _ => false,
            };
            if !valid {
                return Err(self.error(site, wrong_field));
            }
        }
        Ok(())
    }
}
