//! An attributed item's tokens, as rustc gives them to an attribute or derive
//! macro (`rustc_expand/src/expand.rs`, `cfg_eval.rs`).
//!
//! - The item keeps its other outer attributes. A `cfg_attr` the item
//!   satisfies becomes the attributes it selects, framed by its own `#[`
//!   and `]`; one it does not satisfy disappears. A consumed derive list and
//!   the invoking attribute are gone.
//! - A derive also sees its item configured: a field or variant whose `cfg`
//!   fails disappears with its separating comma, and nested `cfg_attr`s are
//!   expanded. An attribute macro sees nested attributes as written.
//!
//! Source text is lexed again; an installed expansion's own tokens are kept
//! when procedural crates are configured, so substituted fragments and doc
//! comments come back exactly as the expansion produced them.
use super::super::{Error, FileId, NodeId, Package};
use crate::{
    expand::configured::Effect,
    lex::{
        Lexer,
        token::{Kind, Punctuation, Token},
    },
    resolve::unit::Unit,
    support::hash::HashMap,
    syntax::{ast::Kind as Node, attribute::Input, token_tree::Span},
};

/// The most token bytes the installed expansions of one compilation keep.
const MAX_RECORDED: usize = 1 << 30;

/// The tokens of every expansion installed while procedural crates are
/// configured, by file and generated position.
#[derive(Default)]
pub(in crate::resolve::expansion) struct Recorded {
    files: HashMap<FileId, Vec<Installed>>,
    bytes: usize,
}
struct Installed {
    span: Span,
    tokens: Box<[Token]>,
}
impl Recorded {
    /// Keep an expansion's tokens; its text begins at `base` in `file`.
    pub(in crate::resolve::expansion) fn record(
        &mut self,
        file: FileId,
        base: u32,
        tokens: &[Token],
    ) -> Result<(), &'static str> {
        self.bytes = self
            .bytes
            .saturating_add(tokens.len().saturating_mul(size_of::<Token>()))
            .saturating_add(size_of::<Installed>());
        if self.bytes > MAX_RECORDED {
            return Err("procedural item tokens exceed their memory budget");
        }
        let shift = |offset: u32| offset.checked_add(base).ok_or("expansion token overflows");
        let tokens = tokens
            .iter()
            .map(|token| {
                Ok(Token {
                    kind: token.kind,
                    start: shift(token.start)?,
                    end: shift(token.end)?,
                })
            })
            .collect::<Result<Box<[_]>, &'static str>>()?;
        let span = Span {
            start: base,
            end: tokens.last().map_or(base, |token| token.end),
        };
        let list = self.files.entry(file).or_default();
        let at = list.partition_point(|installed| installed.span.start <= span.start);
        list.insert(at, Installed { span, tokens });
        Ok(())
    }
    /// The recorded tokens inside `span`, when an installed expansion holds it.
    fn covering(&self, file: FileId, span: Span) -> Option<&[Token]> {
        let expansions = self.files.get(&file)?;
        let index = expansions
            .partition_point(|installed| installed.span.start <= span.start)
            .checked_sub(1)?;
        let installed = expansions
            .get(index)
            .filter(|installed| span.end <= installed.span.end)?;
        let tokens = &installed.tokens;
        let first = tokens.partition_point(|token| token.start < span.start);
        let last = tokens.partition_point(|token| token.start < span.end);
        tokens.get(first..last)
    }
}

/// Which macro receives the item.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Form {
    Attribute,
    Derive,
}

/// One item reconstruction.
pub(super) struct Request<'a> {
    pub(super) package: &'a Package,
    pub(super) recorded: &'a Recorded,
    pub(super) file: FileId,
    /// The outermost attributed node.
    pub(super) owner: NodeId,
    /// The configured effect that invokes the macro.
    pub(super) skip: usize,
    pub(super) form: Form,
}

