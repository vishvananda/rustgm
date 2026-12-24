use crate::source::Missing;
pub(super) mod items;
mod output;
mod spans;

use std::io;
use std::ops::Range;
use std::path::PathBuf;

use crate::lexer::Lexer;
use crate::procedural::{self as wire, Delimiter, EntryKey, Node, TokenReader, Tree};
use crate::token_tree::TreeId;

use super::{
    Context, Diagnostic, Event, ExpandResult, Expanded, ExpansionError, FileId, Graph, HashMap,
    HashSet, Invocation, ItemKind, Lexed, Location, MacroEvent, MacroId, MacroKind, MacroRecord,
    NameId, Names, NodeId, NonZeroU32, Offset, Origin, OutputMarks, ROOT, Session, Site, Span,
    Syntax, Task, Token, TokenKind, Work, builtins, builtins::LineIndex, forwarded_fragments, load,
    macros,
};
use spans::{Place, SpanTable};

#[derive(Default)]
pub(super) struct Provenance {
    pub(super) definitions: HashMap<EntryKey, (PathBuf, Span)>,
    selected: HashMap<EntryKey, MacroId>,
    pub(super) capture_sites: HashMap<(FileId, Offset), (FileId, Span)>,
    pub(super) def_site: HashMap<(FileId, Offset), Context>,
    pub(super) derive_generated: HashSet<(FileId, Offset)>,
    joint_output: HashSet<(FileId, Offset)>,
}

impl Provenance {
    pub(super) fn finish(&mut self) {
        self.selected = HashMap::default();
        self.capture_sites = HashMap::default();
        self.joint_output = HashSet::default();
    }
}

struct Input<'a> {
    graph: &'a Graph,
    expansion: &'a Expanded,
    opaque: &'a forwarded_fragments::OpaqueStore,
    spans: SpanTable,
    captures: Vec<(FileId, Lexed)>,
    item_helpers: Option<(&'a items::Items, &'a HashMap<Offset, NameId>)>,
}

