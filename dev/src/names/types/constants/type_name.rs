use std::fmt::{self, Write};

use super::super::declarations::generics::{Argument, ConstArgument};
use super::super::store::{Abi, List, ObjectBound, Region, UNIT, array_length};
use super::{Checker, ClosureId, DefId, Evaluation, Primitive, Result, Shape, Site, TypeId, Value};

impl Evaluation<'_, '_> {
    pub(super) fn const_type_name(&mut self, item: TypeId, site: Site) -> Result<Value> {
        let types = &self.checker.typed.types;
        let Shape::Item(_, _, args, _) = types.get(item) else {
            unreachable!()
        };
        let [Argument::Type(ty)] = types.arguments.get(args) else {
            unreachable!()
        };
        let ty = ty.resolved_type()?;
        let promotion = self.active.is_empty() && !self.retaining_promotion;
        let storage = self.products.storage(promotion);
        if let Some(&value) = storage
            .reflection
            .as_ref()
            .and_then(|values| values.names.get(&ty))
        {
            return Ok(value);
        }
        let mut name = TypeName {
            checker: &self.checker,
            text: String::new(),
            visits: 0,
        };
        name.ty(ty, 0).map_err(|_| {
            self.checker.error(
                site,
                "type name exceeds the supported formatting depth or size",
            )
        })?;
        let value = storage.text_literal(name.text.as_bytes(), Some(Primitive::Str.ty()));
        storage
            .reflection
            .get_or_insert_with(Box::default)
            .names
            .insert(ty, value);
        Ok(value)
    }
}

struct TypeName<'a, 'g> {
    checker: &'a Checker<'g>,
    text: String,
    visits: u32,
}

