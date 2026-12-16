use super::declarations::{
    generics::{Argument, ConstArgument},
    traits::Application,
};
use super::layout::OffsetStep;
use super::store::{List, Primitive, Shape};
use super::{Checker, DefId, Graph, Result, Site, TypeId, TypedCrate, Types, aggregates};
use crate::literal::number::IntType;
use crate::names::source_bindings::Role;
use crate::names::{Key, ModuleId, NameId, Namespace};
use crate::syntax::items::Shape as Form;

#[derive(Clone, Copy)]
pub(super) enum FieldIndex {
    Tuple(u32),
    Nominal(u32),
}

#[derive(Clone, Copy)]
pub(super) struct RepresentedField {
    pub(super) base: TypeId,
    pub(super) step: OffsetStep,
    pub(super) ty: TypeId,
}

impl aggregates::Aggregates {
    pub(super) fn field_at(
        &self,
        types: &Types,
        base: TypeId,
        step: OffsetStep,
    ) -> Option<(FieldIndex, TypeId)> {
        match types.get(base) {
            Shape::Aggregate(_, nominal, ..) => {
                let variant = self.variants(nominal).get(step.variant as usize)?;
                let field = variant
                    .fields
                    .start
                    .checked_add(step.field)
                    .filter(|field| variant.fields.contains(field))?;
                Some((FieldIndex::Nominal(field), self.field_type(base, field)))
            }
            Shape::Tuple(elements) if step.variant == 0 => {
                let ty = *types.lists.get(elements).get(step.field as usize)?;
                Some((FieldIndex::Tuple(step.field), ty))
            }
            _ => None,
        }
    }
}

impl TypedCrate {
    pub(super) fn field_representation(
        &self,
        graph: &Graph,
        repr: TypeId,
    ) -> Option<(TypeId, OffsetStep)> {
        let Shape::Aggregate(owner, _, _, arguments) = self.types.get(repr) else {
            return None;
        };
        if graph.role(Role::FieldRepresentingType) != Some(owner) {
            return None;
        }
        let [
            Argument::Type(base),
            Argument::Const(variant),
            Argument::Const(field),
        ] = *self.types.arguments.get(arguments)
        else {
            return None;
        };
        let base = base.concrete()?;
        let step = OffsetStep {
            variant: field_ordinal(variant)?,
            field: field_ordinal(field)?,
        };
        Some((base, step))
    }

    pub(super) fn represented_field(
        &self,
        graph: &Graph,
        repr: TypeId,
    ) -> Option<RepresentedField> {
        let (base, step) = self.field_representation(graph, repr)?;
        let (_, ty) = self.aggregates.field_at(&self.types, base, step)?;
        Some(RepresentedField { base, step, ty })
    }

    pub(super) fn implemented_field(
        &self,
        graph: &Graph,
        repr: TypeId,
    ) -> Option<RepresentedField> {
        let field = self.represented_field(graph, repr)?;
        let unpacked_struct = match self.types.get(field.base) {
            Shape::Tuple(_) => true,
            Shape::Aggregate(_, nominal, ..) => {
                let nominal = &self.aggregates.nominals[nominal as usize];
                !nominal.is_enum && !nominal.is_union && nominal.repr.packed == 0
            }
            _ => false,
        };
        (unpacked_struct && self.types.sized(field.base) && self.types.sized(field.ty))
            .then_some(field)
    }
}

