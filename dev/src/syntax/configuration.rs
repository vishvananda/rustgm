use crate::on_demand::OnDemand;
mod body_attributes;
pub(crate) use body_attributes::{
    BodyAttribute, BodyAttributeKind, Directive, Inline, Level, LinkageAttribute, MustUse,
};

use std::num::NonZeroU32;
use std::ops::Range;

use crate::attribute::{Attributes, Effect};
use crate::cfg::{ExpansionFacts, Options};
use crate::lexer::{Lexed, Token};
use crate::source::{Diagnostic, Offset, Source};
use crate::token_tree::TreeId;

use super::{Arena, Attachment, NodeId, Syntax};

#[derive(Clone, Copy)]
pub(crate) enum NameAttribute {
    Path(crate::source::Offset, Option<crate::token_tree::TreeId>),
    Representation(Option<crate::token_tree::TreeId>),
    TargetFeature(crate::source::Offset, Option<crate::token_tree::TreeId>),
    Coroutine(crate::source::Offset, bool),
    Derive {
        group: crate::token_tree::TreeId,
        path_start: u32,
    },
    ProcMacro {
        offset: crate::source::Offset,
        kind: crate::procedural::Kind,
        group: Option<crate::token_tree::TreeId>,
        valid: bool,
    },
    DefineOpaque(crate::source::Offset, Option<crate::token_tree::TreeId>),
    Allocator {
        offset: crate::source::Offset,
        error_handler: bool,
        word: bool,
    },
    IncoherentInherent {
        owner: bool,
    },
    MayDangle {
        offset: crate::source::Offset,
        word: bool,
    },
    DefaultVariant,
    LegacyConstGenerics(Option<crate::token_tree::TreeId>),
    SimdLaneLimit(Option<crate::token_tree::TreeId>),
    ScalarRange {
        start: bool,
        group: Option<crate::token_tree::TreeId>,
    },
    NonNullGuarantee,
    NoCore,
    NoStd,
    NoMain,
    PanicRuntime {
        offset: Offset,
        required: bool,
        word: bool,
    },
    AllocatorFunction {
        offset: Offset,
        valid: bool,
    },
    AllocatorRequirement {
        offset: crate::source::Offset,
        default_provider: bool,
    },
    SourceLanguage {
        offset: crate::source::Offset,
        start: u32,
        end: u32,
    },
    /// A symbol attribute whose value is not one written string literal:
    /// a forwarded literal or a macro call, expanded before linkage reads it.
    LinkageValue {
        start: u32,
        end: u32,
    },
    FeatureNames(crate::token_tree::TreeId),
    Documented,
    DocHidden,
    MacroMismatch(crate::source::Offset, crate::token_tree::TreeId),
    UnstableFeatureBound(crate::token_tree::TreeId),
    Deprecated {
        input: DeprecationInput,
        offset: crate::source::Offset,
        unsafe_wrapped: bool,
    },
    Api(
        ApiAttribute,
        Option<crate::token_tree::TreeId>,
        crate::source::Offset,
        bool,
    ),
    SourceIntrinsic,
    SourceBuiltin(crate::source::Offset, Option<crate::token_tree::TreeId>),
    NoImplicitPrelude,
    PreludeImport(crate::source::Offset),
    MacroExport(bool),
    MacroUse(Option<crate::token_tree::TreeId>),
    MacroTransparency {
        offset: crate::source::Offset,
        opaque: Option<bool>,
    },
    AllowUnstable {
        features: crate::token_tree::TreeId,
        atomic: bool,
        wide_float: u8,
        trait_alias: bool,
        callable_abis: u8,
    },
    CrateFeatures {
        wide_float: u8,
        rustc_attrs: bool,
        intrinsics: bool,
        inherent_associated_types: bool,
        auto_traits: bool,
        trait_alias: bool,
        aggregate_const: bool,
        callable_abis: u8,
    },
    DiagnosticValue {
        start: u32,
        end: u32,
    },
}

#[derive(Clone, Copy)]
pub(crate) enum ApiAttribute {
    Stable,
    Unstable,
    ConstStable,
    ConstUnstable,
    ConstStableIndirect,
    AllowConstFnUnstable,
    DenyExplicitImpl,
    Promotable,
    AsPtr,
    Comptime,
    NonExhaustive,
    SpecializationTrait,
    UnsafeSpecializationMarker,
    DeprecatedSafe2024,
    NonConstTraitMethod,
    ReservationImpl,
    Fundamental,
}

#[derive(Clone, Copy)]
pub(crate) enum DeprecationInput {
    Word,
    Group(crate::token_tree::TreeId),
    Value(Option<crate::token_tree::TreeId>),
}

pub(crate) const ABI_RUST_CALL: u8 = 1;
pub(crate) const ABI_UNADJUSTED: u8 = 2;

#[derive(Default)]
pub(crate) struct Configuration {
    pub(crate) name_attributes: Vec<(NodeId, NameAttribute)>,
    pub(crate) body_attributes: Vec<(NodeId, BodyAttribute)>,
    coroutine_markers: OnDemand<Vec<(NodeId, Offset, bool)>>,
    pub(crate) owners: Vec<ConfiguredOwner>,
    pub(crate) effects: Vec<AttributeEffect>,
    // Only attributes selected by cfg_attr need a separate input range.
    selected_attributes: Vec<(u32, Range<TreeId>)>,
    pub(crate) atomic_feature: bool,
    // Empty until the first disabled owner. Otherwise one bit per syntax node.
    inactive: Vec<u64>,
}

