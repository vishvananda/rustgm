use std::ops::Range;

use crate::cfg::{ExpansionFacts, Options};
use crate::identifier;
use crate::lexer::Kind;
use crate::source::{Diagnostic, Offset, Source, Span};
use crate::token_tree::{Delimiter, Siblings, Style, Tree, TreeId, TreeKind};

const MAX_EXPANSION_DEPTH: usize = 128;

type AttributeId = u32;

#[derive(Clone, Copy)]
pub(crate) enum Effect {
    Keep,
    Cfg(bool),
    CfgAttr(bool),
}

impl Effect {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Keep => "keep",
            Self::Cfg(true) => "cfg=true",
            Self::Cfg(false) => "cfg=false",
            Self::CfgAttr(true) => "cfg_attr=true",
            Self::CfgAttr(false) => "cfg_attr=false",
        }
    }
}

#[derive(Clone)]
pub(crate) enum Input {
    Word,
    Group(TreeId),
    Value(Range<TreeId>),
}

pub(crate) enum Syntax {
    Doc(Span),
    Meta { path: Range<TreeId>, input: Input },
}

pub(crate) struct Attribute {
    pub(crate) span: Span,
    pub(crate) parent: Option<AttributeId>,
    pub(crate) style: Style,
    pub(crate) unsafe_wrapped: bool,
    pub(crate) effect: Effect,
    pub(crate) syntax: Syntax,
    pub(crate) tokens: Range<TreeId>,
}

pub(crate) struct Attributes<'source> {
    source: &'source Source,
    options: &'source Options,
    expansion: Option<ExpansionFacts<'source>>,
    pub(crate) records: Vec<Attribute>,
    stop_at_disabled: bool,
}

#[derive(Clone, Copy)]
struct Origin {
    span: Span,
    style: Style,
    parent: Option<AttributeId>,
    // Diagnostics for exhausted attribute input point at the next sibling.
    end: Offset,
}

struct Meta {
    path: Range<TreeId>,
    input: Input,
    unsafe_wrapped: bool,
    builtin: Builtin,
    tokens: Range<TreeId>,
}

#[derive(Clone, Copy)]
enum Builtin {
    Other,
    Cfg,
    CfgAttr,
    CrateIdentity,
}

impl<'source> Attributes<'source> {
    pub(crate) fn new(source: &'source Source, options: &'source Options) -> Self {
        Self {
            source,
            options,
            expansion: None,
            records: Vec::new(),
            stop_at_disabled: false,
        }
    }

    // Syntax supplies the sibling position and owns the attributes' attachment.
    // Append a contiguous set of records and return its combined cfg fact.
    pub(crate) fn read_at(&mut self, siblings: &mut Siblings<'_>) -> Result<bool, Diagnostic> {
        let mut enabled = true;
        while let Some((_, tree)) = siblings.peek() {
            if let Some((style, body)) = tree.doc() {
                siblings.next();
                self.records.push(Attribute {
                    span: tree.span,
                    parent: None,
                    style,
                    unsafe_wrapped: false,
                    effect: Effect::Keep,
                    syntax: Syntax::Doc(body),
                    tokens: 0..0,
                });
            } else if siblings.eat(self.source, Kind::Punctuation, "#") {
                let style = if siblings.eat(self.source, Kind::Punctuation, "!") {
                    Style::Inner
                } else {
                    Style::Outer
                };
                let end = siblings.offset(self.source.len());
                let (id, group) = siblings
                    .next()
                    .filter(|(_, tree)| matches!(tree.kind, TreeKind::Group(Delimiter::Bracket)))
                    .ok_or(Diagnostic {
                        offset: end,
                        message: "expected attribute bracket",
                    })?;
                let span = Span {
                    start: tree.span.start,
                    end: group.span.end,
                };
                enabled &= self.read_bracket(
                    siblings.children(id),
                    span,
                    style,
                    siblings.offset(self.source.len()),
                )?;
            } else {
                break;
            }
        }
        Ok(enabled)
    }

    pub(crate) fn for_configuration(
        source: &'source Source,
        options: &'source Options,
        expansion: Option<ExpansionFacts<'source>>,
    ) -> Self {
        Self {
            stop_at_disabled: true,
            expansion,
            ..Self::new(source, options)
        }
    }

