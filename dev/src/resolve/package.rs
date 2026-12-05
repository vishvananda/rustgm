//! Configured module instances share parsed files while retaining lexical owners.
mod diagnostic_warnings;
use super::{
    names::{NameId, Names},
    unit::{FileId, NodeKey, Unit},
};
use crate::expand::{
    marks::{ExpansionId, ItemContext, LocalContext, Marks, SyntaxContextId},
    stream::Origin,
};
use crate::support::hash::HashMap;
use crate::syntax::{ast::NodeId, token_tree::Span};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ModuleId(pub u32);
pub struct Module {
    /// The crate whose root this module descends from; the host in every
    /// session without bring-up guests.
    pub krate: super::guests::CrateSlot,
    pub implicit_prelude: bool,
    pub parent: Option<ModuleId>,
    pub declaration: Option<NodeKey>,
    pub name: NameId,
    pub file: FileId,
    pub root: NodeId,
}
pub struct Package {
    pub(crate) marks: Marks,
    pub(super) source: Option<Box<super::bindings::Source>>,
    pub(super) library: Option<Box<super::stability::Library>>,
    pub(super) macro_features: super::bindings::policy::MacroFeatures,
    pub(super) runtime_checks: crate::support::runtime_checks::RuntimeCheckConfig,
    pub(super) lint_cap: crate::support::diagnostics::LintCap,
    pub(super) crate_flags: CrateFlags,
    /// Original bytes of the authenticated sources admitted so far, saturating.
    pub(super) admitted_source_bytes: u32,
    pub units: Vec<Unit>,
    pub file_paths: Vec<std::path::PathBuf>,
    pub crate_name: String,
    pub modules: Vec<Module>,
    pub names: Names,
    pub children: HashMap<(ModuleId, NodeKey), ModuleId>,
}

#[derive(Clone, Copy)]
pub(super) struct CrateFlags(u8);
impl CrateFlags {
    pub(super) const fn new(no_std: bool, bootstrap_metadata: bool) -> Self {
        Self((no_std as u8) | ((bootstrap_metadata as u8) << 1))
    }
}
#[derive(Debug)]
pub struct ExpansionTrace {
    pub macro_name: String,
    pub call: crate::expand::stream::Location,
    pub definition: Option<crate::expand::stream::Location>,
}
#[derive(Debug)]
pub struct Warning {
    pub code: crate::support::diagnostics::WarningCode,
    pub diagnostic: Error,
}
/// A frontend diagnostic. It is one pointer, so the results that carry it
/// return in registers; diagnostics are rare and their data lives on the heap.
pub struct Error(Box<ErrorData>);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RetentionNote {
    Complete,
    Budget,
    UnavailableOrigin,
}
#[derive(Debug)]
pub enum DiagnosticFile {
    Source(FileId),
    Imported(String),
    Unlocated,
}
impl DiagnosticFile {
    #[must_use]
    pub const fn source(&self) -> Option<FileId> {
        match self {
            Self::Source(file) => Some(*file),
            _ => None,
        }
    }
}
#[derive(Debug)]
pub struct ErrorData {
    pub file: DiagnosticFile,
    pub span: Span,
    /// The unprojected source position this error was raised at, if any.
    pub(crate) origin: Option<(FileId, u32)>,
    pub message: String,
    pub expansions: Vec<ExpansionTrace>,
    pub(crate) introduction: ExpansionId,
    retained_warnings: Vec<Warning>,
    warning_bytes: usize,
    warning_work: usize,
    warning_limit_note: RetentionNote,
}
impl Error {
    #[must_use]
    pub fn at(file: FileId, offset: u32, message: impl Into<String>) -> Self {
        Self::from(ErrorData {
            file: DiagnosticFile::Source(file),
            span: Span {
                start: offset,
                end: offset,
            },
            origin: Some((file, offset)),
            message: message.into(),
            expansions: Vec::new(),
            introduction: ExpansionId(0),
            retained_warnings: Vec::new(),
            warning_bytes: 0,
            warning_work: 0,
            warning_limit_note: RetentionNote::Complete,
        })
    }
    pub(crate) fn imported(
        location: super::body_origin::ImportedDiagnostic,
        message: impl Into<String>,
    ) -> Self {
        let (label, span) = location.into_parts();
        Self::from(ErrorData {
            file: DiagnosticFile::Imported(label),
            span,
            origin: None,
            message: message.into(),
            expansions: Vec::new(),
            introduction: ExpansionId(0),
            retained_warnings: Vec::new(),
            warning_bytes: 0,
            warning_work: 0,
            warning_limit_note: RetentionNote::Complete,
        })
    }
    pub(crate) fn unlocated(message: impl Into<String>) -> Self {
        Self::from(ErrorData {
            file: DiagnosticFile::Unlocated,
            span: Span { start: 0, end: 0 },
            origin: None,
            message: message.into(),
            expansions: Vec::new(),
            introduction: ExpansionId(0),
            retained_warnings: Vec::new(),
            warning_bytes: 0,
            warning_work: 0,
            warning_limit_note: RetentionNote::Complete,
        })
    }
}
impl From<ErrorData> for Error {
    #[cold]
    fn from(data: ErrorData) -> Self {
        Self(Box::new(data))
    }
}
impl std::ops::Deref for Error {
    type Target = ErrorData;
    fn deref(&self) -> &ErrorData {
        &self.0
    }
}
impl std::ops::DerefMut for Error {
    fn deref_mut(&mut self) -> &mut ErrorData {
        &mut self.0
    }
}
impl std::fmt::Debug for Error {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(output)
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.file {
            DiagnosticFile::Source(file) => write!(
                output,
                "file {}: {}: {}",
                file.0, self.span.start, self.message
            )?,
            DiagnosticFile::Imported(label) => write!(
                output,
                "file {label}: {}: {}",
                self.span.start, self.message
            )?,
            DiagnosticFile::Unlocated => write!(output, "input: {}", self.message)?,
        }
        match self.warning_limit_note {
            RetentionNote::Complete => {}
            RetentionNote::Budget => write!(
                output,
                "\n  note: retained warning work or storage budget exceeded; further warnings unavailable"
            )?,
            RetentionNote::UnavailableOrigin => write!(
                output,
                "\n  note: retained warning source could not be authenticated; further warnings unavailable"
            )?,
        }
        for trace in &self.expansions {
            write!(
                output,
                "\n  in macro {} at file {}: {}",
                trace.macro_name, trace.call.file.0, trace.call.span.start
            )?;
            if let Some(definition) = trace.definition {
                write!(
                    output,
                    "; defined at file {}: {}",
                    definition.file.0, definition.span.start
                )?;
            } else {
                write!(output, "; builtin")?;
            }
        }
        Ok(())
    }
}
impl std::error::Error for Error {}
impl Package {
    #[must_use]
    pub const fn no_std(&self) -> bool {
        self.crate_flags.0 & 1 != 0
    }