#[derive(Clone)]
pub(crate) struct ConfiguredOwner {
    pub(crate) node: NodeId,
    pub(crate) enabled: bool,
    pub(crate) effects: Range<u32>,
}

#[derive(Clone)]
pub(crate) struct AttributeEffect {
    pub(crate) capture: u32,
    pub(crate) parent: Option<NonZeroU32>,
    pub(crate) effect: Effect,
}

pub(crate) struct ConfigurationCheckpoint {
    name_attributes: usize,
    body_attributes: usize,
    coroutine_markers: usize,
    owners: usize,
    effects: usize,
    selected_attributes: usize,
    inactive: Vec<u64>,
}

impl Configuration {
    pub(crate) fn checkpoint(&self) -> ConfigurationCheckpoint {
        ConfigurationCheckpoint {
            name_attributes: self.name_attributes.len(),
            body_attributes: self.body_attributes.len(),
            coroutine_markers: self.coroutine_markers().len(),
            owners: self.owners.len(),
            effects: self.effects.len(),
            selected_attributes: self.selected_attributes.len(),
            inactive: self.inactive.clone(),
        }
    }

    pub(crate) fn copy_prefix(&self, end: &ConfigurationCheckpoint) -> Self {
        Self {
            name_attributes: self.name_attributes[..end.name_attributes].to_vec(),
            body_attributes: self.body_attributes[..end.body_attributes].to_vec(),
            coroutine_markers: OnDemand::from_slice(
                &self.coroutine_markers()[..end.coroutine_markers],
            ),
            owners: self.owners[..end.owners].to_vec(),
            effects: self.effects[..end.effects].to_vec(),
            selected_attributes: self.selected_attributes[..end.selected_attributes].to_vec(),
            atomic_feature: self.atomic_feature,
            inactive: end.inactive.clone(),
        }
    }

    pub(crate) fn install(
        &mut self,
        source: &Self,
        installed: &super::Installed,
        tables: super::relocate::InstalledTables,
        spans: super::Relocation,
        source_len: usize,
        target_len: usize,
    ) {
        let base = crate::arena_index::offset(self.effects.len());
        self.selected_attributes
            .extend(source.selected_attributes.iter().map(|(id, tokens)| {
                (
                    id + base,
                    tokens.start + tables.trees..tokens.end + tables.trees,
                )
            }));
        self.effects
            .extend(source.effects.iter().map(|entry| AttributeEffect {
                capture: entry.capture + tables.attributes,
                parent: entry.parent.map(|id| crate::arena_index::advance(id, base)),
                effect: entry.effect,
            }));
        self.owners
            .extend(source.owners.iter().map(|entry| ConfiguredOwner {
                node: installed.node(entry.node),
                enabled: entry.enabled,
                effects: entry.effects.start + base..entry.effects.end + base,
            }));
        self.name_attributes
            .extend(source.name_attributes.iter().map(|&(id, attr)| {
                let attr = match attr {
                    NameAttribute::Path(offset, token) => {
                        NameAttribute::Path(spans.offset(offset), token.map(|id| id + tables.trees))
                    }
                    NameAttribute::Representation(group) => {
                        NameAttribute::Representation(group.map(|id| id + tables.trees))
                    }
                    NameAttribute::TargetFeature(offset, group) => NameAttribute::TargetFeature(
                        spans.offset(offset),
                        group.map(|id| id + tables.trees),
                    ),
                    NameAttribute::Derive { group, path_start } => NameAttribute::Derive {
                        group: group + tables.trees,
                        path_start: path_start + tables.trees,
                    },
                    NameAttribute::ProcMacro {
                        offset,
                        kind,
                        group,
                        valid,
                    } => NameAttribute::ProcMacro {
                        offset: spans.offset(offset),
                        group: group.map(|id| id + tables.trees),
                        kind,
                        valid,
                    },
                    NameAttribute::DefineOpaque(offset, group) => NameAttribute::DefineOpaque(
                        spans.offset(offset),
                        group.map(|id| id + tables.trees),
                    ),
                    NameAttribute::Allocator {
                        offset,
                        error_handler,
                        word,
                    } => NameAttribute::Allocator {
                        offset: spans.offset(offset),
                        error_handler,
                        word,
                    },
                    NameAttribute::PanicRuntime {
                        offset,
                        required,
                        word,
                    } => NameAttribute::PanicRuntime {
                        offset: spans.offset(offset),
                        required,
                        word,
                    },
                    NameAttribute::AllocatorFunction { offset, valid } => {
                        NameAttribute::AllocatorFunction {
                            offset: spans.offset(offset),
                            valid,
                        }
                    }
                    NameAttribute::AllocatorRequirement {
                        offset,
                        default_provider,
                    } => NameAttribute::AllocatorRequirement {
                        offset: spans.offset(offset),
                        default_provider,
                    },
                    NameAttribute::PreludeImport(offset) => {
                        NameAttribute::PreludeImport(spans.offset(offset))
                    }
                    NameAttribute::LegacyConstGenerics(group) => {
                        NameAttribute::LegacyConstGenerics(group.map(|id| id + tables.trees))
                    }
                    NameAttribute::SimdLaneLimit(value) => {
                        NameAttribute::SimdLaneLimit(value.map(|id| id + tables.trees))
                    }
                    NameAttribute::ScalarRange { start, group } => NameAttribute::ScalarRange {
                        start,
                        group: group.map(|id| id + tables.trees),
                    },
                    NameAttribute::SourceLanguage { offset, start, end } => {
                        NameAttribute::SourceLanguage {
                            offset: spans.offset(offset),
                            start: start + tables.trees,
                            end: end + tables.trees,
                        }
                    }
                    NameAttribute::LinkageValue { start, end } => NameAttribute::LinkageValue {
                        start: start + tables.trees,
                        end: end + tables.trees,
                    },
                    NameAttribute::Api(kind, group, offset, unsafe_wrapped) => NameAttribute::Api(
                        kind,
                        group.map(|id| id + tables.trees),
                        spans.offset(offset),
                        unsafe_wrapped,
                    ),
                    NameAttribute::MacroUse(group) => {
                        NameAttribute::MacroUse(group.map(|id| id + tables.trees))
                    }
                    NameAttribute::MacroMismatch(at, group) => {
                        NameAttribute::MacroMismatch(spans.offset(at), group + tables.trees)
                    }
                    NameAttribute::UnstableFeatureBound(group) => {
                        NameAttribute::UnstableFeatureBound(group + tables.trees)
                    }
                    NameAttribute::Deprecated {
                        input,
                        offset,
                        unsafe_wrapped,
                    } => {
                        let input = match input {
                            DeprecationInput::Group(group) => {
                                DeprecationInput::Group(group + tables.trees)
                            }
                            DeprecationInput::Value(value) => {
                                DeprecationInput::Value(value.map(|token| token + tables.trees))
                            }
                            DeprecationInput::Word => DeprecationInput::Word,
                        };
                        NameAttribute::Deprecated {
                            input,
                            offset: spans.offset(offset),
                            unsafe_wrapped,
                        }
                    }
                    NameAttribute::FeatureNames(group) => {
                        NameAttribute::FeatureNames(group + tables.trees)
                    }
                    NameAttribute::SourceBuiltin(offset, group) => NameAttribute::SourceBuiltin(
                        spans.offset(offset),
                        group.map(|id| id + tables.trees),
                    ),
                    NameAttribute::AllowUnstable {
                        features,
                        atomic,
                        wide_float,
                        trait_alias,
                        callable_abis,
                    } => NameAttribute::AllowUnstable {
                        features: features + tables.trees,
                        atomic,
                        wide_float,
                        trait_alias,
                        callable_abis,
                    },
                    NameAttribute::DiagnosticValue { start, end } => {
                        NameAttribute::DiagnosticValue {
                            start: start + tables.trees,
                            end: end + tables.trees,
                        }
                    }
                    other => other,
                };
                (installed.node(id), attr)
            }));
        self.body_attributes
            .extend(source.body_attributes.iter().map(|&(owner, attribute)| {
                (
                    installed.node(owner),
                    attribute.relocate(installed, tables.trees, spans),
                )
            }));
        if let Some(markers) = source.coroutine_markers.get() {
            self.coroutine_markers.ensure().extend(
                markers.iter().map(|&(owner, offset, word)| {
                    (installed.node(owner), spans.offset(offset), word)
                }),
            );
        }
        if !source.inactive.is_empty() {
            for i in 0..source_len {
                let node = NodeId::new(i);
                if !source.is_active(node) {
                    let copy = installed.node(node);
                    self.disable(target_len, copy, copy);
                }
            }
        }
    }
    pub(crate) fn has_inactive_nodes(&self) -> bool {
        !self.inactive.is_empty()
    }

