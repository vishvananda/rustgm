//! rustc's derive also bounds each field type path that begins with one of the
//! item's type parameters, such as `I::Item`, unless the path is that
//! parameter alone (`find_type_parameters`).
use super::{Charge, GenericFlavor, Kind, LexError, NodeId, Site, Span, error};
use crate::syntax::ast::{List, MacroContext, TypeFlavor};

/// A projected field type path bounded by a derived impl, with any enclosing
/// higher-ranked lifetime binders required to keep the predicate in scope.
pub(super) struct Projection {
    pub ty: NodeId,
    pub binders: Vec<NodeId>,
}

/// The bounded paths of the active fields' types, in field order, with
/// rustc's repetitions. Constant expressions and a qualified path's own
/// segments are not field type paths. rustc rejects a type macro in a generic
/// item's field.
pub(super) fn collect(
    site: &Site<'_>,
    fields: &[NodeId],
    charge: &Charge<'_>,
) -> Result<Vec<Projection>, LexError> {
    let mut walk = Walk {
        site,
        charge,
        names: Vec::new(),
        binders: Vec::new(),
        found: Vec::new(),
    };
    for &node in site.ast.list(site.item.generics) {
        let Some(parameter) = site.generic_parameter(node, charge)? else {
            continue;
        };
        if parameter.flavor == GenericFlavor::Type {
            let name = walk.name(parameter.name)?;
            let growth = crate::support::retained::Growth::vector::<&str>(
                walk.names.len(),
                walk.names.capacity(),
                1,
            );
            charge(growth.work, growth.bytes)?;
            walk.names
                .try_reserve(1)
                .map_err(|_| error(site.original.start, "derived parameter allocation failed"))?;
            walk.names.push(name);
        }
    }
    if walk.names.is_empty() {
        return Ok(Vec::new());
    }
    for &field in fields {
        let mut node = field;
        while let Kind::Attributed { value, .. } = site.ast.node(node).kind {
            charge(1, 0)?;
            node = value;
        }
        let Kind::FieldDefinition { ty, .. } = site.ast.node(node).kind else {
            return Err(error(
                site.original.start,
                "derive bounds lost an actual field",
            ));
        };
        walk.ty(ty)?;
    }
    Ok(walk.found)
}

struct Walk<'a> {
    site: &'a Site<'a>,
    charge: &'a Charge<'a>,
    names: Vec<&'a str>,
    binders: Vec<(NodeId, &'a str)>,
    found: Vec<Projection>,
}

