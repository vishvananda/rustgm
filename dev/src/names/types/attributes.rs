use crate::literal::{self, Literal, StringKind};
use crate::syntax::configuration::{BodyAttribute, BodyAttributeKind, Inline, Level, MustUse};
use crate::syntax::items::ItemKind;
use std::sync::Arc;

use super::declarations::traits::Assumptions;
use super::store::{CodegenHints, OpaqueId, Shape, array_length};
use crate::names::ModuleId;

use super::{
    Checker, DefId, Error, ExpansionError, FileId, Graph, HashMap, Missing, NonZeroU32, Offset,
    Region, Result, Site, Syntax, Target, TypeId, TypedCrate, Types, UnaryOp, declarations, store,
};

mod documentation;
mod public_items;
mod trait_diagnostic;
pub(super) use trait_diagnostic::describe_type;
pub(super) use trait_diagnostic::{MoveDiagnostics, Options as TraitDiagnostic};
mod lint_levels;
mod opaque_marks;

use lint_levels::{Expectations, Levels};

/// A lint code emitted in `RustGM` diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LintKind {
    UnusedAttributes,
    UnusedMustUse,
    MisplacedDiagnostic,
    UnreachablePatterns,
    MalformedDiagnostic,
    MalformedDiagnosticFormat,
    StaticMutRefs,
    UnsafeOpInUnsafeFn,
    InvalidAtomicOrdering,
    InvalidNullArguments,
    PtrToIntegerTransmute,
    UnreachablePub,
    MissingDocs,
    Deprecated,
    FfiUnwindCalls,
    ImplicitProvenanceCasts,
    UnfulfilledLintExpectations,
    Rust2021IncompatibleOrPatterns,
    OverflowingLiterals,
    MissingDebugImplementations,
    MultipleSupertraitUpcastable,
    InvalidDocAttributes,
    DeprecatedInFuture,
    IneffectiveUnstableTraitImpl,
    BareTraitObjects,
    HiddenGlobReexports,
    EllipsisInclusiveRangePatterns,
    DuplicateMacroAttributes,
    AnonymousParameters,
    DangerousImplicitAutorefs,
    DeadCode,
    UnreachableCode,
    NonCamelCaseTypes,
    LongRunningConstEval,
    PrivateBounds,
    SemicolonInExpressionsFromMacros,
}

impl LintKind {
    const ALL: [Self; 36] = [
        Self::UnusedAttributes,
        Self::UnusedMustUse,
        Self::MisplacedDiagnostic,
        Self::UnreachablePatterns,
        Self::MalformedDiagnostic,
        Self::MalformedDiagnosticFormat,
        Self::StaticMutRefs,
        Self::UnsafeOpInUnsafeFn,
        Self::InvalidAtomicOrdering,
        Self::InvalidNullArguments,
        Self::PtrToIntegerTransmute,
        Self::UnreachablePub,
        Self::MissingDocs,
        Self::Deprecated,
        Self::FfiUnwindCalls,
        Self::ImplicitProvenanceCasts,
        Self::UnfulfilledLintExpectations,
        Self::Rust2021IncompatibleOrPatterns,
        Self::OverflowingLiterals,
        Self::MissingDebugImplementations,
        Self::MultipleSupertraitUpcastable,
        Self::InvalidDocAttributes,
        Self::DeprecatedInFuture,
        Self::IneffectiveUnstableTraitImpl,
        Self::BareTraitObjects,
        Self::HiddenGlobReexports,
        Self::EllipsisInclusiveRangePatterns,
        Self::DuplicateMacroAttributes,
        Self::AnonymousParameters,
        Self::DangerousImplicitAutorefs,
        Self::DeadCode,
        Self::UnreachableCode,
        Self::NonCamelCaseTypes,
        Self::LongRunningConstEval,
        Self::PrivateBounds,
        Self::SemicolonInExpressionsFromMacros,
    ];

    /// Name used by the lint attributes and the diagnostic stream.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::UnusedAttributes => "unused_attributes",
            Self::UnusedMustUse => "unused_must_use",
            Self::MisplacedDiagnostic => "misplaced_diagnostic_attributes",
            Self::UnreachablePatterns => "unreachable_patterns",
            Self::MalformedDiagnostic => "malformed_diagnostic_attributes",
            Self::MalformedDiagnosticFormat => "malformed_diagnostic_format_literals",
            Self::StaticMutRefs => "static_mut_refs",
            Self::UnsafeOpInUnsafeFn => "unsafe_op_in_unsafe_fn",
            Self::InvalidAtomicOrdering => "invalid_atomic_ordering",
            Self::InvalidNullArguments => "invalid_null_arguments",
            Self::PtrToIntegerTransmute => "ptr_to_integer_transmute_in_consts",
            Self::UnreachablePub => "unreachable_pub",
            Self::MissingDocs => "missing_docs",
            Self::Deprecated => "deprecated",
            Self::FfiUnwindCalls => "ffi_unwind_calls",
            Self::ImplicitProvenanceCasts => "implicit_provenance_casts",
            Self::UnfulfilledLintExpectations => "unfulfilled_lint_expectations",
            Self::Rust2021IncompatibleOrPatterns => "rust_2021_incompatible_or_patterns",
            Self::OverflowingLiterals => "overflowing_literals",
            Self::MissingDebugImplementations => "missing_debug_implementations",
            Self::MultipleSupertraitUpcastable => "multiple_supertrait_upcastable",
            Self::InvalidDocAttributes => "invalid_doc_attributes",
            Self::DeprecatedInFuture => "deprecated_in_future",
            Self::IneffectiveUnstableTraitImpl => "ineffective_unstable_trait_impl",
            Self::BareTraitObjects => "bare_trait_objects",
            Self::HiddenGlobReexports => "hidden_glob_reexports",
            Self::EllipsisInclusiveRangePatterns => "ellipsis_inclusive_range_patterns",
            Self::DuplicateMacroAttributes => "duplicate_macro_attributes",
            Self::AnonymousParameters => "anonymous_parameters",
            Self::DeadCode => "dead_code",
            Self::UnreachableCode => "unreachable_code",
            Self::NonCamelCaseTypes => "non_camel_case_types",
            Self::LongRunningConstEval => "long_running_const_eval",
            Self::DangerousImplicitAutorefs => "dangerous_implicit_autorefs",
            Self::PrivateBounds => "private_bounds",
            Self::SemicolonInExpressionsFromMacros => "semicolon_in_expressions_from_macros",
        }
    }

    fn matches(self, name: &str, level: Level) -> bool {
        name == self.name()
            || match name {
                "warnings" => {
                    level == Level::Warn
                        || !matches!(
                            self,
                            Self::StaticMutRefs
                                | Self::UnsafeOpInUnsafeFn
                                | Self::InvalidAtomicOrdering
                                | Self::InvalidNullArguments
                                | Self::MissingDocs
                                | Self::MissingDebugImplementations
                                | Self::MultipleSupertraitUpcastable
                                | Self::DeprecatedInFuture
                                | Self::UnreachablePub
                                | Self::FfiUnwindCalls
                                | Self::ImplicitProvenanceCasts
                                | Self::Rust2021IncompatibleOrPatterns
                                | Self::OverflowingLiterals
                                | Self::IneffectiveUnstableTraitImpl
                                | Self::DangerousImplicitAutorefs
                                | Self::DeadCode
                                | Self::UnreachableCode
                                | Self::NonCamelCaseTypes
                                | Self::LongRunningConstEval
                                | Self::PrivateBounds
                                | Self::SemicolonInExpressionsFromMacros
                        )
                }
                "future_incompatible" => self == Self::SemicolonInExpressionsFromMacros,
                "nonstandard_style" | "bad_style" => self == Self::NonCamelCaseTypes,
                "unused" => matches!(
                    self,
                    Self::UnusedAttributes
                        | Self::UnusedMustUse
                        | Self::DeadCode
                        | Self::UnreachableCode
                ),
                "unknown_or_malformed_diagnostic_attributes" => matches!(
                    self,
                    Self::MisplacedDiagnostic
                        | Self::MalformedDiagnostic
                        | Self::MalformedDiagnosticFormat
                ),
                "rust_2021_compatibility" => matches!(
                    self,
                    Self::Rust2021IncompatibleOrPatterns
                        | Self::BareTraitObjects
                        | Self::EllipsisInclusiveRangePatterns
                ),
                "rust_2018_compatibility" => self == Self::AnonymousParameters,
                _ => false,
            }
    }
}