    pub(crate) fn read_bracket(
        &mut self,
        mut contents: Siblings<'_>,
        span: Span,
        style: Style,
        end: Offset,
    ) -> Result<bool, Diagnostic> {
        let origin = Origin {
            span,
            style,
            parent: None,
            end,
        };
        let meta = read_meta(self.source, &mut contents, origin, false)?;
        self.expand(meta, origin, &contents, 0)
    }

    fn expand(
        &mut self,
        meta: Meta,
        origin: Origin,
        siblings: &Siblings<'_>,
        depth: usize,
    ) -> Result<bool, Diagnostic> {
        let error = |message| Diagnostic {
            offset: origin.span.start,
            message,
        };
        let id =
            AttributeId::try_from(self.records.len()).map_err(|_| error("too many attributes"))?;
        let mut expansion = None;
        let effect = match meta.builtin {
            Builtin::Cfg | Builtin::CfgAttr => {
                let Input::Group(group) = meta.input else {
                    return Err(error("cfg and cfg_attr require parentheses"));
                };
                if !matches!(siblings.tree(group).kind, TreeKind::Group(Delimiter::Paren)) {
                    return Err(error("cfg and cfg_attr require parentheses"));
                }
                let mut args = siblings.children(group);
                if matches!(meta.builtin, Builtin::CfgAttr) && depth == MAX_EXPANSION_DEPTH {
                    return Err(error("cfg_attr nesting limit exceeded"));
                }
                let (value, comma) = self.options.expanded_argument(
                    self.source,
                    &mut args,
                    origin.end,
                    self.expansion,
                )?;
                if matches!(meta.builtin, Builtin::CfgAttr) {
                    if !comma {
                        return Err(error("cfg_attr requires a comma after its predicate"));
                    }
                    expansion = Some((args, value));
                    Effect::CfgAttr(value)
                } else {
                    if args.peek().is_some() {
                        return Err(error("cfg requires exactly one predicate"));
                    }
                    Effect::Cfg(value)
                }
            }
            Builtin::CrateIdentity if origin.parent.is_some() => {
                return Err(error("crate_name and crate_type are forbidden in cfg_attr"));
            }
            _ => Effect::Keep,
        };

        self.records.push(Attribute {
            span: origin.span,
            parent: origin.parent,
            style: origin.style,
            unsafe_wrapped: meta.unsafe_wrapped,
            effect,
            syntax: Syntax::Meta {
                path: meta.path,
                input: meta.input,
            },
            tokens: meta.tokens,
        });

        let mut enabled = !matches!(effect, Effect::Cfg(false));
        if let Some((mut args, selected)) = expansion {
            let origin = Origin {
                parent: Some(id),
                ..origin
            };
            while args.peek().is_some() {
                let child = read_meta(self.source, &mut args, origin, true)?;
                if selected {
                    enabled &= self.expand(child, origin, &args, depth + 1)?;
                    if self.stop_at_disabled && !enabled {
                        break;
                    }
                }
                args.eat(self.source, Kind::Punctuation, ",");
            }
        }
        Ok(enabled)
    }
}

fn read_meta(
    source: &Source,
    siblings: &mut Siblings<'_>,
    origin: Origin,
    in_list: bool,
) -> Result<Meta, Diagnostic> {
    let start = siblings.next_id();
    if !siblings.eat(source, Kind::Identifier, "unsafe") {
        return read_safe_meta(source, siblings, origin.end, in_list);
    }
    let error = |message| Diagnostic {
        offset: origin.span.start,
        message,
    };
    let (group, _) = siblings
        .next()
        .filter(|(_, tree)| matches!(tree.kind, TreeKind::Group(Delimiter::Paren)))
        .filter(|_| at_end(source, siblings, in_list))
        .ok_or(error(
            "unsafe attribute requires one parenthesized attribute",
        ))?;
    let mut enclosed = siblings.children(group);
    if enclosed.eat(source, Kind::Identifier, "unsafe") {
        return Err(error("nested unsafe attribute wrapper"));
    }
    let mut meta = read_safe_meta(source, &mut enclosed, origin.end, false)?;
    meta.unsafe_wrapped = true;
    meta.tokens = start..siblings.next_id();
    Ok(meta)
}

pub(crate) fn meta_syntax(
    source: &Source,
    mut tokens: Siblings<'_>,
    span: Span,
    style: Style,
) -> Result<(Range<TreeId>, Input), Diagnostic> {
    let meta = read_meta(
        source,
        &mut tokens,
        Origin {
            span,
            style,
            parent: None,
            end: span.end,
        },
        false,
    )?;
    Ok((meta.path, meta.input))
}

