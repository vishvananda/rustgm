use crate::fasthash::HashSet;

use super::{
    Checker, DeclarationReader, DefId, Exports, Graph, ImportWork, Kind, List, Missing, Reader,
    Region, Result, Shape, TypeId, TypedCrate, Types, WireResult, Writer, declarations, store,
    types,
};
use crate::names::metadata::ItemRef;
use declarations::generics::{Argument, ConstArgument};
use declarations::traits::object::{INTERFACE_ERRORS, Interface};
use store::{ObjectBound, ObjectInputs};
use types::TypeReference;

pub(super) fn object_operand_types(
    types: &Types,
    bounds: List,
) -> impl Iterator<Item = TypeId> + Clone + '_ {
    types
        .object_bound_list(bounds)
        .iter()
        .copied()
        .flat_map(|bound| {
            let arguments = bound
                .inputs()
                .map_or(List::EMPTY, |inputs| inputs.arguments);
            types::argument_types(types, arguments).chain(bound.result())
        })
}

pub(super) fn reference_object_declarations(
    graph: &Graph,
    types: &Types,
    bounds: List,
    exports: &mut Exports,
) {
    for &bound in types.object_bound_list(bounds) {
        let def = match bound {
            ObjectBound::Principal(def, _)
            | ObjectBound::Supertrait(def, _)
            | ObjectBound::Marker(def)
            | ObjectBound::InheritedMarker(def)
            | ObjectBound::Equality(def, ..) => def,
            ObjectBound::SelfOutlives(_) => continue,
        };
        exports.reference(graph, def);
        if let Some(inputs) = bound.inputs() {
            for &argument in types.arguments.get(inputs.arguments) {
                if let Argument::Const(ConstArgument::Parameter(parameter)) = argument {
                    exports.reference(graph, parameter);
                }
            }
        }
    }
}

pub(super) fn write_object(
    graph: &Graph,
    types: &Types,
    exports: &mut Exports,
    out: &mut Writer,
    region: Region,
    bounds: List,
) -> WireResult<()> {
    types::write_type_region(out, region)?;
    let bounds = types.object_bound_list(bounds);
    out.count(bounds.len())?;
    for &bound in bounds {
        let (tag, def) = match bound {
            ObjectBound::Principal(def, _) => (0, def),
            ObjectBound::Marker(def) => (1, def),
            ObjectBound::InheritedMarker(def) => (2, def),
            ObjectBound::Supertrait(def, _) => (3, def),
            ObjectBound::Equality(def, ..) => (4, def),
            ObjectBound::SelfOutlives(region) => {
                out.byte(5);
                types::write_type_region(out, region)?;
                continue;
            }
        };
        out.byte(tag);
        exports.reference(graph, def).write(out);
        if let Some(inputs) = bound.inputs() {
            out.word(inputs.binders);
            types::write_regions(out, types, inputs.lifetimes)?;
            types::write_arguments(out, graph, types, exports, inputs.arguments)?;
        }
    }
    Ok(())
}