const NOMINAL_MARK: u8 = 1;
const PROJECTED_MARK: u8 = 2;
const OPAQUE_MARK: u8 = 4;
const CLOSURE_MARK: u8 = 8;

#[derive(Default)]
struct FunctionAttributes {
    inline: Option<(Inline, Offset)>,
    cold: bool,
    must_use: Option<Arc<str>>,
}

#[derive(Default)]
pub(super) struct Attributes {
    functions: HashMap<Site, FunctionAttributes>,
    zero_bindings: Option<Box<HashMap<usize, u64>>>,
    pub(super) caller_tracking: HashMap<Site, Offset>,
    pub(super) inherit_overflow_checks: Option<Box<crate::fasthash::HashSet<Site>>>,
    pub(super) naked: Option<Box<crate::fasthash::HashSet<Site>>>,
    type_marks: HashMap<Site, String>,
    has_trait_marks: bool,
    upcast_lint: bool,
    trait_diagnostics: HashMap<Site, trait_diagnostic::Contract>,
    const_diagnostics: Option<Box<HashMap<Site, trait_diagnostic::Options>>>,
    pub(super) move_diagnostics: Option<Box<MoveDiagnostics>>,
    rustc_attrs: Option<bool>,
    inhabited: super::inhabitation::Inhabitation,
    marked: HashMap<TypeId, u8>,
    opaque_marks: Option<Box<opaque_marks::Marks>>,
    type_work: Vec<TypeId>,
    queries: Vec<(TypeId, bool)>,
    levels: Vec<Vec<(Offset, Option<Levels>)>>,
    file_levels: Vec<Levels>,
    expectations: Option<Box<Expectations>>,
    site_warnings: Option<Box<crate::fasthash::HashSet<(Site, LintKind)>>>,
    public_reach: Option<Vec<bool>>,
    pub(super) warnings: Vec<Warning>,
}

pub(crate) struct Warning {
    lint: LintKind,
    diagnostic: ExpansionError,
}

impl std::fmt::Display for Warning {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "warning[{}]: {}", self.lint.name(), self.diagnostic)
    }
}

impl Warning {
    pub(crate) fn code(&self) -> LintKind {
        self.lint
    }

    /// The warning's message and position.
    pub(crate) fn diagnostic(&self) -> &ExpansionError {
        &self.diagnostic
    }

    pub(crate) fn write_all(warnings: &[Self], out: impl std::io::Write) -> std::io::Result<()> {
        use std::io::{BufWriter, Write};
        if warnings.is_empty() {
            return Ok(());
        }
        let mut out = BufWriter::new(out);
        for warning in warnings {
            writeln!(out, "{warning}")?;
        }
        out.flush()
    }
}

impl Attributes {
    fn overflowing_literal(
        &mut self,
        graph: &Graph,
        site: Site,
        message: &'static str,
    ) -> Result<()> {
        let at = graph.modules.file(site.file).span(site.node).start;
        let levels = self.levels_at(graph, site.file, at);
        self.lint(
            graph,
            site.file,
            at,
            LintKind::OverflowingLiterals,
            levels,
            message,
        )
    }

    pub(super) fn codegen_hints(&self, source: Site) -> CodegenHints {
        let Some(attributes) = self.functions.get(&source) else {
            return CodegenHints::default();
        };
        let inline = match attributes.inline {
            Some((Inline::Hint, _)) => CodegenHints::INLINE,
            Some((Inline::Always, _)) => CodegenHints::ALWAYS,
            Some((Inline::Never, _)) => CodegenHints::NEVER,
            _ => 0,
        };
        CodegenHints(inline | (u8::from(attributes.cold) * CodegenHints::COLD))
    }

    pub(super) fn always_inline(&self, source: Site) -> Option<Offset> {
        match self.functions.get(&source)?.inline {
            Some((Inline::Always, offset)) => Some(offset),
            _ => None,
        }
    }

