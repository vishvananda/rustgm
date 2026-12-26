use crate::fasthash::HashMap;
use std::num::NonZeroU32;

use crate::interner::{NameId, Names};
use crate::lexer::Kind;
use crate::parser::fragment::{FragmentRoot, FragmentSide};
use crate::parser::{FragmentKind, FragmentScratch, ParsedFragment};
use crate::source::{Source, Spelling};
use crate::syntax::{Arena, Relocation, Syntax};

use super::definition::{Definition, Inst, LiteralToken, RepeatId, Rule, VariableId};
use super::input::{Input, InputToken};
use super::{Capture, CaptureId, Parsed, Position, Result, error, macro_index};

#[derive(Clone, Copy)]
pub(crate) enum Event {
    Enter(RepeatId),
    Leave,
    Capture(VariableId, CaptureId),
}

#[derive(Clone, Copy)]
struct Trace {
    previous: Option<NonZeroU32>,
    event: Event,
}

#[derive(Clone, Copy)]
struct State {
    pc: u32,
    trace: Option<NonZeroU32>,
}

impl State {
    fn at(self, pc: u32) -> Self {
        Self { pc, ..self }
    }
    fn next(self) -> Self {
        self.at(self.pc + 1)
    }
}

#[derive(Default, Clone, Copy)]
struct Visit {
    generation: u32,
    count: u8,
}

#[derive(Default)]
pub(crate) struct Scratch {
    visit: Vec<Visit>,
    pending: Vec<State>,
    next: Vec<State>,
    trace: Vec<Trace>,
    memo: HashMap<(Position, FragmentKind), CaptureId>,
    generation: u32,
    fragments: FragmentScratch,
}

pub(crate) struct Matched {
    pub(crate) rule: usize,
    pub(crate) captures: Vec<Capture>,
    parsed: Option<Box<ParsedCaptures>>,
    pub(crate) events: Vec<Event>,
    pub(crate) parser_calls: u32,
}

#[derive(Default)]
struct ParsedCaptures {
    fragments: Vec<Parsed>,
    arena: Arena,
    images: Vec<super::input::SpellingImage>,
}

impl Matched {
    pub(crate) fn fragment_tokens<'a>(
        &'a self,
        capture: CaptureId,
        input: &'a Input,
        relocation: Relocation,
    ) -> Option<super::FragmentTokens<'a>> {
        let capture = self.captures.get(capture as usize)?;
        let parsed = self.parsed.as_ref()?;
        let entry = parsed.fragments.get(capture.parsed?.get() as usize - 1)?;
        let image = match entry.image {
            Some(id) => Some(parsed.images.get(id.get() as usize - 1)?),
            None => None,
        };
        Some(input.fragment_tokens(capture.start, capture.end, image, relocation))
    }

    pub(crate) fn retained(
        &self,
        capture: CaptureId,
    ) -> Option<(&crate::parser::ParsedFragment, &Arena)> {
        let id = self.captures[capture as usize].parsed?;
        if id.get() == Capture::FORWARDED {
            return None;
        }
        let parsed = self.parsed.as_ref()?;
        let entry = parsed.fragments.get(id.get() as usize - 1)?;
        Some((&entry.syntax, &parsed.arena))
    }
    pub(crate) fn syntax<'a>(
        &'a self,
        capture: CaptureId,
        source: &'a Source,
    ) -> Option<(&'a crate::parser::ParsedFragment, &'a Arena, Spelling<'a>)> {
        let id = self.captures[capture as usize].parsed?;
        if id.get() == Capture::FORWARDED {
            return None;
        }
        let parsed = self.parsed.as_ref()?;
        let entry = parsed.fragments.get(id.get() as usize - 1)?;
        let spelling = entry.image.map_or(Spelling::Physical(source), |image| {
            parsed.images[image.get() as usize - 1].view(source)
        });
        Some((&entry.syntax, &parsed.arena, spelling))
    }
}