    pub(crate) fn coroutine_markers(&self) -> &[(NodeId, Offset, bool)] {
        self.coroutine_markers.as_slice()
    }

    fn push_name_attribute(&mut self, owner: NodeId, attribute: NameAttribute) {
        if let NameAttribute::Coroutine(offset, word) = attribute {
            self.coroutine_markers.ensure().push((owner, offset, word));
        } else {
            self.name_attributes.push((owner, attribute));
        }
    }

    pub(crate) fn is_active(&self, node: NodeId) -> bool {
        let index = node.index();
        self.inactive
            .get(index / 64)
            .is_none_or(|word| word & (1 << (index % 64)) == 0)
    }

    pub(crate) fn selected_attribute(&self, effect: u32) -> Option<Range<TreeId>> {
        let index = self
            .selected_attributes
            .binary_search_by_key(&effect, |&(id, _)| id)
            .ok()?;
        Some(self.selected_attributes[index].1.clone())
    }

    pub(crate) fn active_node(&self, arena: &Arena, mut node: NodeId) -> Option<NodeId> {
        // An outer attribute can be enabled while an inner attribute removes
        // the syntax it wraps. Both owners remain visible in the AST dump.
        while self.is_active(node) {
            match arena.node(node).kind {
                Syntax::Attributed(_, _, inner) => node = inner,
                _ => return Some(node),
            }
        }
        None
    }

    pub(crate) fn is_active_syntax(&self, arena: &Arena, node: NodeId) -> bool {
        self.inactive.is_empty() || self.active_node(arena, node).is_some()
    }

    pub(crate) fn disable(&mut self, len: usize, first: NodeId, last: NodeId) {
        if self.inactive.len() < len.div_ceil(64) {
            self.inactive.resize(len.div_ceil(64), 0);
        }
        let (first, last) = (first.index(), last.index());
        let (left, right) = (first / 64, last / 64);
        let low = u64::MAX << (first % 64);
        let high = u64::MAX >> (63 - last % 64);
        if left == right {
            self.inactive[left] |= low & high;
        } else {
            self.inactive[left] |= low;
            self.inactive[left + 1..right].fill(u64::MAX);
            self.inactive[right] |= high;
        }
    }
}

