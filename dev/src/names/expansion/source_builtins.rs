use crate::token_tree::TreeId;

use super::format_macro::FormatMode;
use super::{
    Builtin, Context, ExpandResult, HashMap, Location, MacroDefinition, MacroEvent, MacroKind,
    MacroSite, NameId, NodeId, Offset, Session, Site, Span, Task, TokenKind, load, macros,
};

#[derive(Clone, Copy)]
pub(super) enum SourceBuiltin {
    PatternType,
    Derive,
    DeriveClone,
    DeriveCopy,
    CorePanic,
    StdPanic,
    Unreachable,
    CfgSelect,
    Standard(Builtin),
    Formatting(FormatMode),
    Declared(u8),
}

// These compiler-owned declarations can be exported before their expansion is demanded.
const ADDITIONAL_BUILTINS: &[&str] = &[
    "autodiff_forward",
    "autodiff_reverse",
    "offload_kernel",
    "log_syntax",
    "trace_macros",
    "derive_const",
    "test",
    "bench",
    "test_case",
    "global_allocator",
    "contracts_ensures",
    "contracts_requires",
    "alloc_error_handler",
    "cfg_accessible",
    "cfg_eval",
    "define_opaque",
    "From",
    "eii",
    "unsafe_eii",
    "eii_declaration",
    "iter",
    "naked_asm",
    "global_asm",
    "asm",
    "ConstParamTy",
    "CoercePointee",
    "Debug",
    "Default",
    "Eq",
    "Ord",
    "PartialEq",
    "PartialOrd",
    "Hash",
    "quote",
];

impl SourceBuiltin {
    const STANDARD_START: u8 = 8;
    const FORMAT_START: u8 = 32;
    const STD_PANIC: u8 = 47;
    const DECLARED_START: u8 = 48;
    const COUNT: usize = Self::DECLARED_START as usize - 1 + ADDITIONAL_BUILTINS.len();

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::PatternType => "pattern_type",
            Self::Derive => "derive",
            Self::DeriveClone => "Clone",
            Self::DeriveCopy => "Copy",
            Self::CorePanic => "core_panic",
            Self::StdPanic => "std_panic",
            Self::Unreachable => "unreachable",
            Self::CfgSelect => "cfg_select",
            Self::Standard(builtin) => builtin.name(),
            Self::Formatting(mode) => mode.name(),
            Self::Declared(index) => ADDITIONAL_BUILTINS[index as usize],
        }
    }

    pub(super) fn wire(self) -> u8 {
        match self {
            Self::PatternType => 1,
            Self::Derive => 2,
            Self::DeriveClone => 3,
            Self::DeriveCopy => 4,
            Self::CorePanic => 5,
            Self::StdPanic => Self::STD_PANIC,
            Self::Unreachable => 6,
            Self::CfgSelect => 7,
            Self::Standard(builtin) => Self::STANDARD_START + builtin as u8,
            Self::Formatting(mode) => Self::FORMAT_START + mode as u8,
            Self::Declared(index) => Self::DECLARED_START + index,
        }
    }

    pub(super) fn from_wire(tag: u8) -> Option<Self> {
        Some(match tag {
            1 => Self::PatternType,
            2 => Self::Derive,
            3 => Self::DeriveClone,
            4 => Self::DeriveCopy,
            5 => Self::CorePanic,
            6 => Self::Unreachable,
            7 => Self::CfgSelect,
            Self::STD_PANIC => Self::StdPanic,
            tag if tag >= Self::DECLARED_START => {
                let index = tag - Self::DECLARED_START;
                ADDITIONAL_BUILTINS.get(index as usize)?;
                Self::Declared(index)
            }
            tag if tag >= Self::FORMAT_START => {
                Self::Formatting(*FormatMode::ALL.get((tag - Self::FORMAT_START) as usize)?)
            }
            tag if tag >= Self::STANDARD_START => {
                Self::Standard(Builtin::from_index((tag - Self::STANDARD_START) as usize)?)
            }
            _ => return None,
        })
    }

    fn derive(self) -> bool {
        matches!(self, Self::Derive | Self::DeriveClone | Self::DeriveCopy)
            || self.standard_derive().is_some()
    }

    pub(super) fn standard_derive(self) -> Option<super::derives::Standard> {
        let Self::Declared(index) = self else {
            return None;
        };
        super::derives::Standard::named(ADDITIONAL_BUILTINS[index as usize])
    }

    pub(super) fn eager(self) -> Option<super::builtins::EagerAction> {
        use super::builtins::EagerAction;
        match self {
            Self::Formatting(mode) => Some(EagerAction::Format(mode)),
            Self::Declared(index) if ADDITIONAL_BUILTINS[index as usize] == "asm" => {
                Some(EagerAction::Assembly)
            }
            Self::Declared(index) if ADDITIONAL_BUILTINS[index as usize] == "naked_asm" => {
                Some(EagerAction::NakedAssembly)
            }
            Self::Declared(index) if ADDITIONAL_BUILTINS[index as usize] == "global_asm" => {
                Some(EagerAction::GlobalAssembly)
            }
            _ => None,
        }
    }
}