    pub(super) fn check(graph: &Graph) -> Result<Self> {
        let mut defaults = Levels::DEFAULT;
        if graph.source_options.lint_profile == crate::names::LintProfile::Rustc {
            defaults.set(LintKind::NonCamelCaseTypes, Level::Warn);
            defaults.set(LintKind::PrivateBounds, Level::Warn);
        }
        if graph.edition() < crate::edition::Edition::E2024 {
            defaults.set(LintKind::StaticMutRefs, Level::Warn);
            defaults.set(LintKind::UnsafeOpInUnsafeFn, Level::Allow);
        }
        for (name, level) in &graph.source_options.lint_levels {
            for lint in LintKind::ALL {
                let current = defaults[lint as usize];
                if current != Level::Forbid && lint.matches(name, current) {
                    defaults.set(lint, *level);
                }
            }
        }
        let mut result = Self {
            levels: (0..graph.modules.files.len()).map(|_| Vec::new()).collect(),
            file_levels: vec![defaults; graph.modules.files.len()],
            upcast_lint: defaults[LintKind::MultipleSupertraitUpcastable as usize] != Level::Allow,
            ..Self::default()
        };
        let mut parents = vec![None; graph.modules.files.len()];
        for module in &graph.modules.records {
            if let Some(site) = module.declaration
                && site.file != module.file
            {
                parents[module.file.index()] = Some(site);
            }
        }
        let mut entries = Vec::new();
        let mut stack = Vec::new();
        let mut primitive_modules = crate::fasthash::HashSet::default();
        for (index, file) in graph.modules.files.iter().enumerate() {
            let id = FileId::new(index);
            let inherited = parents[index].map_or(defaults, |site| {
                result.levels_at(
                    graph,
                    site.file,
                    graph.modules.file(site.file).span(site.node).start,
                )
            });
            let fallback = if index == 0 || parents[index].is_some() {
                inherited
            } else {
                result.levels_at(graph, FileId::new(0), 0)
            };
            result.file_levels[index] = fallback;
            entries.clear();
            entries.extend(
                file.configuration
                    .body_attributes
                    .iter()
                    .filter(|&&(_, attr)| {
                        !matches!(
                            attr.kind,
                            BodyAttributeKind::WordPath { .. } | BodyAttributeKind::Linkage(..)
                        )
                    })
                    .copied(),
            );
            entries.sort_by_key(|&(owner, _)| {
                let span = file.span(owner);
                (
                    span.start,
                    std::cmp::Reverse(span.end),
                    std::cmp::Reverse(owner.index()),
                )
            });
            for attrs in entries.chunk_by(|left, right| left.0 == right.0) {
                let owner = attrs[0].0;
                let Some(node) = file.unwrap(owner) else {
                    continue;
                };
                let span = file.span(owner);
                while stack.last().is_some_and(|&(end, _)| end <= span.start) {
                    let (end, _) = stack.pop().ok_or(Missing("stack entry"))?;
                    let new = stack.last().map(|&(_, levels)| levels);
                    result.levels[index].push((end, new));
                }
                let previous = stack.last().map_or_else(
                    || result.levels_at(graph, id, span.start),
                    |&(_, levels)| levels,
                );
                let mut levels = previous;
                let mut expected = None;
                for &(_, attr) in attrs {
                    result.apply_level(graph, id, (&mut levels, &mut expected), attr)?;
                }
                if let Some(state) = expected {
                    result
                        .expectations
                        .as_mut()
                        .ok_or(Missing("expectations"))?
                        .publish(&mut levels, state)?;
                }
                if levels != previous {
                    result.upcast_lint |=
                        levels[LintKind::MultipleSupertraitUpcastable as usize] != Level::Allow;
                    stack.push((span.end, levels));
                    result.levels[index].push((span.start, Some(levels)));
                }
                let site = Site { file: id, node };
                for &(_, attr) in attrs {
                    let levels = if graph.source_options.cap_lints {
                        Levels::ALLOW
                    } else {
                        levels
                    };
                    if let BodyAttributeKind::PrimitiveDocumentation { value, name_value } =
                        attr.kind
                    {
                        Self::check_primitive_documentation(
                            graph,
                            site,
                            attr,
                            (value, name_value),
                            &mut primitive_modules,
                        )?;
                        continue;
                    }
                    result.check_attribute(graph, site, levels, attr)?;
                }
            }
            while let Some((end, _)) = stack.pop() {
                let new = stack.last().map(|&(_, levels)| levels);
                result.levels[index].push((end, new));
            }
        }
        let lint = LintKind::Rust2021IncompatibleOrPatterns;
        for &(file, at) in &graph
            .expansion
            .as_ref()
            .ok_or(Missing("macro expansion state"))?
            .legacy_or_patterns
        {
            result.lint(
                graph,
                file,
                at,
                lint,
                result.levels_at(graph, file, at),
                "use pat_param for a single alternative in a pre-2021 macro matcher",
            )?;
        }
        for &(file, at) in &graph
            .expansion
            .as_ref()
            .ok_or(Missing("macro expansion state"))?
            .duplicate_test_attributes
        {
            let levels = result.levels_at(graph, file, at);
            result.lint(
                graph,
                file,
                at,
                LintKind::DuplicateMacroAttributes,
                levels,
                "duplicated test attribute",
            )?;
        }
        for &(file, at) in &graph
            .expansion
            .as_ref()
            .ok_or(Missing("macro expansion state"))?
            .expression_macro_semicolons
        {
            let levels = result.levels_at(graph, file, at);
            result.lint(
                graph,
                file,
                at,
                LintKind::SemicolonInExpressionsFromMacros,
                levels,
                "trailing semicolon in macro used in expression position",
            )?;
        }
        result.check_deprecation(graph)?;
        for &(site, namespace) in &graph.hidden_glob_reexports {
            let at = graph.modules.file(site.file).span(site.node).start;
            let levels = result.levels_at(graph, site.file, at);
            result.lint(
                graph,
                site.file,
                at,
                LintKind::HiddenGlobReexports,
                levels,
                format!(
                    "private item shadows public glob reexport in the {} namespace",
                    namespace.label()
                ),
            )?;
        }
        Ok(result)
    }

    fn check_deprecation(&mut self, graph: &Graph) -> Result<()> {
        if graph.source_options.cap_lints || !graph.has_policies() {
            return Ok(());
        }
        for (site, at, def) in graph
            .expansion
            .as_ref()
            .ok_or(Missing("macro expansion state"))?
            .macro_uses(graph)
        {
            if let Some(policy) = graph.deprecation(def) {
                self.deprecated_use(graph, site.file, at, policy, true)?;
            }
        }
        let mut enclosing_deprecation = Vec::new();
        if graph.api_policies.keys().any(|&def| {
            graph.def(def).kind == crate::names::Kind::Module && graph.deprecation(def).is_some()
        }) {
            enclosing_deprecation.reserve(graph.modules.records.len());
            for module in &graph.modules.records {
                let local = module
                    .definition
                    .filter(|&def| graph.deprecation(def).is_some());
                enclosing_deprecation.push(local.or_else(|| {
                    module
                        .parent
                        .and_then(|parent| enclosing_deprecation[parent.index()])
                }));
            }
        }
        let deprecation_origin =
            |module: ModuleId| enclosing_deprecation.get(module.index()).copied().flatten();
        let imports = graph.imports.iter().flat_map(|import| {
            let (_, module) = import.site_and_module(graph);
            import
                .resolved_targets()
                .map(move |(site, def)| (site, def, module))
        });
        let references = graph
            .references
            .iter()
            .filter_map(|reference| match reference.target {
                Target::Def(def) => {
                    Some((reference.site, def, graph.scope(reference.scope).module))
                }
                _ => None,
            });
        let mut reported = crate::fasthash::HashSet::default();
        for (site, def, module) in imports.chain(references) {
            let owner = if graph.deprecation(def).is_some() {
                Some(def)
            } else {
                deprecation_origin(graph.scope(graph.def(def).scope).module)
            };
            let Some(owner) = owner.filter(|&owner| Some(owner) != deprecation_origin(module))
            else {
                continue;
            };
            let policy = graph
                .deprecation(owner)
                .ok_or(Missing("deprecation policy"))?;
            let file = site.file;
            let at = graph.modules.file(file).span(site.node).start;
            if !reported.insert((file, at, policy)) {
                continue;
            }
            self.deprecated_use(graph, file, at, policy, false)?;
        }
        Ok(())
    }

