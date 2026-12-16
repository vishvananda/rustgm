use crate::names::external::{OptionHeader, ResultHeader, VariantHeader};
use crate::names::types::regions::nominals;

use super::{
    Access, AggregateDeclarations, Checker, ConstructorWork, DefId, Field, Form, List, Nominal,
    NonZeroU32, Repr, Shape, Site, Variant,
};

impl Checker<'_> {
    pub(in crate::names::types) fn reserve_library_option(&mut self) {
        if self.for_regions
            && let Some(&(option, source)) = self.graph.external_option.as_deref()
            && self.typed.definitions[option.definition.index()].is_none()
        {
            self.reserve_library_parameters(option.definition, &[option.parameter], source);
            AggregateDeclarations::declare_option(self, option, source);
        }
    }
}

impl AggregateDeclarations {
    pub(in crate::names::types) fn declare_option(
        checker: &mut Checker<'_>,
        option: OptionHeader,
        source: Site,
    ) {
        let owner = checker.typed.aggregates.nominals.len() as u32;
        checker.typed.aggregates.prelude_option = NonZeroU32::new(owner + 1);
        Self::declare_library_enum(
            checker,
            option.definition,
            source,
            [(option.none, None), (option.some, Some(option.parameter))],
        );
    }

    pub(in crate::names::types) fn declare_result(
        checker: &mut Checker<'_>,
        result: ResultHeader,
        source: Site,
    ) {
        let [ok, err] = result.variants;
        let [value, error] = result.parameters;
        Self::declare_library_enum(
            checker,
            result.definition,
            source,
            [(ok, Some(value)), (err, Some(error))],
        );
    }

    fn declare_library_enum(
        checker: &mut Checker<'_>,
        definition: DefId,
        source: Site,
        variants: [(VariantHeader, Option<DefId>); 2],
    ) {
        let arguments = checker.rigid_arguments(definition);
        let typed = &mut checker.typed;
        let aggregates = &mut typed.aggregates;
        let owner = aggregates.nominals.len() as u32;
        let args = typed.types.arguments.intern(&arguments);
        let ty = typed
            .types
            .intern(Shape::Aggregate(definition, owner, List::EMPTY, args));
        typed.definitions[definition.index()] = Some(ty);
        typed
            .contracts
            .nominals
            .insert(definition, nominals::Nominal::new(0, Vec::new()));

        let first = aggregates.variants.len() as u32;
        for (defs, parameter) in variants {
            let field = aggregates.fields.len() as u32;
            let form = if let Some(parameter) = parameter {
                aggregates.fields.push(Field {
                    ty: typed.definitions[parameter.index()].unwrap(),
                    access: Access::PUBLIC,
                    name: None,
                });
                Form::Tuple
            } else {
                Form::Unit
            };
            let variant = aggregates.variants.len() as u32;
            aggregates.variants.push(Variant {
                source,
                owner,
                fields: field..aggregates.fields.len() as u32,
                form,
                expression: None,
            });
            for def in [defs.value, defs.type_] {
                typed.definitions[def.index()] = Some(ty);
                aggregates.constructors.insert(def, (ty, variant));
            }
        }
        aggregates.nominals.push(Nominal {
            source,
            ty,
            variants: first..first + 2,
            repr: Repr::default(),
            is_enum: true,
            open_enum: false,
            is_union: false,
            integer_cast: false,
            fieldless: false,
            projected_fields: false,
            copy: true,
            clone: true,
            equality: 0,
            explicit: false,
            discr_start: None,
            constructor: None,
        });
        let mut inputs = ConstructorWork::default();
        for (index, (defs, parameter)) in variants.into_iter().enumerate() {
            if parameter.is_some() {
                Self::finish_constructor(
                    checker,
                    defs.value,
                    ty,
                    first + index as u32,
                    &mut inputs,
                );
            }
        }
    }
}
