//! Source Copy/paired Clone produce ordinary impls with real field WF assertions.
mod active_members;
mod cloned_fields;
mod comparisons;
mod constrained_impls;
mod debug_format;
mod derivation_contexts;
mod image_storage;
mod initialized_fields;
mod parameter_admission;
mod parametric_paths;
mod payload_members;
use super::{choice::Charge, delegation::Delegated, derive_types};
use crate::{
    expand::{
        config::Config,
        crate_syntax,
        marks::{ExpansionId, SyntaxContextId},
        stream::{Location, Stream},
    },
    lex::{
        Lexer,
        token::{Kind as TokenKind, LexError, Token},
    },
    literal::storage::StoredValue,
    syntax::{
        ast::{Ast, Kind, MacroContext, NodeId, Syntax},
        expression::fragment::{self, FragmentKind},
        interpolation::{Nonterminal, ParsedSyntax, Splice},
        item::{GenericFlavor, GenericParameter, Item, ItemContext, ItemKind},
        token_tree::{Span, error},
    },
};
pub(crate) use derivation_contexts::{MEMBERS, MemberContext};

pub(crate) struct Site<'a> {
    pub file: crate::support::source::FileId,
    pub source: &'a str,
    pub ast: &'a Syntax<StoredValue>,
    pub literals: &'a crate::literal::storage::Storage,
    pub active: &'a [bool],
    pub item: Item,
    pub original: Span,
    /// The crate that defines the selected derive: 0 is this crate. Each
    /// `crate` path root of the output is that crate's root token, so the
    /// derived impl names its provider's items by crate identity, as `$crate`.
    pub crate_id: u32,
    pub members: [Option<MemberContext>; MEMBERS.len()],
    pub const_: bool,
    pub prior_copy: bool,
    pub packed_debug: bool,
    pub enum_default: Option<NodeId>,
}
impl Site<'_> {
    /// The derived item's configured generic parameter at `node`, or `None`
    /// for one that `cfg` removed. rustc derives from the configured item and
    /// clears every parameter's attributes in the impl it writes
    /// (`create_derived_impl`), so no attribute of a parameter reaches it.
    fn generic_parameter(
        &self,
        mut node: NodeId,
        charge: &Charge<'_>,
    ) -> Result<Option<GenericParameter>, LexError> {
        charge(1, 0)?;
        if self.active.get(node.get() as usize) != Some(&true) {
            return Ok(None);
        }
        while let Kind::Attributed { value, .. } = self.ast.node(node).kind {
            charge(1, 0)?;
            node = value;
        }
        let Kind::Generic(index) = self.ast.node(node).kind else {
            return Err(error(
                self.original.start,
                "derive lost an actual generic parameter",
            ));
        };
        self.ast
            .generics
            .get(index as usize)
            .copied()
            .map(Some)
            .ok_or_else(|| {
                error(
                    self.original.start,
                    "derive lost an actual generic parameter",
                )
            })
    }
}
struct Field {
    parsed: ParsedSyntax,
    original: Span,
    destination: Span,
}
struct Output<'a> {
    site: &'a Site<'a>,
    stream: Stream,
    fields: Vec<Field>,
    charge: &'a Charge<'a>,
    context: (SyntaxContextId, ExpansionId),
    edition: crate::support::edition::Edition,
    /// The field type paths each derived impl bounds after its written
    /// predicates.
    projections: &'a [parametric_paths::Projection],
}

pub(crate) fn build(
    site: &Site<'_>,
    config: &Config,
    charge: &Charge<'_>,
) -> Result<Delegated, LexError> {
    let inventory = active_members::collect(site, charge)?;
    let fields = &inventory.fields;
    let projections = parametric_paths::collect(site, fields, charge)?;
    let copy = site.members[0].is_some();
    let clone = site.members[1].is_some();
    let mut output = Output {
        site,
        stream: Stream::default(),
        fields: Vec::new(),
        charge,
        context: (SyntaxContextId::ROOT, ExpansionId(0)),
        edition: crate::support::edition::Edition::Rust2024,
        projections: &projections,
    };
    if output.select(0) {
        output.header("crate::marker::Copy", false)?;
        output.text("{}")?;
    }
    if clone {
        output.clone_members(fields, &inventory.variants, copy || site.prior_copy)?;
    }
    if output.select(2) {
        output.debug(fields, &inventory.variants)?;
    }
    output.comparison_members(fields, &inventory.variants)?;
    output.parameter_marker()?;
    output.finish(config, fields)
}

