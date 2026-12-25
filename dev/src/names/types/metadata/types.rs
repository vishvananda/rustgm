use super::objects::{
    object_operand_types, read_object, reference_object_declarations, write_object,
};
use super::{
    ClosureId, DefId, Graph, HashMap, Kind, NonZeroU32, Reader, Region, TypeId, TypedCrate, Types,
    WireResult, Writer,
};
use crate::names::metadata::{Exports, ItemRef, MetadataCapabilities};
use crate::names::types::declarations::generics::{Argument, ConstArgument};
use crate::names::types::store::{Abi, List, OpaqueId, Primitive, Shape};

#[derive(Default)]
pub(in crate::names::types) struct TypeEncoder {
    ids: HashMap<TypeId, u32>,
    pub(super) types: Vec<TypeId>,
    pending: Vec<TypeId>,
}

impl TypeEncoder {
    pub(in crate::names::types) fn index(&mut self, types: &Types, ty: TypeId) -> u32 {
        self.pending.push(ty);
        while let Some(&ty) = self.pending.last() {
            if self.ids.contains_key(&ty) {
                self.pending.pop();
                continue;
            }
            let previous = self.pending.len();
            match types.get(ty) {
                Shape::Array(element, _)
                | Shape::DependentArray(element, _)
                | Shape::Pattern(element, _)
                | Shape::Slice(element)
                | Shape::Pointer(_, element)
                | Shape::Reference(_, _, element) => self.dependency(element),
                Shape::Tuple(elements) => {
                    for &element in types.lists.get(elements) {
                        self.dependency(element);
                    }
                }
                Shape::Function {
                    parameters, result, ..
                } => {
                    self.dependency(result);
                    for &parameter in types.lists.get(parameters) {
                        self.dependency(parameter);
                    }
                }
                Shape::Aggregate(_, _, _, arguments)
                | Shape::Opaque(_, _, _, arguments)
                | Shape::Coroutine(_, arguments)
                | Shape::Future(_, _, arguments) => {
                    for ty in argument_types(types, arguments) {
                        self.dependency(ty);
                    }
                }
                Shape::Generator(_, item, arguments) => {
                    self.dependency(item);
                    for ty in argument_types(types, arguments) {
                        self.dependency(ty);
                    }
                }
                Shape::Item(_, signature, arguments, _)
                | Shape::Projection(_, signature, _, arguments) => {
                    self.dependency(signature);
                    for ty in argument_types(types, arguments) {
                        self.dependency(ty);
                    }
                }
                Shape::Closure(_, signature, arguments, environment) => {
                    self.dependency(signature);
                    self.dependency(environment);
                    for ty in argument_types(types, arguments) {
                        self.dependency(ty);
                    }
                }
                Shape::Object(_, bounds) => {
                    for ty in object_operand_types(types, bounds) {
                        self.dependency(ty);
                    }
                }
                _ => {}
            }
            if previous == self.pending.len() {
                self.pending.pop();
                self.ids
                    .insert(ty, crate::arena_index::offset(self.types.len()));
                self.types.push(ty);
            }
        }
        self.ids[&ty]
    }

    fn dependency(&mut self, ty: TypeId) {
        if !self.ids.contains_key(&ty) {
            self.pending.push(ty);
        }
    }

    pub(super) fn reference_declarations(
        &self,
        graph: &Graph,
        types: &Types,
        from: usize,
        exports: &mut Exports,
    ) {
        for &ty in &self.types[from..] {
            let arguments = match types.get(ty) {
                Shape::Opaque(id, _, _, arguments) | Shape::Future(id, _, arguments) => {
                    exports.reference(graph, id.owner);
                    arguments
                }
                Shape::Aggregate(def, _, _, arguments)
                | Shape::Item(def, _, arguments, _)
                | Shape::Generator(def, _, arguments)
                | Shape::Coroutine(def, arguments) => {
                    exports.reference(graph, def);
                    arguments
                }
                Shape::Projection(member, _, _, arguments) => {
                    exports.reference(graph, member);
                    exports.reference(graph, types.declaring_trait(member));
                    arguments
                }
                Shape::Closure(id, _, arguments, _) => {
                    // The type table is ordered by type dependencies, so
                    // an inner closure can precede its parent here. Local
                    // closures get their ordinals when their owner publishes
                    // its children. Only imports need a reference now.
                    if id.0 & ClosureId::IMPORTED != 0 {
                        exports.reference(graph, id.symbol());
                    }
                    arguments
                }
                Shape::Object(_, bounds) => {
                    reference_object_declarations(graph, types, bounds, exports);
                    continue;
                }
                Shape::Parameter(def, _) | Shape::DependentArray(_, def) | Shape::Foreign(def) => {
                    exports.reference(graph, def);
                    continue;
                }
                _ => continue,
            };
            for &argument in type_arguments(types, arguments) {
                if let Argument::Const(ConstArgument::Parameter(def)) = argument {
                    exports.reference(graph, def);
                }
            }
        }
    }

