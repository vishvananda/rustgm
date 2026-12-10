//! Impl formals preserve parsed constraints; nominal applications carry names only.
use super::{GenericFlavor, ItemKind, Kind, LexError, NodeId, Output, error};
use crate::{support::constness::Constness, syntax::ast::List};
impl Output<'_> {
    pub(super) fn generics(&mut self, implementation: Option<&str>) -> Result<(), LexError> {
        let parameters = self.site.ast.list(self.site.item.generics);
        if parameters.is_empty() {
            return Ok(());
        }
        self.text("<")?;
        for &node in parameters {
            let Some(parameter) = self.site.generic_parameter(node, self.charge)? else {
                continue;
            };
            if implementation.is_some() && parameter.flavor == GenericFlavor::Const {
                self.text("const")?;
            }
            self.spelling(parameter.name, parameter.flavor == GenericFlavor::Lifetime)?;
            if let Some(path) = implementation {
                if parameter.flavor == GenericFlavor::Const {
                    self.text(":")?;
                    self.field(parameter.ty.ok_or_else(|| {
                        error(parameter.name.start, "derived const formal lost its type")
                    })?)?;
                }
                let added = parameter.flavor == GenericFlavor::Type && self.adds_bound(path);
                let bounded = parameter.bounds.start != parameter.bounds.end;
                if added
                    && matches!(self.site.item.kind, ItemKind::Union { .. })
                    && matches!(path, "crate::clone::Clone" | "crate::clone::TrivialClone")
                {
                    self.text(":crate::marker::Copy+")?;
                    if self.site.const_ {
                        self.text("[const]")?;
                    }
                    self.text(path)?;
                    if bounded {
                        self.text("+")?;
                        self.bounds(parameter.bounds)?;
                    }
                } else if bounded || added {
                    self.text(":")?;
                    self.bounds(parameter.bounds)?;
                    if added {
                        if bounded {
                            self.text("+")?;
                        }
                        self.derived_bound(path)?;
                    }
                }
            }
            // Source defaults constrain the nominal declaration, not its impl formals.
            self.text(",")?;
        }
        self.text(">")
    }
    /// rustc's derives bound every type parameter and projected field type,
    /// except `StructuralPartialEq` and an enum's `Default`.
    fn adds_bound(&self, path: &str) -> bool {
        path != "crate::marker::StructuralPartialEq"
            && !(path == "crate::default::Default"
                && matches!(self.site.item.kind, ItemKind::Enum { .. }))
    }
    /// Packed Debug copies fields before borrowing the temporary.
    fn derived_bound(&mut self, path: &str) -> Result<(), LexError> {
        if matches!(self.site.item.kind, ItemKind::Union { .. })
            && matches!(path, "crate::clone::Clone" | "crate::clone::TrivialClone")
        {
            self.text("crate::marker::Copy+")?;
        }
        if self.site.const_ {
            self.text("[const]")?;
        }
        self.text(path)?;
        if self.site.packed_debug && path == "crate::fmt::Debug" {
            self.text("+crate::marker::Copy")?;
        }
        Ok(())
    }
    fn binder_nodes(&mut self, binders: &[NodeId]) -> Result<(), LexError> {
        self.text("for<")?;
        for &node in binders {
            let Some(parameter) = self.site.generic_parameter(node, self.charge)? else {
                continue;
            };
            self.spelling(parameter.name, parameter.flavor == GenericFlavor::Lifetime)?;
            if parameter.bounds.start != parameter.bounds.end {
                self.text(":")?;
                self.bounds(parameter.bounds)?;
            }
            self.text(",")?;
        }
        self.text(">")
    }
    fn bounds(&mut self, bounds: List) -> Result<(), LexError> {
        for (index, &node) in self.site.ast.list(bounds).iter().enumerate() {
            (self.charge)(1, 0)?;
            let Kind::Bound {
                optional,
                constness,
                quantified,
                binders,
                value,
            } = self.site.ast.node(node).kind
            else {
                return Err(error(
                    self.site.original.start,
                    "source derive bound requires a wider parsed profile",
                ));
            };
            if index != 0 {
                self.text("+")?;
            }
            if optional {
                self.text("?")?;
            }
            if quantified || binders.start != binders.end {
                let list = self.site.ast.list(binders);
                self.binder_nodes(list)?;
            }
            match constness {
                Constness::Ordinary => {}
                Constness::Conditional => self.text("[const]")?,
                Constness::Const => self.text("const")?,
            }
            self.constraint_type(value)?;
        }
        Ok(())
    }
    fn constraint_type(&mut self, node: NodeId) -> Result<(), LexError> {
        if let Kind::Name(span, _) = self.site.ast.node(node).kind
            && self
                .site
                .source
                .get(span.start as usize..span.end as usize)
                .is_some_and(|name| name.starts_with('\''))
        {
            self.spelling(span, true)
        } else {
            self.field(node)
        }
    }
    pub(super) fn where_predicates(&mut self, path: &str) -> Result<(), LexError> {
        let predicates = self.site.ast.list(self.site.item.where_clause);
        let projections = if self.adds_bound(path) {
            self.projections
        } else {
            &[]
        };
        if !predicates.is_empty() || !projections.is_empty() {
            self.text("where")?;
        }
        for &node in predicates {
            (self.charge)(1, 0)?;
            let Kind::Where {
                quantified,
                binders,
                ty,
                bounds,
            } = self.site.ast.node(node).kind
            else {
                return Err(error(
                    self.site.original.start,
                    "derive lost its parsed where predicate",
                ));
            };
            if quantified || binders.start != binders.end {
                let list = self.site.ast.list(binders);
                self.binder_nodes(list)?;
            }
            self.constraint_type(ty)?;
            self.text(":")?;
            self.bounds(bounds)?;
            self.text(",")?;
        }
        // rustc appends these after the written predicates, without merging.
        for projection in projections {
            (self.charge)(1, 0)?;
            if !projection.binders.is_empty() {
                self.binder_nodes(&projection.binders)?;
            }
            self.field(projection.ty)?;
            self.text(":")?;
            self.derived_bound(path)?;
            self.text(",")?;
        }
        Ok(())
    }
}
