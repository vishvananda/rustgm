use crate::lexer::Kind;
use crate::source::{Diagnostic, Offset};
use crate::syntax::{NodeId, PatternFlavor, Syntax, UnaryOp};
use crate::token_tree::Style;

use super::{FragmentKind, Parser, Result};

impl<const CRATE_MODE: bool, const CLASSIFIED: bool> Parser<'_, CRATE_MODE, CLASSIFIED> {
    pub(super) fn pattern(&mut self, alternatives: bool, rest: bool) -> Result<NodeId> {
        if !alternatives {
            return self.pattern_atom(rest);
        }
        let leading_pipe = self.eat("|")?;
        let first = self.pattern_atom(rest)?;
        if !leading_pipe && self.text()? != "|" {
            return Ok(first);
        }
        let start = self.span(first).start;
        let mark = self.scratch.len();
        self.scratch.push(first);
        while self.eat("|")? {
            let next = self.pattern_atom(rest)?;
            self.scratch.push(next);
        }
        let items = self.list(mark);
        Ok(self.push(start, Syntax::Pattern(PatternFlavor::Or, None, items)))
    }

    fn pattern_atom(&mut self, rest: bool) -> Result<NodeId> {
        self.nested(|parser| {
            if !CRATE_MODE {
                return parser.pattern_atom_inner(rest);
            }
            let start = parser.offset()?;
            if parser.range_operator()? {
                if parser.text()? == ".." && Self::range_boundary(parser.next_text()?) {
                    parser.take()?;
                    return Ok(parser.push(start, Syntax::RestPattern));
                }
                return parser.pattern_range(start, None);
            }
            let first = parser.pattern_atom_inner(rest)?;
            if parser.range_operator()? {
                if !parser.valid_range_bound(first) {
                    return Err(Diagnostic {
                        offset: start,
                        message: "invalid range pattern bound",
                    });
                }
                return parser.pattern_range(start, Some(first));
            }
            Ok(first)
        })
    }

    pub(super) fn pattern_atom_inner(&mut self, rest: bool) -> Result<NodeId> {
        if let Some(kind) = self.opaque_kind()? {
            let node = self.install_opaque_kind(FragmentKind::Pat, kind)?;
            return if kind == FragmentKind::Path {
                self.pattern_path_tail(node, self.span(node).start)
            } else {
                Ok(node)
            };
        }
        let start = self.offset()?;
        match self.text()? {
            "_" => {
                self.take()?;
                return Ok(self.push(start, Syntax::Wildcard));
            }
            ".." if rest => {
                self.take()?;
                return Ok(self.push(start, Syntax::RestPattern));
            }
            "&" | "&&" => {
                self.eat_half("&", "&&")?;
                let mutable = self.eat("mut")?;
                let pattern = if CRATE_MODE {
                    self.nested(|parser| parser.pattern_atom_inner(false))?
                } else {
                    self.pattern_atom(false)?
                };
                return Ok(self.push(start, Syntax::ReferencePattern(mutable, pattern)));
            }
            "-" => {
                self.take()?;
                if !CRATE_MODE
                    && !self.peek()?.is_some_and(|lexed| {
                        matches!(lexed.token.kind, Kind::Integer | Kind::Float)
                    })
                {
                    return Err(Diagnostic {
                        offset: start,
                        message: "negative pattern requires a numeric literal",
                    });
                }
                let Some(literal) = self.literal()? else {
                    return Err(Diagnostic {
                        offset: start,
                        message: "negative pattern requires a literal",
                    });
                };
                return Ok(self.push(start, Syntax::Unary(UnaryOp::Negate, literal)));
            }
            "[" => {
                self.take()?;
                let children = self.comma_list("]", None, |parser| parser.pattern(true, true))?;
                return Ok(self.push(start, Syntax::Pattern(PatternFlavor::Slice, None, children)));
            }
            "(" => return self.tuple_pattern(),
            _ => {}
        }
        if let Some(literal) = self.literal()? {
            return Ok(literal);
        }
        let by_ref = self.eat("ref")?;
        let mutable = self.eat("mut")?;
        if let Some(lexed) = self.peek()?
            && self.name(lexed.token)
            && (by_ref || mutable || !matches!(self.next_text()?, "::" | "("))
            && (!CRATE_MODE
                || by_ref
                || mutable
                || !matches!(self.next_text()?, "{" | "!" | ".." | "..=" | "..."))
        {
            let name = self.take()?;
            if CRATE_MODE && (by_ref || mutable) && matches!(self.text()?, "{" | "(" | "::" | "!") {
                return Err(Diagnostic {
                    offset: start,
                    message: "binding modifier requires an identifier",
                });
            }
            let subpattern = if self.eat("@")? {
                Some(self.pattern_atom(rest)?)
            } else {
                None
            };
            let binding = self.push(
                start,
                Syntax::Binding {
                    mutable,
                    by_ref,
                    name,
                    subpattern,
                },
            );
            if subpattern.is_some()
                && let Some(bindings) = &mut self.arena.at_bindings
            {
                bindings.push(binding);
            }
            return Ok(binding);
        }
        if by_ref || mutable {
            return Err(self.error("expected path segment")?);
        }
        let path = self.path()?;
        if CRATE_MODE && self.eat("!")? {
            return self.macro_invocation(path, super::MacroSite::Pattern);
        }
        self.pattern_path_tail(path, start)
    }

    fn pattern_path_tail(&mut self, path: NodeId, start: Offset) -> Result<NodeId> {
        if CRATE_MODE && self.eat("{")? {
            return self.struct_pattern(path);
        }
        if self.eat("(")? {
            let children = self.comma_list(")", None, |parser| parser.pattern(true, true))?;
            return Ok(self.push(
                start,
                Syntax::Pattern(PatternFlavor::Variant, Some(path), children),
            ));
        }
        Ok(path)
    }

    pub(super) fn literal_pattern_fragment(&self, root: NodeId) -> bool {
        let kind = self.arena.node(root).kind;
        match kind {
            Syntax::Unary(UnaryOp::Negate, operand) => matches!(
                self.arena.node(operand).kind,
                Syntax::DeferredLiteral(Kind::Integer | Kind::Float, ..)
            ),
            _ => matches!(kind, Syntax::Literal(_) | Syntax::DeferredLiteral(..)),
        }
    }

    fn range_operator(&mut self) -> Result<bool> {
        Ok(matches!(self.text()?, ".." | "..=" | "..."))
    }

    fn range_boundary(spelling: &str) -> bool {
        matches!(
            spelling,
            "" | "|" | "," | ")" | "]" | "}" | "=>" | "if" | "=" | ":" | ";" | "in"
        )
    }

    fn pattern_range(&mut self, start: Offset, first: Option<NodeId>) -> Result<NodeId> {
        use crate::syntax::RangeEnd;

        let operator = self.text()?;
        let span = self.take()?;

        let end = match operator {
            "..." => RangeEnd::Ellipsis(span.start),
            "..=" => RangeEnd::Inclusive,
            _ => RangeEnd::Exclusive,
        };
        let inclusive = end.inclusive();
        let last = if Self::range_boundary(self.text()?) {
            if inclusive {
                return Err(Diagnostic {
                    offset: start,
                    message: "inclusive pattern range requires an end",
                });
            }
            if first.is_none() {
                return Err(Diagnostic {
                    offset: start,
                    message: "invalid range pattern bound",
                });
            }
            None
        } else {
            let endpoint = self.offset()?;
            let end = if self.peek()?.is_some_and(|lexed| self.name(lexed.token))
                && !matches!(self.text()?, "ref" | "mut")
            {
                self.path()?
            } else {
                self.pattern_atom_inner(false)?
            };
            if !self.valid_range_bound(end) || self.range_operator()? {
                return Err(Diagnostic {
                    offset: endpoint,
                    message: "invalid range pattern bound",
                });
            }
            Some(end)
        };
        let node = self.push(start, Syntax::PatternRange(first, last, end));
        if let RangeEnd::Ellipsis(offset) = end {
            if CRATE_MODE {
                self.deferred.push(node);
            } else {
                crate::syntax::configuration::check_range_ellipsis(
                    self.spelling_view().keyword_edition(span),
                    offset,
                    first.is_some(),
                )?;
            }
        }
        Ok(node)
    }

    fn valid_range_bound(&self, id: NodeId) -> bool {
        matches!(
            self.arena.node(id).kind,
            Syntax::Name
                | Syntax::Path(..)
                | Syntax::Qualified(..)
                | Syntax::DeferredLiteral(..)
                | Syntax::Unary(UnaryOp::Negate, _)
        )
    }

    fn struct_pattern(&mut self, path: NodeId) -> Result<NodeId> {
        let mark = self.scratch.len();
        let mut rest = false;
        while self.text()? != "}" {
            if self.eat("..")? {
                rest = true;
                if self.eat(",")? && self.text()? == "}" {
                    return Err(Diagnostic {
                        offset: self.cursor.end - 1,
                        message: "expected punctuation",
                    });
                }
                break;
            }
            let owner = self.owner_start();
            let attrs = self.attributes(Style::Outer)?;
            let start = self.offset()?;
            let by_ref = self.eat("ref")?;
            let mutable = self.eat("mut")?;
            let numeric = self.peek()?.is_some_and(|lexed| {
                lexed.token.kind == Kind::Integer
                    && super::expression::canonical_index(self.spelling(lexed.token.span))
            });
            let name = if numeric {
                self.take()?
            } else {
                self.identifier()?
            };
            let value = if !by_ref && !mutable && self.eat(":")? {
                self.pattern(true, false)?
            } else if numeric {
                return Err(Diagnostic {
                    offset: name.start,
                    message: "numeric pattern field requires a pattern",
                });
            } else {
                self.push(
                    start,
                    Syntax::Binding {
                        mutable,
                        by_ref,
                        name,
                        subpattern: None,
                    },
                )
            };
            let field = self.push(start, Syntax::PatternField(name, value));
            let field = self.attach(field, owner, attrs, None)?;
            self.scratch.push(field);
            if !self.eat(",")? {
                break;
            }
        }
        self.expect("}")?;
        let fields = self.list(mark);
        Ok(self.push(
            self.span(path).start,
            Syntax::StructPattern(path, fields, rest),
        ))
    }

    fn tuple_pattern(&mut self) -> Result<NodeId> {
        let start = self.take()?.start;
        let first = if self.text()? == ")" {
            None
        } else {
            Some(self.pattern(true, true)?)
        };
        if let Some(child) = first
            && !self.eat(",")?
        {
            self.expect(")")?;
            if matches!(self.arena.node(child).kind, Syntax::RestPattern) {
                let children = self.arena.list(&[child]);
                return Ok(self.push(start, Syntax::Pattern(PatternFlavor::Tuple, None, children)));
            }
            return Ok(self.push(start, Syntax::Group(child)));
        }
        let children = self.comma_list(")", first, |parser| parser.pattern(true, true))?;
        Ok(self.push(start, Syntax::Pattern(PatternFlavor::Tuple, None, children)))
    }
}