fn read_safe_meta(
    source: &Source,
    siblings: &mut Siblings<'_>,
    end: Offset,
    in_list: bool,
) -> Result<Meta, Diagnostic> {
    let start = siblings.next_id();
    let absolute = siblings.eat(source, Kind::Punctuation, "::");
    let first_name = path_segment(source, siblings, end)?;
    while siblings.eat(source, Kind::Punctuation, "::") {
        path_segment(source, siblings, end)?;
    }
    let path = start..siblings.next_id();
    let builtin = if !absolute && path.end == path.start + 1 {
        match first_name {
            "cfg" => Builtin::Cfg,
            "cfg_attr" => Builtin::CfgAttr,
            "crate_name" | "crate_type" => Builtin::CrateIdentity,
            _ => Builtin::Other,
        }
    } else {
        Builtin::Other
    };

    let input = if at_end(source, siblings, in_list) {
        Input::Word
    } else {
        let (id, tree) = siblings.next().ok_or(Diagnostic {
            offset: end,
            message: "expected attribute input",
        })?;
        if tree.is(source, Kind::Punctuation, "=") {
            let start = siblings.next_id();
            if in_list {
                skip_list_value(source, siblings);
            } else {
                siblings.skip_rest();
            }
            let after = siblings.next_id();
            if start == after {
                return Err(Diagnostic {
                    offset: tree.span.start,
                    message: "expected attribute value",
                });
            }
            Input::Value(start..after)
        } else if matches!(tree.kind, TreeKind::Group(_)) && at_end(source, siblings, in_list) {
            Input::Group(id)
        } else {
            return Err(Diagnostic {
                offset: tree.span.start,
                message: "expected one attribute input",
            });
        }
    };
    Ok(Meta {
        path,
        input,
        builtin,
        unsafe_wrapped: false,
        tokens: start..siblings.next_id(),
    })
}

#[derive(PartialEq, Eq)]
enum ValuePosition {
    Operand,
    AfterOperand,
    PathSeparator,
    TypeName,
    ForBinder,
}

fn skip_list_value(source: &Source, siblings: &mut Siblings<'_>) {
    use ValuePosition::{AfterOperand, ForBinder, Operand, PathSeparator, TypeName};

    // Delimited trees are already opaque. The additional comma-bearing
    // regions in an expression are generic arguments and closure parameters.
    // Track their boundaries without interpreting the value as an expression.
    let mut position = Operand;
    let mut in_type = false;
    let mut closure_parameters = false;
    while let Some((_, tree)) = siblings.peek() {
        let punct = punctuation(source, tree);
        if closure_parameters {
            if punct == "|" {
                closure_parameters = false;
            }
            // A joint `||` closes this closure and opens its body's closure.
        } else {
            match punct {
                "," => break,
                "|" if position == Operand => {
                    closure_parameters = true;
                    in_type = false;
                }
                "<" | "<<" | "<-" if position != AfterOperand => {
                    siblings.next();
                    let operator_follows =
                        skip_angles(source, siblings, usize::from(punct == "<<") + 1);
                    if operator_follows {
                        in_type = false;
                    }
                    position = if operator_follows || position == ForBinder {
                        Operand
                    } else {
                        AfterOperand
                    };
                    continue;
                }
                "::" => position = PathSeparator,
                "->" => {
                    position = Operand;
                    in_type = true;
                }
                "#" if position == Operand => {
                    siblings.next();
                    if siblings.peek().is_some_and(|(_, tree)| {
                        matches!(tree.kind, TreeKind::Group(Delimiter::Bracket))
                    }) {
                        siblings.next();
                    }
                    continue;
                }
                "&" | "&&" | "*" if position == Operand && in_type => {}
                "!" if in_type => {
                    position = AfterOperand;
                    in_type = false;
                }
                "?" | "." => {
                    position = AfterOperand;
                    in_type = false;
                }
                "" => match tree.kind {
                    TreeKind::Leaf(Kind::Identifier) => match source.spelling(tree.span) {
                        "as" => {
                            position = Operand;
                            in_type = true;
                        }
                        "const" if in_type && position == Operand => {}
                        "for" => position = ForBinder,
                        "async" | "break" | "const" | "if" | "in" | "let" | "match" | "move"
                        | "return" | "while" | "yield" => {
                            position = Operand;
                            in_type = false;
                        }
                        _ if in_type => position = TypeName,
                        _ => position = AfterOperand,
                    },
                    TreeKind::Leaf(Kind::RawIdentifier) if in_type => position = TypeName,
                    TreeKind::Leaf(Kind::Lifetime | Kind::RawLifetime) if position == Operand => {}
                    TreeKind::Group(Delimiter::Brace) => {
                        position = AfterOperand;
                        in_type = false;
                    }
                    _ => position = AfterOperand,
                },
                _ => {
                    position = Operand;
                    in_type = false;
                }
            }
        }
        siblings.next();
    }
}