impl<'a> Walk<'a> {
    /// A name's identifier, without a raw prefix, as rustc compares symbols.
    fn name(&self, span: Span) -> Result<&'a str, LexError> {
        let text = self
            .site
            .source
            .get(span.start as usize..span.end as usize)
            .ok_or_else(|| error(span.start, "derived name is outside its source"))?;
        Ok(text.strip_prefix("r#").unwrap_or(text))
    }
    fn push_binders(&mut self, list: List) -> Result<usize, LexError> {
        let mark = self.binders.len();
        for &node in self.site.ast.list(list) {
            let Some(parameter) = self.site.generic_parameter(node, self.charge)? else {
                continue;
            };
            let name = self.name(parameter.name)?;
            (self.charge)(self.binders.len(), 0)?;
            if self.binders.iter().any(|&(_, existing)| existing == name) {
                continue;
            }
            let growth = crate::support::retained::Growth::vector::<(NodeId, &str)>(
                self.binders.len(),
                self.binders.capacity(),
                1,
            );
            (self.charge)(growth.work, growth.bytes)?;
            self.binders
                .try_reserve(1)
                .map_err(|_| error(parameter.name.start, "derived binder allocation failed"))?;
            self.binders.push((node, name));
        }
        Ok(mark)
    }
    fn ty(&mut self, node: NodeId) -> Result<(), LexError> {
        (self.charge)(1, 0)?;
        let actual = self.site.ast.node(node);
        match actual.kind {
            Kind::Path {
                absolute: false,
                segments,
            } if self.parameter_path(segments)? => {
                let mut binders = Vec::new();
                if !self.binders.is_empty() {
                    let growth = crate::support::retained::Growth::vector::<NodeId>(
                        0,
                        0,
                        self.binders.len(),
                    );
                    (self.charge)(growth.work, growth.bytes)?;
                    binders.try_reserve_exact(self.binders.len()).map_err(|_| {
                        error(actual.span.start, "derived binder allocation failed")
                    })?;
                    for &(binder, _) in &self.binders {
                        binders.push(binder);
                    }
                }
                let growth = crate::support::retained::Growth::vector::<Projection>(
                    self.found.len(),
                    self.found.capacity(),
                    1,
                );
                (self.charge)(growth.work, growth.bytes)?;
                self.found
                    .try_reserve(1)
                    .map_err(|_| error(actual.span.start, "derived bound allocation failed"))?;
                self.found.push(Projection { ty: node, binders });
                self.segments(segments)
            }
            Kind::Path { segments, .. } => self.segments(segments),
            Kind::Applied {
                arguments, output, ..
            } => self.arguments(arguments, output),
            Kind::Type { flavor, elements } => {
                let elements = self.site.ast.list(elements);
                // An array's length is a constant expression.
                let types = if flavor == TypeFlavor::Array {
                    elements.get(..1).unwrap_or(elements)
                } else {
                    elements
                };
                for &element in types {
                    self.ty(element)?;
                }
                Ok(())
            }
            Kind::Group(value) | Kind::FieldDefinition { ty: value, .. } => self.ty(value),
            Kind::Qualified {
                ty,
                trait_path,
                path,
            } => {
                self.ty(ty)?;
                if let Some(trait_path) = trait_path {
                    self.path_arguments(trait_path)?;
                }
                self.path_arguments(path)
            }
            Kind::FunctionType(index) => {
                let function = self.site.ast.function_types[index as usize];
                let mark = self.push_binders(function.binders)?;
                for &parameter in self.site.ast.list(function.parameters) {
                    self.ty(parameter)?;
                }
                let result = function.result.map_or(Ok(()), |result| self.ty(result));
                self.binders.truncate(mark);
                result
            }
            Kind::TraitType { bounds, .. } => self.bounds(bounds),
            Kind::Macro {
                context: MacroContext::Type,
                ..
            } => Err(error(
                actual.span.start,
                "`derive` cannot be used on items with type macros",
            )),
            // Names, lifetimes, `!`, `_` and constant expressions.
            _ => Ok(()),
        }
    }
    /// A relative path of two or more segments whose first is a parameter.
    fn parameter_path(&self, segments: List) -> Result<bool, LexError> {
        let segments = self.site.ast.list(segments);
        let [first, _, ..] = segments else {
            return Ok(false);
        };
        let Kind::Name(span, _) = self.site.ast.node(*first).kind else {
            return Ok(false);
        };
        (self.charge)(self.names.len(), 0)?;
        let name = self.name(span)?;
        Ok(self.names.contains(&name))
    }
    fn segments(&mut self, segments: List) -> Result<(), LexError> {
        for &segment in self.site.ast.list(segments) {
            (self.charge)(1, 0)?;
            if let Kind::Applied {
                arguments, output, ..
            } = self.site.ast.node(segment).kind
            {
                self.arguments(arguments, output)?;
            }
        }
        Ok(())
    }
    /// The generic arguments of a trait or associated path, which is not
    /// itself a field type path.
    fn path_arguments(&mut self, node: NodeId) -> Result<(), LexError> {
        (self.charge)(1, 0)?;
        match self.site.ast.node(node).kind {
            Kind::Path { segments, .. } => self.segments(segments),
            Kind::Applied {
                arguments, output, ..
            } => self.arguments(arguments, output),
            _ => Ok(()),
        }
    }
    fn arguments(&mut self, arguments: List, output: Option<NodeId>) -> Result<(), LexError> {
        for &argument in self.site.ast.list(arguments) {
            if let Kind::Constraint {
                target,
                value,
                bounds,
            } = self.site.ast.node(argument).kind
            {
                (self.charge)(1, 0)?;
                self.path_arguments(target)?;
                if let Some(value) = value {
                    self.ty(value)?;
                }
                self.bounds(bounds)?;
            } else {
                self.ty(argument)?;
            }
        }
        output.map_or(Ok(()), |output| self.ty(output))
    }
    fn bounds(&mut self, bounds: List) -> Result<(), LexError> {
        for &bound in self.site.ast.list(bounds) {
            (self.charge)(1, 0)?;
            if let Kind::Bound { binders, value, .. } = self.site.ast.node(bound).kind {
                let mark = self.push_binders(binders)?;
                let result = self.path_arguments(value);
                self.binders.truncate(mark);
                result?;
            }
        }
        Ok(())
    }
}