struct Reader<'a> {
    unit: &'a Unit,
    recorded: &'a Recorded,
    file: FileId,
    steps: usize,
}
impl Reader<'_> {
    fn error(&self, offset: u32, message: &'static str) -> Error {
        Error::at(self.file, offset, message)
    }
    fn charge(&mut self, steps: usize, offset: u32) -> Result<(), Error> {
        self.steps = self.steps.saturating_add(steps);
        if self.steps > MAX_RECORDED {
            return Err(self.error(offset, "procedural item reconstruction work exceeded"));
        }
        Ok(())
    }
    /// The significant tokens of `span`.
    fn tokens(&mut self, span: Span) -> Result<Vec<Token>, Error> {
        if let Some(tokens) = self.recorded.covering(self.file, span) {
            self.charge(tokens.len(), span.start)?;
            return Ok(tokens.to_vec());
        }
        let text = self
            .unit
            .source
            .text()
            .get(span.start as usize..span.end as usize)
            .ok_or_else(|| self.error(span.start, "procedural item is outside its source"))?;
        let mut lexer = Lexer::source(text, false)
            .map_err(|failure| self.error(span.start + failure.offset, failure.message))?;
        let mut tokens = Vec::new();
        while let Some(token) = lexer
            .next_token()
            .map_err(|failure| self.error(span.start + failure.offset, failure.message))?
        {
            if matches!(
                token.kind,
                Kind::Whitespace | Kind::LineComment | Kind::BlockComment
            ) {
                continue;
            }
            tokens.push(Token {
                kind: token.kind,
                start: span.start + token.start,
                end: span.start + token.end,
            });
        }
        self.charge(tokens.len(), span.start)?;
        Ok(tokens)
    }
    /// One kept attribute. A `cfg_attr`'s selected attribute is framed by
    /// the `cfg_attr`'s own `#[` and `]`.
    fn attribute(&mut self, effect: usize, out: &mut Vec<Token>) -> Result<(), Error> {
        let configured = &self.unit.configured.effects[effect];
        let attribute = configured.attribute.attribute;
        if configured.attribute.parent.is_none() {
            out.extend(self.tokens(attribute.span)?);
            return Ok(());
        }
        let frame = self.tokens(attribute.span)?;
        let open = frame
            .iter()
            .position(|token| token.kind == Kind::Punctuation(Punctuation::OpenBracket))
            .ok_or_else(|| self.error(attribute.span.start, "cfg_attr has no bracket"))?;
        let close = *frame
            .last()
            .ok_or_else(|| self.error(attribute.span.start, "cfg_attr has no tokens"))?;
        let forest = &self.unit.configured.ast.attributes[configured.capture as usize].forest;
        let span_of = |index: u32| forest.tree(index).map(|tree| tree.span);
        let start = span_of(attribute.path.start);
        let end = match attribute.input {
            Input::Empty => attribute.path.end.checked_sub(1).and_then(span_of),
            Input::Delimited(group) => span_of(group),
            Input::Equals(range) => range.end.checked_sub(1).and_then(span_of),
            Input::Doc(span) => Some(span),
        };
        let (Some(start), Some(end)) = (start, end) else {
            return Err(self.error(attribute.span.start, "cfg_attr selection lost its trees"));
        };
        out.extend_from_slice(&frame[..=open]);
        out.extend(self.tokens(Span {
            start: start.start,
            end: end.end,
        })?);
        out.push(close);
        Ok(())
    }
    /// The kept attributes of one owner, configured.
    fn attributes(
        &mut self,
        attributes: std::ops::Range<usize>,
        skip: usize,
        out: &mut Vec<Token>,
    ) -> Result<(), Error> {
        for effect in attributes {
            self.charge(1, 0)?;
            let kind = self.unit.configured.effects[effect].attribute.effect;
            if effect == skip || matches!(kind, Effect::CfgAttr(_) | Effect::ExpandedDerive) {
                continue;
            }
            self.attribute(effect, out)?;
        }
        Ok(())
    }
}

/// The tokens an attribute or derive macro receives for its item.
pub(super) fn item(request: &Request<'_>) -> Result<Vec<Token>, Error> {
    let unit = request.package.unit(request.file);
    let mut reader = Reader {
        unit,
        recorded: request.recorded,
        file: request.file,
        steps: 0,
    };
    let ast = &unit.configured.ast;
    let mut tokens = Vec::new();
    let mut node = request.owner;
    let mut chain = Vec::new();
    while let Node::Attributed { value, .. } = ast.node(node).kind {
        reader.charge(1, ast.node(node).span.start)?;
        chain.push(node);
        let owner = owner(unit, node).ok_or_else(|| {
            reader.error(ast.node(node).span.start, "attributed item has no owner")
        })?;
        reader.attributes(owner.attributes.clone(), request.skip, &mut tokens)?;
        node = value;
    }
    let span = ast.node(node).span;
    let body = reader.tokens(span)?;
    if request.form == Form::Attribute {
        tokens.extend(body);
        return Ok(tokens);
    }
    let edits = nested_edits(&mut reader, span, &chain)?;
    apply(&mut reader, body, &edits, &mut tokens)?;
    Ok(tokens)
}

