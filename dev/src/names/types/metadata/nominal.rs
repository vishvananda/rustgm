use super::{
    Checker, DeclarationReader, DefId, Exports, Graph, Kind, List, NonZeroU32, Region, Shape, Site,
    TypeEncoder, TypeId, TypedCrate, WireResult, Writer, aggregates, read_predicates, regions,
    store, types, write_predicates,
};
use crate::literal::number::IntType;
use crate::names::Access;
use crate::names::metadata::wire_index;
use crate::syntax::items::Shape as Form;
use aggregates::{Field, Nominal, Repr, Variant};

impl TypedCrate {
    pub(super) fn write_nominal(
        &self,
        graph: &Graph,
        ty: TypeId,
        exports: &mut Exports,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
    ) -> WireResult<()> {
        let Shape::Aggregate(def, id, regions, arguments) = self.types.get(ty) else {
            return Err("nominal declaration is outside the metadata profile");
        };
        let destructor = self.aggregates.destructors.get(&id).copied();
        let dangles = self.aggregates.may_dangle(id);
        out.byte(u8::from(destructor.is_some()) | (u8::from(dangles.is_some()) << 1));
        if let Some(destructor) = destructor {
            exports.reference(graph, destructor).write(out);
            let arguments = self
                .aggregates
                .drop_arguments
                .get(&id)
                .map_or(&[][..], Box::as_ref);
            out.count(arguments.len())?;
            for &argument in arguments {
                out.word(argument);
            }
            if let Some(dangles) = dangles {
                out.count(dangles.len())?;
                for &slot in dangles {
                    out.word(slot);
                }
            }
        }
        let nominal = &self.aggregates.nominals[id as usize];
        let repr = nominal.repr;
        out.count(self.types.region_lists.get(regions).len())?;
        self.write_nominal_contract(def, arguments != List::EMPTY, graph, exports, encoder, out)?;
        out.byte(repr.c.into());
        out.byte(repr.rust.into());
        let validity = graph
            .source_provider()
            .then(|| self.aggregates.restrictions.get(&id))
            .flatten();
        let non_null = validity.is_some_and(|validity| validity.non_null);
        let start = validity.and_then(|validity| validity.start);
        let end = validity.and_then(|validity| validity.end);
        let limited = repr.simd_limit != 0;
        out.byte(
            u8::from(repr.transparent)
                | (u8::from(non_null) << 1)
                | (u8::from(repr.simd) << 2)
                | (u8::from(limited) << 3)
                | (u8::from(start.is_some()) << 4)
                | (u8::from(end.is_some()) << 5),
        );
        if limited {
            out.word(u32::from(repr.simd_limit));
        }
        if let Some(start) = start {
            out.bits(start);
        }
        if let Some(end) = end {
            out.bits(end);
        }
        for flag in [
            nominal.is_union,
            nominal.variants_info.integer_cast,
            nominal.variants_info.fieldless,
            nominal.derives.copy,
            nominal.derives.clone,
            nominal.projected_fields,
            nominal.discriminants.explicit,
        ] {
            out.byte(flag.into());
        }
        out.byte(nominal.derives.equality);
        out.word(repr.packed);
        out.word(repr.align);
        out.byte(
            repr.integer
                .map(PrimitiveIndex::integer)
                .transpose()?
                .unwrap_or(0),
        );
        out.count(nominal.variants.len())?;
        for variant_id in nominal.variants.clone() {
            let variant = &self.aggregates.variants[variant_id as usize];
            out.byte(match variant.form {
                Form::Unit => 0,
                Form::Tuple => 1,
                Form::Record => 2,
            });
            if nominal.discriminants.explicit {
                out.bits(self.aggregates.discriminant(variant_id));
            }
            out.count(variant.fields.len())?;
            for field in self.aggregates.fields(variant) {
                out.word(encoder.index(&self.types, field.ty));
                out.byte((field.access == Access::PUBLIC).into());
                if let Some(name) = field.name {
                    let file = graph.modules.file(variant.source.file);
                    let mut normalized = String::new();
                    out.string(crate::interner::normalize(
                        file.source.spelling(name.span()),
                        &mut normalized,
                    ))?;
                }
            }
        }
        Ok(())
    }

