use crate::names::external::{OptionHeader, ResultHeader, VariantHeader};
use crate::names::types::regions::nominals;
use crate::source::{Missing, output_index};

use super::{
    Access, AggregateDeclarations, Checker, ConstructorWork, DefId, Field, Form, List, Nominal,
    NonZeroU32, Repr, Shape, Site, Variant,
};

impl Checker<'_> {
    pub(in crate::names::types) fn reserve_library_option(
        &mut self,
    ) -> std::result::Result<(), Missing> {
        if self.flow.regions
            && let Some(&(option, source)) = self.graph.external_option.as_deref()
            && self.typed.definitions[option.definition.index()].is_none()
        {
            self.reserve_library_parameters(option.definition, &[option.parameter], source)?;
            AggregateDeclarations::declare_option(self, option, source)?;
        }
        Ok(())
    }
}

impl AggregateDeclarations {
    pub(in crate::names::types) fn declare_option(
        checker: &mut Checker<'_>,
        option: OptionHeader,
        source: Site,
    ) -> std::result::Result<(), Missing> {
        let owner = output_index(checker.typed.aggregates.nominals.len())?;
        checker.typed.aggregates.prelude_option = Some(
            NonZeroU32::MIN
                .checked_add(owner)
                .ok_or(Missing("representable aggregate handle"))?,
        );
        Self::declare_library_enum(
            checker,
            option.definition,
            source,
            [(option.none, None), (option.some, Some(option.parameter))],
        )?;
        Ok(())
    }

    pub(in crate::names::types) fn declare_result(
        checker: &mut Checker<'_>,
        result: ResultHeader,
        source: Site,
    ) -> std::result::Result<(), Missing> {
        let [ok, err] = result.variants;
        let [value, error] = result.parameters;
        Self::declare_library_enum(
            checker,
            result.definition,
            source,
            [(ok, Some(value)), (err, Some(error))],
        )?;
        Ok(())
    }

    fn declare_library_enum(
        checker: &mut Checker<'_>,
        definition: DefId,
        source: Site,
        variants: [(VariantHeader, Option<DefId>); 2],
    ) -> std::result::Result<(), Missing> {
        let arguments = checker.rigid_arguments(definition)?;
        let typed = &mut checker.typed;
        let aggregates = &mut typed.aggregates;
        let owner = output_index(aggregates.nominals.len())?;
        let args = typed.types.arguments.intern(&arguments);
        let ty = typed
            .types
            .intern(Shape::Aggregate(definition, owner, List::EMPTY, args));
        typed.definitions[definition.index()] = Some(ty);
        typed
            .contracts
            .nominals
            .insert(definition, nominals::Nominal::new(0, Vec::new()));

        let first = output_index(aggregates.variants.len())?;
        for (defs, parameter) in variants {
            let field = output_index(aggregates.fields.len())?;
            let form = if let Some(parameter) = parameter {
                aggregates.fields.push(Field {
                    ty: typed.definitions[parameter.index()]
                        .ok_or(Missing("enum payload parameter"))?,
                    access: Access::PUBLIC,
                    name: None,
                });
                Form::Tuple
            } else {
                Form::Unit
            };
            let variant = output_index(aggregates.variants.len())?;
            aggregates.variants.push(Variant {
                source,
                owner,
                fields: field..output_index(aggregates.fields.len())?,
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
            variants: first..output_index(aggregates.variants.len())?,
            repr: Repr::default(),
            is_enum: true,
            variants_info: super::VariantProperties {
                open_enum: false,
                integer_cast: false,
                fieldless: false,
            },
            is_union: false,
            projected_fields: false,
            derives: super::Derives {
                copy: true,
                clone: true,
                equality: 0,
            },
            discriminants: super::Discriminants {
                explicit: false,
                discr_start: None,
            },
            constructor: None,
        });
        let mut inputs = ConstructorWork::default();
        for (index, (defs, parameter)) in variants.into_iter().enumerate() {
            if parameter.is_some() {
                Self::finish_constructor(
                    checker,
                    defs.value,
                    ty,
                    first
                        .checked_add(output_index(index)?)
                        .ok_or(Missing("library enum variant index"))?,
                    &mut inputs,
                );
            }
        }
        Ok(())
    }
}
