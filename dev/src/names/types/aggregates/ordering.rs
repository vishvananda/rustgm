use crate::names::external::VariantHeader;
use crate::source::{Missing, output_index};

use super::{
    AggregateDeclarations, Checker, DefId, Form, IntType, List, Nominal, NonZeroU32, Repr, Shape,
    Site, TypeId, Variant, equality, regions,
};

impl AggregateDeclarations {
    pub(in crate::names::types) fn declare_fieldless_library_enum<const N: usize>(
        checker: &mut Checker<'_>,
        definition: DefId,
        source: Site,
        integer: IntType,
        variants: [VariantHeader; N],
        tags: [i128; N],
    ) -> std::result::Result<TypeId, Missing> {
        let typed = &mut checker.typed;
        let aggregates = &mut typed.aggregates;
        let owner = output_index(aggregates.nominals.len())?;
        let ty = typed.types.intern(Shape::Aggregate(
            definition,
            owner,
            List::EMPTY,
            List::EMPTY,
        ));
        typed.definitions[definition.index()] = Some(ty);
        let first = output_index(aggregates.variants.len())?;
        let field = output_index(aggregates.fields.len())?;
        let discriminants = Some(
            NonZeroU32::MIN
                .checked_add(output_index(aggregates.discriminants.len())?)
                .ok_or(Missing("representable aggregate handle"))?,
        );
        for (defs, tag) in variants.into_iter().zip(tags) {
            let variant = output_index(aggregates.variants.len())?;
            aggregates.variants.push(Variant {
                source,
                owner,
                fields: field..field,
                form: Form::Unit,
                expression: None,
            });
            aggregates.discriminants.push(tag.to_le_bytes());
            for def in [defs.value, defs.type_] {
                typed.definitions[def.index()] = Some(ty);
                aggregates.constructors.insert(def, (ty, variant));
            }
        }
        aggregates.nominals.push(Nominal {
            source,
            ty,
            variants: first..output_index(aggregates.variants.len())?,
            repr: Repr {
                integer: Some(integer),
                ..Repr::default()
            },
            is_enum: true,
            variants_info: super::VariantProperties {
                open_enum: false,
                integer_cast: true,
                fieldless: true,
            },
            is_union: false,
            projected_fields: false,
            derives: super::Derives {
                copy: true,
                clone: true,
                equality: equality::PARTIAL_EQ | equality::EQ,
            },
            discriminants: super::Discriminants {
                explicit: true,
                discr_start: discriminants,
            },
            constructor: None,
        });
        typed
            .contracts
            .nominals
            .insert(definition, regions::nominals::Nominal::new(0, Vec::new()));
        Ok(ty)
    }
}