impl Session<'_> {
    pub(super) fn record_procedural_capture(
        &mut self,
        file: FileId,
        offset: Offset,
        definition: FileId,
        selected: MacroId,
        marker: u32,
    ) -> ExpandResult<()> {
        if let Some(provenance) = &mut self.expansion.proc_macros {
            let span = self.rules[selected as usize]
                .as_ref()
                .ok_or(Missing("captured macro rule"))?
                .substitution_span(marker);
            provenance
                .capture_sites
                .insert((file, offset), (definition, span));
        }
        Ok(())
    }

    pub(super) fn procedural_id(&mut self, name: NameId, key: EntryKey) -> Option<MacroId> {
        let hosts = self.provider.proc_macros()?;
        let provenance = self.expansion.proc_macros.get_or_insert_with(Box::default);
        Some(*provenance.selected.entry(key).or_insert_with(|| {
            let (path, span) = hosts.definition(key);
            provenance.definitions.insert(key, (path.to_owned(), span));
            let id = crate::arena_index::offset(self.expansion.records.len());
            self.expansion.records.push(MacroRecord {
                name,
                module: ROOT,
                context: 0,
                introduction: 0,
                kind: MacroKind::Procedural(key),
            });
            self.rules.push(None);
            id
        }))
    }

    pub(super) fn expand_procedural(
        &mut self,
        task: Task,
        context: Context,
        capture: u32,
        entry: EntryKey,
    ) -> ExpandResult<(NodeId, Vec<MacroEvent>)> {
        let file = self.graph.modules.file(task.site.file);
        let range = file.arena.captures[capture as usize].clone();
        let original = self.expansion.calls[context as usize - 1].original;
        let definition = &self
            .expansion
            .proc_macros
            .as_ref()
            .ok_or(Missing("procedural macro provenance"))?
            .definitions[&entry];
        let mut input = Input {
            graph: self.graph,
            expansion: self.expansion,
            opaque: &self.opaque,
            spans: SpanTable::new(self.expansion, task.site.file, original, definition.1),
            captures: Vec::new(),
            item_helpers: None,
        };
        let trees = input
            .forest(task.site.file, range.start + 1..range.end, 0)
            .map_err(|err| self.diagnostic(task.site.file, err, Some(context)))?;
        let Input {
            spans, captures, ..
        } = input;
        self.run_procedural(task, context, false, entry, (spans, captures), trees, None)
    }

    fn invoke_procedural_item(
        &mut self,
        task: Task,
        selected: MacroId,
        original: Span,
        item: &items::ItemInput,
        arguments: Option<Range<TreeId>>,
    ) -> ExpandResult<(Context, NodeId, Vec<MacroEvent>)> {
        if task.depth >= self.recursion_limit {
            return Err(self.error(
                task.site.file,
                original.start,
                format!("macro expansion recursion exceeds {}", self.recursion_limit),
                Some(task.parent),
            ));
        }
        let MacroKind::Procedural(entry) = self.expansion.records[selected as usize].kind else {
            unreachable!();
        };
        let context = self.expansion.next_context()?;
        self.expansion.calls.push(Invocation {
            parent: task.parent,
            selected,
            site: task.site,
            original,
            generated: original,
            rule: None,
            parser_calls: 0,
        });
        let definition = &self
            .expansion
            .proc_macros
            .as_ref()
            .ok_or(Missing("procedural macro provenance"))?
            .definitions[&entry];
        let items = self
            .proc_items
            .as_ref()
            .ok_or(Missing("procedural item state"))?;
        let mut input = Input {
            graph: self.graph,
            expansion: self.expansion,
            opaque: &self.opaque,
            spans: SpanTable::new(self.expansion, task.site.file, original, definition.1),
            captures: Vec::new(),
            item_helpers: Some((items, &item.helpers)),
        };
        let result = (|| {
            let trees = input.item(task.site.file, item, items)?;
            let attribute = arguments
                .map(|range| input.forest(task.site.file, range, 0))
                .transpose()?;
            Ok((trees, attribute))
        })();
        let (trees, attribute) =
            result.map_err(|err| self.diagnostic(task.site.file, err, Some(context)))?;
        let Input {
            spans, captures, ..
        } = input;
        let derive = attribute.is_none();
        let (root, events) = self.run_procedural(
            task,
            context,
            derive,
            entry,
            (spans, captures),
            trees,
            attribute,
        )?;
        Ok((context, root, events))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "procedural expansion threads the invocation metadata, span/capture tables and optional attribute tokens"
    )]
    fn run_procedural(
        &mut self,
        task: Task,
        context: Context,
        derive: bool,
        entry: EntryKey,
        (mut spans, captures): (SpanTable, Vec<(FileId, Lexed)>),
        trees: Vec<Tree>,
        attribute: Option<Vec<Tree>>,
    ) -> ExpandResult<(NodeId, Vec<MacroEvent>)> {
        let original = self.expansion.calls[context as usize - 1].original;
        let definition = &self
            .expansion
            .proc_macros
            .as_ref()
            .ok_or(Missing("procedural macro provenance"))?
            .definitions[&entry];
        let edition = self.graph.modules.file(task.site.file).source.edition();
        let mut bridge = Bridge {
            graph: self.graph,
            spans: &mut spans,
            lines: &mut self.line_indices,
            definition: &definition.0,
            edition,
            normalized_ident: String::new(),
        };
        let output = self
            .provider
            .proc_macros()
            .ok_or(Missing("procedural macro provider"))?
            .expand(entry, [0, 1, 2], &trees, attribute.as_deref(), &mut bridge)
            .map_err(|message| {
                self.error(task.site.file, original.start, message, Some(context))
            })?;
        drop(trees);
        drop(attribute);
        self.publish_procedural(task, context, derive, &spans, &captures, &output)
    }
}

