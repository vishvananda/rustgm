use super::{
    Checker, DeclarationReader, DefId, ExportTraits, Exports, Graph, ImportWork, Kind, List,
    Region, Shape, TypeEncoder, TypeId, TypedCrate, WireResult, Writer, declarations,
    read_predicates, read_predicates_for, regions, write_predicates,
};
use crate::syntax::items::GenericKind;
use declarations::generics::{Argument, ConstArgument};
use declarations::traits::families::Family;

impl TypedCrate {
    pub(super) fn write_result_frame(
        &self,
        graph: &Graph,
        def: DefId,
        traits: &ExportTraits,
        exports: &mut Exports,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
    ) -> WireResult<()> {
        let member = self.types.projection_header(def).is_some();
        let family = traits.result_families.get(&def);
        out.byte(match (member, family.is_some()) {
            (false, false) => 0,
            (true, false) => 1,
            (true, true) => 2,
            (false, true) => 3,
        });
        if member {
            let predicates = traits
                .result_contracts
                .get(&def)
                .map_or(&[][..], Vec::as_slice);
            write_predicates(predicates, graph, self, exports, encoder, out)?;
        }
        if let Some(family) = family {
            exports.reference(graph, family.parent).write(out);
            out.word(family.captures);
            out.word(family.regions);
            write_predicates(&family.predicates, graph, self, exports, encoder, out)?;
        }
        Ok(())
    }
}

impl Checker<'_> {
    pub(super) fn finish_family_frames(&self, work: &mut ImportWork<'_>) -> WireResult<()> {
        let types = &self.typed.types;
        for projection in work.family_projections.drain(..) {
            let Shape::Projection(member, _, outer, inputs) = types.get(projection) else {
                unreachable!()
            };
            let family = self
                .family(member)
                .ok_or("metadata family projection has no declaration")?;
            let (own, arguments) = types.arguments.family_arguments(inputs);
            if family.captures as usize != types.region_lists.get(outer).len()
                || (family.regions - family.captures) as usize != types.region_lists.get(own).len()
                || !self.family_arguments_match(member, arguments)
            {
                return Err("metadata family projection arguments disagree with its declaration");
            }
        }
        for (owner, member, definition) in work.family_overrides.drain(..) {
            let declared = self
                .family(member)
                .ok_or("missing associated type family")?;
            let captures = self
                .typed
                .contracts
                .arities
                .get(&owner)
                .copied()
                .unwrap_or(0);
            let own = if let Some(family) = self.family(definition) {
                if family.parent != owner || family.captures != captures {
                    return Err("metadata family definition belongs to a different impl");
                }
                family.regions - captures
            } else {
                0
            };
            let expected = &self.generics.parameters[self.generics.range(member)];
            let actual = &self.generics.parameters[self.generics.range(definition)];
            if own != declared.regions - declared.captures
                || expected.len() != actual.len()
                || !expected
                    .iter()
                    .zip(actual)
                    .all(|(lhs, rhs)| match (lhs.kind, rhs.kind) {
                        (GenericKind::Type, GenericKind::Type) => true,
                        (GenericKind::Const, GenericKind::Const) => {
                            self.generics.const_parameter(lhs.def)
                                == self.generics.const_parameter(rhs.def)
                        }
                        _ => false,
                    })
            {
                return Err("metadata family definition parameters disagree with its declaration");
            }
        }
        Ok(())
    }

    fn family_arguments_match(&self, member: DefId, arguments: List) -> bool {
        let parameters = &self.generics.parameters[self.generics.range(member)];
        let arguments = self.typed.types.arguments.get(arguments);
        parameters.len() == arguments.len()
            && parameters
                .iter()
                .zip(arguments)
                .all(|(parameter, &argument)| match (parameter.kind, argument) {
                    (GenericKind::Type, Argument::Type(_)) => true,
                    (GenericKind::Const, Argument::Const(ConstArgument::Scalar { ty, .. })) => {
                        self.generics.const_parameter(parameter.def) == Some(ty)
                    }
                    (GenericKind::Const, Argument::Const(ConstArgument::Parameter(_))) => true,
                    _ => false,
                })
    }

    pub(super) fn read_result_frame(
        &mut self,
        def: DefId,
        ty: TypeId,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<()> {
        let (member, family) = match input.row.byte()? {
            0 => return Ok(()),
            1 => (true, false),
            2 => (true, true),
            3 => (false, true),
            _ => return Err("invalid metadata associated result frame"),
        };
        let mut header = None;
        if member {
            let Shape::Projection(member, _, lifetimes, inputs) = self.typed.types.get(ty) else {
                return Err("metadata associated result is not a projection");
            };
            if member != def {
                return Err("metadata associated result identity disagrees with its declaration");
            }
            let types = &mut self.typed.types;
            let owner = types.declaring_trait(def);
            let (regions, arguments) = types.arguments.family_arguments(inputs);
            if !family && (regions, arguments) != (List::EMPTY, List::EMPTY) {
                return Err("metadata family projection has no declaration frame");
            }
            header = Some((owner, lifetimes, regions, arguments));
            types
                .set_formal_projection(def, ty)
                .map_err(|missing| missing.0)?;
            let predicates = read_predicates_for(input, &mut self.typed, Some(def))?;
            if predicates
                .iter()
                .any(|&(_, predicate)| matches!(predicate, regions::Predicate::Type(..)))
            {
                self.typed
                    .types
                    .record_projection_outlives(def)
                    .map_err(|missing| missing.0)?;
            }
            let results = self.typed.traits.results.get_or_insert_with(Box::default);
            if !results.import_member(self.graph, owner, def, predicates) {
                return Err("duplicate metadata associated result");
            }
        }
        if family {
            self.read_family_frame(def, header, input)?;
        }
        Ok(())
    }

    fn read_family_frame(
        &mut self,
        def: DefId,
        header: Option<(DefId, List, List, List)>,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<()> {
        let parent = input.next_item(if header.is_some() {
            Kind::Trait
        } else {
            Kind::SelfType
        })?;
        let captures = input.row.word()?;
        let regions = input.row.word()?;
        if captures > regions || regions > 65_536 {
            return Err("invalid metadata associated family binder count");
        }
        if let Some((owner, outer, own, arguments)) = header {
            let types = &self.typed.types;
            let formals = types.region_lists.get(own);
            let identity = (captures..regions).map(|index| Region::Bound { depth: 0, index });
            if parent != owner
                || types.region_lists.get(outer).len() != captures as usize
                || !formals.iter().copied().eq(identity)
                || types.arguments.get(arguments).len() != self.generics.range(def).len()
            {
                return Err(
                    "metadata associated family frame disagrees with its formal projection",
                );
            }
        }
        let predicates = read_predicates(input, &mut self.typed)?;
        let results = self.typed.traits.results.get_or_insert_with(Box::default);
        let families = results.families.get_or_insert_with(Box::default);
        if !families.import(
            def,
            Family {
                parent,
                captures,
                regions,
                predicates,
            },
        ) {
            return Err("duplicate metadata associated family");
        }
        Ok(())
    }
}