// Returns whether the last PA1 token has operator bytes after its closing angle.
fn skip_angles(source: &Source, siblings: &mut Siblings<'_>, mut depth: usize) -> bool {
    for (_, tree) in siblings {
        let punct = punctuation(source, tree);
        let closed = match punct {
            "<" | "<<" | "<-" => {
                depth += usize::from(punct == "<<") + 1;
                continue;
            }
            ">" | ">=" => 1,
            ">>" | ">>=" => 2,
            _ => continue,
        };
        if closed >= depth {
            // The PA1 lexer can join a closing angle with an operator.
            return punct.len() > depth;
        }
        depth -= closed;
    }
    false
}

fn punctuation<'source>(source: &'source Source, tree: &Tree) -> &'source str {
    if matches!(tree.kind, TreeKind::Leaf(Kind::Punctuation)) {
        source.spelling(tree.span)
    } else {
        ""
    }
}

fn at_end(source: &Source, siblings: &Siblings<'_>, in_list: bool) -> bool {
    match siblings.peek() {
        None => true,
        Some((_, tree)) => in_list && tree.is(source, Kind::Punctuation, ","),
    }
}

fn path_segment<'source>(
    source: &'source Source,
    siblings: &mut Siblings<'_>,
    end: Offset,
) -> Result<&'source str, Diagnostic> {
    let offset = siblings.offset(end);
    let error = || Diagnostic {
        offset,
        message: "expected attribute path segment",
    };
    let (_, tree) = siblings.next().ok_or_else(error)?;
    let spelling = source.spelling(tree.span);
    match tree.kind {
        // The macro transcriber emits a single token for `$crate`.
        // Preserve it when parsing a generated cfg_attr path. A dollar
        // sign in handwritten source is ordinary punctuation.
        TreeKind::Leaf(Kind::CrateRoot) => Ok(spelling),
        TreeKind::Leaf(Kind::Identifier) if matches!(spelling, "self" | "super" | "crate") => {
            Ok(spelling)
        }
        TreeKind::Leaf(kind) => identifier::name(kind, spelling).ok_or_else(error),
        TreeKind::Group(_) => Err(error()),
    }
}

/// The name a crate root declares with a leading `#![crate_name = "..."]`,
/// as rustc reads it before expansion to name the crate's outputs when no
/// `--crate-name` is given. Expansion checks the attribute itself.
pub(crate) fn declared_crate_name(source: &Source) -> Result<Option<String>, Diagnostic> {
    use crate::literal::{self, Literal, StringKind};
    let forest = crate::token_tree::Forest::collect(source)?;
    let mut roots = forest.roots();
    loop {
        if roots.peek().is_some_and(|(_, tree)| tree.doc().is_some()) {
            roots.next();
            continue;
        }
        if !(roots.eat(source, Kind::Punctuation, "#") && roots.eat(source, Kind::Punctuation, "!"))
        {
            return Ok(None);
        }
        let Some((group, tree)) = roots.next() else {
            return Ok(None);
        };
        if !matches!(tree.kind, TreeKind::Group(Delimiter::Bracket)) {
            return Ok(None);
        }
        let mut contents = forest.group_contents(group);
        if !(contents.eat(source, Kind::Identifier, "crate_name")
            && contents.eat(source, Kind::Punctuation, "="))
        {
            continue;
        }
        let value = contents
            .next()
            .and_then(|(_, tree)| tree.lexed())
            .map(|token| literal::decode(source, token))
            .transpose()?
            .flatten();
        if let Some(Literal::String(StringKind::Utf8, value)) = value {
            return Ok(String::from_utf8(value.into_owned()).ok());
        }
    }
}