pub(in crate::names) fn valid_tag(tag: u8) -> bool {
    SourceBuiltin::from_wire(tag).is_some()
}

pub(in crate::names) fn client_builtin_crate(tag: u8) -> Option<&'static str> {
    let builtin = SourceBuiltin::from_wire(tag)?;
    match builtin.name() {
        "std_panic" => Some("std"),
        "quote" => Some("proc_macro"),
        _ => None,
    }
}

pub(super) struct Bindings {
    pub(super) attributes: HashMap<Site, (Offset, Option<TreeId>)>,
    declarations: [Option<Site>; SourceBuiltin::COUNT],
}

impl Default for Bindings {
    fn default() -> Self {
        Self {
            attributes: HashMap::default(),
            declarations: [None; SourceBuiltin::COUNT],
        }
    }
}

impl super::Expanded {
    pub(in crate::names) fn generated_by_derive(
        &self,
        file: super::FileId,
        offset: Offset,
    ) -> bool {
        if self
            .proc_macros
            .as_ref()
            .is_some_and(|proc_macros| proc_macros.derive_generated.contains(&(file, offset)))
        {
            return true;
        }
        self.origin(Location { file, offset })
            .and_then(|origin| origin.context)
            .and_then(|context| {
                self.source_builtin(self.calls[context.get() as usize - 1].selected)
            })
            .is_some_and(SourceBuiltin::derive)
    }
}