impl Output<'_> {
    fn finish(self, config: &Config, fields: &[NodeId]) -> Result<Delegated, LexError> {
        self.validate_origins(fields)?;
        self.prepare_parser()?;
        let splices: Vec<_> = self
            .fields
            .iter()
            .map(|field| Splice {
                fragment: Nonterminal::Syntax {
                    kind: match field.parsed.ast.node(field.parsed.ast.root).kind {
                        Kind::Name(..)
                        | Kind::Path { .. }
                        | Kind::Applied { .. }
                        | Kind::Qualified { .. } => FragmentKind::Path,
                        _ => FragmentKind::Type,
                    },
                    parsed: &field.parsed,
                },
                original_source: self.site.source,
                original: field.original,
                destination: field.destination,
            })
            .collect();
        let ast = fragment::parse_expansion(
            &self.stream.source,
            &self.stream.tokens,
            MacroContext::Items(ItemContext::Module),
            &splices,
        )?;
        (self.charge)(
            ast.nodes.len().saturating_add(ast.edges.len()),
            super::choice::syntax_payload(&ast).saturating_mul(4),
        )?;
        let configured = crate_syntax::configure(&self.stream.source, ast, config)?;
        // Configuration interprets demanded literals once in their generated image.
        // Debug labels own their bytes; copied constants retain inline typed values.
        let ast: Ast<'static> = configured.ast.map_literals(|value| match value {
            crate::literal::Value::String(bytes) => {
                (self.charge)(bytes.len().saturating_add(1), bytes.len().saturating_mul(4))?;
                Ok(crate::literal::Value::String(bytes.into_owned().into()))
            }
            crate::literal::Value::Boolean(value) => Ok(crate::literal::Value::Boolean(value)),
            crate::literal::Value::Integer(value) => {
                (self.charge)(1, 0)?;
                Ok(crate::literal::Value::Integer(value))
            }
            crate::literal::Value::Character(value) => {
                (self.charge)(1, 0)?;
                Ok(crate::literal::Value::Character(value))
            }
            crate::literal::Value::Byte(value) => {
                (self.charge)(1, 0)?;
                Ok(crate::literal::Value::Byte(value))
            }
            _ => Err(error(
                self.site.original.start,
                "source derive introduced an unsupported literal",
            )),
        })?;
        let syntax = crate_syntax::ConfiguredSyntax {
            ast,
            owners: configured.owners,
            active: configured.active,
            effects: configured.effects,
            cfg_uses: configured.cfg_uses,
        };
        Ok(Delegated {
            stream: self.stream,
            syntax,
        })
    }
    fn validate_origins(&self, fields: &[NodeId]) -> Result<(), LexError> {
        use crate::expand::stream::OriginKind;
        (self.charge)(self.stream.origins.len(), 0)?;
        for origin in &self.stream.origins {
            let generated = self
                .stream
                .source
                .get(origin.generated.start as usize..origin.generated.end as usize)
                .ok_or_else(|| {
                    error(
                        self.site.original.start,
                        "derived origin exceeds its produced image",
                    )
                })?;
            match origin.kind {
                OriginKind::Captured(_) => {
                    return Err(error(
                        self.site.original.start,
                        "formatting captures cannot authorize derived vocabulary",
                    ));
                }
                OriginKind::Copied => {
                    (self.charge)(generated.len(), 0)?;
                    if origin.context.is_some()
                        || origin.introduction.0 != 0
                        || origin.original.file != self.site.file
                        || self.site.source.get(
                            origin.original.span.start as usize..origin.original.span.end as usize,
                        ) != Some(generated)
                    {
                        return Err(error(
                            self.site.original.start,
                            "derived copied origin changed its actual bytes",
                        ));
                    }
                }
                OriginKind::Anchored => {
                    (self.charge)(
                        generated
                            .len()
                            .saturating_add(fields.len().checked_ilog2().unwrap_or(0) as usize),
                        0,
                    )?;
                    let start = origin.original.span.start;
                    let at = fields
                        .partition_point(|&field| self.site.ast.node(field).span.start < start);
                    if origin.context.is_some()
                        || origin.introduction.0 != 0
                        || origin.original.file != self.site.file
                        || origin.original.span.end != start + 1
                        || !crate::expand::stream::is_index(generated)
                        || fields
                            .get(at)
                            .is_none_or(|&field| self.site.ast.node(field).span.start != start)
                    {
                        return Err(error(
                            self.site.original.start,
                            "derived field index lost its actual field",
                        ));
                    }
                }
                OriginKind::Synthetic(edition) => {
                    if origin.original
                        != (Location {
                            file: self.site.file,
                            span: self.site.original,
                        })
                        || !self.site.members.iter().flatten().any(|member| {
                            origin.context == Some(member.context.0)
                                && origin.introduction == member.context.1
                                && edition == member.edition
                        })
                    {
                        return Err(error(
                            self.site.original.start,
                            "derived vocabulary changed its selected source introduction",
                        ));
                    }
                }
            }
        }
        Ok(())
    }
    fn text(&mut self, text: &str) -> Result<(), LexError> {
        self.prepare_image(text.len())?;
        let span = self.stream.synthetic_image(
            text,
            Location {
                file: self.site.file,
                span: self.site.original,
            },
            self.context.0,
            self.context.1,
            self.edition,
        )?;
        (self.charge)(text.len(), 0)?;
        let mut lexer = Lexer::new(text)?;
        while let Some(mut token) = lexer.next_token()? {
            if matches!(
                token.kind,
                TokenKind::Whitespace | TokenKind::LineComment | TokenKind::BlockComment
            ) {
                continue;
            }
            if matches!(token.kind, TokenKind::Identifier)
                && text.get(token.start as usize..token.end as usize) == Some("crate")
            {
                token.kind = TokenKind::crate_root(self.site.crate_id)?;
            }
            token.start += span.start;
            token.end += span.start;
            self.push_token(token)?;
        }
        Ok(())
    }
    fn spelling(&mut self, original: Span, lifetime: bool) -> Result<(), LexError> {
        let text = self
            .site
            .source
            .get(original.start as usize..original.end as usize)
            .ok_or_else(|| error(original.start, "derived name is outside its source"))?;
        self.prepare_image(text.len())?;
        let span = self.stream.image(
            text,
            Location {
                file: self.site.file,
                span: original,
            },
            None,
            ExpansionId(0),
        )?;
        let kind = match (
            lifetime,
            text.starts_with(if lifetime { "'r#" } else { "r#" }),
        ) {
            (true, true) => TokenKind::RawLifetime,
            (true, false) => TokenKind::Lifetime,
            (false, true) => TokenKind::RawIdentifier,
            (false, false) => TokenKind::Identifier,
        };
        self.push_token(Token {
            kind,
            start: span.start,
            end: span.end,
        })?;
        Ok(())
    }
    /// A tuple field index carries its field's hygiene, so field privacy is
    /// checked where the item is declared rather than where the derive is.
    fn index(&mut self, field: NodeId, index: usize) -> Result<(), LexError> {
        let mut spelling = String::new();
        (self.charge)(20, 20)?;
        spelling
            .try_reserve(20)
            .map_err(|_| error(self.site.original.start, "derived index allocation failed"))?;
        std::fmt::Write::write_fmt(&mut spelling, format_args!("{index}"))
            .map_err(|_| error(self.site.original.start, "derived index formatting failed"))?;
        self.prepare_image(spelling.len())?;
        let span = self.stream.anchored_index(
            &spelling,
            Location {
                file: self.site.file,
                span: self.site.ast.node(field).span,
            },
        )?;
        self.push_token(Token {
            kind: TokenKind::Integer,
            start: span.start,
            end: span.end,
        })
    }
    fn header(&mut self, path: &str, unsafe_: bool) -> Result<(), LexError> {
        self.text("#[automatically_derived]")?;
        if self.site.const_ && path != "crate::marker::StructuralPartialEq" {
            self.text("#[rustc_const_unstable(feature=\"derive_const\",issue=\"118304\")] const")?;
        }
        if unsafe_ {
            self.text("unsafe")?;
        }
        self.text("impl")?;
        self.generics(Some(path))?;
        self.text(path)?;
        self.text("for")?;
        let name = self
            .site
            .item
            .name
            .ok_or_else(|| error(self.site.original.start, "derived struct has no name"))?;
        self.spelling(name, false)?;
        self.generics(None)?;
        self.where_predicates(path)
    }
    fn field(&mut self, ty: NodeId) -> Result<(), LexError> {
        self.prepare_field()?;
        let original = self.site.ast.node(ty).span;
        let parsed = derive_types::owned_field(
            self.site.ast,
            self.site.source,
            self.site.literals,
            ty,
            self.charge,
        )?;
        crate::syntax::transfer::validate_spans(&parsed.ast, |span| {
            if span.start < original.start
                || span.end > original.end
                || self
                    .site
                    .source
                    .get(span.start as usize..span.end as usize)
                    .is_none()
            {
                return Err(error(
                    span.start,
                    "derived type span is outside its actual field type",
                ));
            }
            Ok(span)
        })?;
        let spelling = self
            .site
            .source
            .get(original.start as usize..original.end as usize)
            .ok_or_else(|| error(original.start, "derived field type is outside its source"))?;
        self.prepare_image(spelling.len())?;
        let destination = self.stream.image(
            spelling,
            Location {
                file: self.site.file,
                span: original,
            },
            None,
            ExpansionId(0),
        )?;
        let slot = u32::try_from(self.fields.len())
            .map_err(|_| error(original.start, "too many derived field types"))?;
        self.push_token(Token {
            kind: TokenKind::interpolated(slot)?,
            start: destination.start,
            end: destination.end,
        })?;
        self.fields.push(Field {
            parsed,
            original,
            destination,
        });
        Ok(())
    }
}

#[cfg(test)]
pub(crate) const fn transient_layouts() -> (usize, usize, usize, usize, usize) {
    (
        size_of::<active_members::Inventory>(),
        size_of::<active_members::VariantMembers>(),
        size_of::<Output<'_>>(),
        size_of::<Site<'_>>(),
        size_of::<Field>(),
    )
}