pub(super) fn read_object(
    input: &mut Reader<'_>,
    types: &mut Types,
    children: &[TypeId],
    resolve: &mut impl FnMut(ItemRef, TypeReference) -> WireResult<(DefId, u32)>,
) -> WireResult<Shape<TypeId>> {
    let region = types::read_region(input)?;
    let count = input.count(2)?;
    let mut children = children.iter().copied();
    let mut bounds = Vec::with_capacity(count);
    let mut previous = 0;
    for index in 0..count {
        let tag = input.byte()?;
        if tag < previous || tag == 0 && index != 0 {
            return Err("invalid metadata object bound order");
        }
        previous = tag;
        let row = match tag {
            1 | 2 => {
                let (def, _) = resolve(ItemRef::read(input)?, TypeReference::AutoTrait)?;
                if tag == 1 {
                    ObjectBound::Marker(def)
                } else {
                    ObjectBound::InheritedMarker(def)
                }
            }
            0 | 3 | 4 => {
                let role = if tag == 4 {
                    TypeReference::ResultMember
                } else {
                    TypeReference::Trait
                };
                let (def, _) = resolve(ItemRef::read(input)?, role)?;
                let binders = input.word()?;
                if binders > 65_536 {
                    return Err("metadata object binder count is too large");
                }
                let lifetimes = types::read_regions(input, types)?;
                let arguments = types::read_argument_prefix(input, types, &mut children, resolve)?;
                let inputs = ObjectInputs {
                    binders,
                    lifetimes,
                    arguments,
                };
                match tag {
                    0 => ObjectBound::Principal(def, inputs),
                    3 => ObjectBound::Supertrait(def, inputs),
                    _ => ObjectBound::Equality(
                        def,
                        inputs,
                        children
                            .next()
                            .ok_or("metadata object equality has no result")?,
                    ),
                }
            }
            5 => ObjectBound::SelfOutlives(types::read_region(input)?),
            _ => return Err("invalid metadata object bound tag"),
        };
        bounds.push(row);
    }
    if children.next().is_some()
        || !matches!(
            bounds.first(),
            Some(ObjectBound::Principal(..) | ObjectBound::Marker(_))
        )
    {
        return Err("invalid metadata object arguments");
    }
    // The provider's declaration and arena numbers have been remapped.
    bounds.sort_by_key(|bound| match *bound {
        ObjectBound::Principal(..) => (0, 0, 0, 0, 0),
        ObjectBound::Marker(def) => (1, def.index(), 0, 0, 0),
        ObjectBound::InheritedMarker(def) => (2, def.index(), 0, 0, 0),
        ObjectBound::Supertrait(..) => (3, 0, 0, 0, 0),
        ObjectBound::Equality(def, inputs, _) => (
            4,
            def.index(),
            inputs.binders,
            inputs.lifetimes.raw(),
            inputs.arguments.raw(),
        ),
        ObjectBound::SelfOutlives(_) => (5, 0, 0, 0, 0),
    });
    for pair in bounds.windows(2) {
        let duplicate = match (pair[0], pair[1]) {
            (ObjectBound::Marker(a), ObjectBound::Marker(b))
            | (ObjectBound::InheritedMarker(a), ObjectBound::InheritedMarker(b)) => a == b,
            (ObjectBound::Equality(a, x, _), ObjectBound::Equality(b, y, _)) => a == b && x == y,
            _ => false,
        };
        if duplicate {
            return Err("duplicate metadata object bound");
        }
    }
    Ok(Shape::Object(region, types.intern_object_bounds(&bounds)))
}