    fn deprecated_use(
        &mut self,
        graph: &Graph,
        file: FileId,
        at: Offset,
        (note, scheduled): (&str, bool),
        macro_call: bool,
    ) -> Result<()> {
        if graph
            .expansion
            .as_ref()
            .is_some_and(|expansion| expansion.generated_by_derive(file, at))
        {
            return Ok(());
        }
        let levels = self.levels_at(graph, file, at);
        let (lint, message) = match (scheduled, macro_call) {
            (true, true) => (
                LintKind::DeprecatedInFuture,
                "use of macro scheduled for deprecation",
            ),
            (true, false) => (
                LintKind::DeprecatedInFuture,
                "use of declaration scheduled for deprecation",
            ),
            (false, true) => (LintKind::Deprecated, "use of deprecated macro"),
            (false, false) => (LintKind::Deprecated, "use of deprecated declaration"),
        };
        if levels[lint as usize] == Level::Allow {
            return Ok(());
        }
        let detail = if note.is_empty() { message } else { note };
        let message = format!("{message}: {detail}");
        self.lint(graph, file, at, lint, levels, message)
    }

    pub(super) fn deprecated_associated_item(
        &mut self,
        graph: &Graph,
        site: Site,
        method: DefId,
    ) -> Result<()> {
        let Some(policy) = graph.deprecation(method) else {
            return Ok(());
        };
        if graph.source_options.cap_lints {
            return Ok(());
        }
        let at = graph.modules.file(site.file).span(site.node).start;
        let lint = if policy.1 {
            LintKind::DeprecatedInFuture
        } else {
            LintKind::Deprecated
        };
        if self.levels_at(graph, site.file, at)[lint as usize] != Level::Allow
            && self
                .site_warnings
                .get_or_insert_with(Box::default)
                .insert((site, lint))
        {
            self.deprecated_use(graph, site.file, at, policy, false)?;
        }
        Ok(())
    }

    fn levels_at(&self, graph: &Graph, mut file: FileId, mut at: Offset) -> Levels {
        loop {
            let entries = &self.levels[file.index()];
            let end = entries.partition_point(|&(start, _)| start <= at);
            if let Some(levels) = end.checked_sub(1).and_then(|i| entries[i].1) {
                return levels;
            }
            let Some(caller) = graph
                .expansion
                .as_ref()
                .and_then(|expansion| expansion.invocation_at(file, at))
            else {
                return self.file_levels[file.index()];
            };
            (file, at) = caller;
        }
    }

    fn apply_level(
        &mut self,
        graph: &Graph,
        id: FileId,
        (levels, expected): (&mut Levels, &mut Option<lint_levels::Bindings>),
        attr: BodyAttribute,
    ) -> Result<()> {
        let BodyAttributeKind::Lint(level, group) = attr.kind else {
            return Ok(());
        };
        let capped = graph.source_options.cap_lints;
        let error = |message| Self::diagnostic(graph, id, attr.offset, message);
        if attr.unsafe_wrapped {
            return Err(error(if capped {
                "capped lint attributes cannot use unsafe wrappers"
            } else {
                "lint attributes cannot use unsafe wrappers"
            }));
        }
        let group =
            group.ok_or_else(|| error("lint attribute requires a parenthesized lint list"))?;
        let malformed_path = || {
            error(if capped {
                "capped lint attribute has malformed path arguments"
            } else if level == Level::Expect {
                "unsupported lint expectation requires an implemented lint producer"
            } else {
                "lint attribute has malformed path arguments"
            })
        };
        let file = graph.modules.file(id);
        let name = |token: &crate::token_tree::Tree| {
            let token = token.lexed()?.token;
            crate::identifier::name_in(
                token.kind,
                file.source.spelling(token.span),
                file.source.token_edition(token.span.start),
            )
        };
        let mut terms = file.arena.forest.group_contents(group);
        let first = self
            .expectations
            .as_ref()
            .map_or(0, |records| records.len());
        while let Some((_, token)) = terms.next() {
            use crate::lexer::Kind::Punctuation;

            let word = name(token).ok_or_else(|| {
                if capped {
                    error("capped lint attribute requires an identifier path")
                } else {
                    malformed_path()
                }
            })?;

            if word == "reason" && terms.eat(&file.source, Punctuation, "=") {
                let reason = terms
                    .next()
                    .and_then(|(id, _)| crate::names::source_bindings::string_value(file, id))
                    .ok_or_else(|| error("attribute requires a string literal"))?;
                terms.eat(&file.source, Punctuation, ",");
                if terms.peek().is_some() {
                    return Err(error("lint reason must be the last argument"));
                }
                if let Some(expectations) = &mut self.expectations {
                    expectations.reason(first, reason);
                }
                break;
            }
            let qualified = terms.eat(&file.source, Punctuation, "::");
            if qualified {
                if terms.next().and_then(|(_, token)| name(token)).is_none() {
                    return Err(malformed_path());
                }
                if capped
                    && !matches!(
                        word,
                        "clippy"
                            | "rustfmt"
                            | "rustdoc"
                            | "rustc"
                            | "rust_analyzer"
                            | "miri"
                            | "diagnostic"
                    )
                {
                    return Err(error("unregistered tool in capped lint attribute"));
                }
            }
            if terms.peek().is_some() && !terms.eat(&file.source, Punctuation, ",") {
                return Err(malformed_path());
            }
            if !qualified && !capped {
                let at = if level == Level::Expect
                    && graph.source_options.lint_profile == crate::names::LintProfile::Rustc
                {
                    token.span.start
                } else {
                    attr.offset
                };
                self.apply_lint_name(graph, id, (levels, expected), at, level, word)?;
            }
        }
        Ok(())
    }

