mod definition;
mod expansion_listing;
mod input;
mod matcher;
mod transcribe;

use crate::fasthash::HashMap;
use std::num::NonZeroU32;

use crate::cfg::Options;
use crate::interner::{NameId, Names};
use crate::parser::{FragmentKind, MacroEvent, ParsedFragment, parse_macro_crate};
use crate::source::{Diagnostic, Offset, Source, Span};
use crate::syntax::Syntax;
use crate::syntax::items::ItemKind;

pub(crate) use self::definition::{Definition, LiteralToken, RuleForm};
pub(crate) use self::input::{FragmentTokens, Input};
pub(crate) use self::matcher::{Matched, Scratch, match_rules};
pub(crate) use self::transcribe::{Instance, transcribe};

type Result<T> = std::result::Result<T, Diagnostic>;
pub(crate) type CaptureId = u32;
pub(crate) type DefinitionId = u32;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) struct Position {
    pub(crate) index: u32,
    pub(crate) byte: u8,
}

impl Position {
    pub(crate) const fn new(index: u32) -> Self {
        Self { index, byte: 0 }
    }
}

pub(crate) struct Capture {
    pub(crate) kind: FragmentKind,
    pub(crate) start: Position,
    pub(crate) end: Position,
    parsed: Option<NonZeroU32>,
}

impl Capture {
    const FORWARDED: u32 = 1 << 31;

    pub(crate) fn forwarded(&self, input: &Input) -> Option<u32> {
        self.parsed
            .filter(|id| id.get() == Self::FORWARDED)
            .and_then(|_| input.token(self.start)?.opaque())
    }
}

struct Parsed {
    syntax: ParsedFragment,
    image: Option<NonZeroU32>,
}

pub(crate) enum Piece {
    Definition(LiteralToken),
    Invocation(Position),
    Lifetime(u32, u32),
    Opaque(CaptureId, u32),
    Crate(Span),
    Doc(u32),
    Integer(u32, u32), // Metavariable expression ID and its computed value.
    Generated(u32),
}

impl Piece {
    pub(crate) fn invocation_position(&self) -> Position {
        match *self {
            Self::Invocation(position) => position,
            Self::Lifetime(index, _) => Position::new(index),
            _ => unreachable!(),
        }
    }
}

pub(crate) struct GeneratedIdent {
    pub(crate) origin: Span,
    pub(crate) text: String,
}

pub(crate) struct Invocation {
    pub(crate) span: Span,
    pub(crate) definition: DefinitionId,
    pub(crate) input: Input,
    pub(crate) matched: Matched,
    pub(crate) pieces: Vec<Piece>,
    generated: Vec<GeneratedIdent>,
    #[allow(
        dead_code,
        reason = "the typed view retains the matched repetition instances"
    )]
    pub(crate) instances: Vec<Instance>,
}

#[derive(Default)]
pub(crate) struct Expansion {
    pub(crate) names: Names,
    pub(crate) definitions: Vec<Definition>,
    pub(crate) invocations: Vec<Invocation>,
}

#[derive(Default)]
struct Scope {
    visible: HashMap<NameId, DefinitionId>,
    undo: Vec<(NameId, Option<DefinitionId>)>,
    marks: Vec<usize>,
}

impl Scope {
    fn insert(&mut self, name: NameId, definition: DefinitionId) {
        let previous = self.visible.insert(name, definition);
        if !self.marks.is_empty() {
            self.undo.push((name, previous));
        }
    }

    fn enter(&mut self) {
        self.marks.push(self.undo.len());
    }

