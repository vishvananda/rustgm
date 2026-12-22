use crate::lexer::Kind;
use crate::syntax::items::{FunctionType, Visibility};
use crate::syntax::{NodeId, Syntax, TypeFlavor};
use crate::token_tree::Style;

use super::{Parser, Result};

impl<const CRATE_MODE: bool, const CLASSIFIED: bool> Parser<'_, CRATE_MODE, CLASSIFIED> {
    // The flag records whether an ungrouped path ends the type, so casts can
    // diagnose a following '<' or '<<' without walking the type again.
    pub(super) fn ty(&mut self) -> Result<(NodeId, bool)> {
        self.nested(|parser| parser.type_atom(true))
    }

    pub(super) fn type_no_bounds(&mut self) -> Result<(NodeId, bool)> {
        self.nested(|parser| parser.type_atom(false))
    }

    fn type_atom(&mut self, allow_bounds: bool) -> Result<(NodeId, bool)> {
        if self.opaque_kind()? == Some(super::FragmentKind::Literal) {
            return Err(self.error("expected path segment")?);
        }
        if let Some(node) = self.install_opaque(super::FragmentKind::Ty)? {
            return Ok((node, false));
        }
        let start = self.offset()?;
        let node = match self.text()? {
            "_" => {
                self.take()?;
                self.push(start, Syntax::InferType)
            }
            "!" => {
                self.take()?;
                self.push(start, Syntax::NeverType)
            }
            "(" => {
                self.take()?;
                let first = if self.text()? == ")" {
                    None
                } else {
                    Some(self.ty()?.0)
                };
                if let Some(child) = first
                    && !self.eat(",")?
                {
                    self.expect(")")?;
                    return Ok((self.push(start, Syntax::Group(child)), false));
                }
                let children = self.comma_list(")", first, |parser| Ok(parser.ty()?.0))?;
                self.push(start, Syntax::Type(TypeFlavor::Tuple, children))
            }
            "[" => {
                self.take()?;
                let element = self.ty()?.0;
                let count = if self.eat(";")? {
                    Some(self.array_count()?)
                } else {
                    None
                };
                self.expect("]")?;
                let (flavor, children) = if let Some(count) = count {
                    (TypeFlavor::Array, self.arena.list(&[element, count]))
                } else {
                    (TypeFlavor::Slice, self.arena.list(&[element]))
                };
                self.push(start, Syntax::Type(flavor, children))
            }
            "&" | "&&" => {
                self.eat_half("&", "&&")?;
                let lifetime = self
                    .lifetime(true)?
                    .map(|span| self.arena.push(span, Syntax::Name));
                let flavor = if self.eat("mut")? {
                    TypeFlavor::RefMut
                } else {
                    TypeFlavor::Ref
                };
                let (target, ends_in_path) = self.type_no_bounds()?;
                let children = if let Some(lifetime) = lifetime {
                    self.arena.list(&[lifetime, target])
                } else {
                    self.arena.list(&[target])
                };
                return Ok((
                    self.push(start, Syntax::Type(flavor, children)),
                    ends_in_path,
                ));
            }
            "*" => {
                self.take()?;
                let flavor = if self.eat("const")? {
                    TypeFlavor::PointerConst
                } else if self.eat("mut")? {
                    TypeFlavor::PointerMut
                } else {
                    return Err(self.error("pointer type requires const or mut")?);
                };
                let (target, ends_in_path) = self.type_no_bounds()?;
                let children = self.arena.list(&[target]);
                return Ok((
                    self.push(start, Syntax::Type(flavor, children)),
                    ends_in_path,
                ));
            }
            "fn" | "unsafe" | "extern" if CRATE_MODE => self.function_type(start, None)?,
            "for" if CRATE_MODE => {
                let binders = self.binders()?;
                if matches!(self.text()?, "fn" | "unsafe" | "extern") {
                    self.function_type(start, binders)?
                } else {
                    self.higher_ranked_trait_type(start, binders, allow_bounds)?
                }
            }
            "dyn" | "impl" if CRATE_MODE && self.starts_explicit_trait_type()? => {
                let opaque = self.text()? == "impl";
                self.take()?;
                let bounds = self.trait_bounds(start, allow_bounds)?;
                self.push(start, Syntax::TraitType(opaque, bounds))
            }
            "?" if CLASSIFIED => {
                let bounds = self.trait_bounds(start, allow_bounds)?;
                self.push(start, Syntax::TraitType(false, bounds))
            }
            "builtin" if CRATE_MODE && self.next_text()? == "#" => self.builtin_projection(true)?,
            _ if CLASSIFIED
                && self.peek()?.is_some_and(|token| {
                    matches!(token.token.kind, Kind::Lifetime | Kind::RawLifetime)
                }) =>
            {
                if self.next_text()? != "+" {
                    return Err(self.error("expected type")?);
                }
                let bounds = self.trait_bounds(start, allow_bounds)?;
                self.push(start, Syntax::TraitType(false, bounds))
            }
            _ if CRATE_MODE => {
                let path = self.type_atom_path()?;
                if self.eat("!")? {
                    return Ok((self.macro_invocation(path, super::MacroSite::Type)?, false));
                }
                if allow_bounds
                    && matches!(self.arena.node(path).kind, Syntax::Name | Syntax::Path(..))
                    && self.eat("+")?
                {
                    let span = self.span(path);
                    let bound = self.arena.push(
                        span,
                        Syntax::Bound(false, None, path, crate::syntax::BoundConst::None),
                    );
                    return Ok((self.trait_type_from_bound(span.start, bound, true)?, false));
                }
                return Ok((path, true));
            }
            _ => return Ok((self.path()?, true)),
        };
        Ok((node, false))
    }

    fn starts_explicit_trait_type(&mut self) -> Result<bool> {
        let token = self.current_token()?;
        if self.spelling(token.span) == "impl"
            || self.spelling_view().keyword_edition(token.span) >= crate::edition::Edition::E2018
        {
            return Ok(true);
        }
        let next = self.next_text()?;
        Ok(next.chars().next().is_some_and(crate::identifier::is_start)
            || matches!(next, "'" | "?" | "("))
    }

    pub(super) fn abi(&mut self) -> Result<Option<NodeId>> {
        if self
            .peek()?
            .is_some_and(|lexed| matches!(lexed.token.kind, Kind::String | Kind::RawString))
        {
            self.literal()
        } else {
            Ok(None)
        }
    }

    fn function_type(
        &mut self,
        start: u32,
        binders: Option<crate::syntax::Children>,
    ) -> Result<NodeId> {
        let unsafe_ = self.eat("unsafe")?;
        let external = self.eat("extern")?;
        let abi = if external { self.abi()? } else { None };
        if !self.eat("fn")? {
            return Err(self.error("expected fn in function pointer type")?);
        }
        self.expect("(")?;
        let parameters = self.parameters(|parser, _| parser.function_type_parameter())?;
        let result = if self.eat("->")? {
            Some(self.type_no_bounds()?.0)
        } else {
            None
        };
        let id = self.table_index(self.arena.items.function_types.len())?;
        self.arena.items.function_types.push(FunctionType {
            unsafe_,
            external,
            abi,
            binders,
            parameters,
            result,
        });
        Ok(self.push(start, Syntax::FunctionType(id)))
    }

    fn function_type_parameter(&mut self) -> Result<(NodeId, bool)> {
        let owner = self.owner_start();
        let attrs = self.attributes(Style::Outer)?;
        let start = self.offset()?;
        let name = if self.next_text()? == ":" {
            let name = if self.text()? == "_" {
                self.take()?
            } else {
                self.identifier()?
            };
            self.take()?;
            Some(name)
        } else {
            None
        };
        let variadic = self.eat("...")?;
        let node = if variadic && name.is_none() {
            self.push(start, Syntax::Variadic)
        } else {
            let ty = if variadic {
                self.push(start, Syntax::Variadic)
            } else {
                self.ty()?.0
            };
            self.push(
                start,
                Syntax::field_definition(name, Visibility::Private, ty),
            )
        };
        Ok((self.attach(node, owner, attrs, None)?, variadic))
    }
}
