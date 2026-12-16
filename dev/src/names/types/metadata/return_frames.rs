use super::{
    Checker, DeclarationReader, DefId, Exports, Graph, ImportWork, Kind, List, Region, Shape, Site,
    TypeEncoder, TypeId, TypedCrate, WireResult, Writer, declarations, read_predicates_for,
    regions, store, types, write_predicates,
};
use crate::names::metadata::ItemRef;
use crate::names::source_bindings::Role;
use declarations::opaque::OpaqueOverride;
use std::num::NonZeroU32;
use store::OpaqueId;

impl TypedCrate {
    pub(super) fn write_opaque_overrides(
        &self,
        owner: DefId,
        indices: &[u32],
        encoder: &mut TypeEncoder,
        out: &mut Writer,
    ) -> WireResult<()> {
        if indices.is_empty() {
            return Ok(());
        }
        let returns = self
            .opaque_returns
            .as_ref()
            .ok_or("missing opaque return table")?;
        out.count(indices.len())?;
        for &index in indices {
            let declaration = &returns.declarations[index as usize];
            let selected = &returns.overrides[&(owner, index)];
            out.word(encoder.index(&self.types, declaration.application));
            out.word(encoder.index(&self.types, selected.template));
            out.word(selected.parent_regions);
            types::write_regions(out, &self.types, selected.regions)?;
        }
        Ok(())
    }

    pub(super) fn write_opaque_frame(
        &self,
        graph: &Graph,
        owner: DefId,
        exports: &mut Exports,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
    ) -> WireResult<()> {
        let Some(returns) = self.opaque_returns.as_ref() else {
            return Ok(());
        };
        if !returns.contains_owner(owner) {
            if let Some(result) = returns
                .alias_body_results
                .as_ref()
                .and_then(|bodies| bodies.get(&owner))
            {
                out.count(0)?;
                out.word(encoder.index(&self.types, *result));
            }
            return Ok(());
        }
        out.count(returns.indices(owner).count())?;
        for index in returns.indices(owner) {
            let id = OpaqueId { owner, index };
            let declaration = returns.get(id);
            out.word(declaration.ordinal);
            out.word(encoder.index(&self.types, declaration.application));
            out.byte(declaration.parent.is_some().into());
            if let Some(parent) = declaration.parent {
                exports.reference(graph, parent).write(out);
            }
            out.byte(declaration.hidden.is_some().into());
            if let Some(hidden) = declaration.hidden {
                out.word(encoder.index(&self.types, hidden));
            }
            out.byte(declaration.trait_result.into());
            out.byte(declaration.quantified_family.into());
            types::write_regions(out, &self.types, declaration.outlives)?;
            let captures = declaration.region_map.as_deref().unwrap_or_default();
            out.count(captures.len())?;
            for capture in captures {
                out.word(capture.map_or(0, NonZeroU32::get));
            }
            write_predicates(&declaration.bounds, graph, self, exports, encoder, out)?;
            let groups = returns.quantified_groups(id);
            out.count(groups.clone().count())?;
            for group in groups {
                out.word(group.start);
                out.word(group.end);
            }
        }
        out.byte(returns.compound_result(owner).is_some().into());
        if let Some(result) = returns.compound_result(owner) {
            out.word(encoder.index(&self.types, result));
        }
        Ok(())
    }
}

