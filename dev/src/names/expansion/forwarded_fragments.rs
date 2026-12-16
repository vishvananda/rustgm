use crate::macros::{Capture, CaptureId, Matched};
use crate::parser::{FragmentKind, OpaqueFragments, fragment::FragmentRoot};
use crate::syntax::{Arena, Attachment, Relocation};

use super::{
    Context, Diagnostic, ExpandResult, FileId, HashMap, Lexed, MacroEvent, MacroInput, NodeId,
    Offset, Session, Syntax, Token, TokenKind, parser,
};

#[derive(Default)]
pub(super) struct OpaqueStore {
    pub(super) procedural_items: bool,
    entries: Vec<Opaque>,
    batches: Vec<Batch>,
}

struct Batch {
    file: FileId,
    matched: Matched,
    input: MacroInput,
}

struct Opaque {
    batch: u32,
    capture: CaptureId,
    source_start: Offset,
}

impl OpaqueStore {
    pub(super) fn register(
        &mut self,
        capture: CaptureId,
        source_start: Offset,
        kind: FragmentKind,
    ) -> Option<u32> {
        let index = u32::try_from(self.entries.len())
            .ok()
            .filter(|&id| id < 1 << 28)?;
        self.entries.push(Opaque {
            batch: u32::try_from(self.batches.len()).ok()?,
            capture,
            source_start,
        });
        Some(kind.opaque_token(index))
    }

    pub(super) fn retain(&mut self, file: FileId, mut matched: Matched, input: MacroInput) {
        matched.events = Vec::new();
        self.batches.push(Batch {
            file,
            matched,
            input,
        });
    }

    pub(super) fn input(&self, opaque: u32) -> (FileId, &MacroInput, &Capture) {
        let entry = &self.entries[FragmentKind::opaque_index(opaque)];
        let batch = &self.batches[entry.batch as usize];
        (
            batch.file,
            &batch.input,
            &batch.matched.captures[entry.capture as usize],
        )
    }

    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }
}

impl OpaqueFragments for OpaqueStore {
    fn procedural_items(&self) -> bool {
        self.procedural_items
    }

    fn push_meta_tokens(&self, token: Lexed, pending: &mut Vec<Lexed>) -> Result<(), Diagnostic> {
        let entry = &self.entries[FragmentKind::opaque_index(token.suffix_start)];
        let batch = &self.batches[entry.batch as usize];
        let start = pending.len();
        pending.extend(
            batch
                .matched
                .fragment_tokens(
                    entry.capture,
                    &batch.input,
                    Relocation {
                        from: entry.source_start,
                        to: token.token.span.start,
                    },
                )
                .ok_or(Diagnostic {
                    offset: token.token.span.start,
                    message: "missing forwarded attribute tokens",
                })?,
        );
        pending[start..].reverse();
        Ok(())
    }

    fn visibility(
        &self,
        token: Lexed,
        arena: &mut Arena,
    ) -> Result<crate::syntax::items::Visibility, Diagnostic> {
        use crate::syntax::items::Visibility;
        let entry = &self.entries[FragmentKind::opaque_index(token.suffix_start)];
        let (fragment, original) = self.batches[entry.batch as usize]
            .matched
            .retained(entry.capture)
            .ok_or(Diagnostic {
                offset: token.token.span.start,
                message: "missing forwarded macro fragment",
            })?;
        let FragmentRoot::Visibility(value) = fragment.root else {
            return Err(Diagnostic {
                offset: token.token.span.start,
                message: "expected visibility fragment",
            });
        };
        let Visibility::Restricted(path) = value else {
            return Ok(value);
        };
        let end = path.index() + 1;
        let spans = Relocation {
            from: entry.source_start,
            to: token.token.span.start,
        };
        let installed = arena
            .install(original, end - fragment.nodes as usize..end, spans)
            .map_err(|_| Diagnostic {
                offset: token.token.span.start,
                message: "forwarded fragment exceeds its index limit",
            })?;
        Ok(Visibility::Restricted(installed.node(path)))
    }

