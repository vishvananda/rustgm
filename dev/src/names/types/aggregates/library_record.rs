use super::{
    Access, AggregateDeclarations, Checker, DefId, Field, Form, List, Nominal, NonZeroU32, Region,
    Repr, Shape, Site, TypeId, Variant, instances, store,
};
use crate::names::types::regions::nominals;
use crate::source::{Missing, output_index};

impl AggregateDeclarations {
    pub(in crate::names::types) fn declare_range(
        checker: &mut Checker<'_>,
    ) -> std::result::Result<(), Missing> {
        let Some(&(header, source)) = checker.graph.range.as_deref() else {
            return Ok(());
        };
        checker.reserve_library_parameters(header.definition, &[header.element], source)?;
        let element = checker.typed.definition_type(header.element)?;
        Self::declare_library_record(
            checker,
            header.definition,
            source,
            (Repr::default(), false, true),
            List::EMPTY,
            [
                ("start", element, Access::PUBLIC),
                ("end", element, Access::PUBLIC),
            ],
        )?;
        Ok(())
    }

    pub(in crate::names::types) fn declare_manually_drop(
        checker: &mut Checker<'_>,
    ) -> std::result::Result<(), Missing> {
        let Some(&(header, source)) = checker.graph.manually_drop.as_deref() else {
            return Ok(());
        };
        checker.reserve_library_parameters(header.definition, &[header.element], source)?;
        checker.inherit_library_parameters(header.new, header.definition);
        let element = checker.typed.definition_type(header.element)?;
        let owner = output_index(checker.typed.aggregates.nominals.len())?;
        checker.typed.aggregates.manually_drop_nominal = Some(
            NonZeroU32::MIN
                .checked_add(owner)
                .ok_or(Missing("representable aggregate handle"))?,
        );
        Self::declare_library_record(
            checker,
            header.definition,
            source,
            (
                Repr {
                    transparent: true,
                    ..Repr::default()
                },
                true,
                true,
            ),
            List::EMPTY,
            [("value", element, Access::LIBRARY_PRIVATE)],
        )?;
        let crate_data = &mut checker.typed;
        let result = crate_data.definition_type(header.definition)?;
        let types = &mut crate_data.types;
        let parameters = types.lists.intern(&[element]);
        let signature = types.intern(Shape::Function {
            binders: 0,
            parameters,
            result,
            unsafe_: false,
            abi: store::Abi::Rust,
            variadic: false,
        });
        let method = header.new;
        let item = types.intern(Shape::Item(method, signature, List::EMPTY, List::EMPTY));
        crate_data.definitions[method.index()] = Some(item);
        crate_data.templates.insert(
            method,
            instances::Template::new(std::iter::once(header.element)),
        );
        Ok(())
    }

    pub(in crate::names::types) fn declare_slice_cursors(
        checker: &mut Checker<'_>,
    ) -> std::result::Result<(), Missing> {
        let Some(&(headers, source)) = checker.graph.slice_cursors.as_deref() else {
            return Ok(());
        };
        for (mutable, header) in [false, true].into_iter().zip(headers) {
            let nominal = header.nominal;
            checker.reserve_library_parameters(nominal.definition, &[nominal.element], source)?;
            checker
                .typed
                .contracts
                .arities
                .insert(nominal.definition, 1);
            let element = checker.typed.definition_type(nominal.element)?;
            let types = &mut checker.typed.types;
            let region = Region::Bound { depth: 0, index: 0 };
            let regions = types.region_lists.intern(&[region]);
            let slice = types.intern(Shape::Slice(element));
            let rest = types.intern(Shape::Reference(mutable, region, slice));
            if !mutable {
                checker.typed.aggregates.slice_iter_nominal = Some(
                    NonZeroU32::MIN
                        .checked_add(output_index(checker.typed.aggregates.nominals.len())?)
                        .ok_or(Missing("representable aggregate handle"))?,
                );
            }
            Self::declare_library_record(
                checker,
                nominal.definition,
                source,
                (Repr::default(), false, !mutable),
                regions,
                [("value", rest, Access::LIBRARY_PRIVATE)],
            )?;
        }
        Ok(())
    }

    pub(in crate::names::types) fn declare_library_record<const N: usize>(
        checker: &mut Checker<'_>,
        definition: DefId,
        source: Site,
        (repr, copy, clone): (Repr, bool, bool),
        regions: List,
        fields: [(&str, TypeId, Access); N],
    ) -> std::result::Result<(), Missing> {
        let arguments = checker.rigid_arguments(definition)?;
        let typed = &mut checker.typed;
        let aggregates = &mut typed.aggregates;
        let owner = output_index(aggregates.nominals.len())?;
        let args = typed.types.arguments.intern(&arguments);
        let ty = typed
            .types
            .intern(Shape::Aggregate(definition, owner, regions, args));
        typed.definitions[definition.index()] = Some(ty);
        typed.contracts.nominals.insert(
            definition,
            nominals::Nominal::new(u32::from(regions != List::EMPTY), Vec::new()),
        );
        let variant = output_index(aggregates.variants.len())?;
        let first = output_index(aggregates.fields.len())?;
        let names = checker.field_names.entry(variant).or_default();
        for (name, ty, access) in fields {
            names.insert(name.into(), output_index(aggregates.fields.len())?);
            aggregates.fields.push(Field {
                ty,
                access,
                name: None,
            });
        }
        aggregates.variants.push(Variant {
            source,
            owner,
            fields: first..output_index(aggregates.fields.len())?,
            form: Form::Record,
            expression: None,
        });
        aggregates.nominals.push(Nominal {
            source,
            ty,
            variants: variant..output_index(aggregates.variants.len())?,
            repr,
            is_enum: false,
            variants_info: super::VariantProperties {
                open_enum: false,
                integer_cast: false,
                fieldless: false,
            },
            is_union: false,
            projected_fields: false,
            derives: super::Derives {
                copy,
                clone,
                equality: 0,
            },
            discriminants: super::Discriminants {
                explicit: false,
                discr_start: None,
            },
            constructor: None,
        });
        Ok(())
    }
}