impl Input<'_> {
    fn forest(
        &mut self,
        file: FileId,
        range: Range<TreeId>,
        depth: usize,
    ) -> std::result::Result<Vec<Tree>, Diagnostic> {
        let unit = self.graph.modules.file(file);
        self.tokens(
            file,
            &unit.source,
            unit.arena.forest.classified(range).map(Ok),
            depth,
            None,
        )
    }

    fn tokens(
        &mut self,
        file: FileId,
        source: &crate::source::Source,
        mut tokens: impl Iterator<Item = std::result::Result<Lexed, Diagnostic>>,
        depth: usize,
        following: Option<Lexed>,
    ) -> std::result::Result<Vec<Tree>, Diagnostic> {
        let expansion = self.expansion;
        let mut reader = TokenReader::new(source);
        let mut current = tokens.next().transpose()?;
        while let Some(token) = current {
            current = tokens.next().transpose()?;
            let next = current.or(following);
            let (adjacent, joint) = if let Some(provenance) = &expansion.proc_macros
                && expansion
                    .origin(Location {
                        file,
                        offset: token.token.span.start,
                    })
                    .and_then(|origin| origin.include)
                    .and_then(|context| expansion.context_record(context.get()))
                    .is_some_and(|record| matches!(record.kind, MacroKind::Procedural(_)))
            {
                let adjacent =
                    next.is_some_and(|next| token.token.span.end == next.token.span.start);
                let joint = token.token.kind == TokenKind::Punctuation
                    && provenance
                        .joint_output
                        .contains(&(file, token.token.span.end));
                (adjacent, joint)
            } else {
                next.map(|next| adjacency(expansion, file, source, token, next))
                    .unwrap_or_default()
            };
            self.push_source_token(&mut reader, file, token, (adjacent, joint), depth)?;
        }
        reader.finish()
    }

    fn push_source_token(
        &mut self,
        reader: &mut TokenReader<'_>,
        file: FileId,
        token: Lexed,
        spacing: (bool, bool),
        depth: usize,
    ) -> std::result::Result<(), Diagnostic> {
        let expansion = self.expansion;
        let kind = token.token.kind;
        let marker = matches!(
            kind,
            TokenKind::OpaqueFragment | TokenKind::Lifetime | TokenKind::RawLifetime
        )
        .then(|| {
            expansion
                .proc_macros
                .as_ref()?
                .capture_sites
                .get(&(file, token.token.span.start))
                .copied()
        })
        .flatten();
        if kind == TokenKind::OpaqueFragment || marker.is_some() {
            let (index, stream) = self.capture(file, token, depth + 1)?;
            let (marker_file, marker_span) = marker.unwrap_or((file, token.token.span));
            let span = self
                .spans
                .push(Place::in_source(expansion, marker_file, marker_span));
            reader.stream.push(Tree {
                span,
                spacing: wire::spacing::CAPTURE,
                kind: Node::Group(
                    Delimiter::None,
                    Box::new(wire::Group {
                        open: span,
                        close: span,
                        stream,
                        capture: Some(index),
                    }),
                ),
            });
        } else {
            reader.token(token, spacing, &mut |span| {
                let handle = self.spans.push(Place::in_source(expansion, file, span));
                if matches!(kind, TokenKind::Identifier | TokenKind::RawIdentifier)
                    && let Some((items, helpers)) = self.item_helpers
                    && let Some(&name) = helpers
                        .get(&span.start)
                        .or_else(|| items.forwarded_helper(file, span.start))
                {
                    self.spans.helpers.insert(handle, name);
                }
                handle
            })?;
        }
        Ok(())
    }

    fn capture(
        &mut self,
        file: FileId,
        token: Lexed,
        depth: usize,
    ) -> std::result::Result<(u32, Vec<Tree>), Diagnostic> {
        if depth >= wire::MAX_DEPTH {
            return Err(Diagnostic {
                offset: token.token.span.start,
                message: "procedural macro capture nesting limit exceeded",
            });
        }
        let index = u32::try_from(self.captures.len()).map_err(|_| Diagnostic {
            offset: token.token.span.start,
            message: "procedural macro capture limit exceeded",
        })?;
        self.captures.push((file, token));
        if token.token.kind != TokenKind::OpaqueFragment {
            let source = &self.graph.modules.file(file).source;
            let stream = wire::read_tokens(source, std::iter::once(Ok(token)), |span| {
                self.spans
                    .push(Place::in_source(self.expansion, file, span))
            })?;
            return Ok((index, stream));
        }
        let (file, input, capture) = self.opaque.input(token.suffix_start);
        let source = &self.graph.modules.file(file).source;
        let end_index = capture.end.index + u32::from(capture.end.byte != 0);
        let has_generated = (capture.start.index..end_index).any(|index| {
            let first = if index == capture.start.index {
                capture.start.byte
            } else {
                0
            };
            matches!(
                input.token(macros::Position { index, byte: first }),
                Some(entry) if entry.is_generated()
            )
        });
        let following = input
            .token(capture.end)
            .filter(|next| !next.is_generated())
            .map(|token| token.lexed(capture.end.byte));
        if !has_generated {
            let tokens = (capture.start.index..end_index).map(|index| {
                let first = if index == capture.start.index {
                    capture.start.byte
                } else {
                    0
                };
                let position = macros::Position { index, byte: first };
                let input = input.token(position).ok_or(Diagnostic {
                    offset: token.token.span.start,
                    message: "missing token in procedural macro capture",
                })?;
                let mut lexed = input.lexed(first);
                if index == capture.end.index {
                    lexed.token.span.end = input.origin.start + u32::from(capture.end.byte);
                }
                Ok(lexed)
            });
            let inner = self.tokens(file, source, tokens, depth, following)?;
            return Ok((index, inner));
        }
        let inner = self.capture_with_generated(
            file,
            source,
            input,
            capture,
            token.token.span.start,
            depth,
            following,
        )?;
        Ok((index, inner))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "captured stream assembly needs the source unit, macro input, bounds and nesting depth"
    )]
    fn capture_with_generated(
        &mut self,
        file: FileId,
        source: &crate::source::Source,
        input: &macros::Input,
        capture: &macros::Capture,
        error_offset: Offset,
        depth: usize,
        following: Option<Lexed>,
    ) -> std::result::Result<Vec<Tree>, Diagnostic> {
        let expansion = self.expansion;
        let mut reader = TokenReader::new(source);
        let mut spelling = String::new();
        let end_index = capture.end.index + u32::from(capture.end.byte != 0);
        for index in capture.start.index..end_index {
            let first = if index == capture.start.index {
                capture.start.byte
            } else {
                0
            };
            let position = macros::Position { index, byte: first };
            let entry = input.token(position).ok_or(Diagnostic {
                offset: error_offset,
                message: "missing token in procedural macro capture",
            })?;
            if entry.is_generated() {
                spelling.clear();
                let text = input
                    .token_spelling(source, position, &mut spelling)
                    .map_err(|_| Diagnostic {
                        offset: error_offset,
                        message: "missing generated token spelling",
                    })?;
                let synthetic = Token {
                    kind: entry.kind,
                    span: entry.origin,
                };
                reader.token_with_text(
                    synthetic,
                    text,
                    text.len(),
                    true,
                    (false, false),
                    &mut |span| self.spans.push(Place::in_source(expansion, file, span)),
                )?;
                continue;
            }
            let mut lexed = entry.lexed(first);
            if index == capture.end.index {
                lexed.token.span.end = entry.origin.start + u32::from(capture.end.byte);
            }
            let next = if index + 1 < end_index {
                input
                    .token(macros::Position {
                        index: index + 1,
                        byte: 0,
                    })
                    .filter(|next| !next.is_generated())
                    .map(|next| next.lexed(0))
            } else {
                following
            };
            let (adjacent, joint) = next
                .map(|next| adjacency(expansion, file, source, lexed, next))
                .unwrap_or_default();
            self.push_source_token(&mut reader, file, lexed, (adjacent, joint), depth)?;
        }
        reader.finish()
    }
}

