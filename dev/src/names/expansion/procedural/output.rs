use super::spans::Hygiene;
use super::{
    Context, Delimiter, ExpandResult, ExpansionError, FileId, Lexed, Lexer, MacroEvent, Node,
    NodeId, NonZeroU32, Offset, Origin, Session, Span, SpanTable, Task, Token, TokenKind, Tree,
    valid_ident, wire,
};
use crate::source::Missing;

struct Output<'a, 'b> {
    session: &'a mut Session<'b>,
    task: Task,
    context: Context,
    derive: bool,
    spans: &'a SpanTable,
    captures: &'a [(FileId, Lexed)],
    text: String,
}

impl Session<'_> {
    pub(super) fn publish_procedural(
        &mut self,
        task: Task,
        context: Context,
        derive: bool,
        spans: &SpanTable,
        captures: &[(FileId, Lexed)],
        trees: &[Tree],
    ) -> ExpandResult<(NodeId, Vec<MacroEvent>)> {
        self.tokens.clear();
        let file = task.site.file;
        let start = self.append(file, "\n", context)?.end;
        Output {
            session: self,
            task,
            context,
            derive,
            spans,
            captures,
            text: String::new(),
        }
        .stream(trees)?;
        let end = self.graph.modules.file(file).source.len();
        let span = Span { start, end };
        self.expansion.calls[context as usize - 1].generated = span;
        self.expansion.calls[context as usize - 1].parser_calls = 1;
        self.parse_output(task, context, span).map_err(|error| {
            let original = self.expansion.calls[context as usize - 1].original;
            self.error(
                file,
                original.start,
                format!(
                    "procedural macro output does not parse: {}",
                    error.error.message
                ),
                Some(context),
            )
        })
    }
}

impl Output<'_, '_> {
    fn stream(&mut self, mut trees: &[Tree]) -> ExpandResult<()> {
        while let Some((tree, rest)) = trees.split_first() {
            trees = rest;
            let mut spacing = tree.spacing;
            match &tree.kind {
                Node::Group(delimiter, group) => {
                    if let Some(id) = group.capture {
                        let &(file, token) = self
                            .captures
                            .get(id as usize)
                            .ok_or_else(|| self.error("invalid procedural macro capture handle"))?;
                        let installed = self.session.publish_declarative_token(
                            self.task.site.file,
                            file,
                            token,
                            self.context,
                            None,
                            None,
                        )?;
                        let provenance = self
                            .session
                            .expansion
                            .proc_macros
                            .as_mut()
                            .ok_or(Missing("procedural macro provenance"))?;
                        if let Some(&marker) = provenance
                            .capture_sites
                            .get(&(file, token.token.span.start))
                        {
                            provenance
                                .capture_sites
                                .insert((self.task.site.file, installed.start), marker);
                        }
                    } else {
                        let (open, close) = delimiter.pair();
                        if *delimiter != Delimiter::None {
                            self.punctuation(open, group.open)?;
                            if !group.stream.is_empty() && tree.spacing & wire::spacing::OPEN == 0 {
                                self.separate()?;
                            }
                        }
                        self.stream(&group.stream)?;
                        if *delimiter != Delimiter::None {
                            self.punctuation(close, group.close)?;
                        }
                    }
                }
                Node::Punct(ch, _) => {
                    if *ch == b'\'' {
                        let Some((
                            Tree {
                                span: ident_span,
                                kind: Node::Ident(name, raw),
                                spacing: next_spacing,
                            },
                            rest,
                        )) = trees.split_first()
                        else {
                            return Err(self.error(
                                "procedural macro output does not parse: expected a lifetime name",
                            ));
                        };
                        self.text.clear();
                        self.text.push('\'');
                        if *raw {
                            self.text.push_str("r#");
                        }
                        self.text.push_str(name);
                        self.leaf(
                            *ident_span,
                            if *raw {
                                TokenKind::RawLifetime
                            } else {
                                TokenKind::Lifetime
                            },
                        )?;
                        spacing = *next_spacing;
                        trees = rest;
                    } else {
                        let (_, len) = tree.punctuation(*ch, trees);
                        let start = self
                            .session
                            .graph
                            .modules
                            .file(self.task.site.file)
                            .source
                            .len();
                        let mut joint = false;
                        for part in std::iter::once(tree).chain(trees[..len - 1].iter()) {
                            let Node::Punct(ch, spacing) = part.kind else {
                                unreachable!()
                            };
                            joint = spacing;
                            let text = [ch];
                            self.append(
                                std::str::from_utf8(&text)
                                    .map_err(|_| Missing("valid punctuation spelling"))?,
                                part.span,
                            )?;
                        }
                        self.push_token(TokenKind::Punctuation, start);
                        if joint {
                            let end = self
                                .session
                                .tokens
                                .last()
                                .ok_or(Missing("procedural output token"))?
                                .token
                                .span
                                .end;
                            self.session
                                .expansion
                                .proc_macros
                                .as_mut()
                                .ok_or(Missing("procedural macro provenance"))?
                                .joint_output
                                .insert((self.task.site.file, end));
                        }
                        if len > 1 {
                            spacing = trees[len - 2].spacing;
                        }
                        trees = &trees[len - 1..];
                    }
                }
                Node::Ident(name, raw) => {
                    self.text.clear();
                    if *raw {
                        self.text.push_str("r#");
                    }
                    self.text.push_str(name);
                    let kind = if name.as_ref() == "$crate" && !raw {
                        TokenKind::CrateRoot
                    } else if *raw {
                        TokenKind::RawIdentifier
                    } else {
                        TokenKind::Identifier
                    };
                    if kind != TokenKind::CrateRoot && !valid_ident(name) {
                        return Err(self
                            .error("procedural macro output does not parse: invalid identifier"));
                    }
                    self.leaf(tree.span, kind)?;
                }
                Node::Literal(literal) => {
                    self.text.clear();
                    literal.spelling(&mut self.text);
                    self.literal(
                        tree.span,
                        u32::try_from(literal.suffix.as_ref().map_or(0, |suffix| suffix.len()))?,
                    )?;
                }
            }
            if !trees.is_empty() && spacing & wire::spacing::JOINT == 0 {
                self.separate()?;
            }
        }
        Ok(())
    }

