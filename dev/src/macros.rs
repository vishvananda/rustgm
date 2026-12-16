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

    fn exit(&mut self) {
        let mark = self.marks.pop().expect("a matching scope entry");
        for (name, previous) in self.undo.drain(mark..).rev() {
            if let Some(previous) = previous {
                self.visible.insert(name, previous);
            } else {
                self.visible.remove(&name);
            }
        }
    }
}

pub(crate) fn analyze(source: &Source, options: &Options) -> Result<Expansion> {
    let (arena, configuration, events) = parse_macro_crate(source, options)?;
    let mut expansion = Expansion::default();
    let mut scope = Scope::default();
    let mut scratch = Scratch::default();
    for event in events {
        match event {
            MacroEvent::EnterScope | MacroEvent::EnterFunction(_) | MacroEvent::EnterModule(_) => {
                scope.enter();
            }
            MacroEvent::ExitScope | MacroEvent::ExitModule(_) => scope.exit(),
            MacroEvent::Definition(node) if configuration.is_active(node) => {
                let data = arena.node(node);
                let Syntax::Item(id, _) = data.kind else {
                    unreachable!()
                };
                let item = &arena.items.records[id.0 as usize];
                let ItemKind::MacroRules(capture) = item.kind else {
                    return Err(error(
                        data.span.start,
                        "macro declarations require crate expansion",
                    ));
                };
                let name = expansion.names.intern(source.spelling(item.name.unwrap()));
                let group = arena.captures[capture as usize].start;
                let (compiled, _) = Definition::compile(
                    source,
                    &arena.forest,
                    (group, RuleForm::Legacy, source.edition()),
                    data.span,
                    name,
                    &mut expansion.names,
                )?;
                scope.insert(name, expansion.definitions.len() as u32);
                expansion.definitions.push(compiled);
            }
            MacroEvent::Invocation(node, _) if configuration.is_active(node) => {
                let data = arena.node(node);
                let Syntax::Macro(path, capture) = data.kind else {
                    unreachable!()
                };
                let path = arena.node(path);
                if !matches!(path.kind, Syntax::Name) {
                    return Err(error(
                        data.span.start,
                        "qualified macro invocation is not supported",
                    ));
                }
                let name = expansion.names.intern(source.spelling(path.span));
                let Some(&definition) = scope.visible.get(&name) else {
                    return Err(error(data.span.start, "macro is not in textual scope"));
                };
                let compiled = &expansion.definitions[definition as usize];
                let input = Input::collect(
                    source,
                    &arena.forest,
                    arena.captures[capture as usize].clone(),
                );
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

fn error(offset: Offset, message: &'static str) -> Diagnostic {
    Diagnostic { offset, message }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::fragment::FragmentRoot;

    #[test]
    fn typed_transcription_keeps_the_fragment_root_and_origins() {
        let source = Source::from_bytes(
            b"macro_rules! m {(# $e:expr) => { $e $e $crate }} m!(/// x\n+ 1);".to_vec(),
        )
        .unwrap();
        let result = analyze(&source, &Options::default()).unwrap();
        let invocation = &result.invocations[0];
        let (fragment, arena, spelling) = invocation.matched.syntax(0, &source).unwrap();
        let FragmentRoot::Syntax(root) = fragment.root else {
            panic!("expected expression")
        };
        let Syntax::Binary(_, lhs, rhs) = arena.node(root).kind else {
            panic!("expected addition")
        };
        let Syntax::Array(children) = arena.node(lhs).kind else {
            panic!("expected generated bracket tokens")
        };
        let value = arena.children(children).next().unwrap();
        let Syntax::Binary(_, _, doc) = arena.node(value).kind else {
            panic!("expected doc value")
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
            unreachable!()
        };
        assert_eq!(source.spelling(origin), "$crate");
    }
}