    fn write_nominal_contract(
        &self,
        def: DefId,
        has_arguments: bool,
        graph: &Graph,
        exports: &mut Exports,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
    ) -> WireResult<()> {
        let Some(contract) = self.contracts.nominals.get(&def) else {
            out.byte(0);
            return Ok(());
        };
        out.byte(1 | (u8::from(!contract.parameter_bounds.is_empty()) << 1));
        out.count(contract.variance.len())?;
        for &variance in &contract.variance {
            out.byte(variance);
        }
        if has_arguments {
            out.count(contract.argument_variance.len())?;
            for &variance in &contract.argument_variance {
                out.byte(variance);
            }
        }
        out.count(contract.bounds.len())?;
        for &(longer, shorter) in &contract.bounds {
            types::write_region(out, longer)?;
            types::write_region(out, shorter)?;
        }
        if !contract.parameter_bounds.is_empty() {
            out.count(contract.parameter_bounds.len())?;
            for &(parameter, shorter) in &contract.parameter_bounds {
                out.word(parameter);
                types::write_region(out, shorter)?;
            }
        }
        write_predicates(&contract.declared, graph, self, exports, encoder, out)
    }
}

impl Checker<'_> {
    pub(super) fn read_nominal(
        &mut self,
        def: DefId,
        ty: TypeId,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<()> {
        let Shape::Aggregate(owner, index, regions, arguments) = self.typed.types.get(ty) else {
            return Err("invalid metadata nominal type");
        };
        if owner != def {
            return Err("invalid metadata nominal owner");
        }
        let destructor_flags = input.row.byte()?;
        if !matches!(destructor_flags, 0 | 1 | 3) {
            return Err("invalid metadata destructor flags");
        }
        if destructor_flags & 1 != 0 {
            let destructor = input.next_item(Kind::Function)?;
            self.typed.aggregates.destructors.insert(index, destructor);
            let count = input.row.count(4)?;
            if count != 0 {
                if count != self.typed.types.arguments.get(arguments).len() {
                    return Err("invalid metadata destructor frame size");
                }
                let mut slots = Vec::with_capacity(count);
                let mut used = vec![false; count];
                for _ in 0..count {
                    let slot = input.row.word()?;
                    let seen = used
                        .get_mut(slot as usize)
                        .ok_or("metadata destructor slot out of bounds")?;
                    if std::mem::replace(seen, true) {
                        return Err("duplicate metadata destructor slot");
                    }
                    slots.push(slot);
                }
                self.typed
                    .aggregates
                    .drop_arguments
                    .insert(index, slots.into_boxed_slice());
            }
            if destructor_flags & 2 != 0 {
                self.read_drop_may_dangle(index, regions, arguments, input)?;
            }
        }
        let arguments = self.typed.types.arguments.get(arguments).len();
        if arguments != self.generics.range(def).len() {
            return Err("invalid metadata nominal generic arity");
        }
        let arity = input.row.word()?;
        if self.typed.types.region_lists.get(regions).len() != arity as usize {
            return Err("invalid metadata nominal lifetime arity");
        }
        if arity != 0 {
            self.typed.contracts.arities.insert(def, arity);
        }
        self.read_nominal_contract(def, arity, arguments, input)?;
        let (c, rust, wrapper) = (
            input.row.boolean()?,
            input.row.boolean()?,
            input.row.byte()?,
        );
        let validity = wrapper & (2 | 16 | 32);
        if wrapper & !63 != 0
            || validity != 0 && !input.work.artifact(input.krate).is_source_provider()
        {
            return Err("invalid metadata nominal representation flags");
        }
        let transparent = wrapper & 1 != 0;
        let simd = wrapper & 4 != 0;
        let simd_limit = if wrapper & 8 != 0 {
            let value = input.row.word()?;
            if !simd || !(1..=u32::from(aggregates::MAX_SIMD_LANES)).contains(&value) {
                return Err("invalid metadata SIMD lane limit");
            }
            u16::try_from(value).map_err(|_| "invalid metadata SIMD lane limit")?
        } else {
            0
        };
        if validity != 0 {
            let start = (wrapper & 16 != 0).then(|| input.row.bits()).transpose()?;
            let end = (wrapper & 32 != 0).then(|| input.row.bits()).transpose()?;
            self.typed.aggregates.restrictions.insert(
                index,
                aggregates::ScalarRestriction {
                    non_null: wrapper & 2 != 0,
                    start,
                    end,
                },
            );
        }
        let is_union = input.row.boolean()?;
        let integer_cast = input.row.boolean()?
            && !self.graph.def(def).members.is_some_and(|scope| {
                self.graph
                    .scope(scope)
                    .flags
                    .has(crate::names::ScopeFlags::FOREIGN_NON_EXHAUSTIVE_VARIANT)
            });
        let fieldless = input.row.boolean()?;
        let copy = input.row.boolean()?;
        let clone = input.row.boolean()?;
        let projected_fields = input.row.boolean()?;
        if projected_fields {
            self.typed.aggregates.has_projected_fields = true;
            self.typed.aggregates.has_unparameterized_projected_fields |= arguments == 0;
        }
        let explicit = input.row.boolean()?;
        let equality = input.row.byte()?;
        let packed = input.row.word()?;
        let align = input.row.word()?;
        let integer = PrimitiveIndex::read_integer(input.row.byte()?)?;
        if simd && (c || rust || transparent || integer.is_some() || is_union) {
            return Err("invalid metadata SIMD representation");
        }
        if (packed != 0 && !packed.is_power_of_two()) || (align != 0 && !align.is_power_of_two()) {
            return Err("invalid metadata nominal alignment");
        }
        let repr = Repr {
            c,
            rust,
            transparent,
            simd,
            simd_limit,
            packed,
            align,
            integer,
        };
        let source = self.metadata_site();
        let is_enum = self.graph.def(def).kind == Kind::Enum;
        let start = wire_index(self.typed.aggregates.variants.len())?;
        let discr_start = if explicit {
            let index = wire_index(self.typed.aggregates.discriminants.len())?;
            Some(
                NonZeroU32::MIN
                    .checked_add(index)
                    .ok_or("metadata discriminant table too large")?,
            )
        } else {
            None
        };
        let variants = input.row.count(5)?;
        if !is_enum && variants != 1 {
            return Err("invalid metadata record variant count");
        }
        for _ in 0..variants {
            let form = match input.row.byte()? {
                0 => Form::Unit,
                1 => Form::Tuple,
                2 => Form::Record,
                _ => return Err("invalid metadata variant form"),
            };
            if explicit {
                self.typed
                    .aggregates
                    .discriminants
                    .push(input.row.bits()?.to_le_bytes());
            }
            let first = wire_index(self.typed.aggregates.fields.len())?;
            let count = input.row.count(5)?;
            if matches!(form, Form::Unit) && count != 0 {
                return Err("invalid metadata unit variant");
            }
            for _ in 0..count {
                let ty = input.ty(&mut self.typed)?;
                let access = if input.row.boolean()? {
                    Access::PUBLIC
                } else {
                    Access::LIBRARY_PRIVATE
                };
                if matches!(form, Form::Record) {
                    let name = input.row.string()?;
                    if self
                        .field_names
                        .entry(wire_index(self.typed.aggregates.variants.len())?)
                        .or_default()
                        .insert(name.into(), wire_index(self.typed.aggregates.fields.len())?)
                        .is_some()
                    {
                        return Err("duplicate metadata field");
                    }
                }
                self.typed.aggregates.fields.push(Field {
                    ty,
                    access,
                    name: None,
                });
            }
            let fields = first..wire_index(self.typed.aggregates.fields.len())?;
            self.typed.aggregates.variants.push(Variant {
                source,
                owner: index,
                fields,
                form,
                expression: None,
            });
        }
        let variants = start..wire_index(self.typed.aggregates.variants.len())?;
        self.typed.aggregates.nominals[index as usize] = Nominal {
            source,
            ty,
            variants,
            repr,
            is_enum,
            variants_info: aggregates::VariantProperties {
                open_enum: is_enum && self.graph.foreign_non_exhaustive(def),
                integer_cast,
                fieldless,
            },
            is_union,
            projected_fields,
            derives: aggregates::Derives {
                copy,
                clone,
                equality,
            },
            discriminants: aggregates::Discriminants {
                explicit,
                discr_start,
            },
            constructor: None,
        };
        if self
            .graph
            .role(crate::names::source_bindings::Role::ManuallyDrop)
            == Some(def)
        {
            self.typed.aggregates.manually_drop_nominal = NonZeroU32::new(index + 1);
        }
        Ok(())
    }

    fn read_drop_may_dangle(
        &mut self,
        nominal: u32,
        regions: List,
        arguments: List,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<()> {
        use super::super::declarations::generics::Argument;

        let regions = self.typed.types.region_lists.get(regions).len();
        let arguments = self.typed.types.arguments.get(arguments);
        let count = input.row.count(4)?;
        if count == 0 || count > regions + arguments.len() {
            return Err("invalid metadata may_dangle count");
        }
        let mut slots = Vec::with_capacity(count);
        for _ in 0..count {
            let slot = input.row.word()?;
            if slots.last().is_some_and(|&previous| previous >= slot)
                || (slot as usize)
                    .checked_sub(regions)
                    .is_some_and(|index| !matches!(arguments.get(index), Some(Argument::Type(_))))
            {
                return Err("invalid metadata may_dangle parameter");
            }
            slots.push(slot);
        }
        self.typed
            .aggregates
            .drop_may_dangle
            .get_or_insert_with(Box::default)
            .insert(nominal, slots.into_boxed_slice());
        Ok(())
    }

    fn read_nominal_contract(
        &mut self,
        def: DefId,
        arity: u32,
        arguments: usize,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<()> {
        let flags = input.row.byte()?;
        if flags == 0 {
            return if arity == 0 && arguments == 0 {
                Ok(())
            } else {
                Err("missing metadata nominal lifetime contract")
            };
        }
        if flags != 1 && flags != 3 {
            return Err("invalid metadata nominal contract flags");
        }
        if input.row.count(1)? != arity as usize {
            return Err("invalid metadata nominal variance count");
        }
        let variance = (0..arity)
            .map(|_| {
                let variance = input.row.byte()?;
                if variance <= 3 {
                    Ok(variance)
                } else {
                    Err("invalid metadata nominal variance")
                }
            })
            .collect::<WireResult<Vec<_>>>()?;
        if arguments != 0 && input.row.count(1)? != arguments {
            return Err("invalid metadata nominal argument variance count");
        }
        let argument_variance = (0..arguments)
            .map(|_| {
                let variance = input.row.byte()?;
                if variance <= 3 {
                    Ok(variance)
                } else {
                    Err("invalid metadata nominal argument variance")
                }
            })
            .collect::<WireResult<Vec<_>>>()?;
        let bounds = (0..input.row.count(2)?)
            .map(|_| {
                Ok((
                    types::read_region(&mut input.row)?,
                    types::read_region(&mut input.row)?,
                ))
            })
            .collect::<WireResult<Vec<_>>>()?;
        let mut parameter_bounds = Vec::new();
        if flags == 3 {
            let parameters = &self.generics.parameters[self.generics.range(def)];
            let count = input.row.count(5)?;
            parameter_bounds.reserve(count);
            for _ in 0..count {
                let parameter = input.row.word()?;
                let shorter = types::read_region(&mut input.row)?;
                if !parameters.get(parameter as usize).is_some_and(|parameter| {
                    matches!(parameter.kind, crate::syntax::items::GenericKind::Type)
                }) || !matches!(shorter, Region::Bound { depth: 0, index } if index < arity)
                {
                    return Err("invalid metadata nominal parameter outlives bound");
                }
                parameter_bounds.push((parameter, shorter));
            }
        }
        let declared = read_predicates(input, &mut self.typed)?;
        self.typed.contracts.nominals.insert(
            def,
            regions::nominals::Nominal {
                declared,
                variance,
                argument_variance,
                bounds,
                parameter_bounds: parameter_bounds.into_boxed_slice(),
            },
        );
        Ok(())
    }
}

impl aggregates::Aggregates {
    pub(super) fn reserve_imported_nominal(&mut self, source: Site) -> WireResult<u32> {
        let index = wire_index(self.nominals.len())?;
        self.nominals.push(Nominal {
            source,
            ty: store::UNIT,
            variants: 0..0,
            repr: Repr::default(),
            is_enum: false,
            variants_info: aggregates::VariantProperties {
                open_enum: false,
                integer_cast: false,
                fieldless: false,
            },
            is_union: false,
            projected_fields: false,
            derives: aggregates::Derives {
                copy: false,
                clone: false,
                equality: 0,
            },
            discriminants: aggregates::Discriminants {
                explicit: false,
                discr_start: None,
            },
            constructor: None,
        });
        Ok(index)
    }
}

struct PrimitiveIndex;

impl PrimitiveIndex {
    fn integer(kind: IntType) -> WireResult<u8> {
        u8::try_from(store::Primitive::Integer(kind).ordinal() + 1)
            .map_err(|_| "invalid metadata integer representation")
    }

    fn read_integer(tag: u8) -> WireResult<Option<IntType>> {
        if tag == 0 {
            return Ok(None);
        }
        match store::Primitive::ALL.get(tag as usize - 1) {
            Some(store::Primitive::Integer(kind)) => Ok(Some(*kind)),
            _ => Err("invalid metadata integer representation"),
        }
    }
}