impl Checker<'_> {
    pub(super) fn named_variant(
        &mut self,
        site: Site,
        def: DefId,
        name: NameId,
        module: ModuleId,
        namespace: Namespace,
    ) -> Result<Option<DefId>> {
        let graph = self.graph;
        let Some(scope) = graph.def(def).members else {
            return Ok(None);
        };
        let Some(selected) = graph.binding(Key {
            context: 0,
            scope,
            name,
            namespace,
        }) else {
            return Ok(None);
        };
        if selected.ambiguous || !graph.allows(selected.access, module) {
            return Ok(None);
        }
        if !self
            .typed
            .aggregates
            .constructors
            .contains_key(&selected.def)
            && graph.def(selected.def).site.is_none()
        {
            // Resolving through an alias can discover an imported variant
            // after the initial metadata demands have been processed.
            self.demand_imported_declaration(selected.def, site)?;
        }
        Ok(self
            .typed
            .aggregates
            .constructors
            .contains_key(&selected.def)
            .then_some(selected.def))
    }

    pub(super) fn field_by_name(&mut self, variant: u32, name: &str) -> Option<u32> {
        let mut normalized = String::new();
        let name = crate::interner::normalize(name, &mut normalized);
        let aggregates = &self.typed.aggregates;
        let variant_info = aggregates.variants.get(variant as usize)?;
        let fields = variant_info.fields.clone();
        match variant_info.form {
            Form::Tuple => name
                .parse::<u32>()
                .ok()
                .and_then(|index| fields.start.checked_add(index))
                .filter(|index| fields.contains(index)),
            Form::Record => {
                if let Some(index) = self.field_names.get(&variant) {
                    return index.get(name).copied();
                }
                let file = self.graph.modules.file(variant_info.source.file);
                let mut normalized_field = String::new();
                if fields.len() <= 8 {
                    fields.into_iter().find(|&index| {
                        aggregates.fields[index as usize].name.is_some_and(|span| {
                            crate::interner::normalize(
                                file.source.spelling(span.span()),
                                &mut normalized_field,
                            ) == name
                        })
                    })
                } else {
                    let index = self.field_names.entry(variant).or_insert_with(|| {
                        fields
                            .filter_map(|index| {
                                let field = aggregates.fields[index as usize].name?;
                                Some((
                                    Box::from(crate::interner::normalize(
                                        file.source.spelling(field.span()),
                                        &mut normalized_field,
                                    )),
                                    index,
                                ))
                            })
                            .collect()
                    });
                    index.get(name).copied()
                }
            }
            Form::Unit => None,
        }
    }

    pub(super) fn builtin_field(
        &mut self,
        site: Site,
        goal: Application,
    ) -> Result<Option<RepresentedField>> {
        if self.graph.role(Role::Field) != Some(goal.definition)
            || goal.arguments != List::EMPTY
            || goal.lifetimes != List::EMPTY
        {
            return Ok(None);
        }
        let Some((base, step)) = self.typed.field_representation(self.graph, goal.subject) else {
            return Ok(None);
        };
        self.prepare_reflected_field(site, base, step)?;
        Ok(self.typed.implemented_field(self.graph, goal.subject))
    }

    pub(super) fn prepare_reflected_field(
        &mut self,
        site: Site,
        base: TypeId,
        step: OffsetStep,
    ) -> Result<()> {
        if let Shape::Aggregate(_, nominal, ..) = self.typed.types.get(base) {
            self.require_nominal_fields(nominal, site)?;
            self.prepare_const_value_fields(base)?;
            if let Some((FieldIndex::Nominal(field), _)) =
                self.typed
                    .aggregates
                    .field_at(&self.typed.types, base, step)
                && self.typed.aggregates.has_applied_fields(base)
            {
                self.resolve_applied_field(site, base, field)?;
            }
        }
        Ok(())
    }

    pub(super) fn concrete_field_representation(
        &mut self,
        site: Site,
        base: TypeId,
        step: OffsetStep,
    ) -> Result<TypeId> {
        let role = self
            .graph
            .role(Role::FieldRepresentingType)
            .ok_or_else(|| {
                self.error(
                    site,
                    "type reflection requires the field representing type language item",
                )
            })?;
        if self.typed.definitions[role.index()].is_none() && self.graph.def(role).site.is_none() {
            self.demand_imported_declaration(role, site)?;
        }
        let types = &mut self.typed.types;
        let Some(Shape::Aggregate(_, nominal, ..)) =
            self.typed.definitions[role.index()].map(|ty| types.get(ty))
        else {
            return Err(self.error(site, "field representing type has no nominal declaration"));
        };
        let ordinal = Primitive::Integer(IntType::U32).ty();
        let arguments = types.arguments.intern(&[
            Argument::Type(base.into()),
            Argument::Const(ConstArgument::scalar(ordinal, step.variant.into())),
            Argument::Const(ConstArgument::scalar(ordinal, step.field.into())),
        ]);
        let repr = types.intern(Shape::Aggregate(role, nominal, List::EMPTY, arguments));
        types.publication_revision += 1;
        Ok(repr)
    }
}

fn field_ordinal(argument: ConstArgument) -> Option<u32> {
    let ConstArgument::Scalar { ty, bits } = argument else {
        return None;
    };
    (ty == Primitive::Integer(IntType::U32).ty()).then_some(())?;
    u32::try_from(u128::from_ne_bytes(bits)).ok()
}