pub(crate) fn match_rules(
    source: &Source,
    definition_source: &Source,
    definition: &Definition,
    input: &Input,
    names: &mut Names,
    scratch: &mut Scratch,
    opaque: Option<&dyn crate::parser::OpaqueFragments>,
) -> Result<Matched> {
    // Clearing an occupied table scans its capacity. Bound reusable storage
    // by this invocation so a large call cannot slow all following small ones.
    if scratch.memo.capacity() > input.tokens.len().max(64).saturating_mul(4) {
        scratch.memo = HashMap::default();
    } else {
        scratch.memo.clear();
    }
    let mut engine = Matcher {
        source,
        definition_source,
        definition,
        input,
        names,
        scratch,
        opaque,
        work: 1_000_000 + 128 * (input.tokens.len() as u64),
        captures: Vec::new(),
        parsed: None,
        parser_calls: 0,
    };
    for (index, rule) in definition.rules.iter().enumerate() {
        if let Some(winner) = engine.rule(rule)? {
            let mut events = Vec::new();
            let mut trace = winner.trace;
            while let Some(id) = trace {
                let record = engine.scratch.trace[id.get() as usize - 1];
                events.push(record.event);
                trace = record.previous;
            }
            events.reverse();
            return Ok(Matched {
                rule: index,
                captures: engine.captures,
                parsed: engine.parsed,
                events,
                parser_calls: engine.parser_calls,
            });
        }
    }
    let offset = input.tokens.first().map_or(0, |token| token.origin.start);
    Err(error(offset, "no macro rule matches this invocation"))
}

struct Matcher<'a> {
    source: &'a Source,
    definition_source: &'a Source,
    definition: &'a Definition,
    input: &'a Input,
    names: &'a mut Names,
    scratch: &'a mut Scratch,
    opaque: Option<&'a dyn crate::parser::OpaqueFragments>,
    work: u64,
    captures: Vec<Capture>,
    parsed: Option<Box<ParsedCaptures>>,
    parser_calls: u32,
}