impl Session<'_> {
    pub(super) fn client_builtin_provider(&self, provider: &str) -> bool {
        self.graph.source_client()
            && self.crate_name == provider
            && self.graph.requests_feature("staged_api")
    }

    pub(super) fn macro_definition(
        &mut self,
        site: Site,
        name: NameId,
        form: macros::RuleForm,
        capture: u32,
    ) -> ExpandResult<(MacroKind, Option<Box<MacroDefinition>>)> {
        let file = self.graph.modules.file(site.file);
        let span = file.span(site.node);
        if !matches!(form, macros::RuleForm::Legacy) && !self.graph.requests_feature("decl_macro") {
            return Err(self.error(
                site.file,
                span.start,
                "macro declarations require the decl_macro feature",
                None,
            ));
        }
        if let Some(&(offset, group)) = self.source_builtins.attributes.get(&site) {
            if !self.graph.requests_feature("rustc_attrs") {
                return Err(self.error(
                    site.file,
                    offset,
                    "builtin macro declaration requires the `rustc_attrs` feature",
                    None,
                ));
            }
            let spelling = if let Some(group) = group {
                let mut parts = file.arena.forest.group_contents(group);
                let name = parts.next().filter(|(_, tree)| {
                    matches!(
                        tree.kind,
                        crate::token_tree::TreeKind::Leaf(TokenKind::Identifier)
                    )
                });
                let Some((_, name)) = name else {
                    return Err(self.error(
                        site.file,
                        offset,
                        "expected one builtin macro name",
                        None,
                    ));
                };
                if parts.peek().is_some() && !derive_helper_arguments(file, parts) {
                    return Err(self.error(
                        site.file,
                        offset,
                        "invalid source builtin macro helper attributes",
                        None,
                    ));
                }
                file.source.spelling(name.span)
            } else {
                self.graph.names.get(name)
            };
            let builtin = match spelling {
                "pattern_type" => SourceBuiltin::PatternType,
                "derive" => SourceBuiltin::Derive,
                "Clone" => SourceBuiltin::DeriveClone,
                "Copy" => SourceBuiltin::DeriveCopy,
                "core_panic" => SourceBuiltin::CorePanic,
                "std_panic" => SourceBuiltin::StdPanic,
                "unreachable" => SourceBuiltin::Unreachable,
                "cfg_select" => SourceBuiltin::CfgSelect,
                _ => Builtin::from_name(spelling)
                    .map(SourceBuiltin::Standard)
                    .or_else(|| {
                        FormatMode::ALL
                            .into_iter()
                            .find(|mode| mode.name() == spelling)
                            .map(SourceBuiltin::Formatting)
                    })
                    .or_else(|| {
                        ADDITIONAL_BUILTINS
                            .iter()
                            .position(|&name| name == spelling)
                            .and_then(|index| u8::try_from(index).ok())
                            .map(SourceBuiltin::Declared)
                    })
                    .ok_or_else(|| {
                        self.error(
                            site.file,
                            offset,
                            format!("unsupported source builtin macro `{spelling}`"),
                            None,
                        )
                    })?,
            };
            let selected = match client_builtin_crate(builtin.wire()) {
                Some(provider) => self.client_builtin_provider(provider),
                None => self.graph.source_provider(),
            };
            if !selected {
                return Err(self.error(
                    site.file,
                    offset,
                    "builtin macro must come from the selected source provider",
                    None,
                ));
            }
            if builtin.derive() {
                let valid = if let macros::RuleForm::Single(group) = form {
                    let mut tokens = file.arena.forest.group_contents(group);
                    tokens.eat(&file.source, TokenKind::Punctuation, "$")
                        && tokens.next().is_some_and(|(_, token)| {
                            token
                                .lexed()
                                .is_some_and(|lexed| lexed.token.kind == TokenKind::Identifier)
                        })
                        && tokens.eat(&file.source, TokenKind::Punctuation, ":")
                        && tokens.eat(&file.source, TokenKind::Identifier, "item")
                        && tokens.next().is_none()
                } else {
                    false
                };
                if !valid {
                    return Err(self.error(
                        site.file,
                        offset,
                        "builtin derive requires one item parameter",
                        None,
                    ));
                }
            }
            let binding = &mut self.source_builtins.declarations[builtin.wire() as usize - 1];
            if binding.replace(site).is_some() {
                return Err(self.error(site.file, offset, "duplicate source builtin macro", None));
            }
            self.expansion.attributes.entry(site).or_default().builtin = Some(builtin);
            return Ok((
                MacroKind::SourceBuiltin {
                    site,
                    span,
                    builtin,
                },
                None,
            ));
        }
        let edition = self.expansion.origin_edition(
            self.graph,
            Location {
                file: site.file,
                offset: span.start,
            },
        );
        let (rules, legacy_or_patterns) = MacroDefinition::compile(
            &file.source,
            &file.arena.forest,
            (file.arena.captures[capture as usize].start, form, edition),
            span,
            name,
            &mut self.graph.names,
        )
        .map_err(|error| self.diagnostic(site.file, error, None))?;
        self.expansion
            .legacy_or_patterns
            .extend(legacy_or_patterns.into_iter().map(|at| (site.file, at)));
        for feature in rules.metavar_features() {
            if !self.graph.requests_feature(feature) {
                return Err(self.error(
                    site.file,
                    span.start,
                    format!("macro metavariable expression requires the `{feature}` feature"),
                    None,
                ));
            }
        }
        let attrs = self.expansion.macro_attributes(site).unwrap_or_default();
        let kind = MacroKind::Declarative {
            site,
            span: rules.span,
            rule_count: u32::try_from(rules.rule_count())?,
            local_inner: attrs.local_inner,
            opaque_items: self.graph.has_source_sysroot()
                && attrs
                    .opaque_items
                    .unwrap_or(!matches!(form, macros::RuleForm::Legacy)),
        };
        Ok((kind, Some(Box::new(rules))))
    }

    pub(super) fn source_builtin(
        &mut self,
        task: Task,
        context: Context,
        capture: u32,
        builtin: SourceBuiltin,
    ) -> ExpandResult<(NodeId, Vec<MacroEvent>)> {
        match builtin {
            SourceBuiltin::PatternType => self.pattern_type(task, context, capture),
            SourceBuiltin::CorePanic | SourceBuiltin::StdPanic | SourceBuiltin::Unreachable => {
                let offset = self.expansion.calls[context as usize - 1].original.start;
                let edition = self.expansion.origin_edition(
                    self.graph,
                    Location {
                        file: task.site.file,
                        offset,
                    },
                );
                let old = edition < crate::edition::Edition::E2021;
                let target = match (builtin, old) {
                    (SourceBuiltin::Unreachable, true) => "unreachable_2015",
                    (SourceBuiltin::Unreachable, false) => "unreachable_2021",
                    (_, true) => "panic_2015",
                    (_, false) => "panic_2021",
                };
                self.forward_panic(task, context, capture, target)
            }
            SourceBuiltin::CfgSelect => self.cfg_select(task, context, capture),
            SourceBuiltin::Standard(builtin) => self.builtin(task, context, capture, builtin),
            SourceBuiltin::Formatting(_) => {
                unreachable!("formatting inputs require eager expansion")
            }
            SourceBuiltin::Declared(_) => Err(self.error(
                task.site.file,
                self.expansion.calls[context as usize - 1].original.start,
                format!("unsupported source builtin expansion `{}`", builtin.name()),
                Some(context),
            )),
            _ => Err(self.error(
                task.site.file,
                self.expansion.calls[context as usize - 1].original.start,
                "builtin derive requires derive attribute syntax",
                Some(context),
            )),
        }
    }

    fn pattern_type(
        &mut self,
        task: Task,
        context: Context,
        capture: u32,
    ) -> ExpandResult<(NodeId, Vec<MacroEvent>)> {
        let file_id = task.site.file;
        let file = self.graph.modules.file(file_id);
        let offset = file.span(task.site.node).start;
        let error = |message| self.error(file_id, offset, message, Some(context));
        if task.grammar != MacroSite::Type {
            return Err(error("pattern type macro requires type position"));
        }
        if !self.graph.requests_feature("pattern_types")
            && !self
                .expansion
                .permits_feature(file_id, offset, "pattern_types")
        {
            return Err(error("pattern types require the `pattern_types` feature"));
        }
        let range = file.arena.captures[capture as usize].clone();
        let forest = &file.arena.forest;
        let group = forest.nodes[range.start as usize].span;
        let span = Span {
            start: group.start + 1,
            end: group.end - 1,
        };
        self.tokens.clear();
        self.tokens
            .extend(forest.classified(range.start + 1..range.end));
        self.expansion.calls[context as usize - 1].generated = span;
        self.parse_output(
            Task {
                grammar: MacroSite::PatternType,
                ..task
            },
            context,
            span,
        )
    }
}

fn derive_helper_arguments(file: &load::File, mut parts: crate::token_tree::Siblings<'_>) -> bool {
    use crate::token_tree::{Delimiter, TreeKind};
    if !parts.eat(&file.source, TokenKind::Punctuation, ",")
        || !parts.eat(&file.source, TokenKind::Identifier, "attributes")
    {
        return false;
    }
    let Some((group, tree)) = parts.next() else {
        return false;
    };
    if !matches!(tree.kind, TreeKind::Group(Delimiter::Paren)) || parts.next().is_some() {
        return false;
    }
    let mut helpers = file.arena.forest.group_contents(group);
    while let Some((_, helper)) = helpers.next() {
        if !matches!(
            helper.kind,
            TreeKind::Leaf(TokenKind::Identifier | TokenKind::RawIdentifier)
        ) || helpers.peek().is_some() && !helpers.eat(&file.source, TokenKind::Punctuation, ",")
        {
            return false;
        }
    }
    true
}