impl Arena {
    fn restore_configured_tails(&mut self, first_node: usize, cfg: &Configuration) {
        for index in first_node..self.len() {
            let (Syntax::Block(_, statements, tail) | Syntax::Expansion(statements, tail)) =
                self.nodes[index].kind
            else {
                continue;
            };
            if tail.is_some_and(|node| cfg.is_active_syntax(self, node))
                || !cfg.is_active(NodeId::new(index))
            {
                continue;
            }

            // Configuration can expose a semicolonless statement as the tail.
            // At parse time each block owns its child list, so shrink it in place.
            let mut retained = statements;
            let mut tail = None;
            if let Some(list) = statements.0 {
                let children = self.child_words(statements);
                if let Some(last) = children
                    .iter()
                    .rposition(|&node| cfg.is_active_syntax(self, NodeId(node)))
                {
                    let owner = NodeId(children[last]);
                    let (statement, attrs) = match self.node(owner).kind {
                        Syntax::Attributed(start, end, inner) => (inner, Some((start, end))),
                        _ => (owner, None),
                    };
                    if let Syntax::Statement(expr, false) = self.node(statement).kind {
                        tail = Some(if let Some((start, end)) = attrs {
                            self.nodes[owner.index()].kind = Syntax::Attributed(start, end, expr);
                            owner
                        } else {
                            expr
                        });
                        retained = NonZeroU32::new(crate::arena_index::offset(last)).map_or_else(
                            Default::default,
                            |len| {
                                self.children[list.get() as usize - 1] = len;
                                statements
                            },
                        );
                    }
                }
            }
            self.nodes[index].kind = match self.nodes[index].kind {
                Syntax::Block(flavor, ..) => Syntax::Block(flavor, retained, tail),
                _ => Syntax::Expansion(retained, tail),
            };
        }
    }
}

pub(crate) fn configure(
    source: &Source,
    options: &Options,
    arena: &mut Arena,
    attachments: &[Attachment],
    deferred: &[NodeId],
    retain_name_attributes: bool,
    expansion: Option<ExpansionFacts<'_>>,
) -> Result<Configuration, Diagnostic> {
    let mut configuration = Configuration {
        atomic_feature: expansion.is_some_and(|facts| facts.atomic),
        ..Configuration::default()
    };
    configure_appended(
        source,
        options,
        arena,
        attachments,
        deferred,
        retain_name_attributes,
        expansion,
        &mut configuration,
        0,
    )?;
    Ok(configuration)
}

