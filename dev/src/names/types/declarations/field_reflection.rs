use super::super::layout::OffsetStep;
use super::generics::{Argument, ConstArgument};
use super::{Annotation, IntType, List, Namespace, Primitive, Result, Shape, Site, Syntax, Term};
use crate::names::{ROOT, source_bindings::Role};

impl Annotation<'_, '_> {
    pub(super) fn field_representation(
        &mut self,
        site: Site,
        base: Site,
        path: Site,
        depth: usize,
    ) -> Result<Term> {
        let graph = self.checker.graph;
        if !graph.requests_feature("builtin_syntax")
            && !graph.expansion.as_ref().is_some_and(|expanded| {
                expanded.permits_feature(site.file, self.checker.span(site).start, "builtin_syntax")
            })
        {
            return Err(self
                .checker
                .error(site, "builtin type requires the builtin_syntax feature"));
        }
        let ty = self.lower(base, depth + 1)?;
        let ty = self.terms.root(ty);
        let step = self.represented_field_path(site, path, ty)?;
        let def = graph.role(Role::FieldRepresentingType).ok_or_else(|| {
            self.checker.error(
                site,
                "field_of requires the field representing type language item",
            )
        })?;
        if self.checker.typed.definitions[def.index()].is_none() && graph.def(def).site.is_none() {
            self.checker.demand_imported_declaration(def, site)?;
        }
        let Some(Shape::Aggregate(_, nominal, ..)) =
            self.checker.typed.definitions[def.index()].map(|ty| self.checker.typed.types.get(ty))
        else {
            return Err(self
                .checker
                .error(site, "field representing type has no nominal declaration"));
        };
        let u32 = Primitive::Integer(IntType::U32).ty();
        let arguments = [
            Argument::Type(ty),
            Argument::Const(ConstArgument::scalar(u32, step.variant.into())),
            Argument::Const(ConstArgument::scalar(u32, step.field.into())),
        ];
        Ok(self.terms.nominal(
            &mut self.checker.typed.types,
            def,
            nominal,
            List::EMPTY,
            &arguments,
        ))
    }

    fn represented_field_path(&mut self, site: Site, path: Site, ty: Term) -> Result<OffsetStep> {
        let graph = self.checker.graph;
        let file = graph.modules.file(path.file);
        let (variant, member) = match self.checker.syntax(path) {
            Syntax::Field(qualifier, field)
                if matches!(self.checker.syntax(path.child(qualifier)), Syntax::Name) =>
            {
                (Some(self.checker.span(path.child(qualifier))), field)
            }
            Syntax::Name | Syntax::Literal(_) => (None, self.checker.span(path)),
            _ => return Err(self.checker.error(path, "field_of requires a single field")),
        };
        let spelling = file.source.spelling(member);
        match self.terms.shape(&self.checker.typed.types, ty) {
            Some(Shape::Tuple(fields)) if variant.is_none() => {
                let field = spelling
                    .parse::<u32>()
                    .ok()
                    .filter(|&field| {
                        (spelling.len() == 1 || !spelling.starts_with('0'))
                            && (field as usize)
                                < self.terms.list_len(&self.checker.typed.types, ty, fields)
                    })
                    .ok_or_else(|| self.checker.error(path, "invalid field_of tuple field"))?;
                Ok(OffsetStep { variant: 0, field })
            }
            Some(Shape::Aggregate(def, nominal, ..)) => {
                let first = self.checker.typed.aggregates.nominals[nominal as usize]
                    .variants
                    .start;
                let is_enum = self.checker.typed.aggregates.nominals[nominal as usize].is_enum;
                let module = graph.expression_modules.get(&site).copied().unwrap_or(ROOT);
                let variant = match (is_enum, variant) {
                    (true, Some(name)) => graph
                        .names
                        .find(file.source.spelling(name))
                        .map(|name| {
                            self.checker
                                .named_variant(path, def, name, module, Namespace::Type)
                        })
                        .transpose()?
                        .flatten()
                        .map(|def| self.checker.typed.aggregates.constructors[&def].1)
                        .ok_or_else(|| self.checker.error(path, "unknown field_of enum variant"))?,
                    (true, None) => {
                        return Err(self
                            .checker
                            .error(path, "field_of on an enum requires a variant"));
                    }
                    (false, Some(_)) => {
                        return Err(self.checker.error(path, "field_of requires a single field"));
                    }
                    (false, None) => first,
                };
                let field = self
                    .checker
                    .field_by_name(variant, spelling)
                    .ok_or_else(|| self.checker.error(path, "unknown field_of field"))?;
                let aggregates = &self.checker.typed.aggregates;
                if !graph.allows(aggregates.fields[field as usize].access, module) {
                    return Err(self.checker.error(path, "aggregate field is private"));
                }
                let start = aggregates.variants[variant as usize].fields.start;
                Ok(OffsetStep {
                    variant: variant - first,
                    field: field - start,
                })
            }
            _ => Err(self
                .checker
                .error(path, "field_of requires a structure, union, enum or tuple")),
        }
    }
}