    fn apply_lint_name(
        &mut self,
        graph: &Graph,
        file: FileId,
        (levels, expected): (&mut Levels, &mut Option<lint_levels::Bindings>),
        at: Offset,
        level: Level,
        name: &str,
    ) -> Result<()> {
        let mut named_lints = 0;
        for lint in LintKind::ALL {
            let old = levels[lint as usize];
            if lint.matches(name, old) {
                let unsafe_lint =
                    matches!(lint, LintKind::StaticMutRefs | LintKind::UnsafeOpInUnsafeFn);
                if old == Level::Forbid && level != Level::Forbid {
                    if unsafe_lint && level == Level::Deny {
                        continue;
                    }
                    return Err(Self::diagnostic(
                        graph,
                        file,
                        at,
                        if lint == LintKind::UnreachablePatterns {
                            "forbidden unreachable pattern lint cannot be weakened".into()
                        } else if lint == LintKind::InvalidAtomicOrdering {
                            "forbidden atomic ordering lint cannot be weakened".into()
                        } else if unsafe_lint {
                            "forbidden unsafe lint cannot be weakened".into()
                        } else {
                            format!("forbidden {} lint cannot be weakened", lint.name())
                        },
                    ));
                }
                named_lints |= 1 << lint as u8;
                if level != Level::Expect || lint != LintKind::UnfulfilledLintExpectations {
                    levels.set(lint, level);
                }
            }
        }
        if level == Level::Expect {
            if named_lints == 0 {
                return Err(Self::diagnostic(
                    graph,
                    file,
                    at,
                    "unsupported lint expectation requires an implemented lint producer",
                ));
            }
            self.expectations.get_or_insert_with(Box::default).record(
                *levels,
                expected,
                (file, at),
                named_lints,
            )?;
        }
        Ok(())
    }

    fn check_attribute(
        &mut self,
        graph: &Graph,
        site: Site,
        levels: Levels,
        attr: BodyAttribute,
    ) -> Result<()> {
        use BodyAttributeKind::{
            Bench, DiagnosticDirective, Documentation, InheritOverflowChecks, Inline, MustUse,
            Naked, Test, TestCase, TrackCaller, TraitDiagnostic,
        };

        let fail = |message| Self::diagnostic(graph, site.file, attr.offset, message);
        let item = if let Syntax::Item(id, _) = graph.syntax(site) {
            Some(&graph.modules.file(site.file).arena.items.records[id.0 as usize].kind)
        } else {
            None
        };
        let function = matches!(item, Some(ItemKind::Function { .. }));
        let lint = |this: &mut Self, lint, message| {
            this.lint(graph, site.file, attr.offset, lint, levels, message)
        };

        match attr.kind {
            Test { .. } if attr.unsafe_wrapped => Err(fail("test is not an unsafe attribute")),
            Test { word: false } => Err(fail("test attribute requires word syntax")),
            Test { .. } if matches!(item, Some(ItemKind::MacroInvocation(_))) => lint(
                self,
                LintKind::UnusedAttributes,
                "test attribute is unused on a macro invocation",
            ),
            Test { .. } => Err(fail("test attribute requires a free function")),
            Bench if !graph.requests_feature("test") => {
                Err(fail("bench requires the test feature"))
            }
            TestCase if !graph.requests_feature("custom_test_frameworks") => Err(fail(
                "test_case requires the custom_test_frameworks feature",
            )),
            Naked { word } => {
                if !word
                    || !attr.unsafe_wrapped
                    || !matches!(item, Some(ItemKind::Function { body: Some(_), .. }))
                {
                    return Err(fail("unsafe(naked) requires a function definition"));
                }
                if !self.naked.get_or_insert_with(Box::default).insert(site) {
                    return Err(fail("duplicate naked attribute"));
                }
                Ok(())
            }
            TrackCaller { word } => {
                if !word || attr.unsafe_wrapped {
                    return Err(fail("track_caller requires a word attribute"));
                }
                if !function {
                    return Err(fail("track_caller requires a function"));
                }
                self.caller_tracking.entry(site).or_insert(attr.offset);
                Ok(())
            }
            InheritOverflowChecks => {
                // On a function or a closure expression.
                self.inherit_overflow_checks
                    .get_or_insert_with(Box::default)
                    .insert(site);
                Ok(())
            }
            BodyAttributeKind::Cold => {
                if !attr.unsafe_wrapped
                    && (function || matches!(graph.syntax(site), Syntax::Closure { .. }))
                {
                    self.functions.entry(site).or_default().cold = true;
                }
                Ok(())
            }
            Inline(_) if attr.unsafe_wrapped => {
                Err(fail("inline attribute cannot use an unsafe wrapper"))
            }
            Inline(self::Inline::Invalid) => {
                Err(fail("inline attribute requires exactly always or never"))
            }
            Inline(_) if !function && !matches!(graph.syntax(site), Syntax::Closure { .. }) => {
                lint(
                    self,
                    LintKind::UnusedAttributes,
                    "inline attribute requires a function body",
                )
            }
            Inline(_) if matches!(item, Some(ItemKind::Function { body: None, .. })) => lint(
                self,
                LintKind::UnusedAttributes,
                "inline attribute on a function without a body has no effect",
            ),
            Inline(hint) => {
                let entry = self.functions.entry(site).or_default();
                if entry.inline.is_some() {
                    lint(
                        self,
                        LintKind::UnusedAttributes,
                        "duplicate inline attribute",
                    )
                } else {
                    entry.inline = Some((hint, attr.offset));
                    Ok(())
                }
            }
            MustUse(_) if attr.unsafe_wrapped => {
                Err(fail("must_use attribute cannot use an unsafe wrapper"))
            }
            MustUse(self::MustUse::InvalidForm) => Err(fail(
                "must_use attribute requires no arguments or one string literal message",
            )),
            MustUse(self::MustUse::InvalidString) => {
                Err(fail("must_use message requires a string literal"))
            }
            MustUse(form)
                if function
                    || matches!(
                        item,
                        Some(ItemKind::Struct(..) | ItemKind::Enum(..) | ItemKind::Trait { .. })
                    ) =>
            {
                let duplicate = if function {
                    self.functions
                        .get(&site)
                        .is_some_and(|attributes| attributes.must_use.is_some())
                } else {
                    self.type_marks.contains_key(&site)
                };
                if duplicate {
                    return lint(
                        self,
                        LintKind::UnusedAttributes,
                        "duplicate must_use attribute",
                    );
                }
                let message = match form {
                    self::MustUse::Word => String::new(),
                    self::MustUse::String(token) => {
                        let file = graph.modules.file(site.file);
                        let token = file.arena.forest.nodes[token as usize]
                            .lexed()
                            .ok_or(Missing("lexed attribute token"))?;
                        match literal::decode(&file.source, token) {
                            Ok(Some(Literal::String(StringKind::Utf8, message))) => {
                                String::from_utf8(message.into_owned()).map_err(|_| {
                                    Missing("valid UTF-8 in a decoded string literal")
                                })?
                            }
                            _ => return Err(fail("must_use message requires a string literal")),
                        }
                    }
                    _ => unreachable!(),
                };
                if function {
                    self.functions.entry(site).or_default().must_use = Some(message.into());
                } else {
                    self.type_marks.insert(site, message);
                    self.has_trait_marks |= matches!(item, Some(ItemKind::Trait { .. }));
                }
                Ok(())
            }
            TraitDiagnostic { internal, .. } if !matches!(item, Some(ItemKind::Trait { .. })) => {
                if internal {
                    lint(
                        self,
                        LintKind::UnusedAttributes,
                        "rustc_on_unimplemented requires a trait owner",
                    )
                } else {
                    lint(
                        self,
                        LintKind::MisplacedDiagnostic,
                        "diagnostic::on_unimplemented requires a trait owner",
                    )
                }
            }
            TraitDiagnostic {
                internal,
                group,
                name,
            } => self.trait_diagnostic(
                graph,
                site,
                levels,
                (attr.offset, name),
                internal,
                group.map(NonZeroU32::get),
            ),
            DiagnosticDirective(kind, group) => {
                self.check_diagnostic_directive(graph, site, levels, attr, kind, group)
            }
            Documentation { group, end } => {
                self.check_documentation(graph, site, levels, attr, (group, end))
            }
            _ => Ok(()),
        }
    }