#[expect(
    clippy::too_many_arguments,
    reason = "configured syntax and the ranges appended by the parser"
)]
pub(crate) fn configure_appended(
    source: &Source,
    options: &Options,
    arena: &mut Arena,
    attachments: &[Attachment],
    deferred: &[NodeId],
    retain_name_attributes: bool,
    expansion: Option<ExpansionFacts<'_>>,
    configuration: &mut Configuration,
    first_node: usize,
) -> Result<(), Diagnostic> {
    let mut attributes = Attributes::for_configuration(source, options, expansion);
    let mut literal_index = 0;
    let mut pending = Vec::new();
    let mut disabled = false;
    let effect_index = |count| {
        u32::try_from(count).map_err(|_| Diagnostic {
            offset: source.len(),
            message: "attribute table exceeds index limit",
        })
    };
    push_roots(
        &mut pending,
        attachments,
        0..effect_index(attachments.len())?,
    );
    while let Some(index) = pending.pop() {
        let attachment = &attachments[index as usize];
        while let Some(&node) = deferred
            .get(literal_index)
            .filter(|node| node.index() < attachment.first_node.index())
        {
            decode(source, arena, node)?;
            literal_index += 1;
        }
        let Syntax::Attributed(first, end, _) = arena.node(attachment.owner).kind else {
            unreachable!("attachment references its owner");
        };
        let start = effect_index(configuration.effects.len())?;
        let mut enabled = true;
        for id in first..end {
            let capture = &arena.attributes[id as usize];
            if let Some(bracket) = capture.bracket {
                if options.body_attributes()
                    && arena
                        .forest
                        .group_contents(bracket)
                        .peek()
                        .is_some_and(|(_, head)| source.spelling(head.span) == "cfg_attr")
                {
                    validate_attribute_literal_group(source, &arena.forest, bracket)?;
                }
                let base = effect_index(configuration.effects.len())?;
                enabled = attributes.read_bracket(
                    arena.forest.group_contents(bracket),
                    capture.span,
                    capture.style,
                    capture.span.end,
                )?;
                if retain_name_attributes {
                    if matches!(capture.style, crate::token_tree::Style::Inner) {
                        configuration
                            .name_attributes
                            .extend(attributes.records.iter().filter_map(|record| {
                                let crate::attribute::Syntax::Meta {
                                    path,
                                    input: crate::attribute::Input::Group(group),
                                } = &record.syntax
                                else {
                                    return None;
                                };
                                (path.end == path.start + 1
                                    && source
                                        .spelling(arena.forest.nodes[path.start as usize].span)
                                        == "feature")
                                    .then_some((
                                        attachment.owner,
                                        NameAttribute::FeatureNames(*group),
                                    ))
                            }));
                    }
                    if options.body_attributes() {
                        configuration
                            .body_attributes
                            .extend(attributes.records.iter().filter_map(|record| {
                                BodyAttribute::read(source, arena, attachment, record)
                                    .map(|attribute| (attachment.owner, attribute))
                            }));
                    }
                    for attribute in attributes.records.iter().filter_map(|record| {
                        name_attribute(source, arena, record).filter(|attribute| {
                            !matches!(
                                attribute,
                                NameAttribute::CrateFeatures { .. }
                                    | NameAttribute::NoCore
                                    | NameAttribute::AllocatorRequirement { .. }
                            ) || matches!(capture.style, crate::token_tree::Style::Inner)
                        })
                    }) {
                        configuration.push_name_attribute(attachment.owner, attribute);
                    }
                }
                for attribute in attributes.records.drain(..) {
                    if (options.parsing.procedural_items || options.test_harness())
                        && attribute.parent.is_some()
                        && matches!(attribute.effect, Effect::Keep | Effect::Cfg(true))
                    {
                        let index = effect_index(configuration.effects.len())?;
                        configuration
                            .selected_attributes
                            .push((index, attribute.tokens));
                    }
                    let parent = if let Some(parent) = attribute.parent {
                        let id = base
                            .checked_add(parent)
                            .and_then(|index| index.checked_add(1))
                            .and_then(NonZeroU32::new)
                            .ok_or(Diagnostic {
                                offset: attribute.span.start,
                                message: "attribute parent exceeds index limit",
                            })?;
                        Some(id)
                    } else {
                        None
                    };
                    configuration.effects.push(AttributeEffect {
                        capture: id,
                        parent,
                        effect: attribute.effect,
                    });
                }
            } else {
                if retain_name_attributes && options.body_attributes() {
                    configuration
                        .name_attributes
                        .push((attachment.owner, NameAttribute::Documented));
                }
                configuration.effects.push(AttributeEffect {
                    capture: id,
                    parent: None,
                    effect: Effect::Keep,
                });
            }
            if !enabled {
                break;
            }
        }
        configuration.owners.push(ConfiguredOwner {
            node: attachment.owner,
            enabled,
            effects: start..effect_index(configuration.effects.len())?,
        });
        if enabled {
            push_roots(&mut pending, attachments, attachment.subtree_start..index);
        } else {
            if options.body_attributes() {
                validate_retained_attribute_literals(
                    source,
                    arena,
                    &attachments[attachment.subtree_start as usize..index as usize],
                )?;
            }
            configuration.disable(arena.len(), attachment.first_node, attachment.owner);
            literal_index = attachment.deferred_end as usize;
            disabled = true;
        }
    }
    for &node in &deferred[literal_index..] {
        decode(source, arena, node)?;
    }
    if disabled && retain_name_attributes {
        arena.restore_configured_tails(first_node, configuration);
    }
    Ok(())
}

fn validate_retained_attribute_literals(
    source: &Source,
    arena: &Arena,
    attachments: &[Attachment],
) -> Result<(), Diagnostic> {
    for attachment in attachments {
        let Syntax::Attributed(first, end, _) = arena.node(attachment.owner).kind else {
            continue;
        };
        for capture in &arena.attributes[first as usize..end as usize] {
            let Some(bracket) = capture.bracket else {
                continue;
            };
            let forest = &arena.forest;
            let Some((_, head)) = forest.group_contents(bracket).next() else {
                continue;
            };
            if !matches!(
                source.spelling(head.span),
                "doc" | "diagnostic" | "cfg_attr" | "unsafe"
            ) {
                continue;
            }
            validate_attribute_literal_group(source, forest, bracket)?;
        }
    }
    Ok(())
}

pub(crate) fn validate_attribute_literal_group(
    source: &Source,
    forest: &crate::token_tree::Forest,
    group: crate::token_tree::TreeId,
) -> Result<(), Diagnostic> {
    let end = forest.nodes[group as usize].after(group) as usize;
    for mut token in forest.nodes[group as usize + 1..end]
        .iter()
        .filter_map(super::super::token_tree::Tree::lexed)
    {
        use crate::lexer::Kind::{
            Byte, ByteString, CString, Character, RawByteString, RawCString, RawString, String,
        };
        if matches!(
            token.token.kind,
            String
                | RawString
                | ByteString
                | RawByteString
                | CString
                | RawCString
                | Character
                | Byte
        ) {
            // Attribute consumers decide whether a suffix is valid for their grammar.
            token.token.span.end = token.suffix_start;
            crate::literal::decode(source, token)?;
        }
    }
    Ok(())
}

/// Interpret the runtime markers retained for crate and item validation.
fn runtime_attribute(
    arena: &Arena,
    record: &crate::attribute::Attribute,
    word: &str,
    input: &crate::attribute::Input,
) -> Option<NameAttribute> {
    use crate::attribute::Input;
    use crate::lexer::Kind;
    use crate::token_tree::TreeKind;
    match word {
        "needs_allocator" | "default_lib_allocator" if matches!(input, Input::Word) => {
            Some(NameAttribute::AllocatorRequirement {
                offset: record.span.start,
                default_provider: word == "default_lib_allocator",
            })
        }
        "panic_runtime" | "needs_panic_runtime" => Some(NameAttribute::PanicRuntime {
            offset: record.span.start,
            required: word == "needs_panic_runtime",
            word: matches!(input, Input::Word) && !record.unsafe_wrapped,
        }),
        "rustc_allocator"
        | "rustc_deallocator"
        | "rustc_reallocator"
        | "rustc_allocator_zeroed"
        | "rustc_allocator_zeroed_variant" => {
            let form = if word == "rustc_allocator_zeroed_variant" {
                matches!(input, Input::Value(range) if range.end == range.start + 1
                  && matches!(arena.forest.nodes[range.start as usize].kind, TreeKind::Leaf(Kind::String|Kind::RawString)))
            } else {
                matches!(input, Input::Word)
            };
            Some(NameAttribute::AllocatorFunction {
                offset: record.span.start,
                valid: form
                    && !record.unsafe_wrapped
                    && matches!(record.style, crate::token_tree::Style::Outer),
            })
        }
        _ => None,
    }
}