fn adjacency(
    expansion: &Expanded,
    file: FileId,
    source: &crate::source::Source,
    token: Lexed,
    next: Lexed,
) -> (bool, bool) {
    let location = Location {
        file,
        offset: token.token.span.start,
    };
    let origin = expansion.origin(location);
    let adjacent = token.token.span.end == next.token.span.start
        || origin.is_some()
            && Place::in_source(expansion, file, token.token.span).touches(Place::in_source(
                expansion,
                file,
                next.token.span,
            ));
    let joint = token.token.kind == TokenKind::Punctuation
        && adjacent
        && next.token.kind == TokenKind::Punctuation
        && !matches!(
            source.spelling(next.token.span),
            "(" | ")" | "[" | "]" | "{" | "}"
        );
    let declarative = origin
        .and_then(|origin| origin.context)
        .and_then(|context| expansion.context_record(context.get()))
        .is_some_and(|record| {
            matches!(
                record.kind,
                MacroKind::Declarative { .. } | MacroKind::Imported(_)
            )
        });
    (if declarative { joint } else { adjacent }, joint)
}

struct Bridge<'a> {
    graph: &'a Graph,
    spans: &'a mut SpanTable,
    lines: &'a mut HashMap<FileId, LineIndex>,
    edition: crate::edition::Edition,
    definition: &'a std::path::Path,
    normalized_ident: String,
}