    pub(crate) const fn bootstrap_metadata(&self) -> bool {
        self.crate_flags.0 & 2 != 0
    }

    /// Borrow the compiler-controlled CPU baseline from the configuration owner.
    pub(crate) fn target_features() -> impl Iterator<Item = &'static str> {
        crate::expand::config::target_features()
    }
    pub(crate) const fn panic_strategy(&self) -> crate::support::runtime_checks::PanicStrategy {
        self.runtime_checks.panic_strategy()
    }
    pub(crate) fn requested_wide_float(&self, half: bool) -> bool {
        self.macro_features.wide_float(half)
    }
    pub(crate) fn coherence_is_core(&self) -> bool {
        self.macro_features.coherence()
    }
    pub(crate) fn preserves_ub_checks(&self) -> bool {
        self.macro_features.preserve_ub()
    }
    pub(crate) fn requested_cfg_ub_checks(&self) -> bool {
        self.macro_features.cfg_ub()
    }
    /// The crate-level loader attributes this crate publishes, read from its
    /// root, which loading already validated.
    /// # Errors
    /// Propagates a malformed root attribute.
    pub fn loader_flags(&self) -> Result<crate::support::crates::LoaderFlags, &'static str> {
        let Some(unit) = self.units.first() else {
            return Ok(crate::support::crates::LoaderFlags::default());
        };
        let builtins = unit
            .word_attribute(Some(unit.configured.ast.root), "compiler_builtins")
            .map_err(|error| error.message)?;
        let panic = unit
            .word_attribute(Some(unit.configured.ast.root), "panic_runtime")
            .map_err(|error| error.message)?;
        let needs_panic = unit
            .word_attribute(Some(unit.configured.ast.root), "needs_panic_runtime")
            .map_err(|error| error.message)?;
        crate::support::crates::LoaderFlags::from_bits(
            u8::from(builtins) | (u8::from(panic) << 1) | (u8::from(needs_panic) << 2),
        )
    }

    /// Whether the root of some crate of the session, the host's alone in a
    /// session without guests, has the inner word attribute `name`, which
    /// loading validated.
    /// # Errors
    /// Propagates a malformed root attribute or a missing crate root.
    pub fn any_root_word(&self, name: &str) -> Result<bool, &'static str> {
        let members = self.crate_members();
        let host = members.is_empty().then_some(ModuleId(0));
        for root in host
            .into_iter()
            .chain(members.iter().map(|member| member.root))
        {
            let module = self
                .modules
                .get(root.0 as usize)
                .ok_or("crate root module is missing")?;
            let unit = self
                .units
                .get(module.file.0 as usize)
                .ok_or("crate root source is missing")?;
            if unit
                .word_attribute(Some(module.root), name)
                .map_err(|error| error.message)?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The source loader copies this immutable compilation input once.
    #[must_use]
    pub const fn runtime_checks(&self) -> crate::support::runtime_checks::RuntimeCheckConfig {
        self.runtime_checks
    }
    /// Immutable diagnostic input copied by the source loader once per package.
    #[must_use]
    pub const fn lint_cap(&self) -> crate::support::diagnostics::LintCap {
        self.lint_cap
    }
    /// The authenticated input that grants the source lint-policy ledger: the
    /// original bytes of each admitted source identity, counted once. Copied
    /// instances, aliases and expansion output are not admissions.
    pub(crate) const fn admitted_source_bytes(&self) -> usize {
        self.admitted_source_bytes as usize
    }

    pub(crate) fn requested_internal_attributes(&self) -> bool {
        self.macro_features.internal()
    }
    pub(crate) fn requested_unboxed_closures(&self) -> bool {
        self.macro_features.unboxed()
    }
    /// Library requests and completed policy are published only by resolution.
    #[must_use]
    pub fn library_policy(&self) -> Option<&super::stability::Library> {
        self.library.as_deref()
    }

    pub(crate) fn origin(&self, file: FileId, offset: u32) -> Option<Origin> {
        let origins = &self.unit(file).origins;
        // Generated text is appended after the original source, so offsets
        // before the first generated span belong to no expansion.
        if origins
            .first()
            .is_none_or(|origin| offset < origin.generated.start)
        {
            return None;
        }
        let index = origins.partition_point(|origin| {
            origin.generated.end <= offset && origin.generated.start != offset
        });
        origins
            .get(index)
            .filter(|origin| origin.generated.start <= offset && offset <= origin.generated.end)
            .copied()
    }
    /// # Errors
    /// Rejects malformed or excessively deep expansion provenance.
    pub fn syntax_context(&self, file: FileId, offset: u32) -> Result<SyntaxContextId, Error> {
        super::unit::contexts::at(&self.units, file, offset)
    }
    /// # Errors
    /// Rejects missing source provenance or a token context outside this package.
    pub(crate) fn local_context(&self, file: FileId, offset: u32) -> Result<LocalContext, Error> {
        self.marks
            .local(self.syntax_context(file, offset)?)
            .map_err(|message| Error::at(file, offset, message))
    }

    pub(crate) fn item_context(&self, file: FileId, offset: u32) -> Result<ItemContext, Error> {
        self.marks
            .item(self.syntax_context(file, offset)?)
            .map_err(|message| Error::at(file, offset, message))
    }

    /// Read canonical names directly from a parsed path.
    /// # Errors
    /// Rejects malformed path facts, unsupported crate identities and name overflow.
    pub fn path_names(
        &mut self,
        file: super::unit::FileId,
        node: NodeId,
    ) -> Result<(bool, Vec<NameId>), Error> {
        let mut names = Vec::new();
        let absolute = self.path_names_into(file, node, &mut names)?;
        Ok((absolute, names))
    }

    /// Append a path's canonical names to caller-owned scratch storage.
    /// # Errors
    /// Rejects malformed path facts, unsupported crate identities and name overflow.
    pub fn path_names_into(
        &mut self,
        file: super::unit::FileId,
        node: NodeId,
        names: &mut Vec<NameId>,
    ) -> Result<bool, Error> {
        self.append_path(file, node, names)
    }

    #[must_use]
    pub fn unit(&self, file: FileId) -> &Unit {
        &self.units[file.0 as usize]
    }
    /// A name the parser interned, or the span's interned spelling.
    /// # Errors
    /// Rejects invalid source spans and name-arena overflow.
    pub fn parsed_name(
        &mut self,
        file: FileId,
        span: Span,
        parsed: Option<NameId>,
    ) -> Result<NameId, Error> {
        match parsed {
            Some(name) => Ok(name),
            None => self.name(file, span),
        }
    }
    /// # Errors
    /// Rejects invalid source spans and name-arena overflow.
    pub fn name(&mut self, file: FileId, span: Span) -> Result<NameId, Error> {
        let unit = &self.units[file.0 as usize];
        let spelling = unit
            .spelling(span)
            .map_err(|e| Error::at(file, e.offset, e.message))?;
        self.names
            .intern(spelling)
            .map_err(|e| Error::at(file, span.start, e))
    }
    #[must_use]
    pub fn is_descendant(&self, mut module: ModuleId, ancestor: ModuleId) -> bool {
        loop {
            if module == ancestor {
                return true;
            }
            let Some(parent) = self.modules[module.0 as usize].parent else {
                return false;
            };
            module = parent;
        }
    }
}