/// A symbol attribute whose value is not one written string literal: a
/// forwarded fragment or a macro call, expanded before linkage reads it.
fn linkage_value(arena: &Arena, input: &crate::attribute::Input) -> Option<NameAttribute> {
    let crate::attribute::Input::Value(tokens) = input else {
        return None;
    };
    let forwarded = matches!(
        arena.forest.nodes[tokens.start as usize].kind,
        crate::token_tree::TreeKind::Leaf(crate::lexer::Kind::OpaqueFragment)
    );
    (tokens.end > tokens.start + 1 || forwarded).then_some(NameAttribute::LinkageValue {
        start: tokens.start,
        end: tokens.end,
    })
}

fn name_attribute(
    source: &Source,
    arena: &Arena,
    record: &crate::attribute::Attribute,
) -> Option<NameAttribute> {
    use crate::attribute::{Input, Syntax as AttributeSyntax};
    use crate::lexer::Kind;
    let AttributeSyntax::Meta { path, input } = &record.syntax else {
        return None;
    };
    let word = source.spelling(arena.forest.nodes[(path.end - 1) as usize].span);
    let word = word.strip_prefix("r#").unwrap_or(word);
    if matches!(word, "derive" | "derive_const")
        && let Input::Group(group) = input
    {
        // The argument group immediately follows the path in the attribute's token trees.
        debug_assert_eq!(*group, path.end);
        return Some(NameAttribute::Derive {
            group: *group,
            path_start: path.start,
        });
    }
    if path.end != path.start + 1 {
        if path.end == path.start + 3
            && word == "on_unmatched_args"
            && source.spelling(arena.forest.nodes[path.start as usize].span) == "diagnostic"
            && !record.unsafe_wrapped
            && let Input::Group(group) = *input
            && matches!(
                arena.forest.nodes[group as usize].kind,
                crate::token_tree::TreeKind::Group(crate::token_tree::Delimiter::Paren)
            )
        {
            return Some(NameAttribute::MacroMismatch(record.span.start, group));
        }
        return None;
    }
    if let Some(kind) = crate::procedural::Kind::attribute(word) {
        let group = match input {
            Input::Group(group) => Some(*group),
            _ => None,
        };
        let shape = match kind {
            crate::procedural::Kind::Derive => group.is_some(),
            _ => matches!(input, Input::Word),
        };
        return Some(NameAttribute::ProcMacro {
            offset: record.span.start,
            kind,
            group,
            valid: shape
                && !record.unsafe_wrapped
                && matches!(record.style, crate::token_tree::Style::Outer),
        });
    }
    let api = match word {
        "stable" => Some(ApiAttribute::Stable),
        "unstable" => Some(ApiAttribute::Unstable),
        "rustc_const_stable" => Some(ApiAttribute::ConstStable),
        "rustc_const_unstable" => Some(ApiAttribute::ConstUnstable),
        "rustc_const_stable_indirect" | "rustc_intrinsic_const_stable_indirect" => {
            Some(ApiAttribute::ConstStableIndirect)
        }
        "rustc_allow_const_fn_unstable" => Some(ApiAttribute::AllowConstFnUnstable),
        "rustc_deny_explicit_impl" => Some(ApiAttribute::DenyExplicitImpl),
        "rustc_promotable" => Some(ApiAttribute::Promotable),
        "rustc_as_ptr" => Some(ApiAttribute::AsPtr),
        "rustc_comptime" => Some(ApiAttribute::Comptime),
        "non_exhaustive" => Some(ApiAttribute::NonExhaustive),
        "rustc_specialization_trait" => Some(ApiAttribute::SpecializationTrait),
        "rustc_unsafe_specialization_marker" => Some(ApiAttribute::UnsafeSpecializationMarker),
        "rustc_deprecated_safe_2024" => Some(ApiAttribute::DeprecatedSafe2024),
        "rustc_non_const_trait_method" => Some(ApiAttribute::NonConstTraitMethod),
        "rustc_reservation_impl" => Some(ApiAttribute::ReservationImpl),
        "fundamental" => Some(ApiAttribute::Fundamental),
        _ => None,
    };
    if let Some(api) = api {
        let group = match input {
            Input::Group(group) => Some(*group),
            Input::Value(tokens)
                if matches!(
                    api,
                    ApiAttribute::NonExhaustive
                        | ApiAttribute::ConstStableIndirect
                        | ApiAttribute::ReservationImpl
                        | ApiAttribute::SpecializationTrait
                        | ApiAttribute::UnsafeSpecializationMarker
                        | ApiAttribute::Fundamental
                ) =>
            {
                Some(tokens.start)
            }
            _ => None,
        };
        return Some(NameAttribute::Api(
            api,
            group,
            record.span.start,
            record.unsafe_wrapped,
        ));
    }
    if let Some(attribute) = runtime_attribute(arena, record, word, input) {
        return Some(attribute);
    }
    match word {
        "coroutine" if path.end == path.start + 1 => Some(NameAttribute::Coroutine(
            record.span.start,
            matches!(input, Input::Word),
        )),
        "unstable_feature_bound" => match input {
            Input::Group(group) => Some(NameAttribute::UnstableFeatureBound(*group)),
            _ => None,
        },
        "deprecated" => Some(NameAttribute::Deprecated {
            input: match input {
                Input::Word => DeprecationInput::Word,
                Input::Group(group) => DeprecationInput::Group(*group),
                Input::Value(range) => {
                    DeprecationInput::Value((range.end == range.start + 1).then_some(range.start))
                }
            },
            offset: record.span.start,
            unsafe_wrapped: record.unsafe_wrapped,
        }),
        "may_dangle" => Some(NameAttribute::MayDangle {
            offset: record.span.start,
            word: matches!(input, Input::Word) && !record.unsafe_wrapped,
        }),
        "repr" => Some(NameAttribute::Representation(match input {
            Input::Group(group) => Some(*group),
            _ => None,
        })),
        "target_feature" => Some(NameAttribute::TargetFeature(
            record.span.start,
            match input {
                Input::Group(group) => Some(*group),
                _ => None,
            },
        )),
        "global_allocator" | "alloc_error_handler" => Some(NameAttribute::Allocator {
            offset: record.span.start,
            error_handler: word == "alloc_error_handler",
            word: matches!(input, Input::Word),
        }),
        "rustc_has_incoherent_inherent_impls" | "rustc_allow_incoherent_impl"
            if matches!(input, Input::Word) =>
        {
            Some(NameAttribute::IncoherentInherent {
                owner: word == "rustc_has_incoherent_inherent_impls",
            })
        }
        "define_opaque" => Some(NameAttribute::DefineOpaque(
            record.span.start,
            match input {
                Input::Group(group) => Some(*group),
                _ => None,
            },
        )),
        "rustc_legacy_const_generics" => Some(NameAttribute::LegacyConstGenerics(match input {
            Input::Group(group) => Some(*group),
            _ => None,
        })),
        "rustc_simd_monomorphize_lane_limit" => Some(NameAttribute::SimdLaneLimit(match input {
            Input::Value(tokens) if tokens.end == tokens.start + 1 => Some(tokens.start),
            _ => None,
        })),
        "rustc_layout_scalar_valid_range_start" | "rustc_layout_scalar_valid_range_end" => {
            Some(NameAttribute::ScalarRange {
                start: word.ends_with("_start"),
                group: match input {
                    Input::Group(group) => Some(*group),
                    _ => None,
                },
            })
        }
        "rustc_nonnull_optimization_guaranteed" if matches!(input, Input::Word) => {
            Some(NameAttribute::NonNullGuarantee)
        }
        "path" => {
            let value = match input {
                Input::Value(tokens) if tokens.end - tokens.start == 1 => arena.forest.nodes
                    [tokens.start as usize]
                    .lexed()
                    .filter(|lexed| matches!(lexed.token.kind, Kind::String | Kind::RawString))
                    .map(|_| tokens.start),
                _ => None,
            };
            Some(NameAttribute::Path(record.span.start, value))
        }
        "lang" => {
            let (start, end) = match input {
                Input::Value(tokens) => (tokens.start, tokens.end),
                _ => (0, 0),
            };
            Some(NameAttribute::SourceLanguage {
                offset: record.span.start,
                start,
                end,
            })
        }
        "doc" => match input {
            Input::Value(_) => Some(NameAttribute::Documented),
            Input::Group(group) if doc_hidden_group(source, arena, *group) => {
                Some(NameAttribute::DocHidden)
            }
            _ => None,
        },
        "rustc_diagnostic_item" => match input {
            Input::Value(tokens) => Some(NameAttribute::DiagnosticValue {
                start: tokens.start,
                end: tokens.end,
            }),
            _ => None,
        },
        "no_std" if matches!(input, Input::Word) => Some(NameAttribute::NoStd),
        "no_core" if matches!(input, Input::Word) => Some(NameAttribute::NoCore),
        "no_main" if matches!(input, Input::Word) => Some(NameAttribute::NoMain),
        "rustc_intrinsic" if matches!(input, Input::Word) => Some(NameAttribute::SourceIntrinsic),
        "rustc_builtin_macro" => match input {
            Input::Word => Some(NameAttribute::SourceBuiltin(record.span.start, None)),
            Input::Group(group) => Some(NameAttribute::SourceBuiltin(
                record.span.start,
                Some(*group),
            )),
            Input::Value(_) => None,
        },
        "export_name" | "link_name" | "linkage" => linkage_value(arena, input),
        "no_implicit_prelude" if matches!(input, Input::Word) => {
            Some(NameAttribute::NoImplicitPrelude)
        }
        "prelude_import" if matches!(input, Input::Word) => {
            Some(NameAttribute::PreludeImport(record.span.start))
        }
        "default" if matches!(input, Input::Word) => Some(NameAttribute::DefaultVariant),
        "macro_export" => match input {
            Input::Word => Some(NameAttribute::MacroExport(false)),
            Input::Group(group) => Some(NameAttribute::MacroExport(
                arena
                    .forest
                    .group_contents(*group)
                    .any(|(_, tree)| source.spelling(tree.span) == "local_inner_macros"),
            )),
            Input::Value(_) => None,
        },
        "macro_use" => match input {
            Input::Word => Some(NameAttribute::MacroUse(None)),
            Input::Group(group) => Some(NameAttribute::MacroUse(Some(*group))),
            Input::Value(_) => None,
        },
        "rustc_macro_transparency" => {
            let opaque = match input {
                Input::Value(tokens) if tokens.end == tokens.start + 1 => {
                    match source.spelling(arena.forest.nodes[tokens.start as usize].span) {
                        "\"opaque\"" => Some(true),
                        "\"semiopaque\"" | "\"transparent\"" => Some(false),
                        _ => None,
                    }
                }
                _ => None,
            };
            Some(NameAttribute::MacroTransparency {
                offset: record.span.start,
                opaque,
            })
        }
        "feature" | "allow_internal_unstable" => {
            let Input::Group(group) = input else {
                return None;
            };
            if !matches!(
                arena.forest.nodes[*group as usize].kind,
                crate::token_tree::TreeKind::Group(crate::token_tree::Delimiter::Paren)
            ) {
                return None;
            }
            let mut flags = 0;
            let mut rustc_attrs = false;
            let mut intrinsics = false;
            let mut inherent_associated_types = false;
            let mut auto_traits = false;
            let mut trait_alias = false;
            let mut aggregate_const = false;
            let mut callable_abis = 0;
            for (_, token) in arena.forest.group_contents(*group) {
                flags |= match source.spelling(token.span) {
                    "f16" => 1,
                    "f128" => 2,
                    "inherent_associated_types" => {
                        inherent_associated_types = true;
                        0
                    }
                    "rustc_attrs" => {
                        rustc_attrs = true;
                        0
                    }
                    "intrinsics" => {
                        intrinsics = true;
                        0
                    }
                    "min_adt_const_params" | "adt_const_params" => {
                        aggregate_const = true;
                        0
                    }
                    "auto_traits" => {
                        auto_traits = true;
                        0
                    }
                    "trait_alias" => {
                        trait_alias = true;
                        0
                    }
                    "unboxed_closures" => {
                        callable_abis |= ABI_RUST_CALL;
                        0
                    }
                    "abi_unadjusted" => {
                        callable_abis |= ABI_UNADJUSTED;
                        0
                    }
                    _ => 0,
                };
            }
            if word == "feature" {
                (flags != 0
                    || rustc_attrs
                    || intrinsics
                    || inherent_associated_types
                    || auto_traits
                    || trait_alias
                    || aggregate_const
                    || callable_abis != 0)
                    .then_some(NameAttribute::CrateFeatures {
                        wide_float: flags,
                        rustc_attrs,
                        intrinsics,
                        inherent_associated_types,
                        auto_traits,
                        trait_alias,
                        aggregate_const,
                        callable_abis,
                    })
            } else {
                let atomic = crate::parser::has_atomic_feature(source, &arena.forest, *group);
                Some(NameAttribute::AllowUnstable {
                    features: *group,
                    atomic,
                    wide_float: flags,
                    trait_alias,
                    callable_abis,
                })
            }
        }
        _ => None,
    }
}

