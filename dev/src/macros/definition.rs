use crate::fasthash::HashMap;
use std::ops::Range;

use crate::interner::{NameId, Names};
use crate::lexer::Kind;
use crate::parser::FragmentKind;
use crate::source::{Offset, Source, Span};
use crate::token_tree::{Forest, Siblings, Style, TreeId, TreeKind};

use super::{Result, error, macro_index};

pub(super) mod metavars;

pub(super) type VariableId = u32;
pub(super) type RepeatId = u32;

#[derive(Clone, Copy)]
pub(crate) struct LiteralToken {
    pub(crate) span: Span,
    pub(crate) kind: Kind,
}

impl LiteralToken {
    fn punctuation(span: Span) -> Self {
        Self {
            span,
            kind: Kind::Punctuation,
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Operator {
    Star,
    Plus,
    Optional,
}

#[derive(Clone, Copy)]
pub(super) enum Inst {
    Token(LiteralToken),
    Name(Kind, NameId),
    Crate,
    Capture(VariableId),
    Skip(u32),
    Enter(RepeatId),
    Leave,
    Repeat {
        start: u32,
        separator: Option<LiteralToken>,
    },
    RepeatName {
        start: u32,
        kind: Kind,
        name: NameId,
    },
    Accept,
}

#[derive(Clone, Copy)]
pub(super) enum Template {
    Token(LiteralToken),
    Use(VariableId, u32),
    Crate(Span),
    Doc(u32),
    Repeat(u32),
    Metavar(u32),
}

pub(crate) struct TemplateDoc {
    pub(crate) style: Style,
    #[allow(dead_code, reason = "retained for definition-site diagnostics")]
    pub(crate) origin: Span,
    pub(crate) body: Span,
}

pub(super) struct TemplateRepeat {
    pub(super) end: u32,
    pub(super) operator: Operator,
    pub(super) separator: Option<LiteralToken>,
    pub(super) drivers: Range<u32>,
}

pub(super) struct Variable {
    pub(super) kind: FragmentKind,
    pub(super) repeat: Option<RepeatId>,
    pub(super) used: bool,
    inferred_pat_param: bool,
    span: Span,
}

pub(super) struct Repeat {
    pub(super) parent: Option<RepeatId>,
    pub(super) depth: u8,
}

pub(super) struct Rule {
    pub(super) start: u32,
    pub(super) template: Range<u32>,
    pub(super) template_repeats: bool,
}

pub(crate) struct Definition {
    pub(crate) span: Span,
    pub(crate) name: NameId,
    pub(super) rules: Vec<Rule>,
    pub(super) matcher: Vec<Inst>,
    pub(super) variables: Vec<Variable>,
    pub(super) repeats: Vec<Repeat>,
    pub(super) template: Vec<Template>,
    substitution_spans: Vec<Span>,
    pub(super) template_repeats: Vec<TemplateRepeat>,
    pub(super) drivers: Vec<RepeatId>,
    pub(super) docs: Vec<TemplateDoc>,
    pub(super) metavars: Option<Box<metavars::Program>>,
    // Sparse token suffixes and IDs of opaque tokens captured by an enclosing macro.
    suffixes: Vec<(Offset, Offset)>,
}

#[derive(Clone, Copy)]
pub(crate) enum RuleForm {
    Legacy,
    Arms,
    Single(TreeId),
}

impl Definition {
    pub(crate) fn suffix_start(&self, token: LiteralToken) -> Offset {
        if self.suffixes.is_empty() {
            return token.span.end;
        }
        self.suffixes
            .binary_search_by_key(&token.span.start, |&(start, _)| start)
            .map_or(token.span.end, |index| self.suffixes[index].1)
    }

    pub(crate) fn rule_count(&self) -> usize {
        self.rules.len()
    }
    pub(crate) fn substitution_span(&self, marker: u32) -> Span {
        self.substitution_spans[marker as usize]
    }

    pub(crate) fn document(&self, id: u32) -> &TemplateDoc {
        &self.docs[id as usize]
    }

    pub(crate) fn compile(
        source: &Source,
        forest: &Forest,
        (group, form, edition): (TreeId, RuleForm, crate::edition::Edition),
        span: Span,
        name: NameId,
        names: &mut Names,
    ) -> Result<(Self, Vec<Offset>)> {
        let mut compiler = Compiler {
            source,
            forest,
            names,
            edition,
            legacy_or_patterns: Vec::new(),
            definition: Self {
                span,
                name,
                rules: Vec::new(),
                matcher: Vec::new(),
                variables: Vec::new(),
                repeats: Vec::new(),
                template: Vec::new(),
                substitution_spans: Vec::new(),
                template_repeats: Vec::new(),
                drivers: Vec::new(),
                docs: Vec::new(),
                metavars: None,
                suffixes: Vec::new(),
            },
            variables: HashMap::default(),
            matcher_repeat: None,
            template_depth: 0,
            driver_stack: Vec::new(),
            follow_scratch: Vec::new(),
        };
        if let RuleForm::Single(matcher) = form {
            let start = compiler.compile_matcher(matcher, span.end)?;
            compiler.compile_template(start, group, span.end)?;
        } else {
            let (separator, message) = if matches!(form, RuleForm::Legacy) {
                (";", "macro rules require semicolon separation")
            } else {
                (",", "macro arms require comma separation")
            };
            let mut rules = forest.group_contents(group);
            while rules.peek().is_some() {
                compiler.rule(&mut rules, span.end)?;
                if !rules.eat(source, Kind::Punctuation, separator) && rules.peek().is_some() {
                    return Err(error(rules.offset(span.end), message));
                }
            }
        }
        if compiler.definition.rules.is_empty() {
            return Err(error(
                span.start,
                "macro definition requires at least one rule",
            ));
        }
        compiler
            .definition
            .suffixes
            .sort_unstable_by_key(|&(start, _)| start);
        Ok((compiler.definition, compiler.legacy_or_patterns))
    }
}

struct Compiler<'a> {
    source: &'a Source,
    forest: &'a Forest,
    names: &'a mut Names,
    edition: crate::edition::Edition,
    legacy_or_patterns: Vec<Offset>,
    definition: Definition,
    variables: HashMap<NameId, VariableId>,
    matcher_repeat: Option<RepeatId>,
    template_depth: usize,
    driver_stack: Vec<Vec<RepeatId>>,
    follow_scratch: Vec<u16>,
}

struct Repetition {
    operator: Operator,
    separator: Option<LiteralToken>,
    suffix: Option<(Offset, Offset)>,
}

impl Compiler<'_> {
    fn group(siblings: &mut Siblings<'_>, end: Offset, message: &'static str) -> Result<TreeId> {
        let pos = siblings.offset(end);
        siblings
            .next()
            .filter(|(_, tree)| matches!(tree.kind, TreeKind::Group(_)))
            .map(|(id, _)| id)
            .ok_or(error(pos, message))
    }

    fn rule(&mut self, rules: &mut Siblings<'_>, end: Offset) -> Result<()> {
        let matcher = Self::group(rules, end, "expected delimited macro matcher")?;
        let start = self.compile_matcher(matcher, rules.offset(end))?;
        if !rules.eat(self.source, Kind::Punctuation, "=>") {
            return Err(error(rules.offset(end), "macro rule requires =>"));
        }
        let template = Self::group(rules, end, "expected delimited macro template")?;
        self.compile_template(start, template, rules.offset(end))
    }

    fn compile_matcher(&mut self, matcher: TreeId, end: Offset) -> Result<u32> {
        self.variables.clear();
        let start = macro_index(self.definition.matcher.len(), end)?;
        self.matcher(self.forest.group_contents(matcher), 0, end)?;
        self.definition.matcher.push(Inst::Accept);
        self.follow(start)?;
        Ok(start)
    }

    fn compile_template(&mut self, start: u32, template: TreeId, end: Offset) -> Result<()> {
        let from = macro_index(self.definition.template.len(), end)?;
        let repeats = self.definition.template_repeats.len();
        self.template(self.forest.group_contents(template), 0, end)?;
        self.definition.rules.push(Rule {
            start,
            template: from..macro_index(self.definition.template.len(), end)?,
            template_repeats: repeats != self.definition.template_repeats.len(),
        });
        Ok(())
    }

    fn repetition(
        &self,
        siblings: &mut Siblings<'_>,
        start: Offset,
        end: Offset,
    ) -> Result<Repetition> {
        fn op(spelling: &str) -> Option<Operator> {
            Some(match spelling {
                "*" => Operator::Star,
                "+" => Operator::Plus,
                "?" => Operator::Optional,
                _ => return None,
            })
        }
        let missing = |offset| error(offset, "expected macro repetition operator");
        let pos = siblings.offset(end);
        let lexed = siblings
            .next()
            .and_then(|(_, tree)| tree.lexed())
            .ok_or_else(|| missing(pos))?;
        let spelling = self.source.spelling(lexed.token.span);
        if let Some(operator) = op(spelling) {
            return Ok(Repetition {
                operator,
                separator: None,
                suffix: None,
            });
        }
        let pos = siblings.offset(end);
        let operator = siblings
            .next()
            .and_then(|(_, tree)| tree.lexed())
            .and_then(|lexed| op(self.source.spelling(lexed.token.span)))
            .ok_or_else(|| missing(pos))?;
        if operator == Operator::Optional {
            return Err(error(
                start,
                "optional macro repetition cannot have a separator",
            ));
        }
        Ok(Repetition {
            operator,
            separator: Some(LiteralToken {
                span: lexed.token.span,
                kind: lexed.token.kind,
            }),
            suffix: (lexed.suffix_start != lexed.token.span.end)
                .then_some((lexed.token.span.start, lexed.suffix_start)),
        })
    }

    fn nesting(siblings: &Siblings<'_>, depth: u8, end: Offset) -> Result<()> {
        if depth == 128 {
            return Err(error(
                siblings.offset(end),
                "macro definition nesting limit exceeded",
            ));
        }
        Ok(())
    }

    fn matcher(&mut self, mut siblings: Siblings<'_>, depth: u8, end: Offset) -> Result<bool> {
        Self::nesting(&siblings, depth, end)?;
        let mut nullable = true;
        while let Some((id, tree)) = siblings.next() {
            let span = tree.span;
            match tree.kind {
                TreeKind::Group(_) => {
                    self.definition.matcher.push(Inst::Token(open_token(span)));
                    self.matcher(siblings.children(id), depth + 1, siblings.offset(end))?;
                    self.definition.matcher.push(Inst::Token(close_token(span)));
                    nullable = false;
                }
                TreeKind::Leaf(kind)
                    if tree.is(self.source, Kind::Punctuation, "$")
                        && siblings.peek().is_some() =>
                {
                    let (id, next) = siblings
                        .next()
                        .ok_or_else(|| error(span.start, "missing macro matcher after $"))?;
                    match next.kind {
                        TreeKind::Group(crate::token_tree::Delimiter::Paren) => {
                            let repeat = self.repetition(&mut siblings, span.start, end)?;
                            let body = siblings.children(id);
                            if body.peek().is_none() {
                                return Err(error(span.start, "empty macro repetition"));
                            }
                            let skip = self.definition.matcher.len();
                            if repeat.operator != Operator::Plus {
                                self.definition.matcher.push(Inst::Skip(0));
                            }
                            let parent = self.matcher_repeat;
                            let repeat_depth = parent.map_or(0, |parent| {
                                self.definition.repeats[parent as usize].depth + 1
                            });
                            let id = macro_index(self.definition.repeats.len(), span.start)?;
                            self.definition.repeats.push(Repeat {
                                parent,
                                depth: repeat_depth,
                            });
                            self.matcher_repeat = Some(id);
                            let start = macro_index(self.definition.matcher.len(), span.start)?;
                            self.definition.matcher.push(Inst::Enter(id));
                            if self.matcher(body, depth + 1, siblings.offset(end))? {
                                return Err(error(
                                    span.start,
                                    "macro repetition can match empty input",
                                ));
                            }
                            self.matcher_repeat = parent;
                            self.definition.matcher.push(Inst::Leave);
                            if repeat.operator != Operator::Optional {
                                let inst = match repeat.separator {
                                    Some(token) if is_name(token.kind) => Inst::RepeatName {
                                        start,
                                        kind: token.kind,
                                        name: self.names.intern(self.source.spelling(token.span)),
                                    },
                                    separator => Inst::Repeat { start, separator },
                                };
                                self.definition.matcher.push(inst);
                            }
                            if repeat.operator != Operator::Plus {
                                self.definition.matcher[skip] = Inst::Skip(macro_index(
                                    self.definition.matcher.len(),
                                    span.start,
                                )?);
                            }
                            nullable &= repeat.operator != Operator::Plus;
                        }
                        TreeKind::Leaf(Kind::Identifier | Kind::RawIdentifier) => {
                            use crate::edition::Edition;

                            let spelling = self.source.spelling(next.span);
                            if spelling == "crate" {
                                self.definition.matcher.push(Inst::Crate);
                                nullable = false;
                                continue;
                            }
                            if !siblings.eat(self.source, Kind::Punctuation, ":") {
                                return Err(error(
                                    next.span.start,
                                    "matcher metavariable requires a fragment specifier",
                                ));
                            }
                            let pos = siblings.offset(end);
                            let kind = siblings
                                .next()
                                .and_then(|(_, tree)| {
                                    FragmentKind::parse(self.source.spelling(tree.span))
                                })
                                .ok_or(error(pos, "unknown macro fragment specifier"))?;

                            let inferred_pat_param =
                                kind == FragmentKind::Pat && self.edition < Edition::E2021;
                            let kind = match kind {
                                FragmentKind::Pat if inferred_pat_param => FragmentKind::PatParam,
                                FragmentKind::Expr if self.edition < Edition::E2024 => {
                                    FragmentKind::Expr2021
                                }
                                _ => kind,
                            };
                            let name = self.names.intern(spelling);
                            let variable =
                                macro_index(self.definition.variables.len(), span.start)?;
                            if self.variables.insert(name, variable).is_some() {
                                return Err(error(
                                    next.span.start,
                                    "duplicate macro matcher variable",
                                ));
                            }
                            self.definition.variables.push(Variable {
                                kind,
                                repeat: self.matcher_repeat,
                                used: false,
                                inferred_pat_param,
                                span,
                            });
                            self.definition.matcher.push(Inst::Capture(variable));
                            nullable &= kind == FragmentKind::Vis;
                        }
                        _ => {
                            return Err(error(
                                next.span.start,
                                "expected macro matcher variable or repetition",
                            ));
                        }
                    }
                    debug_assert_eq!(kind, Kind::Punctuation);
                }
                TreeKind::Leaf(kind) => {
                    let spelling = self.source.spelling(span);
                    if is_name(kind) {
                        self.definition
                            .matcher
                            .push(Inst::Name(kind, self.names.intern(spelling)));
                    } else {
                        self.definition
                            .matcher
                            .push(Inst::Token(LiteralToken { span, kind }));
                    }
                    nullable = false;
                }
            }
        }
        Ok(nullable)
    }

    fn follow(&mut self, start: u32) -> Result<()> {
        use Inst as I;
        let code = &self.definition.matcher[start as usize..];
        let mut allowed = std::mem::take(&mut self.follow_scratch);
        allowed.resize(code.len() + 1, ALL);
        allowed[code.len()] = ALL;
        let lint_start = self.legacy_or_patterns.len();
        let mut forbidden = None;
        for (i, inst) in code.iter().enumerate().rev() {
            let next = allowed[i + 1];
            allowed[i] = match *inst {
                I::Token(token) => self.token_follow(token),
                I::Name(kind, name) => self.name_follow(kind, name),
                I::Crate => bit(FragmentKind::Vis) | NO_OR,
                I::Capture(id) => {
                    let var = &self.definition.variables[id as usize];
                    if next & bit(var.kind) == 0 && restricted(var.kind) {
                        forbidden = Some(var.span.start);
                    }
                    if var.inferred_pat_param && next & NO_OR == 0 {
                        self.legacy_or_patterns.push(var.span.start);
                    }
                    let first = match var.kind {
                        FragmentKind::Block => bit(FragmentKind::Ty) | bit(FragmentKind::Path),
                        FragmentKind::Ident | FragmentKind::Ty | FragmentKind::Path => {
                            bit(FragmentKind::Vis)
                        }
                        _ => 0,
                    } | NO_OR;
                    if var.kind == FragmentKind::Vis {
                        first & next
                    } else {
                        first
                    }
                }
                I::Skip(target) => next & allowed[(target - start) as usize],
                I::Repeat {
                    separator: Some(token),
                    ..
                } => next & self.token_follow(token),
                I::RepeatName { kind, name, .. } => next & self.name_follow(kind, name),
                I::Enter(_)
                | I::Leave
                | I::Accept
                | I::Repeat {
                    separator: None, ..
                } => next,
            };
        }
        self.legacy_or_patterns[lint_start..].reverse();
        self.follow_scratch = allowed;
        if let Some(offset) = forbidden {
            return Err(error(
                offset,
                "token is forbidden after this macro fragment",
            ));
        }
        Ok(())
    }

    fn token_follow(&self, token: LiteralToken) -> u16 {
        follow_token(token.kind, self.source.spelling(token.span), self.edition)
    }

    fn name_follow(&self, kind: Kind, name: NameId) -> u16 {
        if kind == Kind::Identifier {
            follow_token(kind, self.names.get(name), self.edition)
        } else {
            bit(FragmentKind::Vis) | NO_OR
        }
    }

    fn template(&mut self, mut siblings: Siblings<'_>, depth: u8, end: Offset) -> Result<()> {
        Self::nesting(&siblings, depth, end)?;
        while let Some((id, tree)) = siblings.next() {
            let span = tree.span;
            match tree.kind {
                TreeKind::Group(_) => {
                    self.definition
                        .template
                        .push(Template::Token(open_token(span)));
                    self.template(siblings.children(id), depth + 1, siblings.offset(end))?;
                    self.definition
                        .template
                        .push(Template::Token(close_token(span)));
                }
                TreeKind::Leaf(_)
                    if tree.is(self.source, Kind::Punctuation, "$")
                        && siblings.peek().is_some() =>
                {
                    let (id, next) = siblings
                        .peek()
                        .ok_or_else(|| error(span.start, "missing macro template after $"))?;
                    match next.kind {
                        TreeKind::Group(crate::token_tree::Delimiter::Brace) => {
                            siblings.next();
                            self.metavar_expression(
                                siblings.children(id),
                                Span {
                                    start: span.start,
                                    end: next.span.end,
                                },
                            )?;
                        }
                        TreeKind::Group(crate::token_tree::Delimiter::Paren) => {
                            siblings.next();
                            let repeat = self.repetition(&mut siblings, span.start, end)?;
                            self.definition.suffixes.extend(repeat.suffix);
                            let placeholder = self.definition.template.len();
                            self.definition.template.push(Template::Repeat(u32::MAX));
                            let child_depth = self.template_depth;
                            if child_depth == self.driver_stack.len() {
                                self.driver_stack.push(Vec::new());
                            }
                            self.template_depth += 1;
                            self.template(siblings.children(id), depth + 1, siblings.offset(end))?;
                            self.template_depth = child_depth;
                            let end = macro_index(self.definition.template.len(), span.start)?;
                            let driver_start = self.definition.drivers.len();
                            let drivers = &mut self.driver_stack[child_depth];
                            drivers.sort_unstable();
                            drivers.dedup();
                            self.definition.drivers.extend(drivers.iter().copied());
                            drivers.clear();
                            let driver_end = self.definition.drivers.len();
                            let id =
                                macro_index(self.definition.template_repeats.len(), span.start)?;
                            self.definition.template_repeats.push(TemplateRepeat {
                                end,
                                operator: repeat.operator,
                                separator: repeat.separator,
                                drivers: macro_index(driver_start, span.start)?
                                    ..macro_index(driver_end, span.start)?,
                            });
                            self.definition.template[placeholder] = Template::Repeat(id);
                        }
                        TreeKind::Leaf(Kind::Identifier | Kind::RawIdentifier) => {
                            let spelling = self.source.spelling(next.span);
                            if spelling == "crate" {
                                siblings.next();
                                self.definition.template.push(Template::Crate(Span {
                                    start: span.start,
                                    end: next.span.end,
                                }));
                            } else if let Some(&variable) =
                                self.variables.get(&self.names.intern(spelling))
                            {
                                siblings.next();
                                self.definition.variables[variable as usize].used = true;
                                self.add_drivers(variable);
                                let marker = macro_index(
                                    self.definition.substitution_spans.len(),
                                    span.start,
                                )?;
                                self.definition.substitution_spans.push(Span {
                                    start: span.start,
                                    end: next.span.end,
                                });
                                self.definition
                                    .template
                                    .push(Template::Use(variable, marker));
                            } else {
                                self.definition
                                    .template
                                    .push(Template::Token(LiteralToken::punctuation(span)));
                            }
                        }
                        _ => self
                            .definition
                            .template
                            .push(Template::Token(LiteralToken::punctuation(span))),
                    }
                }
                TreeKind::Leaf(kind) => {
                    let op = if let Some((style, body)) = tree.doc() {
                        let id = macro_index(self.definition.docs.len(), span.start)?;
                        self.definition.docs.push(TemplateDoc {
                            style,
                            origin: span,
                            body,
                        });
                        Template::Doc(id)
                    } else {
                        let suffix = tree
                            .lexed()
                            .ok_or_else(|| error(span.start, "expected a macro template token"))?
                            .suffix_start;
                        if suffix != span.end || kind == Kind::OpaqueFragment {
                            self.definition.suffixes.push((span.start, suffix));
                        }
                        Template::Token(LiteralToken { span, kind })
                    };
                    self.definition.template.push(op);
                }
            }
        }
        Ok(())
    }

    fn add_drivers(&mut self, variable: VariableId) {
        if self.template_depth == 0 {
            return;
        }
        let mut repeat = self.definition.variables[variable as usize].repeat;
        while let Some(id) = repeat {
            let meta = &self.definition.repeats[id as usize];
            let depth = meta.depth as usize;
            if depth < self.template_depth {
                let drivers = &mut self.driver_stack[depth];
                if drivers.last() != Some(&id) {
                    drivers.push(id);
                }
            }
            repeat = meta.parent;
        }
    }
}

fn open_token(span: Span) -> LiteralToken {
    LiteralToken::punctuation(Span {
        start: span.start,
        end: span.start + 1,
    })
}

fn close_token(span: Span) -> LiteralToken {
    LiteralToken::punctuation(Span {
        start: span.end - 1,
        end: span.end,
    })
}

fn is_name(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Identifier | Kind::RawIdentifier | Kind::Lifetime | Kind::RawLifetime
    )
}