    pub(super) fn has_type_marks(&self) -> bool {
        !self.type_marks.is_empty()
    }

    pub(super) fn checks_projected_discard(
        &mut self,
        graph: &Graph,
        typed: &TypedCrate,
        site: Site,
        ty: TypeId,
    ) -> bool {
        self.has_trait_marks
            && typed.types.contains_projection(ty)
            && self.levels_at(
                graph,
                site.file,
                graph.modules.file(site.file).span(site.node).start,
            )[LintKind::UnusedMustUse as usize]
                != Level::Allow
            && self.mark_kinds(typed, ty) & PROJECTED_MARK != 0
    }

    pub(super) fn inherit_trait_marks(
        &mut self,
        graph: &Graph,
        traits: &declarations::traits::TraitTable,
    ) {
        if !self
            .functions
            .values()
            .any(|attrs| attrs.must_use.is_some())
        {
            return;
        }
        for method in traits
            .methods
            .iter()
            .filter(|m| m.declaration != m.selected)
        {
            let Some(declaration) = graph.def(method.declaration).site else {
                continue;
            };
            let Some(mark) = self
                .functions
                .get(&declaration)
                .and_then(|attrs| attrs.must_use.clone())
            else {
                continue;
            };
            let Some(selected) = graph.def(method.selected).site else {
                continue;
            };
            self.functions.entry(selected).or_default().must_use = Some(mark);
        }
    }

    pub(super) fn discard_type(
        &mut self,
        graph: &Graph,
        typed: &TypedCrate,
        module: ModuleId,
        site: Site,
        (ty, contracts): (TypeId, Option<&Assumptions>),
    ) -> Result<()> {
        let at = graph.modules.file(site.file).span(site.node).start;
        let levels = self.levels_at(graph, site.file, at);
        if levels[LintKind::UnusedMustUse as usize] == Level::Allow
            || self.mark_kinds(typed, ty) == 0
            || !self.inhabited.contains(graph, typed, module, ty)
        {
            return Ok(());
        }
        self.type_work.push(ty);
        while let Some(ty) = self.type_work.pop() {
            match typed.types.get(ty) {
                Shape::Tuple(list) => self.type_work.extend(
                    typed
                        .types
                        .lists
                        .get(list)
                        .iter()
                        .rev()
                        .copied()
                        .filter(|ty| self.marked[ty] != 0),
                ),
                Shape::Array(element, length)
                    if array_length(length) != 0 && self.marked[&element] != 0 =>
                {
                    self.type_work.push(element);
                }
                Shape::Aggregate(_, id, _, _) => {
                    self.discard_bound(
                        graph,
                        site.file,
                        at,
                        levels,
                        typed.aggregates.nominals[id as usize].source,
                    )?;
                }
                Shape::Projection(..) => {
                    if let Some(bound) = contracts
                        .into_iter()
                        .flat_map(|contracts| contracts.for_subject(ty))
                        .filter_map(|goal| graph.def(goal.definition).site)
                        .find(|source| self.type_marks.contains_key(source))
                    {
                        self.discard_bound(graph, site.file, at, levels, bound)?;
                    }
                }
                Shape::Opaque(id, ..) => {
                    if let Some(bound) = self.opaque_discard_mark(graph, typed, id) {
                        self.discard_bound(graph, site.file, at, levels, bound)?;
                    }
                }
                Shape::Closure(..) => self.lint(
                    graph,
                    site.file,
                    at,
                    LintKind::UnusedMustUse,
                    levels,
                    "unused closure that must be used",
                )?,
                _ => {}
            }
        }
        Ok(())
    }

    fn discard_bound(
        &mut self,
        graph: &Graph,
        file: FileId,
        at: Offset,
        levels: Levels,
        bound: Site,
    ) -> Result<()> {
        let Some(message) = self.type_marks.get(&bound) else {
            return Ok(());
        };
        let message = if message.is_empty() {
            String::from("unused must_use result")
        } else {
            format!("unused must_use result: {message}")
        };
        self.lint(graph, file, at, LintKind::UnusedMustUse, levels, message)
    }

    fn mark_kinds(&mut self, typed: &TypedCrate, ty: TypeId) -> u8 {
        self.queries.push((ty, false));
        while let Some((ty, complete)) = self.queries.pop() {
            if self.marked.contains_key(&ty) {
                continue;
            }
            let found = match typed.types.get(ty) {
                Shape::Aggregate(_, id, _, _) => {
                    let source = typed.aggregates.nominals[id as usize].source;
                    u8::from(self.type_marks.contains_key(&source)) * NOMINAL_MARK
                }
                // Only the ability to carry a mark is structural. The
                // applicable result contract is scoped to the discard.
                Shape::Projection(..) => u8::from(self.has_trait_marks) * PROJECTED_MARK,
                Shape::Opaque(..) => u8::from(self.has_trait_marks) * OPAQUE_MARK,
                Shape::Closure(..) => CLOSURE_MARK,
                Shape::Tuple(list) => {
                    let children = typed.types.lists.get(list);
                    if complete {
                        children.iter().fold(0, |kinds, ty| kinds | self.marked[ty])
                    } else {
                        self.queries.push((ty, true));
                        self.queries.extend(children.iter().map(|&ty| (ty, false)));
                        continue;
                    }
                }
                Shape::Array(element, length) if array_length(length) != 0 => {
                    if let Some(&marked) = self.marked.get(&element) {
                        marked
                    } else {
                        self.queries.extend([(ty, true), (element, false)]);
                        continue;
                    }
                }
                _ => 0,
            };
            self.marked.insert(ty, found);
        }
        self.marked[&ty]
    }

