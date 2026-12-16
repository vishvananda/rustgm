use super::{
    Access, AggregateDeclarations, Checker, DefId, Field, Form, List, Nominal, NonZeroU32, Region,
    Repr, Shape, Site, TypeId, Variant, instances, store,
};
use crate::names::types::regions::nominals;

impl AggregateDeclarations {
    pub(in crate::names::types) fn declare_range(checker: &mut Checker<'_>) {
        let Some(&(header, source)) = checker.graph.range.as_deref() else {
            return;
        };
        checker.reserve_library_parameters(header.definition, &[header.element], source);
        let element = checker.typed.definitions[header.element.index()].unwrap();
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
        );
    }

    pub(in crate::names::types) fn declare_manually_drop(checker: &mut Checker<'_>) {
        let Some(&(header, source)) = checker.graph.manually_drop.as_deref() else {
            return;
        };
        checker.reserve_library_parameters(header.definition, &[header.element], source);
        checker.inherit_library_parameters(header.new, header.definition);
        let element = checker.typed.definitions[header.element.index()].unwrap();
        let owner = checker.typed.aggregates.nominals.len() as u32;
        checker.typed.aggregates.manually_drop_nominal = NonZeroU32::new(owner + 1);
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
        );
        let typed = &mut checker.typed;
        let result = typed.definitions[header.definition.index()].unwrap();
        let types = &mut typed.types;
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
        typed.definitions[method.index()] = Some(item);
        typed.templates.insert(
            method,
            instances::Template::new(std::iter::once(header.element)),
        );
    }

    pub(in crate::names::types) fn declare_slice_cursors(checker: &mut Checker<'_>) {
        let Some(&(headers, source)) = checker.graph.slice_cursors.as_deref() else {
            return;
        };
        for (mutable, header) in [false, true].into_iter().zip(headers) {
            let nominal = header.nominal;
            checker.reserve_library_parameters(nominal.definition, &[nominal.element], source);
            checker
                .typed
                .contracts
                .arities
                .insert(nominal.definition, 1);
            let element = checker.typed.definitions[nominal.element.index()].unwrap();
            let types = &mut checker.typed.types;
            let region = Region::Bound { depth: 0, index: 0 };
            let regions = types.region_lists.intern(&[region]);
            let slice = types.intern(Shape::Slice(element));
            let rest = types.intern(Shape::Reference(mutable, region, slice));
            if !mutable {
                checker.typed.aggregates.slice_iter_nominal =
                    NonZeroU32::new(checker.typed.aggregates.nominals.len() as u32 + 1);
            }
            Self::declare_library_record(
                checker,
                nominal.definition,
                source,
                (Repr::default(), false, !mutable),
                regions,
                [("value", rest, Access::LIBRARY_PRIVATE)],
            );
        }
    }

    pub(in crate::names::types) fn declare_library_record<const N: usize>(
        checker: &mut Checker<'_>,
        definition: DefId,
        source: Site,
        (repr, copy, clone): (Repr, bool, bool),
        regions: List,
        fields: [(&str, TypeId, Access); N],
    ) {
        let arguments = checker.rigid_arguments(definition);
        let typed = &mut checker.typed;
        let aggregates = &mut typed.aggregates;
        let owner = aggregates.nominals.len() as u32;
        let args = typed.types.arguments.intern(&arguments);
        let ty = typed
            .types
            .intern(Shape::Aggregate(definition, owner, regions, args));
        typed.definitions[definition.index()] = Some(ty);
        typed.contracts.nominals.insert(
            definition,
            nominals::Nominal::new(u32::from(regions != List::EMPTY), Vec::new()),
        );
        let variant = aggregates.variants.len() as u32;
        let first = aggregates.fields.len() as u32;
        let names = checker.field_names.entry(variant).or_default();
        for (name, ty, access) in fields {
            names.insert(name.into(), aggregates.fields.len() as u32);
            aggregates.fields.push(Field {
                ty,
                access,
                name: None,
            });
        }
        aggregates.variants.push(Variant {
            source,
            owner,
            fields: first..aggregates.fields.len() as u32,
            form: Form::Record,
            expression: None,
        });
        aggregates.nominals.push(Nominal {
            source,
            ty,
            variants: variant..variant + 1,
            repr,
            is_enum: false,
            open_enum: false,
            is_union: false,
            integer_cast: false,
            fieldless: false,
            projected_fields: false,
            copy,
            clone,
            equality: 0,
            explicit: false,
            discr_start: None,
            constructor: None,
        });
    }
}
