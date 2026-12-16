use super::super::super::declarations::generics::{Argument, ConstArgument};
use super::super::super::layout::OffsetStep;
use super::super::super::store::List;
use super::{DefId, Info, Result, TypeId, Value, query};
use crate::names::Kind;
use crate::names::api_policy::NON_EXHAUSTIVE;
use crate::syntax::items::Shape as Form;

impl Info<'_, '_, '_> {
    pub(super) fn aggregate(
        &mut self,
        kind: TypeId,
        ty: TypeId,
        owner: DefId,
        nominal: u32,
        args: (List, List),
    ) -> Result<Value> {
        let site = self.site;
        if let query::Access::Query(checker) | query::Access::Complete(checker) =
            &mut self.eval.checker
        {
            checker.require_nominal_fields(nominal, site)?;
            checker.prepare_const_value_fields(ty)?;
        }
        self.eval.prepare_offset(ty)?;
        let checker = &*self.eval.checker;
        let nominal = &checker.typed.aggregates.nominals[nominal as usize];
        let variants = nominal.variants.clone();
        let open = Value::scalar(checker.graph.policy_flag(owner, NON_EXHAUSTIVE).into());
        if nominal.is_enum {
            let members = self.enum_members(owner, variants.clone())?;
            return self.variant_record(kind, "Enum", |this, [generics, entries, _]| {
                let generics = this.generics(generics, args)?;
                let entries = this.slice(entries, members.len(), |this, entry, index| {
                    this.enum_variant(
                        entry,
                        ty,
                        variants.start + index as u32,
                        index as u32,
                        members[index],
                    )
                })?;
                Ok([generics, entries, open])
            });
        }
        let kind_name = if nominal.is_union { "Union" } else { "Struct" };
        let variant = variants.start;
        let count = checker.typed.aggregates.variants[variant as usize]
            .fields
            .len();
        self.variant_record(kind, kind_name, |this, [generics, fields, _]| {
            Ok([
                this.generics(generics, args)?,
                this.fields(fields, ty, 0, count, Some(variant))?,
                open,
            ])
        })
    }

    fn enum_members(&mut self, owner: DefId, variants: std::ops::Range<u32>) -> Result<Vec<DefId>> {
        let graph = self.eval.checker.graph;
        let scope = graph
            .def(owner)
            .members
            .ok_or_else(|| self.schema_error())?;
        let mut slot = graph.scope(scope).first;
        let mut members = vec![None; variants.len()];
        while let Some(id) = slot {
            let entry = &graph.slots[id.index()];
            slot = entry.next;
            let Some(def) = entry.binding.map(|binding| binding.def) else {
                continue;
            };
            if graph.def(def).kind != Kind::Variant {
                continue;
            }
            let variant = self.variant_index(def)?;
            if variants.contains(&variant) {
                let member = &mut members[(variant - variants.start) as usize];
                if member.is_none() || graph.policy_flag(def, NON_EXHAUSTIVE) {
                    *member = Some(def);
                }
            }
        }
        members
            .into_iter()
            .map(|member| member.ok_or_else(|| self.schema_error()))
            .collect()
    }

    fn enum_variant(
        &mut self,
        ty: TypeId,
        owner: TypeId,
        variant: u32,
        index: u32,
        def: DefId,
    ) -> Result<Value> {
        let graph = self.eval.checker.graph;
        let name = graph.names.get(graph.def(def).name);
        let open = graph.policy_flag(def, NON_EXHAUSTIVE);
        let count = self.eval.checker.typed.aggregates.variants[variant as usize]
            .fields
            .len();
        self.record(ty, |this, [_, fields, _]| {
            Ok([
                this.text(name),
                this.fields(fields, owner, index, count, Some(variant))?,
                Value::scalar(open.into()),
            ])
        })
    }

    pub(super) fn fields(
        &mut self,
        slice: TypeId,
        owner: TypeId,
        index: u32,
        count: usize,
        variant: Option<u32>,
    ) -> Result<Value> {
        let names = variant.and_then(|variant| self.record_names(variant));
        self.slice(slice, count, |this, field, ordinal| {
            let step = OffsetStep {
                variant: index,
                field: ordinal as u32,
            };
            let typed = &this.eval.checker.typed;
            let (_, ty) = typed
                .aggregates
                .field_at(&typed.types, owner, step)
                .ok_or_else(|| this.schema_error())?;
            let offset = this.eval.offset_value(this.site, owner, &[step])?;
            this.record(field, |this, [_, id, _]| {
                let spelling;
                let name = if let Some(names) = &names {
                    names[ordinal]
                        .as_deref()
                        .ok_or_else(|| this.schema_error())?
                } else {
                    spelling = ordinal.to_string();
                    &spelling
                };
                Ok([
                    this.text(name),
                    this.identity(id, ty)?,
                    Value::scalar(offset.into()),
                ])
            })
        })
    }

    fn record_names(&self, variant: u32) -> Option<Vec<Option<Box<str>>>> {
        let checker = &*self.eval.checker;
        let aggregates = &checker.typed.aggregates;
        let info = &aggregates.variants[variant as usize];
        if !matches!(info.form, Form::Record) {
            return None;
        }
        if let Some(index) = checker.field_names.get(&variant) {
            let mut names = vec![None; info.fields.len()];
            for (name, &field) in index {
                names[(field - info.fields.start) as usize] = Some(name.clone());
            }
            return Some(names);
        }
        let file = checker.graph.modules.file(info.source.file);
        let mut scratch = String::new();
        Some(
            aggregates
                .fields(info)
                .iter()
                .map(|field| {
                    field.name.map(|span| {
                        Box::from(crate::interner::normalize(
                            file.source.spelling(span.span()),
                            &mut scratch,
                        ))
                    })
                })
                .collect(),
        )
    }

    fn generics(&mut self, ty: TypeId, (regions, args): (List, List)) -> Result<Value> {
        let types = &self.eval.checker.typed.types;
        let lifetimes = types.region_lists.get(regions).len();
        let count = lifetimes + types.arguments.get(args).len();
        self.slice(ty, count, |this, generic, index| {
            if index < lifetimes {
                return this.empty_variant_record(generic, "Lifetime");
            }
            let arg = this.eval.checker.typed.types.arguments.get(args)[index - lifetimes];
            let (variant, arg) = match arg {
                Argument::Type(ty) => ("Type", ty.concrete().ok_or_else(|| this.schema_error())?),
                Argument::Const(
                    ConstArgument::Scalar { ty, .. }
                    | ConstArgument::Variant { ty, .. }
                    | ConstArgument::Aggregate { ty, .. },
                ) => ("Const", ty),
                Argument::Const(_) => return Err(this.schema_error()),
            };
            this.variant_record(generic, variant, |this, [id]| Ok([this.identity(id, arg)?]))
        })
    }
}
