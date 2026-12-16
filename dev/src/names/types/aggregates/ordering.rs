use crate::names::external::VariantHeader;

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
    ) -> TypeId {
        let typed = &mut checker.typed;
        let aggregates = &mut typed.aggregates;
        let owner = aggregates.nominals.len() as u32;
        let ty = typed.types.intern(Shape::Aggregate(
            definition,
            owner,
            List::EMPTY,
            List::EMPTY,
        ));
        typed.definitions[definition.index()] = Some(ty);
        let first = aggregates.variants.len() as u32;
        let field = aggregates.fields.len() as u32;
        let discriminants = NonZeroU32::new(aggregates.discriminants.len() as u32 + 1);
        for (ordinal, (defs, tag)) in variants.into_iter().zip(tags).enumerate() {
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
                aggregates
                    .constructors
                    .insert(def, (ty, first + ordinal as u32));
            }
        }
        aggregates.nominals.push(Nominal {
            source,
            ty,
            variants: first..first + N as u32,
            repr: Repr {
                integer: Some(integer),
                ..Repr::default()
            },
            is_enum: true,
            open_enum: false,
            is_union: false,
            integer_cast: true,
            fieldless: true,
            projected_fields: false,
            copy: true,
            clone: true,
            equality: equality::PARTIAL_EQ | equality::EQ,
            explicit: true,
            discr_start: discriminants,
            constructor: None,
        });
        typed
            .contracts
            .nominals
            .insert(definition, regions::nominals::Nominal::new(0, Vec::new()));
        ty
    }
}