impl TypedCrate {
    pub(super) fn write_object_interface(
        &self,
        graph: &Graph,
        def: DefId,
        exports: &mut Exports,
        out: &mut Writer,
    ) -> WireResult<()> {
        let Some(interface) = self
            .traits
            .object_interfaces
            .as_ref()
            .and_then(|interfaces| interfaces.get(&def))
        else {
            out.byte(0);
            return Ok(());
        };
        if let Some((cause, reason)) = interface.incompatible {
            out.byte(2);
            let tag = INTERFACE_ERRORS
                .iter()
                .position(|&candidate| candidate == reason)
                .ok_or("unknown dyn compatibility diagnostic")?;
            out.byte(u8::try_from(tag).map_err(|_| "metadata tag exceeds one byte")?);
            exports.reference(graph, cause).write(out);
        } else {
            out.byte(1);
            for members in [&interface.required, &interface.methods] {
                out.count(members.len())?;
                for &member in members {
                    exports.reference(graph, member).write(out);
                }
            }
        }
        Ok(())
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn prepare_metadata_object_interfaces(&mut self) -> Result<()> {
        let count = self
            .typed
            .metadata_plan
            .as_ref()
            .ok_or(Missing("metadata plan"))?
            .exports
            .definitions
            .len();
        for index in 0..count {
            let def = self
                .typed
                .metadata_plan
                .as_ref()
                .ok_or(Missing("metadata plan"))?
                .exports
                .definitions[index];
            if self
                .graph
                .definitions
                .get(def.index())
                .is_some_and(|def| def.kind == Kind::Trait)
            {
                self.prepare_object_interface(def)?;
            }
        }
        Ok(())
    }

    pub(super) fn read_object_interface(
        &mut self,
        def: DefId,
        members: &[DefId],
        methods: std::ops::Range<usize>,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<()> {
        let interface = match input.row.byte()? {
            0 => return Ok(()),
            1 => {
                let mut required = Vec::new();
                let mut seen = HashSet::default();
                for _ in 0..input.row.count(8)? {
                    let result = input.next_item(Kind::Alias)?;
                    if members.binary_search(&result).is_err() || !seen.insert(result) {
                        return Err("invalid metadata object associated member");
                    }
                    required.push(result);
                }
                let mut methods_from_wire = Vec::new();
                let count = input.row.count(8)?;
                let mut receivers: HashSet<_> = self.typed.associated.members[methods]
                    .iter()
                    .filter(|method| {
                        count != 0
                            && (method.receiver.is_some()
                                || self
                                    .graph
                                    .policy_flag(method.def, crate::names::api_policy::FINAL))
                    })
                    .map(|method| method.def)
                    .collect();
                for _ in 0..count {
                    let slot = input.next_item(Kind::Function)?;
                    if !receivers.remove(&slot) {
                        return Err("invalid metadata object method slot");
                    }
                    methods_from_wire.push(slot);
                }
                Interface {
                    required,
                    methods: methods_from_wire,
                    incompatible: None,
                }
            }
            2 => {
                let reason = *INTERFACE_ERRORS
                    .get(input.row.byte()? as usize)
                    .ok_or("invalid metadata dyn compatibility diagnostic")?;
                let reference = ItemRef::read(&mut input.row)?;
                let cause = input.item(reference)?;
                Interface {
                    incompatible: Some((cause, reason)),
                    ..Interface::default()
                }
            }
            _ => return Err("invalid metadata object interface"),
        };
        let interfaces = self
            .typed
            .traits
            .object_interfaces
            .get_or_insert_with(Box::default);
        if interfaces.insert(def, interface).is_some() {
            return Err("duplicate metadata object interface");
        }
        Ok(())
    }

    pub(super) fn finish_object_headers(&mut self, work: &mut ImportWork<'_>) -> WireResult<()> {
        for object in work.object_shapes.drain(..) {
            let Shape::Object(_, bounds) = self.typed.types.get(object) else {
                unreachable!()
            };
            let first = self.typed.types.object_principal(bounds);
            let equalities: HashSet<_> = self
                .typed
                .types
                .object_bound_list(bounds)
                .iter()
                .filter_map(|bound| match *bound {
                    ObjectBound::Equality(member, inputs, _) => Some((member, inputs)),
                    _ => None,
                })
                .collect();
            for index in 0..self.typed.types.object_bound_list(bounds).len() {
                let row = self.typed.types.object_bound_list(bounds)[index];
                match row {
                    ObjectBound::Principal(def, inputs) | ObjectBound::Supertrait(def, inputs) => {
                        if first.is_none() {
                            return Err("metadata object supertrait has no principal");
                        }
                        if self.graph.call_trait(def).is_some() {
                            self.prepare_object_interface(def)
                                .map_err(|_| "invalid metadata callable object interface")?;
                        } else {
                            let schema = self
                                .typed
                                .traits
                                .schemas
                                .get(&def)
                                .filter(|schema| !schema.auto)
                                .ok_or("invalid metadata object principal")?;
                            let types = &self.typed.types;
                            if schema.lifetimes as usize
                                != types.region_lists.get(inputs.lifetimes).len()
                                || self.generics.range(def).len()
                                    != types.arguments.get(inputs.arguments).len()
                            {
                                return Err("metadata object arguments disagree with its trait");
                            }
                        }
                        let interface = self
                            .typed
                            .traits
                            .object_interfaces
                            .as_ref()
                            .and_then(|interfaces| interfaces.get(&def))
                            .filter(|interface| interface.incompatible.is_none())
                            .ok_or("invalid metadata object trait interface")?;
                        if interface
                            .required
                            .iter()
                            .any(|&member| !equalities.contains(&(member, inputs)))
                        {
                            return Err("metadata object is missing an associated result");
                        }
                    }
                    ObjectBound::Marker(def) | ObjectBound::InheritedMarker(def)
                        if !self.is_auto_trait(def) =>
                    {
                        return Err("invalid metadata object marker");
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }
}