    fn exit(&mut self) -> std::result::Result<(), AnalysisError> {
        let mark = self
            .marks
            .pop()
            .ok_or(AnalysisError::Missing("matching macro scope"))?;
        for (name, previous) in self.undo.drain(mark..).rev() {
            if let Some(previous) = previous {
                self.visible.insert(name, previous);
            } else {
                self.visible.remove(&name);
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum AnalysisError {
    Source(Diagnostic),
    Missing(&'static str),
}

impl From<Diagnostic> for AnalysisError {
    fn from(error: Diagnostic) -> Self {
        Self::Source(error)
    }
}

pub(crate) fn analyze(
    source: &Source,
    options: &Options,
) -> std::result::Result<Expansion, AnalysisError> {
    let (arena, configuration, events) = parse_macro_crate(source, options)?;
    let mut expansion = Expansion::default();
    let mut scope = Scope::default();
    let mut scratch = Scratch::default();
    for event in events {
        match event {
            MacroEvent::EnterScope | MacroEvent::EnterFunction(_) | MacroEvent::EnterModule(_) => {
                scope.enter();
            }
            MacroEvent::ExitScope | MacroEvent::ExitModule(_) => scope.exit()?,
            MacroEvent::Definition(node) if configuration.is_active(node) => {
                let data = arena.node(node);
                let Syntax::Item(id, _) = data.kind else {
                    return Err(AnalysisError::Missing("macro definition item"));
                };
                let item = &arena.items.records[id.0 as usize];
                let ItemKind::MacroRules(capture) = item.kind else {
                    return Err(error(
                        data.span.start,
                        "macro declarations require crate expansion",
                    )
                    .into());
                };
                let name = expansion.names.intern(
                    source.spelling(
                        item.name
                            .ok_or(AnalysisError::Missing("macro definition name"))?,
                    ),
                );
                let group = arena.captures[capture as usize].start;
                let (compiled, _) = Definition::compile(
                    source,
                    &arena.forest,
                    (group, RuleForm::Legacy, source.edition()),
                    data.span,
                    name,
                    &mut expansion.names,
                )?;
                let id = u32::try_from(expansion.definitions.len())
                    .map_err(|_| error(data.span.start, "too many macro definitions"))?;
                scope.insert(name, id);
                expansion.definitions.push(compiled);
            }
            MacroEvent::Invocation(node, _) if configuration.is_active(node) => {
                let data = arena.node(node);
                let Syntax::Macro(path, capture) = data.kind else {
                    return Err(AnalysisError::Missing("macro invocation path"));
                };
                let path = arena.node(path);
                if !matches!(path.kind, Syntax::Name) {
                    return Err(error(
                        data.span.start,
                        "qualified macro invocation is not supported",
                    )
                    .into());
                }
                let name = expansion.names.intern(source.spelling(path.span));
                let Some(&definition) = scope.visible.get(&name) else {
                    return Err(error(data.span.start, "macro is not in textual scope").into());
                };
                let compiled = &expansion.definitions[definition as usize];
                let input = Input::collect(
                    source,
                    &arena.forest,
                    arena.captures[capture as usize].clone(),
                )?;
                let matched = match_rules(
                    source,
                    source,
                    compiled,
                    &input,
                    &mut expansion.names,
                    &mut scratch,
                    None,
                )?;
                let output = transcribe(
                    compiled,
                    &matched,
                    (source, source, &input),
                    data.span.start,
                )?;
                expansion.invocations.push(Invocation {
                    span: data.span,
                    definition,
                    input,
                    matched,
                    pieces: output.pieces,
                    generated: output.generated,
                    instances: output.instances,
                });
            }
            _ => {}
        }
    }
    Ok(expansion)
}

fn macro_index(index: usize, offset: Offset) -> Result<u32> {
    u32::try_from(index).map_err(|_| error(offset, "macro table exceeds its index limit"))
}

fn error(offset: Offset, message: &'static str) -> Diagnostic {
    Diagnostic { offset, message }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::fragment::FragmentRoot;

    #[test]
    fn typed_transcription_keeps_the_fragment_root_and_origins() -> std::result::Result<(), String>
    {
        let source = Source::from_bytes(
            b"macro_rules! m {(# $e:expr) => { $e $e $crate }} m!(/// x\n+ 1);".to_vec(),
        )
        .map_err(|err| format!("{err:?}"))?;
        let result = analyze(&source, &Options::default()).map_err(|err| format!("{err:?}"))?;
        let invocation = result
            .invocations
            .first()
            .ok_or("missing macro invocation")?;
        let (fragment, arena, spelling) = invocation
            .matched
            .syntax(0, &source)
            .ok_or("missing fragment syntax")?;
        let FragmentRoot::Syntax(root) = fragment.root else {
            return Err("expected expression".into());
        };
        let Syntax::Binary(_, lhs, rhs) = arena.node(root).kind else {
            return Err("expected addition".into());
        };
        let Syntax::Array(children) = arena.node(lhs).kind else {
            return Err("expected generated bracket tokens".into());
        };
        let value = arena
            .children(children)
            .next()
            .ok_or("empty doc attribute")?;
        let Syntax::Binary(_, _, doc) = arena.node(value).kind else {
            return Err("expected doc value".into());
        };
        assert_eq!(spelling.spelling(arena.node(doc).span), "r\" x\"");
        assert_eq!(spelling.spelling(arena.node(rhs).span), "1");
        assert_eq!(
            source.spelling(spelling.physical_span(arena.node(doc).span)),
            "/// x"
        );
        assert_eq!(
            source.spelling(spelling.physical_span(arena.node(rhs).span)),
            "1"
        );
        assert_eq!(
            source.spelling(spelling.physical_span(arena.node(root).span)),
            "/// x\n+ 1"
        );
        assert!(matches!(
            invocation.pieces.as_slice(),
            [Piece::Opaque(0, _), Piece::Opaque(0, _), Piece::Crate(_)]
        ));
        let Piece::Crate(origin) = invocation.pieces[2] else {
            return Err("missing crate origin".into());
        };
        assert_eq!(source.spelling(origin), "$crate");
        Ok(())
    }
}