impl Checker<'_> {
    pub(super) fn read_opaque_overrides(
        &mut self,
        trait_def: DefId,
        owner: DefId,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<()> {
        for _ in 0..input.row.count(16)? {
            let application = input.ty(&mut self.typed)?;
            let template = input.ty(&mut self.typed)?;
            let parent_regions = input.row.word()?;
            let regions = types::read_regions(&mut input.row, &mut self.typed.types)?;
            let Shape::Opaque(id, ..) = self.typed.types.get(application) else {
                return Err("invalid metadata opaque implementation application");
            };
            let returns = self
                .typed
                .opaque_returns
                .as_mut()
                .ok_or("missing opaque return table")?;
            let declared = returns.get(id);
            if declared.application != application
                || declared.parent != Some(trait_def)
                || !declared.trait_result
                || self
                    .typed
                    .traits
                    .schemas
                    .get(&trait_def)
                    .is_none_or(|schema| parent_regions != schema.lifetimes)
            {
                return Err("metadata opaque implementation belongs to a different trait");
            }
            if returns
                .overrides
                .insert(
                    (owner, id.index),
                    OpaqueOverride {
                        template,
                        parent_regions,
                        regions,
                    },
                )
                .is_some()
            {
                return Err("duplicate metadata opaque implementation result");
            }
        }
        Ok(())
    }

    pub(super) fn read_opaque_frame(
        &mut self,
        owner: DefId,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<()> {
        let count = input.row.count(24)?;
        if count == 0 {
            if self.graph.def(owner).kind != Kind::Function {
                return Err("invalid metadata opaque alias body");
            }
            let result = input.ty(&mut self.typed)?;
            self.typed
                .opaque_returns
                .get_or_insert_with(Box::default)
                .alias_body_results
                .get_or_insert_with(Box::default)
                .insert(owner, result);
            return Ok(());
        }
        for _ in 0..count {
            let ordinal = input.row.word()?;
            let application = input.ty(&mut self.typed)?;
            let Shape::Opaque(id, _, regions, _) = self.typed.types.get(application) else {
                return Err("invalid metadata opaque result application");
            };
            let declared = self
                .typed
                .opaque_returns
                .as_ref()
                .ok_or("missing opaque return table")?
                .get(id);
            if id.owner != owner
                || declared.ordinal != ordinal
                || declared.application != store::UNIT
            {
                return Err("invalid metadata opaque result declaration identity");
            }
            let parent = if input.row.boolean()? {
                let item = ItemRef::read(&mut input.row)?;
                let parent = input.item(item)?;
                if !matches!(self.graph.def(parent).kind, Kind::SelfType | Kind::Trait) {
                    return Err("invalid metadata opaque result parent");
                }
                Some(parent)
            } else {
                None
            };
            let hidden = input
                .row
                .boolean()?
                .then(|| input.ty(&mut self.typed))
                .transpose()?;
            let trait_result = input.row.boolean()?;
            let quantified_family = input.row.boolean()?;
            if trait_result != self.typed.traits.method_traits.contains_key(&owner)
                || trait_result
                    && parent
                        != self
                            .typed
                            .traits
                            .method_traits
                            .get(&owner)
                            .map(|&(owner, _)| owner)
                || !trait_result
                    && hidden.is_none()
                    && self
                        .graph
                        .role(crate::names::source_bindings::Role::AsyncDropInPlace)
                        != Some(owner)
            {
                return Err("invalid metadata opaque result owner frame");
            }
            let outlives = types::read_regions(&mut input.row, &mut self.typed.types)?;
            let public_count = self.typed.types.region_lists.get(regions).len();
            let capture_count = input.row.count(4)?;
            let region_map = if capture_count == 0 {
                None
            } else {
                let captures = (0..capture_count)
                    .map(|_| input.row.word().map(NonZeroU32::new))
                    .collect::<WireResult<Box<[_]>>>()?;
                if capture_count <= public_count
                    || !captures
                        .iter()
                        .flatten()
                        .map(|slot| slot.get() as usize)
                        .eq(1..=public_count)
                {
                    return Err("invalid metadata opaque lifetime capture map");
                }
                Some(captures)
            };
            let slots = region_map.as_ref().map_or(public_count, |map| map.len());
            if self.typed.types.region_lists.get(outlives).iter().any(|&region| {
                !matches!(region, Region::Static)
                    && !matches!(region, Region::Bound { depth: 0, index } if (index as usize) < slots)
            }) {
                return Err("invalid metadata opaque outlives region");
            }
            let bounds =
                read_predicates_for(input, &mut self.typed, Some(owner))?.into_boxed_slice();
            if let Some(frame) = hidden
                && matches!(self.typed.types.get(frame), Shape::Future(id, ..) if id.owner == owner)
            {
                self.record_imported_async(application, frame, &bounds)?;
            }
            let returns = self
                .typed
                .opaque_returns
                .as_mut()
                .ok_or("missing opaque return table")?;
            let declaration = returns.get_mut(id);
            declaration.application = application;
            declaration.parent = parent;
            declaration.hidden = hidden;
            declaration.trait_result = trait_result;
            declaration.quantified_family = quantified_family;
            declaration.outlives = outlives;
            declaration.region_map = region_map;
            declaration.bounds = bounds;
            let bounds = declaration.bounds.len();
            returns.has_trait_results |= trait_result;
            let mut end = 0;
            for _ in 0..input.row.count(8)? {
                let start = input.row.word()? as usize;
                let next = input.row.word()? as usize;
                if start < end || start >= next || next > bounds {
                    return Err("invalid metadata opaque quantified predicate group");
                }
                returns
                    .record_quantified_group(id, start..next)
                    .map_err(|missing| missing.0)?;
                end = next;
            }
        }
        if input.row.boolean()? {
            let result = input.ty(&mut self.typed)?;
            self.typed
                .opaque_returns
                .as_mut()
                .ok_or("missing opaque return table")?
                .record_body_result(owner, result)
                .map_err(|missing| missing.0)?;
        }
        Ok(())
    }

    fn record_imported_async(
        &mut self,
        application: TypeId,
        frame: TypeId,
        bounds: &[(Site, regions::Predicate)],
    ) -> WireResult<()> {
        use regions::Predicate;

        let types = &self.typed.types;
        let Shape::Opaque(id, _, regions, arguments) = types.get(application) else {
            unreachable!();
        };
        let error = "invalid metadata async result contract";
        let [
            (_, Predicate::Trait(future)),
            (_, Predicate::ProjectionEq(projection, output)),
        ] = *bounds
        else {
            return Err(error);
        };
        let Shape::Projection(member, subject, List::EMPTY, List::EMPTY) = types.get(projection)
        else {
            return Err(error);
        };
        if types.get(frame) != Shape::Future(id, regions, arguments)
            || Some(member) != self.graph.role(Role::FutureOutput)
            || subject != application
            || Some(future.definition) != self.graph.role(Role::Future)
            || future.subject != application
            || future.lifetimes != List::EMPTY
            || future.arguments != List::EMPTY
            || !types.sized(output)
        {
            return Err(error);
        }
        self.typed
            .async_functions
            .get_or_insert_with(Box::default)
            .insert(id.owner, (frame, output));
        Ok(())
    }

    pub(super) fn finish_opaque_headers(&self, work: &mut ImportWork<'_>) -> WireResult<()> {
        let types = &self.typed.types;
        for ty in work.opaque_shapes.drain(..) {
            let Shape::Opaque(id, flags, regions, arguments) = types.get(ty) else {
                unreachable!()
            };
            let declared = self
                .typed
                .opaque_returns
                .as_ref()
                .ok_or("missing opaque return table")?
                .get(id);
            let Shape::Opaque(_, formal_flags, formal_regions, formals) =
                types.get(declared.application)
            else {
                return Err("metadata opaque result has no declaration");
            };
            let arg_kind = |arg: &declarations::generics::Argument| std::mem::discriminant(arg);
            if flags != formal_flags
                || types.region_lists.get(regions).len()
                    != types.region_lists.get(formal_regions).len()
                || !types.arguments.get(arguments).iter().map(arg_kind).eq(types
                    .arguments
                    .get(formals)
                    .iter()
                    .map(arg_kind))
            {
                return Err("invalid metadata opaque result inputs");
            }
        }
        Ok(())
    }
}