    fn install(
        &self,
        token: Lexed,
        arena: &mut Arena,
        attachments: &mut Vec<Attachment>,
        deferred: &mut Vec<NodeId>,
        events: &mut Vec<MacroEvent>,
    ) -> std::result::Result<NodeId, Diagnostic> {
        let entry = &self.entries[FragmentKind::opaque_index(token.suffix_start)];
        let (fragment, original) = self.batches[entry.batch as usize]
            .matched
            .retained(entry.capture)
            .ok_or(Diagnostic {
                offset: token.token.span.start,
                message: "missing forwarded macro fragment",
            })?;
        let FragmentRoot::Syntax(root) = fragment.root else {
            return Err(Diagnostic {
                offset: token.token.span.start,
                message: "expected syntax fragment",
            });
        };
        let start = root.index() + 1 - fragment.nodes as usize;
        let relocation = Relocation {
            from: entry.source_start,
            to: token.token.span.start,
        };
        let installed = arena
            .install(original, start..root.index() + 1, relocation)
            .map_err(|_| Diagnostic {
                offset: token.token.span.start,
                message: "forwarded fragment exceeds its index limit",
            })?;
        if let Some(side) = &fragment.side {
            let base = |start: usize, count: usize| {
                let overflow = || Diagnostic {
                    offset: token.token.span.start,
                    message: "forwarded fragment exceeds its index limit",
                };
                let first = u32::try_from(start).map_err(|_| overflow())?;
                if count > (u32::MAX - first) as usize {
                    return Err(overflow());
                }
                Ok(first)
            };
            let attr_base = base(attachments.len(), side.attachments.len())?;
            let deferred_base = base(deferred.len(), side.deferred.len())?;
            attachments.extend(side.attachments.iter().map(|attr| Attachment {
                owner: installed.node(attr.owner),
                first_node: installed.node(attr.first_node),
                first_attachment: attr_base + attr.first_attachment,
                deferred_end: deferred_base + attr.deferred_end,
            }));
            deferred.extend(side.deferred.iter().map(|&id| installed.node(id)));
            events.extend(
                side.events
                    .iter()
                    .map(|event| event.relocated(|id| installed.node(id))),
            );
        }
        Ok(installed.node(root))
    }
}

impl crate::cfg::CfgCaptures for OpaqueStore {
    fn cfg_element(&self, token: Lexed) -> Option<crate::cfg::CapturedCfg<'_>> {
        use crate::cfg::{CapturedCfg, MetaArgs};
        use crate::parser::fragment::MetaInput;

        let entry = self
            .entries
            .get(FragmentKind::opaque_index(token.suffix_start))?;
        let (fragment, arena) = self.batches[entry.batch as usize]
            .matched
            .retained(entry.capture)?;
        let location = Relocation {
            from: entry.source_start,
            to: token.token.span.start,
        };
        let literal = |node| {
            let node = arena.node(node);
            let Syntax::DeferredLiteral(kind, suffix) = node.kind else {
                return None;
            };
            Some(Lexed {
                token: Token {
                    kind,
                    span: location.span(node.span),
                },
                suffix_start: location.offset(suffix),
            })
        };
        match &fragment.root {
            FragmentRoot::Syntax(node) => literal(*node).map(CapturedCfg::Literal),
            FragmentRoot::Meta {
                path,
                input,
                unsafe_wrapped: false,
            } => {
                let args = match input {
                    MetaInput::Word => MetaArgs::Word,
                    MetaInput::Value(node) => MetaArgs::Value(literal(*node)),
                    MetaInput::Group(group) => {
                        MetaArgs::Group(arena.forest.group_contents(group.start), location)
                    }
                };
                Some(CapturedCfg::Meta {
                    path: location.span(*path),
                    args,
                })
            }
            _ => None,
        }
    }
}

impl Session<'_> {
    pub(super) fn declarative_capture(
        &mut self,
        file_id: FileId,
        context: Context,
        input: &MacroInput,
        matched: &Matched,
        id: CaptureId,
        captures: &mut HashMap<CaptureId, u32>,
    ) -> ExpandResult<(Lexed, Option<String>)> {
        let capture = &matched.captures[id as usize];
        let span = input.capture_span(capture.start, capture.end);
        let source = &self.graph.modules.file(file_id).source;
        let projected = if let Some((parsed, arena, view)) = matched.syntax(id, source)
            && matches!(view, crate::source::Spelling::Projected { .. })
        {
            if let parser::fragment::FragmentRoot::Syntax(root) = parsed.root {
                let bounds = arena.node(root).span;
                Some((bounds.start, view.snippet(bounds)))
            } else if capture.kind == FragmentKind::Meta {
                // A projected meta starts inside a synthesized doc attribute.
                self.spelling.clear();
                let text = input.capture_spelling(
                    source,
                    capture.start,
                    capture.end,
                    &mut self.spelling,
                )?;
                Some((0, text.to_owned()))
            } else {
                None
            }
        } else {
            None
        };
        let basis = projected.as_ref().map_or(span.start, |(start, _)| *start);
        let opaque = if let Some(opaque) = capture.forwarded(input) {
            opaque
        } else if let Some(&opaque) = captures.get(&id) {
            opaque
        } else {
            let opaque = self
                .opaque
                .register(id, basis, capture.kind)
                .ok_or_else(|| {
                    self.error(
                        file_id,
                        span.start,
                        "opaque capture limit exceeded",
                        Some(context),
                    )
                })?;
            captures.insert(id, opaque);
            opaque
        };
        Ok((
            Lexed {
                token: Token {
                    kind: TokenKind::OpaqueFragment,
                    span,
                },
                suffix_start: opaque,
            },
            projected.map(|(_, text)| text),
        ))
    }
}