/// The tokens inside an attribute macro's delimiters.
pub(super) fn arguments(
    package: &Package,
    recorded: &Recorded,
    file: FileId,
    effect: usize,
) -> Result<Vec<Token>, Error> {
    let unit = package.unit(file);
    let attribute = unit.configured.effects[effect].attribute.attribute;
    let mut reader = Reader {
        unit,
        recorded,
        file,
        steps: 0,
    };
    match attribute.input {
        Input::Empty => Ok(Vec::new()),
        Input::Delimited(group) => {
            let forest = &unit.configured.ast.attributes
                [unit.configured.effects[effect].capture as usize]
                .forest;
            let span = forest
                .tree(group)
                .ok_or_else(|| reader.error(attribute.span.start, "attribute lost its input"))?
                .span;
            let mut tokens = reader.tokens(span)?;
            if tokens.len() < 2 {
                return Err(reader.error(span.start, "attribute input lost its delimiters"));
            }
            tokens.pop();
            tokens.remove(0);
            Ok(tokens)
        }
        Input::Equals(_) | Input::Doc(_) => Err(reader.error(
            attribute.span.start,
            "key-value macro attributes are not supported",
        )),
    }
}

fn owner(unit: &Unit, node: NodeId) -> Option<&crate::expand::crate_syntax::Owner> {
    let index = unit
        .owner_indices
        .get(node.get() as usize)
        .copied()
        .flatten()?;
    unit.configured.owners.get(index.get() as usize - 1)
}

/// A derive's configuration of its item: what replaces each nested span.
struct Edit {
    span: Span,
    /// A disabled owner also takes its separating comma.
    removed: bool,
    replacement: Vec<Token>,
}

fn nested_edits(reader: &mut Reader<'_>, item: Span, chain: &[NodeId]) -> Result<Vec<Edit>, Error> {
    let unit = reader.unit;
    let ast = &unit.configured.ast;
    let mut edits = Vec::new();
    reader.charge(unit.configured.owners.len(), item.start)?;
    for owner in &unit.configured.owners {
        let span = ast.node(owner.node).span;
        if chain.contains(&owner.node) || span.start < item.start || span.end > item.end {
            continue;
        }
        if !owner.enabled {
            edits.push(Edit {
                span,
                removed: true,
                replacement: Vec::new(),
            });
            continue;
        }
        for effect in owner.attributes.clone() {
            let configured = &unit.configured.effects[effect].attribute;
            if configured.parent.is_some() || !matches!(configured.effect, Effect::CfgAttr(_)) {
                continue;
            }
            let mut replacement = Vec::new();
            for child in owner.attributes.clone() {
                let nested = &unit.configured.effects[child].attribute;
                if nested.parent.is_some()
                    && nested.attribute.span == configured.attribute.span
                    && !matches!(nested.effect, Effect::CfgAttr(_))
                {
                    reader.attribute(child, &mut replacement)?;
                }
            }
            edits.push(Edit {
                span: configured.attribute.span,
                removed: false,
                replacement,
            });
        }
    }
    edits.sort_unstable_by_key(|edit| (edit.span.start, std::cmp::Reverse(edit.span.end)));
    // An edit inside a removed owner is removed with it.
    let mut kept: Vec<Edit> = Vec::with_capacity(edits.len());
    for edit in edits {
        if kept
            .last()
            .is_some_and(|last| last.removed && edit.span.end <= last.span.end)
        {
            continue;
        }
        kept.push(edit);
    }
    Ok(kept)
}

fn apply(
    reader: &mut Reader<'_>,
    body: Vec<Token>,
    edits: &[Edit],
    out: &mut Vec<Token>,
) -> Result<(), Error> {
    let mut edits = edits.iter().peekable();
    let mut tokens = body.into_iter().peekable();
    while let Some(token) = tokens.next() {
        reader.charge(1, token.start)?;
        let Some(edit) = edits.next_if(|edit| edit.span.start <= token.start) else {
            out.push(token);
            continue;
        };
        out.extend_from_slice(&edit.replacement);
        while tokens.next_if(|next| next.end <= edit.span.end).is_some() {}
        if edit.removed {
            tokens.next_if(|next| next.kind == Kind::Punctuation(Punctuation::Comma));
        }
    }
    Ok(())
}
