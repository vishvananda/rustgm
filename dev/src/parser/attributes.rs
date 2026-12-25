use crate::lexer::Kind;
use crate::source::{Diagnostic, Offset, Span};
use crate::syntax::{Attachment, AttributeCapture, NodeId, Syntax};
use crate::token_tree::{Style, check_doc};

use super::{FragmentKind, Parser, Result};

#[derive(Clone, Copy)]
pub(super) struct OwnerStart {
    pub(super) first_node: usize,
    subtree_start: usize,
}

#[derive(Clone, Copy)]
pub(super) struct Attributes {
    first: u32,
    end: u32,
}

impl Attributes {
    pub(super) fn is_empty(self) -> bool {
        self.first == self.end
    }
}

impl<const CRATE_MODE: bool, const CLASSIFIED: bool> Parser<'_, CRATE_MODE, CLASSIFIED> {
    pub(super) fn has_word_attribute(&self, attributes: Attributes, word: &str) -> bool {
        self.arena.attributes[attributes.first as usize..attributes.end as usize]
            .iter()
            .filter_map(|attribute| attribute.bracket)
            .any(|bracket| {
                let mut tokens = self.arena.forest.group_contents(bracket);
                tokens
                    .next()
                    .is_some_and(|(_, token)| self.spelling(token.span) == word)
                    && tokens.next().is_none()
            })
    }

    pub(super) fn owner_start(&self) -> OwnerStart {
        OwnerStart {
            first_node: self.arena.len(),
            subtree_start: self.attachments.len(),
        }
    }

    #[inline]
    pub(super) fn attributes(&mut self, style: Style) -> Result<Attributes> {
        if CRATE_MODE
            && self.peek()?.is_some_and(|lexed| {
                let token = lexed.token;
                match token.kind {
                    Kind::InnerLineDoc | Kind::InnerBlockDoc => style == Style::Inner,
                    Kind::OuterLineDoc | Kind::OuterBlockDoc => style == Style::Outer,
                    Kind::Punctuation => self.spelling(token.span) == "#",
                    _ => false,
                }
            })
        {
            self.capture_attributes(style)
        } else {
            Ok(Attributes { first: 0, end: 0 })
        }
    }

    fn capture_attributes(&mut self, style: Style) -> Result<Attributes> {
        let first = self.table_index(self.arena.attributes.len())?;
        while let Some(lexed) = self.peek()? {
            let token = lexed.token;
            let capture = if let Some((actual, body)) = Style::doc(token.kind, token.span) {
                if actual != style {
                    break;
                }
                check_doc(self.spelling_view(), token.span, body)?;
                self.take()?;
                AttributeCapture {
                    span: token.span,
                    style,
                    bracket: None,
                }
            } else if token.kind == Kind::Punctuation
                && self.spelling(token.span) == "#"
                && (self.next_text()? == "!") == (style == Style::Inner)
            {
                let start = self.take()?.start;
                if style == Style::Inner {
                    self.take()?;
                }
                if self.text()? != "[" {
                    return Err(self.error("expected attribute bracket")?);
                }
                let spelling = self.spelling_view();
                let mut pending = Vec::new();
                let mut attribute = AttributeTokens::default();
                let group = self
                    .arena
                    .forest
                    .capture(spelling, || {
                        loop {
                            let token = if let Some(token) = pending.pop() {
                                Some(token)
                            } else {
                                self.cursor.take()?
                            };
                            // The attribute parser needs the original tokens
                            // of a forwarded meta item or its path. Keep path
                            // fragments in macro arguments opaque.
                            if CLASSIFIED
                                && let Some(token) = token
                                && token.token.kind == Kind::OpaqueFragment
                                && attribute.unpack(FragmentKind::opaque_kind(token.suffix_start))
                                && let Some(opaque) = self.opaque
                            {
                                opaque.push_meta_tokens(token, &mut pending)?;
                            } else {
                                if CLASSIFIED && let Some(token) = token {
                                    attribute.observe(token.token, spelling);
                                }
                                return Ok(token);
                            }
                        }
                    })
                    .map_err(|error| {
                        if error.message == "unclosed captured delimiter" {
                            Diagnostic {
                                offset: self.cursor.end,
                                message: "unexpected end of expression",
                            }
                        } else {
                            error
                        }
                    })?;
                AttributeCapture {
                    span: Span {
                        start,
                        end: self.cursor.end,
                    },
                    style,
                    bracket: Some(group.start),
                }
            } else {
                break;
            };
            self.arena.attributes.push(capture);
        }
        Ok(Attributes {
            first,
            end: self.table_index(self.arena.attributes.len())?,
        })
    }

    pub(super) fn attach(
        &mut self,
        node: NodeId,
        owner_start: OwnerStart,
        attributes: Attributes,
        start: Option<Offset>,
    ) -> Result<NodeId> {
        if attributes.is_empty() {
            return Ok(node);
        }
        let node_span = self.span(node);
        let span = Span {
            start: start
                .unwrap_or_else(|| self.arena.attributes[attributes.first as usize].span.start),
            end: node_span.end,
        };
        let owner = self.arena.push(
            span,
            Syntax::Attributed(attributes.first, attributes.end, node),
        );
        if !CLASSIFIED || self.macro_events.is_some() {
            self.attachments.push(Attachment {
                owner,
                first_node: NodeId::new(owner_start.first_node),
                subtree_start: self.table_index(owner_start.subtree_start)?,
                deferred_end: self.table_index(self.deferred.len())?,
            });
        }
        if self.procedural_items {
            let mut subject = node;
            while let Syntax::Attributed(_, _, inner) = self.arena.node(subject).kind {
                subject = inner;
            }
            if !matches!(
                self.arena.node(subject).kind,
                Syntax::Item(..)
                    | Syntax::Variant(_)
                    | Syntax::FieldDefinition(..)
                    | Syntax::RestrictedFieldDefinition(..)
            ) || self.arena.attributes[attributes.first as usize].style == Style::Inner
            {
                self.macro_event(super::MacroEvent::CheckAttributes(owner));
            }
        }
        Ok(owner)
    }
}