const ALL: u16 = u16::MAX;
// The unused fragment-mask bit tracks whether all possible successors avoid `|`.
const NO_OR: u16 = 1 << 15;
const fn bit(kind: FragmentKind) -> u16 {
    1 << kind as u8
}

fn restricted(kind: FragmentKind) -> bool {
    use FragmentKind as F;
    matches!(
        kind,
        F::Expr | F::Expr2021 | F::Stmt | F::Pat | F::PatParam | F::Path | F::Ty | F::Vis
    )
}

fn follow_token(kind: Kind, spelling: &str, edition: crate::edition::Edition) -> u16 {
    use FragmentKind as F;
    if matches!(spelling, ")" | "]" | "}") {
        return ALL;
    }
    let mut mask = if spelling == "|" { 0 } else { NO_OR };
    if matches!(spelling, "=>" | "," | ";") {
        mask |= bit(F::Expr) | bit(F::Expr2021) | bit(F::Stmt);
    }
    if matches!(spelling, "=>" | "," | "=" | "if" | "in") {
        mask |= bit(F::Pat) | bit(F::PatParam);
    }
    if spelling == "|" {
        mask |= bit(F::PatParam);
    }
    if matches!(
        spelling,
        "=>" | "," | "=" | "|" | ";" | ":" | ">" | ">>" | "[" | "{" | "as" | "where"
    ) {
        mask |= bit(F::Path) | bit(F::Ty);
    }
    if spelling != "priv" && F::Vis.can_begin(kind, spelling, edition) {
        mask |= bit(F::Vis);
    }
    mask
}
