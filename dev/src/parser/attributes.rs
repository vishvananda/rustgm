use crate::lexer::Kind;
use crate::source::{Diagnostic, Offset, Span};
use crate::syntax::{Attachment, AttributeCapture, NodeId, Syntax};
use crate::token_tree::{Style, check_doc};

use super::{FragmentKind, Parser, Result};

#[derive(Clone, Copy)]
pub(super) struct OwnerStart {
    pub(super) first_node: usize,
    first_attachment: usize,
}

pub(super) struct Attributes {
    first: u32,
    end: u32,
}

impl Attributes {
    pub(super) fn is_empty(&self) -> bool {
        self.first == self.end
    }
}

impl<const CRATE_MODE: bool, const CLASSIFIED: bool> Parser<'_, CRATE_MODE, CLASSIFIED> {
    pub(super) fn has_word_attribute(&self, attributes: &Attributes, word: &str) -> bool {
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
            first_attachment: self.attachments.len(),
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
        let first = self.arena.attributes.len() as u32;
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
                let mut fragments: Vec<crate::macros::FragmentTokens<'_>> = Vec::new();
                let mut attribute = AttributeTokens::default();
                let group = self
                    .arena
                    .forest
                    .capture(spelling, || {
                        loop {
                            let token = if let Some(fragment) = fragments.last_mut() {
                                let Some(token) = fragment.next() else {
                                    fragments.pop();
                                    continue;
                                };
                                Some(token)
                            } else {
                                self.cursor.take()?
                            };
                            // A forwarded meta fragment is opaque to a macro matcher.
                            // An installed attribute needs its original path and input tokens.
                            if CLASSIFIED
                                && let Some(token) = token
                                && token.token.kind == Kind::OpaqueFragment
                                && (FragmentKind::opaque_kind(token.suffix_start)
                                    == FragmentKind::Meta
                                    || attribute.inside.is_some()
                                        && FragmentKind::opaque_kind(token.suffix_start)
                                            == FragmentKind::Literal)
                                && let Some(opaque) = self.opaque
                            {
                                fragments.push(opaque.meta_tokens(token));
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
            end: self.arena.attributes.len() as u32,
        })
    }

    pub(super) fn attach(
        &mut self,
        node: NodeId,
        owner_start: OwnerStart,
        attributes: Attributes,
        start: Option<Offset>,
    ) -> NodeId {
        if attributes.is_empty() {
            return node;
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
                first_attachment: owner_start.first_attachment as u32,
                deferred_end: self.deferred.len() as u32,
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
        owner
    }
}

#[derive(Default)]
struct AttributeTokens {
    depth: u32,
    inside: Option<u32>,
    before_literal_group: bool,
}

impl AttributeTokens {
    fn observe(&mut self, token: crate::lexer::Token, spelling: crate::source::Spelling<'_>) {
        let text = spelling.spelling(token.span);
        if token.kind == Kind::Punctuation {
            match text {
                "(" => {
                    if self.before_literal_group && self.inside.is_none() {
                        self.inside = Some(self.depth);
                    }
                    self.depth += 1;
                }
                ")" => {
                    self.depth = self.depth.saturating_sub(1);
                    if self.inside == Some(self.depth) {
                        self.inside = None;
                    }
                }
                _ => {}
            }
        }
        self.before_literal_group = matches!(token.kind, Kind::Identifier | Kind::RawIdentifier)
            && matches!(
                text.strip_prefix("r#").unwrap_or(text),
                "doc" | "target_feature"
            );
    }
}