impl<'a> TypeName<'a, '_> {
    fn guard(&mut self, depth: u32) -> fmt::Result {
        self.visits += 1;
        if depth > 256 || self.visits > 65536 || self.text.len() > 1024 * 1024 {
            return Err(fmt::Error);
        }
        Ok(())
    }

    fn ty(&mut self, ty: TypeId, depth: u32) -> fmt::Result {
        self.guard(depth)?;
        let depth = depth + 1;
        let types = &self.checker.typed.types;
        let ty = types.revealed(ty).unwrap_or(ty);
        match types.get(ty) {
            Shape::Never => self.text.push('!'),
            Shape::Primitive(primitive) => self.text.push_str(primitive.name()),
            Shape::Tuple(fields) => {
                let fields = types.lists.get(fields);
                self.text.push('(');
                self.type_list(fields, depth)?;
                if fields.len() == 1 {
                    self.text.push(',');
                }
                self.text.push(')');
            }
            Shape::Array(element, words) => {
                self.text.push('[');
                self.ty(element, depth)?;
                write!(self.text, "; {}]", array_length(words))?;
            }
            Shape::Slice(element) => {
                self.text.push('[');
                self.ty(element, depth)?;
                self.text.push(']');
            }
            Shape::Reference(mutable, region, referent) => {
                self.text.push('&');
                if matches!(region, Region::Bound { .. }) {
                    self.text.push_str("'_ ");
                }
                if mutable {
                    self.text.push_str("mut ");
                }
                self.ty(referent, depth)?;
            }
            Shape::Pointer(mutable, pointee) => {
                self.text
                    .push_str(if mutable { "*mut " } else { "*const " });
                self.ty(pointee, depth)?;
            }
            Shape::Pattern(base, restriction) => {
                self.ty(base, depth)?;
                self.text.push_str(" is ");
                types.describe_pattern(&mut self.text, base, restriction)?;
            }
            Shape::Function {
                abi,
                variadic,
                parameters,
                result,
                unsafe_,
                ..
            } => {
                self.function(
                    abi,
                    (unsafe_, variadic),
                    types.lists.get(parameters),
                    result,
                    depth,
                )?;
            }
            Shape::Aggregate(def, _, _, args) | Shape::Item(def, _, args, _) => {
                self.path(def);
                let arguments = self.arguments(def, args);
                if !arguments.is_empty() {
                    self.text.push('<');
                    self.argument_list(arguments, depth)?;
                    self.text.push('>');
                }
            }
            Shape::Object(_, bounds) => self.object(types.object_bound_list(bounds), depth)?,
            Shape::Closure(id, ..) => self.closure(id, depth)?,
            Shape::Opaque(id, ..) | Shape::Future(id, ..) => self.path(id.owner),
            Shape::Generator(def, ..) | Shape::Coroutine(def, _) | Shape::Foreign(def) => {
                self.path(def);
            }
            Shape::Parameter(..) | Shape::Projection(..) | Shape::DependentArray(..) => {
                self.text.push('_');
            }
        }
        Ok(())
    }

    fn path(&mut self, def: DefId) {
        use crate::names::external::AutoMarker;
        let graph = self.checker.graph;
        if !graph.has_source_sysroot()
            && let Some(marker) = graph.auto_marker(def)
        {
            self.text.push_str(match marker {
                AutoMarker::Send => "core::marker::Send",
                AutoMarker::Sync => "core::marker::Sync",
                AutoMarker::Unpin => "core::marker::Unpin",
                AutoMarker::UnwindSafe => "core::panic::unwind_safe::UnwindSafe",
                AutoMarker::RefUnwindSafe => "core::panic::unwind_safe::RefUnwindSafe",
            });
        } else {
            graph.write_defining_path(&mut self.text, def);
        }
    }

    fn closure(&mut self, id: ClosureId, depth: u32) -> fmt::Result {
        self.guard(depth)?;
        let owner = if id.0 & ClosureId::IMPORTED == 0 {
            self.checker
                .typed
                .named_closures
                .as_ref()
                .and_then(|owners| owners.get(&id).copied())
        } else {
            self.checker.graph.imported_closure_owner(id.symbol())
        };
        if let Some(owner) = owner {
            let parent =
                ClosureId::from_symbol(owner, self.checker.typed.closure_count).or_else(|| {
                    self.checker
                        .graph
                        .imported_closure_owner(owner)
                        .and_then(|_| ClosureId::imported(owner))
                });
            if let Some(parent) = parent {
                self.closure(parent, depth + 1)?;
            } else {
                self.path(owner);
            }
            self.text.push_str("::");
        }
        self.text.push_str("{{closure}}");
        Ok(())
    }

    fn function(
        &mut self,
        abi: Abi,
        (unsafe_, variadic): (bool, bool),
        parameters: &[TypeId],
        result: TypeId,
        depth: u32,
    ) -> fmt::Result {
        if unsafe_ {
            self.text.push_str("unsafe ");
        }
        if abi != Abi::Rust {
            write!(self.text, "extern \"{}\" ", abi.name())?;
        }
        self.text.push_str("fn(");
        self.type_list(parameters, depth)?;
        if variadic {
            if !parameters.is_empty() {
                self.text.push_str(", ");
            }
            self.text.push_str("...");
        }
        self.text.push(')');
        if result != UNIT {
            self.text.push_str(" -> ");
            self.ty(result, depth)?;
        }
        Ok(())
    }

    fn type_list(&mut self, types: &[TypeId], depth: u32) -> fmt::Result {
        for (index, &ty) in types.iter().enumerate() {
            if index != 0 {
                self.text.push_str(", ");
            }
            self.ty(ty, depth)?;
        }
        Ok(())
    }

    fn arguments(&self, def: DefId, args: List) -> &'a [Argument] {
        let arguments = self.checker.typed.types.arguments.get(args);
        let generics = &self.checker.generics;
        let parameters = generics.parameters[generics.range(def)]
            .iter()
            .filter(|parameter| {
                !matches!(parameter.kind, crate::syntax::items::GenericKind::Lifetime)
            });
        // A default may be omitted only if every argument after it is also omitted.
        let mut needed = 0;
        let mut matched = 0;
        for (index, (parameter, argument)) in parameters.zip(arguments).enumerate() {
            if generics.defaults.get(&parameter.def) != Some(argument) {
                needed = index + 1;
            }
            matched = index + 1;
        }
        if matched == arguments.len() {
            &arguments[..needed]
        } else {
            arguments
        }
    }

    fn argument_list(&mut self, arguments: &[Argument], depth: u32) -> fmt::Result {
        for (index, &argument) in arguments.iter().enumerate() {
            if index != 0 {
                self.text.push_str(", ");
            }
            match argument {
                Argument::Type(ty) => self.ty(ty.concrete().ok_or(fmt::Error)?, depth)?,
                Argument::Const(value) => self.constant(value, depth)?,
            }
        }
        Ok(())
    }

    fn constant(&mut self, value: ConstArgument, depth: u32) -> fmt::Result {
        self.guard(depth)?;
        match value {
            ConstArgument::Scalar { ty, bits } => {
                let bits = u128::from_ne_bytes(bits);
                match self.checker.typed.types.get(ty) {
                    Shape::Primitive(Primitive::Integer(kind)) if kind.is_signed() => {
                        write!(self.text, "{}", super::signed_value(bits, kind))?;
                    }
                    Shape::Primitive(Primitive::Bool) => write!(self.text, "{}", bits != 0)?,
                    Shape::Primitive(Primitive::Char) => {
                        let scalar = u32::try_from(bits)
                            .ok()
                            .and_then(char::from_u32)
                            .ok_or(fmt::Error)?;
                        write!(self.text, "{scalar:?}")?;
                    }
                    _ => write!(self.text, "{bits}")?,
                }
            }
            ConstArgument::Aggregate { ty, .. } | ConstArgument::Variant { ty, .. } => {
                self.ty(ty, depth + 1)?;
            }
            ConstArgument::Parameter(_) | ConstArgument::Infer(_) => self.text.push('_'),
        }
        Ok(())
    }

    fn object(&mut self, bounds: &[ObjectBound], depth: u32) -> fmt::Result {
        self.text.push_str("dyn ");
        let mut has_bound = false;
        for &bound in bounds {
            match bound {
                ObjectBound::Principal(def, inputs) => {
                    self.path(def);
                    let arguments = self.arguments(def, inputs.arguments);
                    let has_arguments = !arguments.is_empty();
                    if has_arguments {
                        self.text.push('<');
                        self.argument_list(arguments, depth)?;
                    }
                    let mut open = has_arguments;
                    for &bound in bounds {
                        if let ObjectBound::Equality(member, _, target) = bound {
                            self.text.push_str(if open { ", " } else { "<" });
                            open = true;
                            let graph = self.checker.graph;
                            self.text.push_str(graph.names.get(graph.def(member).name));
                            self.text.push_str(" = ");
                            self.ty(target, depth)?;
                        }
                    }
                    if open {
                        self.text.push('>');
                    }
                }
                ObjectBound::Marker(def) => {
                    if has_bound {
                        self.text.push_str(" + ");
                    }
                    self.path(def);
                }
                _ => continue,
            }
            has_bound = true;
        }
        Ok(())
    }
}