fn doc_hidden_group(source: &Source, arena: &Arena, group: TreeId) -> bool {
    let mut item_len = 0usize;
    let mut is_hidden = false;
    for (_, tree) in arena.forest.group_contents(group) {
        let text = source.spelling(tree.span);
        if text == "," {
            if item_len == 1 && is_hidden {
                return true;
            }
            item_len = 0;
            is_hidden = false;
        } else {
            item_len += 1;
            is_hidden = item_len == 1 && text == "hidden";
        }
    }
    item_len == 1 && is_hidden
}

fn push_roots(pending: &mut Vec<u32>, attachments: &[Attachment], range: Range<u32>) {
    let mut end = range.end;
    while end > range.start {
        let root = end - 1;
        pending.push(root);
        end = attachments[root as usize].subtree_start;
    }
}

fn decode(source: &Source, arena: &mut Arena, id: NodeId) -> Result<(), Diagnostic> {
    let node = arena.node(id);
    if let Syntax::PatternRange(first, _, super::RangeEnd::Ellipsis(offset)) = node.kind {
        return check_range_ellipsis(source.token_edition(offset), offset, first.is_some());
    }
    let Syntax::DeferredLiteral(kind, suffix_start) = node.kind else {
        unreachable!("deferred literal index");
    };
    let span = node.span;
    let literal = arena
        .literals
        .decode(
            source,
            Lexed {
                token: Token { span, kind },
                suffix_start,
            },
        )?
        .ok_or(Diagnostic {
            offset: span.start,
            message: "expected literal token",
        })?;
    arena.materialize_literal(id, literal);
    Ok(())
}

pub(crate) fn check_range_ellipsis(
    edition: crate::edition::Edition,
    offset: u32,
    has_start: bool,
) -> Result<(), Diagnostic> {
    use crate::edition::Edition::{E2021, E2024};
    let message = match edition {
        E2024 => "obsolete range pattern is unavailable in edition 2024",
        E2021 => "obsolete range pattern is unavailable in edition 2021",
        _ if !has_start => "range-to patterns with `...` are unavailable, use `..=`",
        _ => return Ok(()),
    };
    Err(Diagnostic { offset, message })
}
