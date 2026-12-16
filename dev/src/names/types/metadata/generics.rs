use super::{
    Checker, DeclarationReader, DefId, Exports, Graph, ImportWork, Kind, Namespace, Result, Shape,
    TypeEncoder, TypedCrate, ValueGraph, WireResult, Writer, constants, declarations, store, types,
};
use crate::names::metadata::ItemRef;
use crate::names::metadata::wire_index;
use crate::syntax::items::GenericKind;
use declarations::generics::{Argument, CLONE, COPY, ConstArgument, SIZED, SOURCE_COPY};

impl TypedCrate {
    pub(super) fn write_generic_frame(
        &self,
        graph: &Graph,
        owner: DefId,
        exports: &mut Exports,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
    ) -> WireResult<()> {
        let Some(generics) = &self.export_generics else {
            out.word(0);
            return Ok(());
        };
        let range = generics.range(owner);
        out.count(range.len())?;
        if range.is_empty() {
            return Ok(());
        }
        out.count(range.len() - generics.anonymous_parameters(owner).len())?;
        for parameter in &generics.parameters[range] {
            let def = parameter.def;
            exports.reference(graph, def).write(out);
            out.byte(parameter.required);
            out.byte(parameter.sized.into());
            let ty = match parameter.kind {
                GenericKind::Const => generics.const_parameter(def),
                GenericKind::Type => self.definitions[def.index()],
                GenericKind::Lifetime => None,
            }
            .ok_or("metadata generic parameter has no type")?;
            out.word(encoder.index(&self.types, ty));
            match generics.defaults.get(&def).copied() {
                Some(Argument::Const(ConstArgument::Aggregate { ty, value })) => {
                    let value = self
                        .data
                        .as_ref()
                        .and_then(|data| data.arguments.get(value as usize))
                        .copied()
                        .ok_or("metadata const default has no evaluated value")?;
                    out.byte(2);
                    self.write_value_graph(
                        constants::TypedValue { ty, value },
                        encoder,
                        out,
                        None,
                    )?;
                }
                Some(default) => {
                    out.byte(1);
                    types::write_argument(out, graph, exports, default, |ty| {
                        Some(encoder.index(&self.types, ty))
                    })?;
                }
                None => out.byte(0),
            }
        }
        Ok(())
    }
}

impl Checker<'_> {
    pub(super) fn finish_const_defaults(&mut self, work: &mut ImportWork<'_>) -> WireResult<()> {
        for (def, graph) in work.argument_defaults.drain(..) {
            for ty in graph.product_types() {
                if matches!(self.typed.types.get(ty), Shape::Aggregate(..)) {
                    self.prepare_const_value_fields(ty)
                        .map_err(|_| "invalid metadata const default field application")?;
                }
            }
            let argument = self.typed.import_const_argument(&graph)?;
            self.generics
                .defaults
                .insert(def, Argument::Const(argument));
        }
        Ok(())
    }

    pub(in crate::names::types) fn validate_legacy_frames(&self) -> Result<()> {
        let Some(legacy) = &self.graph.legacy_metadata else {
            return Ok(());
        };
        let mut declarations: Vec<_> = legacy.positions.keys().copied().collect();
        declarations.sort_unstable();
        for def in declarations {
            let Some(item) = self.typed.definitions[def.index()] else {
                continue;
            };
            let Shape::Item(_, signature, ..) = self.typed.types.get(item) else {
                continue;
            };
            let Shape::Function { parameters, .. } = self.typed.types.get(signature) else {
                unreachable!()
            };
            let count = self.generics.parameters[self.generics.range(def)]
                .iter()
                .filter(|parameter| matches!(parameter.kind, GenericKind::Const))
                .count();
            let positions = &legacy.positions[&def];
            let total = self.typed.types.lists.get(parameters).len() + count;
            if positions.len() != count
                || positions.iter().any(|&position| position as usize >= total)
            {
                let site = self
                    .graph
                    .def(def)
                    .site
                    .unwrap_or_else(|| self.metadata_site());
                return Err(self.error(
                    site,
                    "legacy const positions disagree with function parameters",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn read_generic_frame(
        &mut self,
        owner: DefId,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<()> {
        let count = input.row.count(15)?;
        if count == 0 {
            return Ok(());
        }
        let explicit = input.row.word()? as usize;
        let mut frame = Vec::with_capacity(count);
        for _ in 0..count {
            let item = ItemRef::read(&mut input.row)?;
            if item.krate != 0 {
                return Err("metadata generic parameter must belong to its declaration crate");
            }
            let def = input.item(item)?;
            let definition = self.graph.def(def);
            if item.krate != 0 || definition.kind != Kind::Generic {
                return Err("invalid metadata generic parameter identity");
            }
            let required = input.row.byte()?;
            let sized = input.row.boolean()?;
            let ty = input.ty(&mut self.typed)?;
            let const_ty = match definition.namespace {
                Namespace::Value
                    if required == 0
                        && !sized
                        && (matches!(
                            self.typed.types.get(ty),
                            Shape::Primitive(
                                store::Primitive::Integer(_)
                                    | store::Primitive::Bool
                                    | store::Primitive::Char
                            )
                        ) || matches!(self.typed.types.get(ty), Shape::Aggregate(def, ..)
                            if self.graph.def(def).kind == Kind::Enum)
                            || self.graph.has_source_sysroot()
                                && matches!(
                                    self.typed.types.get(ty),
                                    Shape::Aggregate(..) | Shape::Array(..) | Shape::Tuple(_)
                                )) =>
                {
                    Some(ty)
                }
                Namespace::Type
                    if required & !(SIZED | COPY | CLONE | SOURCE_COPY) == 0
                        && matches!(self.typed.types.get(ty), Shape::Parameter(parameter, _) if parameter == def)
                        && self.typed.types.sized(ty) == sized
                        && self.typed.types.is_copy(ty)
                            == (required & (COPY | SOURCE_COPY) != 0)
                        && self.typed.types.is_clone(ty)
                            == (required & (CLONE | COPY | SOURCE_COPY) != 0) =>
                {
                    None
                }
                _ => return Err("invalid metadata generic parameter type"),
            };
            self.typed.definitions[def.index()] = Some(ty);
            let default = match input.row.byte()? {
                0 => None,
                1 => {
                    let default = input.argument(&mut self.typed)?;
                    if matches!(default, Argument::Const(_)) != const_ty.is_some() {
                        return Err("invalid metadata generic default kind");
                    }
                    Some(default)
                }
                2 if let Some(ty) = const_ty => {
                    let graph = ValueGraph::read(ty, input, &mut self.typed)?;
                    input.work.argument_defaults.push((def, graph));
                    None
                }
                _ => return Err("invalid metadata generic default kind"),
            };
            frame.push((def, const_ty, default, required, sized));
        }
        let range = self
            .generics
            .import_frame(owner, input.source, frame.into_iter(), explicit)
            .ok_or("invalid metadata generic parameter frame")?;
        for (ordinal, param) in self.generics.parameters[range].iter().enumerate() {
            self.typed
                .types
                .parameter_origins
                .insert(param.def, (owner, wire_index(ordinal)?));
        }
        Ok(())
    }
}
