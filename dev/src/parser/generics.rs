use crate::lexer::Kind;
use crate::source::Diagnostic;
use crate::syntax::items::{Generic, GenericKind};
use crate::syntax::{Children, NodeId, Syntax, UnaryOp};
use crate::token_tree::Style;

use super::{Parser, Result};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PathMode {
    Simple,
    Attribute,
    Expression,
    Type,
}

impl PathMode {
    fn allows_arguments(self) -> bool {
        matches!(self, Self::Expression | Self::Type)
    }
}

fn opens_angles(spelling: &str) -> bool {
    matches!(spelling, "<" | "<<" | "<<=" | "<-")
}

impl<const CRATE_MODE: bool, const CLASSIFIED: bool> Parser<'_, CRATE_MODE, CLASSIFIED> {
    fn angle_end(&mut self) -> Result<bool> {
        Ok(matches!(self.text()?, ">" | ">>" | ">>=" | ">="))
    }

    fn take_angle(&mut self, angle: &str) -> Result<()> {
        let spelling = self.text()?;
        if !spelling.starts_with(angle) {
            return Err(self.error("expected punctuation")?);
        }
        if spelling == angle {
            self.take()?;
        } else {
            let mut span = self.current_token()?.span;
            span.start += 1;
            self.cursor.keep_punctuation(span);
        }
        Ok(())
    }

    fn angles(&mut self, mut entry: impl FnMut(&mut Self) -> Result<NodeId>) -> Result<Children> {
        self.take_angle("<")?;
        let mark = self.scratch.len();
        while !self.angle_end()? {
            let node = entry(self)?;
            self.scratch.push(node);
            if !self.eat(",")? {
                break;
            }
        }
        self.take_angle(">")?;
        Ok(self.list(mark))
    }

    pub(super) fn starts_impl_generics(&mut self) -> Result<bool> {
        if self.text()? != "<" {
            return Ok(false);
        }
        let Some(next) = self.cursor.peek_next()? else {
            return Ok(false);
        };
        Ok(matches!(
            next.token.kind,
            Kind::Lifetime | Kind::RawLifetime | Kind::OuterLineDoc | Kind::OuterBlockDoc
        ) || matches!(self.spelling(next.token.span), ">" | "#" | "const")
            || (self.name(next.token) && matches!(self.third_text()?, ">" | "," | ":" | "=")))
    }

    pub(super) fn generic_parameters(&mut self) -> Result<Children> {
        if opens_angles(self.text()?) {
            self.angles(|parser| parser.generic_parameter(false))
        } else {
            Ok(Children::default())
        }
    }

    pub(super) fn binders(&mut self) -> Result<Option<Children>> {
        if self.eat("for")? {
            Ok(Some(self.angles(|parser| parser.generic_parameter(true))?))
        } else {
            Ok(None)
        }
    }

    fn generic_parameter(&mut self, binder: bool) -> Result<NodeId> {
        let owner = self.owner_start();
        let attrs = self.attributes(Style::Outer)?;
        let start = self.offset()?;
        let (kind, name) = if let Some(lifetime) = self.lifetime(true)? {
            (GenericKind::Lifetime, lifetime)
        } else if binder {
            return Err(self.error("for binder requires lifetime parameters")?);
        } else if self.eat("const")? {
            (GenericKind::Const, self.identifier()?)
        } else {
            (GenericKind::Type, self.identifier()?)
        };
        let (ty, bounds, default);
        if matches!(kind, GenericKind::Const) {
            self.expect(":")?;
            ty = Some(self.ty()?.0);
            bounds = Children::default();
            default = if self.eat("=")? {
                Some(self.const_argument()?)
            } else {
                None
            };
        } else {
            ty = None;
            bounds = if self.eat(":")? {
                if matches!(kind, GenericKind::Lifetime) {
                    self.lifetime_bounds()?
                } else {
                    self.bounds()?
                }
            } else {
                Children::default()
            };
            default = if matches!(kind, GenericKind::Type) && self.eat("=")? {
                Some(self.ty()?.0)
            } else {
                None
            };
        }
        let id = self.table_index(self.arena.items.generics.len())?;
        self.arena.items.generics.push(Generic {
            kind,
            name,
            ty,
            bounds,
            default,
        });
        let node = self.push(start, Syntax::Generic(id));
        self.attach(node, owner, attrs, None)
    }

    pub(super) fn simple_path(&mut self) -> Result<NodeId> {
        if let Some(path) = self.module_path_fragment("expected path segment")? {
            return Ok(path);
        }
        self.path_in(PathMode::Simple)
    }

    /// A captured `path` fragment, or a `ty` fragment that is a plain path,
    /// supplies a whole module-style path: a use path, a visibility
    /// restriction or an item macro path. Such a path cannot have generic
    /// arguments, and nothing can extend it with further segments.
    pub(super) fn module_path_fragment(
        &mut self,
        not_path: &'static str,
    ) -> Result<Option<NodeId>> {
        let Some(kind @ (super::FragmentKind::Path | super::FragmentKind::Ty)) =
            self.opaque_kind()?
        else {
            return Ok(None);
        };
        let offset = self.offset()?;
        let path = self.install_opaque_kind(kind, kind)?;
        let arguments = Diagnostic {
            offset,
            message: "unexpected generic arguments in path",
        };
        let segments = match self.arena.node(path).kind {
            Syntax::Name | Syntax::CrateRoot => return Ok(Some(path)),
            Syntax::Path(_, segments) => segments,
            Syntax::Applied(..) => return Err(arguments),
            _ => {
                return Err(Diagnostic {
                    offset,
                    message: not_path,
                });
            }
        };
        if self.arena.children(segments).any(|segment| {
            !matches!(
                self.arena.node(segment).kind,
                Syntax::Name | Syntax::CrateRoot
            )
        }) {
            return Err(arguments);
        }
        Ok(Some(path))
    }

    pub(super) fn path_in(&mut self, mode: PathMode) -> Result<NodeId> {
        self.path_with_nesting(mode, false)
    }

    pub(super) fn type_atom_path(&mut self) -> Result<NodeId> {
        self.path_with_nesting(PathMode::Type, true)
    }

    fn path_with_nesting(&mut self, mode: PathMode, already_nested: bool) -> Result<NodeId> {
        let (start, spelling) = self.peek()?.map_or((self.cursor.end, ""), |lexed| {
            (lexed.token.span.start, self.spelling(lexed.token.span))
        });
        if CRATE_MODE && mode.allows_arguments() && opens_angles(spelling) {
            // A type atom has already charged this level. Each qualified
            // subject enters a new type level through ty().
            if already_nested {
                return self.qualified_path(start, mode);
            }
            return self.nested(|parser| parser.qualified_path(start, mode));
        }
        let absolute = spelling == "::";
        if absolute {
            self.take()?;
        }
        self.path_segments(start, absolute, mode)
    }

    fn trait_path(&mut self) -> Result<NodeId> {
        if let Some(kind @ (super::FragmentKind::Path | super::FragmentKind::Ty)) =
            self.opaque_kind()?
        {
            let offset = self.offset()?;
            let path = self.install_opaque_kind(kind, kind)?;
            // An opaque type can name a trait here only if it is a path.
            // Unlike module paths, trait paths admit generic arguments.
            if !matches!(
                self.arena.node(path).kind,
                Syntax::Name | Syntax::CrateRoot | Syntax::Path(..) | Syntax::Applied(..)
            ) {
                return Err(Diagnostic {
                    offset,
                    message: "expected path segment",
                });
            }
            return Ok(path);
        }
        self.path_in(PathMode::Type)
    }

    fn qualified_path(&mut self, start: u32, mode: PathMode) -> Result<NodeId> {
        self.take_angle("<")?;
        let ty = self.ty()?.0;
        let trait_path = if self.eat("as")? {
            Some(self.trait_path()?)
        } else {
            None
        };
        self.take_angle(">")?;
        self.expect("::")?;
        let rest_start = self.offset()?;
        let rest = self.path_segments(rest_start, false, mode)?;
        Ok(self.push(start, Syntax::Qualified(ty, trait_path, rest)))
    }

    pub(super) fn simple_path_segment(&mut self) -> Result<NodeId> {
        if self.text()? == "Self" {
            return Err(self.error("expected path segment")?);
        }
        self.path_segment()
    }

    fn path_segments(&mut self, start: u32, absolute: bool, mode: PathMode) -> Result<NodeId> {
        let first = self.path_segment_in(mode)?;
        let first = self.path_arguments(first, mode)?;
        if !absolute
            && self.text()? != "::"
            && (!CRATE_MODE || matches!(self.arena.node(first).kind, Syntax::Name))
        {
            return Ok(first);
        }
        let mark = self.scratch.len();
        self.scratch.push(first);
        while self.eat("::")? {
            let next = self.path_segment_in(mode)?;
            let next = self.path_arguments(next, mode)?;
            self.scratch.push(next);
        }
        let segments = self.list(mark);
        Ok(self.push(start, Syntax::Path(absolute, segments)))
    }

    fn path_segment_in(&mut self, mode: PathMode) -> Result<NodeId> {
        if mode == PathMode::Simple {
            self.simple_path_segment()
        } else {
            self.path_segment()
        }
    }

    fn path_arguments(&mut self, base: NodeId, mode: PathMode) -> Result<NodeId> {
        if !CRATE_MODE || !mode.allows_arguments() {
            return Ok(base);
        }
        let spelling = self.text()?;
        if mode == PathMode::Type && (opens_angles(spelling) || spelling == "(") {
            return self.apply_arguments(base, spelling);
        }
        if spelling == "::" {
            let next = self.next_text()?;
            if opens_angles(next) || next == "(" {
                self.take()?;
                return self.apply_arguments(base, next);
            }
        }
        Ok(base)
    }

    pub(super) fn apply_arguments(&mut self, base: NodeId, spelling: &str) -> Result<NodeId> {
        let parenthesized = spelling == "(";
        let (arguments, result) = if parenthesized {
            self.take()?;
            let arguments = self.comma_list(")", None, |parser| Ok(parser.ty()?.0))?;
            let result = if self.eat("->")? {
                Some(self.type_no_bounds()?.0)
            } else {
                None
            };
            (arguments, result)
        } else {
            (self.angles(Self::generic_argument)?, None)
        };
        Ok(self.push(
            self.span(base).start,
            Syntax::Applied(base, arguments, result, parenthesized),
        ))
    }

    fn generic_argument(&mut self) -> Result<NodeId> {
        if let Some(kind) = self.opaque_kind()?
            && matches!(
                kind,
                super::FragmentKind::Literal
                    | super::FragmentKind::Block
                    | super::FragmentKind::Expr
                    | super::FragmentKind::Expr2021
            )
        {
            let diagnostic = self.error("expected path segment")?;
            let node = self.install_opaque_kind(kind, kind)?;
            // As for an unbraced constant argument, a forwarded expression is
            // a literal, a negated literal, a block or a one-segment path.
            let allowed = match self.arena.node(node).kind {
                Syntax::Literal(_)
                | Syntax::DeferredLiteral(..)
                | Syntax::Block(..)
                | Syntax::Name => true,
                Syntax::Unary(UnaryOp::Negate, child) => matches!(
                    self.arena.node(child).kind,
                    Syntax::Literal(_) | Syntax::DeferredLiteral(..)
                ),
                _ => false,
            };
            return if allowed { Ok(node) } else { Err(diagnostic) };
        }

        if let Some(lifetime) = self.lifetime(true)? {
            return Ok(self.arena.push(lifetime, Syntax::Name));
        }
        if matches!(self.text()?, "{" | "-")
            || self
                .peek()?
                .is_some_and(|lexed| self.is_literal_token(lexed.token))
        {
            return self.const_argument();
        }
        let target = self.ty()?.0;
        if matches!(self.text()?, "=" | ":") {
            let segment = match self.arena.node(target).kind {
                Syntax::Name => true,
                Syntax::Path(false, parts) => self.arena.children(parts).len() == 1,
                _ => false,
            };
            if !segment {
                return Err(self.error("associated constraint requires one path segment")?);
            }
            let (equality, bounds) = if self.eat("=")? {
                (Some(self.ty()?.0), Children::default())
            } else {
                self.take()?;
                (None, self.bounds()?)
            };
            return Ok(self.push(
                self.span(target).start,
                Syntax::Constraint(target, equality, bounds),
            ));
        }
        Ok(target)
    }

    fn const_argument(&mut self) -> Result<NodeId> {
        if let Some(kind) = self.opaque_kind()?
            && matches!(
                kind,
                super::FragmentKind::Literal | super::FragmentKind::Block
            )
        {
            return self.install_opaque_kind(kind, kind);
        }
        let start = self.offset()?;
        if self.eat("-")? {
            let Some(literal) = self.literal()? else {
                return Err(self.error("expected literal")?);
            };
            return Ok(self.push(start, Syntax::Unary(UnaryOp::Negate, literal)));
        }
        if self.text()? == "{" {
            return self.plain_block();
        }
        if let Some(literal) = self.literal()? {
            return Ok(literal);
        }
        self.identifier()
            .map(|name| self.arena.push(name, Syntax::Name))
    }

    pub(super) fn where_clause(&mut self) -> Result<Children> {
        let mark = self.scratch.len();
        self.where_predicates()?;
        Ok(self.list(mark))
    }

    pub(super) fn where_predicates(&mut self) -> Result<()> {
        if self.eat("where")? {
            while !matches!(self.text()?, "{" | ";" | "=" | "") {
                let start = self.offset()?;
                let binders = self.binders()?;
                let lifetime = if binders.is_none() {
                    self.lifetime(true)?
                } else {
                    None
                };
                let subject = if let Some(span) = lifetime {
                    self.arena.push(span, Syntax::Name)
                } else {
                    self.ty()?.0
                };
                self.expect(":")?;
                let bounds = if lifetime.is_some() {
                    self.lifetime_bounds()?
                } else {
                    self.bounds()?
                };
                let node = self.push(start, Syntax::Where(binders, subject, bounds));
                self.scratch.push(node);
                if !self.eat(",")? {
                    break;
                }
            }
        }
        Ok(())
    }

    fn lifetime_bounds(&mut self) -> Result<Children> {
        let mark = self.scratch.len();
        while let Some(span) = self.lifetime(true)? {
            let lifetime = self.arena.push(span, Syntax::Name);
            let bound = self.arena.push(
                span,
                Syntax::Bound(false, None, lifetime, crate::syntax::BoundConst::None),
            );
            self.scratch.push(bound);
            if !self.eat("+")? {
                break;
            }
        }
        Ok(self.list(mark))
    }

    fn starts_bound(&mut self) -> Result<bool> {
        let text = self.text()?;
        Ok(matches!(
            text,
            "?" | "for" | "(" | "[" | "const" | "::" | "Self" | "self" | "super" | "crate" | "use"
        ) || self.peek()?.is_some_and(|lexed| {
            matches!(lexed.token.kind, Kind::Lifetime | Kind::RawLifetime)
                || CLASSIFIED
                    && lexed.token.kind == Kind::OpaqueFragment
                    && matches!(
                        super::FragmentKind::opaque_kind(lexed.suffix_start),
                        super::FragmentKind::Path | super::FragmentKind::Ty
                    )
                || CLASSIFIED && lexed.token.kind == Kind::CrateRoot
                || self.name(lexed.token)
        }))
    }

    pub(super) fn trait_bounds(&mut self, start: u32, allow_bounds: bool) -> Result<Children> {
        if !self.starts_bound()? {
            return Err(Diagnostic {
                offset: start,
                message: "trait type requires a bound",
            });
        }
        if allow_bounds {
            self.bounds()
        } else {
            // A single-bound type leaves a following `+` to its caller.
            let bound = self.bound()?;
            Ok(self.arena.list(&[bound]))
        }
    }

    pub(super) fn bounds(&mut self) -> Result<Children> {
        let mark = self.scratch.len();
        self.more_bounds()?;
        Ok(self.list(mark))
    }

    fn more_bounds(&mut self) -> Result<()> {
        while self.starts_bound()? {
            let bound = self.bound()?;
            self.scratch.push(bound);
            if !self.eat("+")? {
                break;
            }
        }
        Ok(())
    }

    pub(super) fn higher_ranked_trait_type(
        &mut self,
        start: u32,
        binders: Option<Children>,
        allow_bounds: bool,
    ) -> Result<NodeId> {
        let constant = self.const_bound_qualifier()?;
        let value = self.bound_value(false, binders)?;
        let first = self.push(start, Syntax::Bound(false, binders, value, constant));
        let more = allow_bounds && self.eat("+")?;
        self.trait_type_from_bound(start, first, more)
    }

    pub(super) fn trait_type_from_bound(
        &mut self,
        start: u32,
        first: NodeId,
        more: bool,
    ) -> Result<NodeId> {
        let mark = self.scratch.len();
        self.scratch.push(first);
        if more {
            self.more_bounds()?;
        }
        let bounds = self.list(mark);
        Ok(self.push(start, Syntax::TraitType(false, bounds)))
    }

    fn bound(&mut self) -> Result<NodeId> {
        let start = self.offset()?;
        if self.eat("use")? {
            let names = self.angles(|parser| {
                let name = if let Some(span) = parser.lifetime(true)? {
                    span
                } else if parser.text()? == "Self" {
                    parser.take()?
                } else {
                    parser.identifier()?
                };
                Ok(parser.arena.push(name, Syntax::Name))
            })?;
            return Ok(self.push(start, Syntax::PreciseCapture(names)));
        }
        let grouped = self.eat("(")?;
        let mut constant = self.const_bound_qualifier()?;
        let relaxed = self.eat("?")?;
        let binders = self.binders()?;
        if binders.is_some() && constant == crate::syntax::BoundConst::None {
            constant = self.const_bound_qualifier()?;
        }
        let value = self.bound_value(relaxed, binders)?;
        if grouped {
            self.expect(")")?;
        }
        Ok(self.push(start, Syntax::Bound(relaxed, binders, value, constant)))
    }

    fn const_bound_qualifier(&mut self) -> Result<crate::syntax::BoundConst> {
        use crate::syntax::BoundConst;
        if self.eat("[")? {
            self.expect("const")?;
            self.expect("]")?;
            Ok(BoundConst::Conditional)
        } else if self.eat("const")? {
            Ok(BoundConst::Always)
        } else {
            Ok(BoundConst::None)
        }
    }

    fn bound_value(&mut self, relaxed: bool, binders: Option<Children>) -> Result<NodeId> {
        if binders.is_some() && (relaxed || self.text()? == "?") {
            return Err(self.error("higher-ranked bounds cannot relax trait requirements")?);
        }
        if let Some(lexed) = self.peek()?
            && matches!(lexed.token.kind, Kind::Lifetime | Kind::RawLifetime)
        {
            if binders.is_some() || relaxed {
                return Err(self.error("higher-ranked bound requires a trait")?);
            }
            let lifetime = self.lifetime(true)?.ok_or(Diagnostic {
                offset: lexed.token.span.start,
                message: "expected a lifetime",
            })?;
            Ok(self.arena.push(lifetime, Syntax::Name))
        } else {
            self.trait_path()
        }
    }
}