    pub(super) fn long_running_const_eval(
        &mut self,
        graph: &Graph,
        site: Site,
        turn: Site,
    ) -> Result<()> {
        // The constant owns the lint level, even when execution has
        // reached a loop or call in a different function.
        let at = graph.modules.file(site.file).span(site.node).start;
        let lint = LintKind::LongRunningConstEval;
        if self
            .site_warnings
            .get_or_insert_with(Box::default)
            .insert((site, lint))
        {
            self.lint(
                graph,
                turn.file,
                graph.modules.file(turn.file).span(turn.node).start,
                lint,
                self.levels_at(graph, site.file, at),
                "constant evaluation is taking a long time",
            )?;
        }
        Ok(())
    }

    pub(super) fn unreachable_code(&mut self, graph: &Graph, site: Site, tail: bool) -> Result<()> {
        let at = graph.modules.file(site.file).span(site.node).start;
        let levels = self.levels_at(graph, site.file, at);
        self.lint(
            graph,
            site.file,
            at,
            LintKind::UnreachableCode,
            levels,
            if tail {
                "unreachable expression"
            } else {
                "unreachable statement"
            },
        )
    }

    pub(super) fn unreachable_pattern(&mut self, graph: &Graph, site: Site) -> Result<()> {
        let at = graph.modules.file(site.file).span(site.node).start;
        let levels = self.levels_at(graph, site.file, at);
        self.lint(
            graph,
            site.file,
            at,
            LintKind::UnreachablePatterns,
            levels,
            "unreachable pattern",
        )
    }

    pub(super) fn mutable_static_reference(&mut self, graph: &Graph, site: Site) -> Result<()> {
        let at = graph.modules.file(site.file).span(site.node).start;
        let levels = self.levels_at(graph, site.file, at);
        let message = if levels[LintKind::StaticMutRefs as usize] == Level::Warn {
            "creating a reference to a mutable static is discouraged"
        } else {
            "references to mutable statics are denied in edition 2024"
        };
        self.unsafe_lint(graph, site, (at, levels), LintKind::StaticMutRefs, message)
    }

    pub(super) fn unsafe_operation(&mut self, graph: &Graph, site: Site) -> Result<()> {
        let at = graph.modules.file(site.file).span(site.node).start;
        let levels = self.levels_at(graph, site.file, at);
        self.unsafe_lint(
            graph,
            site,
            (at, levels),
            LintKind::UnsafeOpInUnsafeFn,
            "unsafe operation in unsafe function requires an explicit unsafe block",
        )
    }

    pub(super) fn invalid_atomic_ordering(&mut self, graph: &Graph, site: Site) -> Result<()> {
        let at = graph.modules.file(site.file).span(site.node).start;
        let levels = self.levels_at(graph, site.file, at);
        self.unsafe_lint(
            graph,
            site,
            (at, levels),
            LintKind::InvalidAtomicOrdering,
            "invalid atomic ordering for this operation",
        )
    }

    pub(super) fn invalid_null_argument(&mut self, graph: &Graph, site: Site) -> Result<()> {
        let at = graph.modules.file(site.file).span(site.node).start;
        let levels = self.levels_at(graph, site.file, at);
        self.unsafe_lint(
            graph,
            site,
            (at, levels),
            LintKind::InvalidNullArguments,
            "invalid null pointer in arguments (through a cast or binding)",
        )
    }

    pub(super) fn record_zero_binding(&mut self, binding: DefId) {
        let index = binding.index();
        let word = self
            .zero_bindings
            .get_or_insert_with(Box::default)
            .entry(index / 64)
            .or_default();
        *word |= 1 << (index % 64);
    }

    pub(super) fn binding_is_zero(&self, binding: DefId) -> bool {
        let index = binding.index();
        self.zero_bindings
            .as_ref()
            .and_then(|words| words.get(&(index / 64)))
            .is_some_and(|word| word & (1 << (index % 64)) != 0)
    }

    pub(super) fn ptr_to_integer_transmute(&mut self, graph: &Graph, site: Site) -> Result<()> {
        let at = graph.modules.file(site.file).span(site.node).start;
        let levels = self.levels_at(graph, site.file, at);
        self.unsafe_lint(
            graph,
            site,
            (at, levels),
            LintKind::PtrToIntegerTransmute,
            "pointers cannot be transmuted to integers during const evaluation",
        )
    }

    pub(super) fn implicit_provenance_cast(
        &mut self,
        graph: &Graph,
        site: Site,
        exposes: bool,
    ) -> Result<()> {
        let at = graph.modules.file(site.file).span(site.node).start;
        let levels = self.levels_at(graph, site.file, at);
        self.unsafe_lint(
            graph,
            site,
            (at, levels),
            LintKind::ImplicitProvenanceCasts,
            if exposes {
                "pointer-to-integer cast uses exposed provenance"
            } else {
                "integer-to-pointer cast uses exposed provenance"
            },
        )
    }

    pub(super) fn complete_expectations(&mut self, graph: &Graph) -> Result<()> {
        let Some(expectations) = self.expectations.take() else {
            return Ok(());
        };
        for (file, at, self_expectation, reason) in expectations.unfulfilled() {
            let levels = self.levels_at(graph, file, at);
            let mut message = String::from("this lint expectation is unfulfilled");
            if let Some(reason) = reason {
                message.push_str(": ");
                message.push_str(reason);
            }
            if self_expectation {
                message.push_str("; unfulfilled_lint_expectations cannot be expected");
            }
            self.lint(
                graph,
                file,
                at,
                LintKind::UnfulfilledLintExpectations,
                levels,
                message,
            )?;
        }
        Ok(())
    }

    fn unsafe_lint(
        &mut self,
        graph: &Graph,
        site: Site,
        (at, levels): (Offset, Levels),
        lint: LintKind,
        message: &'static str,
    ) -> Result<()> {
        if levels[lint as usize] == Level::Warn
            && !self
                .site_warnings
                .get_or_insert_with(Default::default)
                .insert((site, lint))
        {
            return Ok(());
        }
        self.lint(graph, site.file, at, lint, levels, message)
    }

    pub(super) fn ffi_unwind_call(
        &mut self,
        graph: &Graph,
        site: Site,
        direct: bool,
    ) -> Result<()> {
        let at = graph.modules.file(site.file).span(site.node).start;
        let levels = self.levels_at(graph, site.file, at);
        let message = if direct {
            "call to foreign function with FFI-unwind ABI"
        } else {
            "call to function pointer with FFI-unwind ABI"
        };
        self.unsafe_lint(graph, site, (at, levels), LintKind::FfiUnwindCalls, message)
    }