#[derive(Default)]
struct AttributeTokens {
    at_path: bool,
    depth: u32,
    inside: Option<(u32, AttributeGroup)>,
    before_group: Option<AttributeGroup>,
    before_value: bool,
    after_value: bool,
}

#[derive(Clone, Copy)]
enum AttributeGroup {
    Derive,
    ExprLiteral,
    Repr,
}

impl AttributeTokens {
    fn unpack(&self, kind: FragmentKind) -> bool {
        match kind {
            FragmentKind::Meta => true,
            FragmentKind::Path | FragmentKind::Ty => {
                self.at_path || matches!(self.inside, Some((_, AttributeGroup::Derive)))
            }
            FragmentKind::Literal => {
                self.after_value
                    || matches!(
                        self.inside,
                        Some((_, AttributeGroup::Repr | AttributeGroup::ExprLiteral))
                    )
            }
            // Built-in literal-taking attributes (e.g. `repr`, `target_feature`,
            // `deprecated`, `must_use`, `path`, lint `reason`) accept a single
            // literal forwarded as an `:expr` fragment. Leave rejecting compound
            // expressions and invalid values to each attribute's consumer.
            FragmentKind::Expr | FragmentKind::Expr2021 => {
                self.after_value
                    || matches!(
                        self.inside,
                        Some((_, AttributeGroup::Repr | AttributeGroup::ExprLiteral))
                    )
            }
            _ => false,
        }
    }

    fn observe(&mut self, token: crate::lexer::Token, spelling: crate::source::Spelling<'_>) {
        let text = spelling.spelling(token.span);
        if token.kind == Kind::Punctuation {
            match text {
                "(" => {
                    if let Some(group) = self.before_group
                        && self.inside.is_none()
                    {
                        self.inside = Some((self.depth, group));
                    }
                    self.depth += 1;
                }
                ")" => {
                    self.depth = self.depth.saturating_sub(1);
                    if self.inside.is_some_and(|(depth, _)| depth == self.depth) {
                        self.inside = None;
                    }
                }
                _ => {}
            }
        }
        self.after_value = self.before_value && token.kind == Kind::Punctuation && text == "=";
        self.at_path = token.kind == Kind::Punctuation && text == "[" && self.depth == 0;
        let name = matches!(token.kind, Kind::Identifier | Kind::RawIdentifier)
            .then(|| text.strip_prefix("r#").unwrap_or(text));
        self.before_group = name.and_then(|word| match word {
            "derive" | "derive_const" => Some(AttributeGroup::Derive),
            "doc" | "target_feature" | "deprecated" | "allow" | "warn" | "deny" | "forbid"
            | "expect" => Some(AttributeGroup::ExprLiteral),
            "repr" => Some(AttributeGroup::Repr),
            _ => None,
        });
        self.before_value =
            name.is_some_and(|word| matches!(word, "deprecated" | "must_use" | "path"));
    }
}
