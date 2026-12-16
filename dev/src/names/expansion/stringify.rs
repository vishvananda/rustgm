use crate::source::Missing;
use std::ops::Range;

use unicode_normalization::{IsNormalized, UnicodeNormalization, is_nfc_quick};

use crate::macros::Position;
use crate::token_tree::{Classified, TreeId};

use super::{Context, ExpandResult, FileId, Lexed, Location, MacroInput, Session, Span, TokenKind};

const TOKEN_LIMIT: usize = 1_000_000;
const FRAME_LIMIT: usize = 4096;

enum Input<'a> {
    Forest(Classified<'a>),
    Capture {
        input: &'a MacroInput,
        next: Position,
        end: Position,
    },
}

struct Frame<'a> {
    file: FileId,
    input: Input<'a>,
}

impl Frame<'_> {
    fn next(&mut self) -> Option<(Lexed, Option<(&MacroInput, Position)>)> {
        match &mut self.input {
            Input::Forest(tokens) => tokens.next().map(|token| (token, None)),
            Input::Capture { input, next, end } if next != end => {
                let position = *next;
                let token = input.token(position)?;
                let mut lexed = token.lexed(position.byte);
                if position.index == end.index {
                    lexed.token.span.end = token.origin.start + u32::from(end.byte);
                    *next = *end;
                    return Some((lexed, None));
                }
                *next = Position::new(position.index + 1);
                Some((lexed, token.is_generated().then_some((*input, position))))
            }
            Input::Capture { .. } => None,
        }
    }
}

#[derive(Clone, Copy)]
struct Place {
    file: FileId,
    span: Span,
    context: Context,
    frame: usize,
}

impl Session<'_> {
    pub(super) fn stringify(
        &self,
        file: FileId,
        context: Context,
        range: Range<TreeId>,
    ) -> ExpandResult<String> {
        let folder = &self.graph.modules.file(file).arena.forest;
        let mut frames = vec![Frame {
            file,
            input: Input::Forest(folder.classified(range)),
        }];
        let mut previous = None;
        let mut output = Layout::default();
        let mut worked = 0;
        let mut scratch = String::new();
        let mut normalized = String::new();
        let mut next_frame = 1;
        let mut frame_ids = vec![0usize];
        while let Some(frame) = frames.last_mut() {
            let file = frame.file;
            let Some((lexed, spelling)) = frame.next() else {
                frames.pop();
                frame_ids.pop();
                continue;
            };
            worked += 1;
            let token = lexed.token;
            if worked > TOKEN_LIMIT {
                return Err(self.error(
                    file,
                    token.span.start,
                    "stringify token visit limit exceeded",
                    Some(context),
                ));
            }
            if token.kind == TokenKind::OpaqueFragment {
                if frames.len() == FRAME_LIMIT {
                    return Err(self.error(
                        file,
                        token.span.start,
                        "stringify nesting limit exceeded",
                        Some(context),
                    ));
                }
                let (file, input, capture) = self.opaque.input(lexed.suffix_start);
                frames.push(Frame {
                    file,
                    input: Input::Capture {
                        input,
                        next: capture.start,
                        end: capture.end,
                    },
                });
                frame_ids.push(next_frame);
                next_frame += 1;
                continue;
            }
            let source = &self.graph.modules.file(file).source;
            let spelling = if let Some((input, position)) = spelling {
                scratch.clear();
                input.token_spelling(source, position, &mut scratch)?
            } else {
                source.spelling(token.span)
            };
            let text = if matches!(
                token.kind,
                TokenKind::Identifier
                    | TokenKind::RawIdentifier
                    | TokenKind::Lifetime
                    | TokenKind::RawLifetime
            ) && is_nfc_quick(spelling.chars()) != IsNormalized::Yes
            {
                normalized.clear();
                normalized.extend(spelling.nfc());
                &normalized
            } else {
                spelling
            };
            let frame = *frame_ids.last().ok_or(Missing("stringify frame"))?;
            let place = self.token_place(file, token.span, frame);
            let space = if let Some(previous) = previous {
                self.token_gap(previous, place)
            } else {
                ""
            };
            if matches!(text, "{" | "(" | "[") && output.groups.len() + frames.len() > FRAME_LIMIT {
                return Err(self.error(
                    file,
                    token.span.start,
                    "stringify nesting limit exceeded",
                    Some(context),
                ));
            }
            output.token(space, text, token.kind == TokenKind::Punctuation);
            previous = Some(place);
        }
        Ok(output.result)
    }

    fn token_place(&self, file: FileId, span: Span, frame: usize) -> Place {
        let (start, context) = self.expansion.physical(Location {
            file,
            offset: span.start,
        });
        let end = if span.start < span.end {
            self.expansion
                .physical(Location {
                    file,
                    offset: span.end - 1,
                })
                .0
        } else {
            start
        };
        let end = if end.file == start.file && end.offset >= start.offset {
            end.offset + 1
        } else {
            start.offset + 1
        };
        Place {
            file: start.file,
            span: Span {
                start: start.offset,
                end,
            },
            context,
            frame,
        }
    }

    fn token_gap(&self, first: Place, next: Place) -> &str {
        if first.file != next.file
            || first.context != next.context
            || first.frame != next.frame
            || first.span.end > next.span.start
        {
            return " ";
        }
        let source = &self.graph.modules.file(first.file).source;
        let between = source.spelling(Span {
            start: first.span.end,
            end: next.span.start,
        });
        if between.bytes().all(|byte| byte.is_ascii_whitespace()) {
            between
        } else if between.contains('\n') {
            "\n"
        } else {
            " "
        }
    }
}

#[derive(Default)]
struct Layout {
    result: String,
    groups: Vec<(bool, usize)>,
    column: usize,
    line: usize,
    braces: usize,
}

impl Layout {
    fn token(&mut self, gap: &str, text: &str, punctuation: bool) {
        let close = punctuation && matches!(text, "}" | ")" | "]");
        let open = punctuation && matches!(text, "{" | "(" | "[");
        let mut closing_brace = false;
        if close
            && let Some((brace, opening_line)) = self.groups.pop()
            && brace
        {
            self.braces -= 1;
            closing_brace = self.line != opening_line;
        }
        if closing_brace
            || !gap.is_empty() && !gap.contains('\n') && self.column + gap.len() + text.len() > 78
        {
            self.result.push('\n');
            self.line += 1;
            self.column = (self.braces * 4).min(18);
            self.result.extend(std::iter::repeat_n(' ', self.column));
        } else {
            self.push(gap);
        }
        self.push(text);
        if open {
            let brace = text == "{";
            self.groups.push((brace, self.line));
            self.braces += usize::from(brace);
        }
    }

    fn push(&mut self, text: &str) {
        self.result.push_str(text);
        if let Some((_, tail)) = text.rsplit_once('\n') {
            self.column = tail.len();
            self.line += text.bytes().filter(|&byte| byte == b'\n').count();
        } else {
            self.column += text.len();
        }
    }
}