    pub(super) fn discard(
        &mut self,
        graph: &Graph,
        references: &HashMap<Site, DefId>,
        original: Site,
    ) -> Result<()> {
        let mut value = original;
        while let Syntax::Group(inner)
        | Syntax::Attributed(_, _, inner)
        | Syntax::Block(_, _, Some(inner))
        | Syntax::Expansion(_, Some(inner))
        | Syntax::Label(_, inner) = graph.syntax(value)
        {
            value = value.child(inner);
        }
        let at = graph.modules.file(original.file).span(original.node).start;
        let levels = self.levels_at(graph, original.file, at);
        if levels[LintKind::UnusedMustUse as usize] == Level::Allow {
            return Ok(());
        }
        let callee = match graph.syntax(value) {
            Syntax::Call(callee, _) => {
                let mut callee = value.child(callee);
                while let Syntax::Group(inner) | Syntax::Attributed(_, _, inner) =
                    graph.syntax(callee)
                {
                    callee = callee.child(inner);
                }
                Some(callee)
            }
            Syntax::MethodCall(..) | Syntax::GenericMethodCall(..) => Some(value),
            _ => None,
        };
        let detail = match graph.syntax(value) {
            _ if let Some(callee) = callee => {
                let Some(def) = references.get(&callee).map(|&def| graph.def(def)) else {
                    return Ok(());
                };
                let Some(message) = def
                    .site
                    .filter(|_| def.kind == super::super::Kind::Function)
                    .and_then(|site| self.functions.get(&site)?.must_use.as_deref())
                else {
                    return Ok(());
                };
                if !message.is_empty() {
                    return self.lint(
                        graph,
                        original.file,
                        at,
                        LintKind::UnusedMustUse,
                        levels,
                        format!("unused must_use result: {message}"),
                    );
                }
                "unused must_use result"
            }
            Syntax::Unary(UnaryOp::Borrow | UnaryOp::BorrowMut, _) => {
                "unused borrow that must be used"
            }
            Syntax::Unary(UnaryOp::Negate | UnaryOp::Not, _) => {
                "unused operation that must be used"
            }
            Syntax::Binary(op, _, _) if op.kind.precedence() != crate::syntax::ASSIGNMENT => {
                "unused operation that must be used"
            }
            _ => return Ok(()),
        };
        self.lint(
            graph,
            original.file,
            at,
            LintKind::UnusedMustUse,
            levels,
            detail,
        )
    }

    fn lint(
        &mut self,
        graph: &Graph,
        file: FileId,
        at: Offset,
        lint: LintKind,
        levels: Levels,
        message: impl Into<String>,
    ) -> Result<()> {
        let level = match levels[lint as usize] {
            _ if graph.source_options.cap_lints => Level::Allow,
            Level::Deny | Level::Forbid if graph.source_options.lint_cap == Some(Level::Warn) => {
                Level::Warn
            }
            level => level,
        };
        match level {
            Level::Allow => Ok(()),
            Level::Expect => {
                if let Some(expectations) = &mut self.expectations {
                    expectations.fulfill(levels, lint)?;
                }
                Ok(())
            }
            Level::Warn => {
                self.warnings.push(Warning {
                    lint,
                    diagnostic: Self::diagnostic(graph, file, at, message),
                });
                Ok(())
            }
            Level::Deny | Level::Forbid => Err(Self::diagnostic(graph, file, at, message)),
        }
    }

    fn diagnostic(
        graph: &Graph,
        file: FileId,
        at: Offset,
        message: impl Into<String>,
    ) -> ExpansionError {
        let error = Error::new(file, at, message);
        if let Some(expansion) = &graph.expansion {
            expansion.diagnostic(graph, error, None)
        } else {
            error.into()
        }
    }
}

impl Checker<'_> {
    pub(super) fn lint_raw_autoref(&mut self, site: Site) -> Result<()> {
        let graph = self.graph;
        let at = self.span(site).start;
        if let Some(attributes) = &mut self.attributes {
            let levels = attributes.levels_at(graph, site.file, at);
            attributes.unsafe_lint(
                graph,
                site,
                (at, levels),
                LintKind::DangerousImplicitAutorefs,
                "implicit autoref creates a reference to the dereference of a raw pointer",
            )?;
        }
        Ok(())
    }

    pub(super) fn lint_anonymous_parameter(&mut self, site: Site, at: Offset) -> Result<()> {
        if let Some(attributes) = &mut self.attributes {
            let graph = self.graph;
            let levels = attributes.levels_at(graph, site.file, at);
            attributes.unsafe_lint(
                graph,
                site,
                (at, levels),
                LintKind::AnonymousParameters,
                "anonymous trait parameters are deprecated, use an explicit `_:` pattern",
            )?;
        }
        Ok(())
    }

    pub(super) fn lint_range_ellipsis(&mut self, site: Site, at: Offset) -> Result<()> {
        if let Some(attributes) = &mut self.attributes {
            let graph = self.graph;
            let levels = attributes.levels_at(graph, site.file, at);
            attributes.unsafe_lint(
                graph,
                site,
                (at, levels),
                LintKind::EllipsisInclusiveRangePatterns,
                "`...` range patterns are deprecated, use `..=`",
            )?;
        }
        Ok(())
    }
    pub(super) fn lint_bare_trait_object(&mut self, site: Site) -> Result<()> {
        let graph = self.graph;
        let file = graph.modules.file(site.file);
        let at = file.span(site.node).start;
        if graph.edition_at(site.file, at) >= crate::edition::Edition::E2021 {
            return Err(self.error(site, "trait object types require `dyn` in this edition"));
        }
        if let Some(attributes) = &mut self.attributes {
            let levels = attributes.levels_at(graph, site.file, at);
            attributes.unsafe_lint(
                graph,
                site,
                (at, levels),
                LintKind::BareTraitObjects,
                "trait objects without an explicit `dyn` are deprecated",
            )?;
        }
        Ok(())
    }

    pub(super) fn lint_unstable_impl_header(
        &mut self,
        site: Site,
        goal: super::declarations::traits::Application,
        at: Offset,
    ) -> Result<()> {
        let graph = self.graph;
        let Some(attributes) = &self.attributes else {
            return Ok(());
        };
        if graph.source_options.cap_lints {
            return Ok(());
        }
        let lint = LintKind::IneffectiveUnstableTraitImpl;
        let levels = attributes.levels_at(graph, site.file, at);
        if levels[lint as usize] == Level::Allow || self.impl_header_has_unstable_input(site, goal)
        {
            return Ok(());
        }
        self.attributes
            .as_mut()
            .ok_or(Missing("checked attributes"))?
            .lint(
                graph,
                site.file,
                at,
                lint,
                levels,
                "unstable annotation has no effect on an impl of stable types and a stable trait",
            )
    }

    pub(super) fn overflowing_literal(&mut self, site: Site, message: &'static str) -> Result<()> {
        match &mut self.attributes {
            Some(attributes) => attributes.overflowing_literal(self.graph, site, message),
            None => Err(self.error(site, message)),
        }
    }
}