    pub(super) fn write(
        &self,
        graph: &Graph,
        typed: &TypedCrate,
        capabilities: MetadataCapabilities,
        exports: &mut Exports,
        out: &mut Writer,
    ) -> WireResult<()> {
        out.count(self.types.len())?;
        for &ty in &self.types {
            out.row(|row| self.write_type(graph, typed, capabilities, exports, row, ty))?;
        }
        Ok(())
    }

    fn write_type(
        &self,
        graph: &Graph,
        crate_data: &TypedCrate,
        capabilities: MetadataCapabilities,
        exports: &mut Exports,
        out: &mut Writer,
        ty: TypeId,
    ) -> WireResult<()> {
        let types = &crate_data.types;
        let shape = types.get(ty);
        if let Shape::Object(region, bounds) = shape {
            let operands = object_operand_types(types, bounds);
            out.count(operands.clone().count())?;
            for ty in operands {
                out.word(self.ids[&ty]);
            }
            out.byte(16);
            return write_object(graph, types, exports, out, region, bounds);
        }
        let single;
        let closure;
        let (children, result, arguments) = match shape {
            Shape::Array(element, _)
            | Shape::DependentArray(element, _)
            | Shape::Pattern(element, _)
            | Shape::Slice(element)
            | Shape::Pointer(_, element)
            | Shape::Reference(_, _, element) => {
                single = [element];
                (single.as_slice(), None, List::EMPTY)
            }
            Shape::Tuple(elements) => (types.lists.get(elements), None, List::EMPTY),
            Shape::Function {
                parameters, result, ..
            } => (types.lists.get(parameters), Some(result), List::EMPTY),
            Shape::Item(_, signature, args, _) => (&[][..], Some(signature), args),
            Shape::Generator(_, item, args) => (&[][..], Some(item), args),
            Shape::Projection(_, subject, _, args) => (&[][..], Some(subject), args),
            Shape::Closure(_, signature, args, environment) => {
                closure = [signature, environment];
                (closure.as_slice(), None, args)
            }
            Shape::Aggregate(_, _, _, args)
            | Shape::Opaque(_, _, _, args)
            | Shape::Coroutine(_, args)
            | Shape::Future(_, _, args) => (&[][..], None, args),
            _ => (&[][..], None, List::EMPTY),
        };
        let argument_count = argument_types(types, arguments).count();
        out.count(children.len() + usize::from(result.is_some()) + argument_count)?;
        for ty in children
            .iter()
            .copied()
            .chain(result)
            .chain(argument_types(types, arguments))
        {
            out.word(self.ids[&ty]);
        }
        match shape {
            Shape::Never => out.byte(0),
            Shape::Foreign(def) => {
                out.byte(19);
                exports.reference(graph, def).write(out);
            }
            Shape::Primitive(kind) => {
                out.byte(1);
                out.byte(
                    u8::try_from(kind.ty().index() - 2)
                        .map_err(|_| "metadata tag exceeds one byte")?,
                );
            }
            Shape::Pattern(_, constraint) => {
                out.byte(18);
                if let Some(constraint) = constraint {
                    write_type_pattern(
                        out,
                        types
                            .type_patterns
                            .as_ref()
                            .ok_or("missing type pattern table")?,
                        constraint,
                    );
                } else {
                    out.byte(0);
                }
            }
            Shape::Tuple(_) => out.byte(2),
            Shape::Array(_, length) => {
                out.byte(3);
                out.word(length[0]);
                out.word(length[1]);
            }
            Shape::Slice(_) => out.byte(4),
            Shape::Pointer(mutable, _) => {
                out.byte(5);
                out.byte(mutable.into());
            }
            Shape::Reference(mutable, region, _) => {
                out.byte(6);
                out.byte(mutable.into());
                write_type_region(out, region)?;
            }
            Shape::Function {
                binders,
                unsafe_,
                abi,
                variadic,
                ..
            } => {
                out.byte(7);
                out.word(binders);
                out.byte(unsafe_.into());
                let convention = match abi {
                    Abi::Rust => 0,
                    Abi::C => 1,
                    Abi::CUnwind => 2,
                    Abi::RustCall => 3,
                    Abi::Unadjusted => 4,
                    Abi::Custom => 5,
                    Abi::SysV64 => 6,
                    Abi::SysV64Unwind => 7,
                    Abi::System => 8,
                    Abi::SystemUnwind => 9,
                    Abi::Cdecl => 10,
                    Abi::CdeclUnwind => 11,
                    Abi::Win64 => 12,
                    Abi::Win64Unwind => 13,
                    Abi::EfiApi => 14,
                };
                out.byte(convention | (u8::from(variadic) << 7));
            }
            Shape::Aggregate(def, _, lifetimes, arguments) => {
                out.byte(if arguments == List::EMPTY { 8 } else { 12 });
                exports.reference(graph, def).write(out);
                write_regions(out, types, lifetimes)?;
                if arguments != List::EMPTY {
                    write_arguments(out, graph, types, exports, arguments)?;
                }
            }
            Shape::Parameter(def, _) => {
                out.byte(9);
                exports.reference(graph, def).write(out);
                out.byte(types.sized(ty).into());
                out.byte(types.is_copy(ty).into());
                out.byte(types.is_clone(ty).into());
            }
            Shape::DependentArray(_, parameter) => {
                out.byte(10);
                exports.reference(graph, parameter).write(out);
            }
            Shape::Item(def, _, arguments, lifetimes) => {
                out.byte(11);
                exports.reference(graph, def).write(out);
                write_regions(out, types, lifetimes)?;
                write_arguments(out, graph, types, exports, arguments)?;
            }
            Shape::Projection(member, _, lifetimes, arguments) => {
                let (owner, flags) = types
                    .projection_header(member)
                    .ok_or("missing projection header")?;
                let family = types.arguments.family_arguments(arguments);
                let has_family_inputs = family != (List::EMPTY, List::EMPTY);
                out.byte(if has_family_inputs { 15 } else { 13 });
                exports.reference(graph, member).write(out);
                exports.reference(graph, owner).write(out);
                for flag in flags {
                    out.byte(flag.into());
                }
                write_regions(out, types, lifetimes)?;
                write_arguments(out, graph, types, exports, arguments)?;
                if has_family_inputs {
                    write_regions(out, types, family.0)?;
                    write_arguments(out, graph, types, exports, family.1)?;
                }
            }
            Shape::Closure(id, _, arguments, _) => {
                out.byte(14);
                exports.reference(graph, id.symbol()).write(out);
                write_arguments(out, graph, types, exports, arguments)?;
            }
            Shape::Opaque(id, _, regions, arguments) => {
                out.byte(17);
                exports.reference(graph, id.owner).write(out);
                out.word(
                    crate_data
                        .opaque_returns
                        .as_ref()
                        .ok_or("missing opaque return table")?
                        .get(id)
                        .ordinal,
                );
                out.byte(types.is_copy(ty).into());
                out.byte(types.is_clone(ty).into());
                write_regions(out, types, regions)?;
                write_arguments(out, graph, types, exports, arguments)?;
            }
            Shape::Future(id, regions, arguments)
                if crate_data.async_function(id.owner).is_some() =>
            {
                out.byte(20);
                exports.reference(graph, id.owner).write(out);
                out.word(
                    crate_data
                        .opaque_returns
                        .as_ref()
                        .ok_or("missing opaque return table")?
                        .get(id)
                        .ordinal,
                );
                write_regions(out, types, regions)?;
                write_arguments(out, graph, types, exports, arguments)?;
            }
            Shape::Future(id, regions, arguments)
                if capabilities.resumable_bodies
                    && crate_data.async_closure_owner(ty).is_some() =>
            {
                out.byte(24);
                exports.reference(graph, id.owner).write(out);
                out.byte(
                    u8::try_from(id.index).map_err(|_| "metadata opaque index exceeds one byte")?,
                );
                write_regions(out, types, regions)?;
                write_arguments(out, graph, types, exports, arguments)?;
            }
            Shape::Future(id, regions, arguments)
                if capabilities.resumable_bodies
                    && id.index == 0
                    && graph.def(id.owner).kind == Kind::AsyncBlock =>
            {
                if regions == List::EMPTY {
                    out.byte(21);
                    exports.reference(graph, id.owner).write(out);
                } else {
                    out.byte(25);
                    exports.reference(graph, id.owner).write(out);
                    write_regions(out, types, regions)?;
                }
                write_arguments(out, graph, types, exports, arguments)?;
            }
            Shape::Generator(def, _, arguments) | Shape::Coroutine(def, arguments)
                if capabilities.resumable_bodies =>
            {
                out.byte(if matches!(shape, Shape::Generator(..)) {
                    22
                } else {
                    23
                });
                exports.reference(graph, def).write(out);
                write_arguments(out, graph, types, exports, arguments)?;
            }
            _ => return Err("type is outside the metadata profile"),
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(super) enum TypeReference {
    Nominal,
    Foreign,
    TypeParameter,
    ConstParameter,
    Callable,
    Closure,
    Opaque(u32),
    AsyncFrame(u32),
    AsyncBlock,
    YieldingBlock,
    ResultMember,
    Trait,
    AutoTrait,
}

pub(super) fn read_shape(
    input: &mut Reader<'_>,
    types: &mut Types,
    children: &[TypeId],
    capabilities: MetadataCapabilities,
    mut resolve: impl FnMut(ItemRef, TypeReference) -> WireResult<(DefId, u32)>,
) -> WireResult<Shape<TypeId>> {
    let one = || {
        if let &[ty] = children {
            Ok(ty)
        } else {
            Err("invalid metadata type operand count")
        }
    };
    let shape = match input.byte()? {
        0 if children.is_empty() => Shape::Never,
        19 if children.is_empty() => {
            let (def, _) = resolve(ItemRef::read(input)?, TypeReference::Foreign)?;
            Shape::Foreign(def)
        }
        1 if children.is_empty() => Shape::Primitive(
            *Primitive::ALL
                .get(input.byte()? as usize)
                .ok_or("invalid metadata primitive")?,
        ),
        2 => Shape::Tuple(types.lists.intern(children)),
        3 => Shape::Array(one()?, [input.word()?, input.word()?]),
        4 => Shape::Slice(one()?),
        5 => Shape::Pointer(input.boolean()?, one()?),
        6 => Shape::Reference(input.boolean()?, read_region(input)?, one()?),
        7 => {
            let binders = input.word()?;
            if binders > 65_536 {
                return Err("metadata signature binder count is too large");
            }
            let unsafe_ = input.boolean()?;
            let flags = input.byte()?;
            let variadic = flags & 0x80 != 0;
            let abi = match flags & 0x7f {
                0 => Abi::Rust,
                1 => Abi::C,
                2 => Abi::CUnwind,
                3 => Abi::RustCall,
                4 => Abi::Unadjusted,
                5 => Abi::Custom,
                6 => Abi::SysV64,
                7 => Abi::SysV64Unwind,
                8 => Abi::System,
                9 => Abi::SystemUnwind,
                10 => Abi::Cdecl,
                11 => Abi::CdeclUnwind,
                12 => Abi::Win64,
                13 => Abi::Win64Unwind,
                14 => Abi::EfiApi,
                _ => return Err("unsupported metadata calling convention"),
            };
            if variadic && !abi.permits_variadic() {
                return Err("invalid metadata variadic calling convention");
            }
            let (&result, parameters) = children
                .split_last()
                .ok_or("metadata signature is missing its result")?;
            if abi == Abi::RustCall {
                let valid = parameters.split_last().is_some_and(|(&last, prefix)| {
                    prefix.len() <= 1
                        && (matches!(types.get(last), Shape::Tuple(_))
                            || types.has_parameters(last))
                });
                if !valid {
                    return Err("invalid metadata rust-call parameters");
                }
            }
            Shape::Function {
                binders,
                parameters: types.lists.intern(parameters),
                result,
                unsafe_,
                abi,
                variadic,
            }
        }
        8 if children.is_empty() => {
            let (def, nominal) = resolve(ItemRef::read(input)?, TypeReference::Nominal)?;
            let regions = read_regions(input, types)?;
            Shape::Aggregate(def, nominal, regions, List::EMPTY)
        }
        12 => {
            let (def, nominal) = resolve(ItemRef::read(input)?, TypeReference::Nominal)?;
            let regions = read_regions(input, types)?;
            let arguments = read_arguments(input, types, children, &mut resolve)?;
            Shape::Aggregate(def, nominal, regions, arguments)
        }
        9 if children.is_empty() => {
            let (def, _) = resolve(ItemRef::read(input)?, TypeReference::TypeParameter)?;
            let sized = input.boolean()?;
            let copy = input.boolean()?;
            let clone = input.boolean()?;
            if copy && !clone {
                return Err("invalid metadata parameter capabilities");
            }
            let ty = types.parameter(def, sized, copy, clone);
            types.get(ty)
        }
        10 => {
            let (parameter, _) = resolve(ItemRef::read(input)?, TypeReference::ConstParameter)?;
            Shape::DependentArray(one()?, parameter)
        }
        11 => {
            let (def, _) = resolve(ItemRef::read(input)?, TypeReference::Callable)?;
            let (&signature, children) = children
                .split_first()
                .ok_or("metadata callable has no signature")?;
            if !matches!(types.get(signature), Shape::Function { .. }) {
                return Err("invalid metadata callable signature");
            }
            let lifetimes = read_regions(input, types)?;
            let arguments = read_arguments(input, types, children, &mut resolve)?;
            Shape::Item(def, signature, arguments, lifetimes)
        }
        tag @ (13 | 15) => {
            let (member, _) = resolve(ItemRef::read(input)?, TypeReference::ResultMember)?;
            let (owner, _) = resolve(ItemRef::read(input)?, TypeReference::Trait)?;
            let flags @ [sized, copy, clone] =
                [input.boolean()?, input.boolean()?, input.boolean()?];
            if copy && !clone
                || types
                    .projection_header(member)
                    .is_some_and(|header| header != (owner, flags))
            {
                return Err("inconsistent metadata associated result header");
            }
            if types.projection_header(member).is_none() {
                types.reserve_projection_member(member, owner, sized, (copy, clone));
            }
            let (&subject, arguments) = children
                .split_first()
                .ok_or("metadata projection has no subject")?;
            let lifetimes = read_regions(input, types)?;
            let mut children = arguments.iter().copied();
            let mut arguments = read_argument_prefix(input, types, &mut children, &mut resolve)?;
            if tag == 15 {
                let regions = read_regions(input, types)?;
                let own = read_argument_prefix(input, types, &mut children, &mut resolve)?;
                if (regions, own) == (List::EMPTY, List::EMPTY) {
                    return Err("metadata family application has no family operands");
                }
                arguments = types.arguments.with_family(arguments, (regions, own));
            }
            if children.next().is_some() {
                return Err("extra metadata projection argument type");
            }
            Shape::Projection(member, subject, lifetimes, arguments)
        }
        14 => {
            let (def, _) = resolve(ItemRef::read(input)?, TypeReference::Closure)?;
            let id =
                ClosureId::imported(def).ok_or("metadata closure identity is out of bounds")?;
            let &[signature, environment, ref children @ ..] = children else {
                return Err("metadata closure has no signature or environment");
            };
            if !matches!(types.get(signature), Shape::Function { .. })
                || !matches!(types.get(environment), Shape::Tuple(_))
            {
                return Err("invalid metadata closure signature or environment");
            }
            let arguments = read_arguments(input, types, children, &mut resolve)?;
            Shape::Closure(id, signature, arguments, environment)
        }
        16 => read_object(input, types, children, &mut resolve)?,
        17 => {
            let owner = ItemRef::read(input)?;
            let (owner, index) = resolve(owner, TypeReference::Opaque(input.word()?))?;
            let copy = input.boolean()?;
            let clone = input.boolean()?;
            if copy && !clone {
                return Err("invalid metadata opaque capabilities");
            }
            let regions = read_regions(input, types)?;
            let arguments = read_arguments(input, types, children, &mut resolve)?;
            let ty =
                types.opaque_return(OpaqueId { owner, index }, regions, arguments, (copy, clone));
            types.get(ty)
        }
        20 => {
            let item = ItemRef::read(input)?;
            let (owner, index) = resolve(item, TypeReference::AsyncFrame(input.word()?))?;
            let regions = read_regions(input, types)?;
            let arguments = read_arguments(input, types, children, &mut resolve)?;
            Shape::Future(OpaqueId { owner, index }, regions, arguments)
        }
        tag @ (21 | 25) => {
            if !capabilities.resumable_bodies {
                return Err("generated body type requires resumable metadata capability");
            }
            let item = ItemRef::read(input)?;
            let (owner, _) = resolve(item, TypeReference::AsyncBlock)?;
            let regions = if tag == 25 {
                read_regions(input, types)?
            } else {
                List::EMPTY
            };
            let arguments = read_arguments(input, types, children, &mut resolve)?;
            if !matches!(
                types.arguments.get(arguments).first(),
                Some(Argument::Type(_))
            ) {
                return Err("metadata async block has no output type");
            }
            Shape::Future(OpaqueId { owner, index: 0 }, regions, arguments)
        }
        24 => {
            if !capabilities.resumable_bodies {
                return Err("generated body type requires resumable metadata capability");
            }
            let (owner, _) = resolve(ItemRef::read(input)?, TypeReference::Closure)?;
            let consuming = input.boolean()?;
            let regions = read_regions(input, types)?;
            let arguments = read_arguments(input, types, children, &mut resolve)?;
            let [Argument::Type(output), Argument::Type(closure)] = *types.arguments.get(arguments)
            else {
                return Err("invalid metadata async closure future arguments");
            };
            let Shape::Closure(id, signature, ..) =
                types.get(closure.concrete().ok_or("nonconcrete metadata closure")?)
            else {
                return Err("invalid metadata async closure future receiver");
            };
            if id.symbol() != owner
                || !matches!(types.get(signature), Shape::Function { result, .. } if Some(result) == output.concrete())
                || types.region_lists.get(regions).len() > usize::from(!consuming)
            {
                return Err("invalid metadata async closure future");
            }
            Shape::Future(
                OpaqueId {
                    owner,
                    index: u32::from(consuming),
                },
                regions,
                arguments,
            )
        }
        tag @ (22 | 23) => {
            if !capabilities.resumable_bodies {
                return Err("generated body type requires resumable metadata capability");
            }
            let item = ItemRef::read(input)?;
            let (owner, _) = resolve(item, TypeReference::YieldingBlock)?;
            if tag == 22 {
                let (&item, arguments) = children
                    .split_first()
                    .ok_or("metadata generator has no item type")?;
                let arguments = read_arguments(input, types, arguments, &mut resolve)?;
                Shape::Generator(owner, item, arguments)
            } else {
                let arguments = read_arguments(input, types, children, &mut resolve)?;
                if !matches!(
                    types.arguments.get(arguments),
                    [Argument::Type(_), Argument::Type(_), Argument::Type(_), ..]
                ) {
                    return Err("metadata coroutine has incomplete associated types");
                }
                Shape::Coroutine(owner, arguments)
            }
        }
        18 => {
            let base = one()?;
            let tag = input.byte()?;
            let constraint = if tag == 0 {
                None
            } else {
                let Shape::Primitive(kind @ (Primitive::Integer(_) | Primitive::Char)) =
                    types.get(base)
                else {
                    return Err("invalid metadata pattern scalar base");
                };
                let maximum = super::super::patterns::ranks::numeric_max(kind)
                    .ok_or("invalid numeric pattern type")?;
                let signed = matches!(kind, Primitive::Integer(kind) if kind.is_signed());
                Some(read_type_pattern(
                    input,
                    types.type_patterns.get_or_insert_with(Box::default),
                    tag,
                    maximum,
                    signed,
                )?)
            };
            Shape::Pattern(base, constraint)
        }
        _ => return Err("invalid metadata type tag or operand count"),
    };
    Ok(shape)
}

use super::super::type_patterns::{Form as PatternForm, PatternId, TypePattern, TypePatterns};

fn write_type_pattern(out: &mut Writer, patterns: &TypePatterns, constraint: PatternId) {
    let pattern = patterns.get(constraint);
    out.byte(match pattern.form {
        PatternForm::Range => 1,
        PatternForm::LowerFirst => 2,
        PatternForm::UpperFirst => 3,
    });
    let (start, end) = pattern.bounds();
    out.bits(start);
    out.bits(end);
}

fn read_type_pattern(
    input: &mut Reader<'_>,
    patterns: &mut TypePatterns,
    tag: u8,
    maximum: u128,
    signed: bool,
) -> WireResult<PatternId> {
    let form = match tag {
        1 => PatternForm::Range,
        2 if signed => PatternForm::LowerFirst,
        3 if signed => PatternForm::UpperFirst,
        _ => return Err("invalid metadata type pattern"),
    };
    let start = input.bits()?;
    let end = input.bits()?;
    if (start > end) == (form == PatternForm::Range) || start.max(end) > maximum {
        return Err("invalid metadata type pattern bounds");
    }
    patterns
        .intern(TypePattern::new(form, start, end))
        .map_err(|_| "too many metadata type patterns")
}

pub(super) fn argument_types(
    types: &Types,
    arguments: List,
) -> impl Iterator<Item = TypeId> + Clone + '_ {
    type_arguments(types, arguments).filter_map(|argument| match *argument {
        Argument::Type(ty) => Some(ty.canonical_type()),
        Argument::Const(ConstArgument::Scalar { ty, .. } | ConstArgument::Variant { ty, .. }) => {
            Some(ty)
        }
        Argument::Const(_) => None,
    })
}

fn type_arguments(types: &Types, arguments: List) -> impl Iterator<Item = &Argument> + Clone {
    let (_, family) = types.arguments.family_arguments(arguments);
    types
        .arguments
        .get(arguments)
        .iter()
        .chain(types.arguments.get(family))
}

pub(super) fn write_regions(out: &mut Writer, types: &Types, regions: List) -> WireResult<()> {
    let regions = types.region_lists.get(regions);
    out.count(regions.len())?;
    for &region in regions {
        write_type_region(out, region)?;
    }
    Ok(())
}

pub(super) fn read_regions(input: &mut Reader<'_>, types: &mut Types) -> WireResult<List> {
    let regions = (0..input.count(1)?)
        .map(|_| read_region(input))
        .collect::<WireResult<Vec<_>>>()?;
    Ok(types.region_lists.intern(&regions))
}

pub(super) fn write_arguments(
    out: &mut Writer,
    graph: &Graph,
    types: &Types,
    exports: &mut Exports,
    args: List,
) -> WireResult<()> {
    let args = types.arguments.get(args);
    out.count(args.len())?;
    for &argument in args {
        write_argument(out, graph, exports, argument, |_| None)?;
    }
    Ok(())
}

pub(super) fn write_argument(
    out: &mut Writer,
    graph: &Graph,
    exports: &mut Exports,
    argument: Argument,
    write_type: impl FnOnce(TypeId) -> Option<u32>,
) -> WireResult<()> {
    match argument {
        Argument::Type(ty) => {
            out.byte(0);
            if let Some(index) =
                write_type(ty.concrete().ok_or("unresolved metadata type argument")?)
            {
                out.word(index);
            }
        }
        Argument::Const(ConstArgument::Scalar { ty, bits }) => {
            out.byte(1);
            if let Some(index) = write_type(ty) {
                out.word(index);
            }
            out.bits(u128::from_ne_bytes(bits));
        }
        Argument::Const(ConstArgument::Parameter(def)) => {
            out.byte(2);
            exports.reference(graph, def).write(out);
        }
        Argument::Const(ConstArgument::Variant { ty, ordinal }) => {
            out.byte(3);
            if let Some(index) = write_type(ty) {
                out.word(index);
            }
            out.word(ordinal);
        }
        Argument::Const(_) => return Err("const argument is outside the metadata profile"),
    }
    Ok(())
}

fn read_arguments(
    input: &mut Reader<'_>,
    types: &mut Types,
    children: &[TypeId],
    resolve: &mut impl FnMut(ItemRef, TypeReference) -> WireResult<(DefId, u32)>,
) -> WireResult<List> {
    let mut children = children.iter().copied();
    let arguments = read_argument_prefix(input, types, &mut children, resolve)?;
    if children.next().is_some() {
        return Err("extra metadata argument type");
    }
    Ok(arguments)
}

pub(super) fn read_argument_prefix(
    input: &mut Reader<'_>,
    types: &mut Types,
    children: &mut impl Iterator<Item = TypeId>,
    resolve: &mut impl FnMut(ItemRef, TypeReference) -> WireResult<(DefId, u32)>,
) -> WireResult<List> {
    let count = input.count(1)?;
    let mut result = Vec::with_capacity(count);
    for _ in 0..count {
        result.push(read_argument(
            input,
            |_| {
                children
                    .next()
                    .ok_or("metadata argument is missing its type")
            },
            |item| resolve(item, TypeReference::ConstParameter).map(|(def, _)| def),
        )?);
    }
    Ok(types.arguments.intern(&result))
}

pub(super) fn read_argument<'a>(
    input: &mut Reader<'a>,
    ty: impl FnOnce(&mut Reader<'a>) -> WireResult<TypeId>,
    parameter: impl FnOnce(ItemRef) -> WireResult<DefId>,
) -> WireResult<Argument> {
    let tag = input.byte()?;
    read_argument_payload(tag, input, ty, parameter)
}

pub(super) fn read_argument_payload<'a>(
    tag: u8,
    input: &mut Reader<'a>,
    ty: impl FnOnce(&mut Reader<'a>) -> WireResult<TypeId>,
    parameter: impl FnOnce(ItemRef) -> WireResult<DefId>,
) -> WireResult<Argument> {
    match tag {
        0 => Ok(ty(input)?.into()),
        1 => Ok(Argument::Const(ConstArgument::scalar(
            ty(input)?,
            input.bits()?,
        ))),
        2 => Ok(Argument::Const(ConstArgument::Parameter(parameter(
            ItemRef::read(input)?,
        )?))),
        3 => Ok(Argument::Const(ConstArgument::Variant {
            ty: ty(input)?,
            ordinal: input.word()?,
        })),
        _ => Err("invalid metadata generic argument tag"),
    }
}

pub(super) fn write_region(out: &mut Writer, region: Region) -> WireResult<()> {
    match region {
        Region::Static => out.byte(0),
        Region::Erased => out.byte(1),
        Region::Bound { depth, index } => {
            out.byte(2);
            out.word(depth);
            out.word(index);
        }
        Region::Pending(_) => return Err("metadata type retains an inference region"),
    }
    Ok(())
}

pub(in crate::names::types) fn write_type_region(
    out: &mut Writer,
    region: Region,
) -> WireResult<()> {
    if let Region::Pending(id) = region {
        out.byte(3);
        out.word(id.get());
        return Ok(());
    }
    write_region(out, region)
}

pub(in crate::names::types) fn read_region(input: &mut Reader<'_>) -> WireResult<Region> {
    match input.byte()? {
        0 => Ok(Region::Static),
        1 => Ok(Region::Erased),
        2 => Ok(Region::Bound {
            depth: input.word()?,
            index: input.word()?,
        }),
        3 => {
            let id =
                NonZeroU32::new(input.word()?).ok_or("invalid metadata proof region identity")?;
            Ok(if input.proof_regions {
                Region::Pending(id)
            } else {
                Region::Erased
            })
        }
        _ => Err("invalid metadata region"),
    }
}