impl Matcher<'_> {
    fn charge(&mut self, position: Position, amount: u64) -> Result<()> {
        self.work = self.work.checked_sub(amount).ok_or_else(|| {
            error(
                self.input.offset(position),
                "macro matcher work limit exceeded",
            )
        })?;
        Ok(())
    }

    fn rule(&mut self, rule: &Rule) -> Result<Option<State>> {
        self.scratch.pending.clear();
        self.scratch.next.clear();
        self.scratch.trace.clear();
        self.scratch.pending.push(State {
            pc: rule.start,
            trace: None,
        });
        let mut position = Position::new(0);
        loop {
            let scratch = &mut *self.scratch;
            scratch.generation = scratch.generation.wrapping_add(1);
            if scratch.generation == 0 {
                scratch.visit.fill(Visit::default());
                scratch.generation = 1;
            }
            let token = self.input.token(position);
            let token_name = std::cell::OnceCell::new();
            let mut fragment = None;
            let mut accepted = None;
            while let Some(state) = self.scratch.pending.pop() {
                self.charge(position, 1)?;
                if !self.visit(state.pc - rule.start) {
                    continue;
                }
                match self.definition.matcher[state.pc as usize] {
                    Inst::Crate => {
                        if token.is_some_and(|token| token.kind == Kind::CrateRoot) {
                            self.scratch.next.push(state.next());
                        }
                    }
                    Inst::Accept if token.is_none() => {
                        if accepted.replace(state).is_some() {
                            return Err(self.ambiguity(position));
                        }
                    }
                    Inst::Accept => {}
                    Inst::Token(literal) => {
                        if self.literal_matches(position, literal) {
                            self.scratch.next.push(state.next());
                        }
                    }
                    Inst::Name(kind, name) => {
                        if self.name_matches(position, token, &token_name, kind, name) {
                            self.scratch.next.push(state.next());
                        }
                    }
                    Inst::Skip(target) => {
                        self.scratch.pending.push(state.at(target));
                        self.scratch.pending.push(state.next());
                    }
                    Inst::Enter(id) => {
                        self.record_pending(state.next(), Event::Enter(id), position)?;
                    }
                    Inst::Leave => self.record_pending(state.next(), Event::Leave, position)?,
                    Inst::RepeatName { start, kind, name } => {
                        if self.name_matches(position, token, &token_name, kind, name) {
                            self.scratch.next.push(state.at(start));
                        }
                        self.scratch.pending.push(state.next());
                    }
                    Inst::Repeat { start, separator } => {
                        if let Some(separator) = separator {
                            if self.literal_matches(position, separator) {
                                self.scratch.next.push(state.at(start));
                            }
                        } else {
                            self.scratch.pending.push(state.at(start));
                        }
                        self.scratch.pending.push(state.next());
                    }
                    Inst::Capture(id) => {
                        let kind = self.definition.variables[id as usize].kind;
                        if token.is_some_and(|token| {
                            !token.is_close()
                                && token.opaque().map_or_else(
                                    || {
                                        kind.can_begin(
                                            token.kind,
                                            token.spelling(self.source, position.byte),
                                            self.source.token_edition(
                                                token.lexed(position.byte).token.span.start,
                                            ),
                                        )
                                    },
                                    |id| may_begin_with_opaque(kind, FragmentKind::opaque_kind(id)),
                                )
                        }) && fragment.replace((state, id, kind)).is_some()
                        {
                            return Err(self.ambiguity(position));
                        }
                    }
                }
            }
            if let Some((state, variable, kind)) = fragment {
                if !self.scratch.next.is_empty() {
                    return Err(self.ambiguity(position));
                }
                let (end, id) = self.capture(position, kind)?;
                self.record_pending(state.next(), Event::Capture(variable, id), position)?;
                position = end;
            } else if self.scratch.next.is_empty() {
                return Ok(accepted);
            } else {
                std::mem::swap(&mut self.scratch.pending, &mut self.scratch.next);
                position = Position::new(position.index + 1);
            }
        }
    }

    fn visit(&mut self, pc: u32) -> bool {
        let scratch = &mut *self.scratch;
        let pc = pc as usize;
        if pc >= scratch.visit.len() {
            scratch.visit.resize(pc + 1, Visit::default());
        }
        let entry = &mut scratch.visit[pc];
        if entry.generation != scratch.generation {
            *entry = Visit {
                generation: scratch.generation,
                count: 1,
            };
            true
        } else if entry.count == 1 {
            // Retain two histories since a shared suffix can reveal ambiguity.
            entry.count = 2;
            true
        } else {
            false
        }
    }

    fn ambiguity(&self, position: Position) -> crate::source::Diagnostic {
        error(
            self.input.offset(position),
            "local ambiguity in macro matcher",
        )
    }

    fn name_matches(
        &mut self,
        position: Position,
        token: Option<InputToken>,
        cached: &std::cell::OnceCell<Option<NameId>>,
        kind: Kind,
        name: NameId,
    ) -> bool {
        token.is_some_and(|token| {
            token.kind == kind
                && *cached.get_or_init(|| {
                    self.names
                        .find_spelling(token.spelling(self.source, position.byte))
                }) == Some(name)
        })
    }

    fn literal_matches(&self, position: Position, literal: LiteralToken) -> bool {
        self.input
            .token(position)
            .is_some_and(|token| token.kind == literal.kind)
            && self.input.matches(
                self.source,
                position,
                self.definition_source.spelling(literal.span),
            )
    }

    fn record_pending(&mut self, state: State, event: Event, position: Position) -> Result<()> {
        self.scratch.trace.push(Trace {
            previous: state.trace,
            event,
        });
        self.scratch.pending.push(State {
            trace: NonZeroU32::new(macro_index(
                self.scratch.trace.len(),
                self.input.offset(position),
            )?),
            ..state
        });
        Ok(())
    }

    fn composite_opaque(&self, start: Position, kind: FragmentKind) -> bool {
        let Ok(next) = self.input.next_tree(start) else {
            return false;
        };
        let Some(token) = self.input.token(next) else {
            return false;
        };
        let spelling = token.spelling(self.source, next.byte);
        match kind {
            FragmentKind::Expr | FragmentKind::Expr2021 => {
                matches!(spelling, "as" | "?" | "." | "(" | "[" | ".." | "..=")
                    || crate::syntax::BinaryOp::parse(spelling).is_some()
            }
            FragmentKind::Pat => matches!(spelling, "|" | ".." | "..="),
            FragmentKind::PatParam => matches!(spelling, ".." | "..="),
            _ => false,
        }
    }

    fn capture(&mut self, start: Position, kind: FragmentKind) -> Result<(Position, CaptureId)> {
        let key = (start, kind);
        let memoize = self.definition.rules.len() > 1;
        if memoize && let Some(&id) = self.scratch.memo.get(&key) {
            return Ok((self.captures[id as usize].end, id));
        }
        // A forwarded fragment is the whole capture only when it is one of
        // this kind; otherwise the parser reads it inside a larger fragment.
        let opaque_kind = self
            .input
            .token(start)
            .and_then(InputToken::opaque)
            .map(FragmentKind::opaque_kind);
        let forwarded = opaque_kind.is_some_and(|actual| kind.accepts_opaque(actual));
        let composite = forwarded && !kind.transparent() && self.composite_opaque(start, kind);
        let (end, parsed) = if forwarded && !kind.transparent() && !composite {
            (
                self.input.next_tree(start)?,
                NonZeroU32::new(Capture::FORWARDED),
            )
        } else if kind.transparent() {
            (self.input.next_tree(start)?, None)
        } else {
            let (end, syntax, image) =
                if kind == FragmentKind::Path && opaque_kind == Some(FragmentKind::Ty) {
                    let (end, syntax) = self.capture_type_as_path(start)?;
                    (end, syntax, None)
                } else {
                    self.parser_calls += 1;
                    let parsed = self.parsed.get_or_insert_with(Box::default);
                    self.input.parse(
                        self.source,
                        start,
                        kind,
                        &mut parsed.arena,
                        &mut self.scratch.fragments,
                        self.opaque,
                    )?
                };
            let offset = self.input.offset(start);
            let parsed = self.parsed.get_or_insert_with(Box::default);
            let image = if let Some(image) = image {
                parsed.images.push(image);
                NonZeroU32::new(macro_index(parsed.images.len(), offset)?)
            } else {
                None
            };
            parsed.fragments.push(Parsed { syntax, image });
            let index = macro_index(parsed.fragments.len(), offset)?;
            if index >= Capture::FORWARDED {
                return Err(error(offset, "too many parsed macro fragments"));
            }
            let id = NonZeroU32::new(index);
            self.charge(start, u64::from(end.index - start.index))?;
            (end, id)
        };
        let id = macro_index(self.captures.len(), self.input.offset(start))?;
        self.captures.push(Capture {
            kind,
            start,
            end,
            parsed,
        });
        if memoize {
            self.scratch.memo.insert(key, id);
        }
        Ok((end, id))
    }

    /// Matches a forwarded `:ty` fragment against a `:path` metavariable when
    /// the captured type is itself a path (excluding qualified paths such as
    /// `<T as Trait>::Item`), matching rustc's nonterminal coercion.
    fn capture_type_as_path(&mut self, start: Position) -> Result<(Position, ParsedFragment)> {
        let offset = self.input.offset(start);
        let token = self
            .input
            .token(start)
            .ok_or_else(|| error(offset, "expected macro input token"))?
            .lexed(start.byte);
        let opaque = self
            .opaque
            .ok_or_else(|| error(offset, "opaque fragment is not available in this parser"))?;
        let parsed = self.parsed.get_or_insert_with(Box::default);
        let first = parsed.arena.len();
        let mut attachments = Vec::new();
        let mut deferred = Vec::new();
        let mut events = Vec::new();
        let root = opaque.install(
            token,
            &mut parsed.arena,
            &mut attachments,
            &mut deferred,
            &mut events,
        )?;
        if !matches!(
            parsed.arena.node(root).kind,
            Syntax::Name | Syntax::CrateRoot | Syntax::Path(..) | Syntax::Applied(..)
        ) {
            return Err(error(offset, "expected path segment"));
        }
        let nodes = macro_index(parsed.arena.len() - first, offset)?;
        let side =
            (!events.is_empty() || !attachments.is_empty() || !deferred.is_empty()).then(|| {
                Box::new(FragmentSide {
                    events,
                    attachments,
                    deferred,
                })
            });
        Ok((
            self.input.next_tree(start)?,
            ParsedFragment {
                root: FragmentRoot::Syntax(root),
                nodes,
                side,
            },
        ))
    }
}

fn may_begin_with_opaque(kind: FragmentKind, actual: FragmentKind) -> bool {
    kind.may_begin_with_opaque(actual) || (kind == FragmentKind::Path && actual == FragmentKind::Ty)
}