impl wire::Callbacks for Bridge<'_> {
    fn callback(
        &mut self,
        method: u8,
        frame: &mut wire::Reader<'_>,
        reply: &mut wire::Writer,
        errors: &mut Vec<String>,
    ) -> io::Result<()> {
        use wire::call::{FROM_STR, IDENT, LITERAL_FROM_STR, TO_STRING};
        match method {
            FROM_STR | LITERAL_FROM_STR => {
                let text = frame.text()?;
                let source =
                    crate::source::Source::from_bytes_in(text.as_bytes().to_vec(), self.edition)
                        .map_err(|_| wire::invalid("invalid source text"))?;
                let mut lexer = Lexer::fragment(&source);
                let trees = wire::read_tokens(
                    &source,
                    std::iter::from_fn(|| {
                        // A literal must occupy the entire input. Keep trivia
                        // visible to the token reader, including after a minus.
                        if method == LITERAL_FROM_STR {
                            lexer.next_with_suffix().transpose()
                        } else {
                            lexer.next_significant().transpose()
                        }
                    }),
                    |_| 1,
                );
                match trees.and_then(|mut trees| {
                    if method == LITERAL_FROM_STR {
                        literal_callback(&mut trees)?;
                    }
                    Ok(trees)
                }) {
                    Ok(trees) => {
                        reply.byte(0);
                        if method == LITERAL_FROM_STR {
                            reply.tree(&trees[0]);
                        } else {
                            reply.stream(&trees);
                        }
                    }
                    Err(error) => {
                        let message = format!("{} in text lexed by `from_str`", error.message);
                        if method == FROM_STR {
                            errors.push(message.clone());
                        }
                        reply.byte(1);
                        reply.text(&message);
                    }
                }
            }
            TO_STRING => reply.text(&wire::print(&frame.stream()?, self.edition)),
            IDENT => {
                let text = frame.text()?;
                if valid_ident(text) {
                    reply.byte(0);
                    reply.text(crate::interner::normalize(text, &mut self.normalized_ident));
                } else {
                    reply.byte(1);
                }
            }
            method => self.span_callback(method, frame, reply)?,
        }
        Ok(())
    }
}

fn valid_ident(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(crate::identifier::is_start)
        && chars.all(crate::identifier::is_continue)
}

fn literal_callback(trees: &mut Vec<Tree>) -> std::result::Result<(), Diagnostic> {
    if let [
        Tree {
            kind: Node::Punct(b'-', _),
            ..
        },
        Tree {
            kind: Node::Literal(lit),
            ..
        },
    ] = trees.as_mut_slice()
        && matches!(lit.kind, 2 | 3)
    {
        lit.symbol = format!("-{}", lit.symbol).into();
        trees.remove(0);
    }
    if matches!(
        trees.as_slice(),
        [Tree {
            kind: Node::Literal(_),
            ..
        }]
    ) {
        Ok(())
    } else {
        Err(Diagnostic {
            offset: 0,
            message: "expected exactly one literal",
        })
    }
}