    fn separate(&mut self) -> ExpandResult<()> {
        self.session
            .append(self.task.site.file, " ", self.context)?;
        Ok(())
    }

    fn literal(&mut self, handle: u32, suffix: u32) -> ExpandResult<()> {
        let text = std::mem::take(&mut self.text);
        let span = self.append(&text, handle)?;
        self.text = text;
        let file = self.session.graph.modules.file(self.task.site.file);
        let mut lexer = Lexer::from_offset(&file.source, span.start);
        let mut token =
            lexer.next_significant().ok().flatten().ok_or_else(|| {
                self.error("procedural macro output does not parse: invalid literal")
            })?;
        if file.source.spelling(token.token.span) == "-" {
            self.session.tokens.push(token);
            token = lexer.next_significant().ok().flatten().ok_or_else(|| {
                self.error("procedural macro output does not parse: invalid negative literal")
            })?;
        }
        if token.token.span.end != span.end
            || token.suffix_start != span.end - suffix
            || !crate::literal::is_literal_kind(
                token.token.kind,
                file.source.spelling(token.token.span),
            )
        {
            return Err(self.error("procedural macro output does not parse: invalid literal"));
        }
        self.session.tokens.push(token);
        Ok(())
    }

    fn punctuation(&mut self, text: &str, handle: u32) -> ExpandResult<()> {
        let span = self.append(text, handle)?;
        self.push_token(TokenKind::Punctuation, span.start);
        Ok(())
    }

    fn leaf(&mut self, handle: u32, kind: TokenKind) -> ExpandResult<()> {
        let text = std::mem::take(&mut self.text);
        let span = self.append(&text, handle)?;
        self.text = text;
        self.push_token(kind, span.start);
        Ok(())
    }

    fn push_token(&mut self, kind: TokenKind, start: Offset) {
        let file = self.session.graph.modules.file(self.task.site.file);
        let end = file.source.len();
        self.session.tokens.push(Lexed {
            token: Token {
                kind,
                span: Span { start, end },
            },
            suffix_start: end,
        });
    }

    fn append(&mut self, text: &str, handle: u32) -> ExpandResult<Span> {
        let file = self.task.site.file;
        let place = self
            .spans
            .get(handle)
            .map_err(|error| self.error(error.to_string()))?;
        let invocation = self.session.expansion.calls[self.context as usize - 1].original;
        let (source_file, source) = place
            .file
            .map_or((file, invocation), |file| (file, place.span));
        let span = self.session.append(file, text, self.context)?;
        if place.edition != self.session.graph.modules.file(file).source.edition() {
            self.session.graph.modules.files[file.index()]
                .source
                .record_token_edition(span, place.edition);
            self.session.expansion.foreign_editions = true;
        }
        if let Some(&name) = self.spans.helpers.get(&handle)
            && self.session.graph.names.get(name) == text.strip_prefix("r#").unwrap_or(text)
        {
            self.session
                .proc_items
                .as_mut()
                .ok_or(Missing("procedural item state"))?
                .forward_helper(file, span.start, name);
        }
        let expansion = &mut *self.session.expansion;
        let context = match place.hygiene {
            Hygiene::Inherited(context) | Hygiene::CallSite(context) => context,
            Hygiene::Mixed => self.context,
            Hygiene::Definition => {
                expansion
                    .proc_macros
                    .as_mut()
                    .ok_or(Missing("procedural macro provenance"))?
                    .def_site
                    .insert((file, span.start), self.context);
                self.context
            }
        };
        if self.derive && !matches!(place.hygiene, Hygiene::Inherited(_)) {
            expansion
                .proc_macros
                .as_mut()
                .ok_or(Missing("procedural macro provenance"))?
                .derive_generated
                .insert((file, span.start));
        }
        expansion.origins[file.index()].push(Origin {
            span,
            file: source_file,
            source,
            context: NonZeroU32::new(context),
            include: NonZeroU32::new(self.context),
        });
        Ok(span)
    }

    fn error(&self, message: impl Into<String>) -> ExpansionError {
        let original = self.session.expansion.calls[self.context as usize - 1].original;
        self.session.error(
            self.task.site.file,
            original.start,
            message,
            Some(self.context),
        )
    }
}
