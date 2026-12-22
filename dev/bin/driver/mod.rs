mod counts;
mod crate_options;
mod graph_stdout;
mod library;
mod metadata_options;
mod procedural;
mod rustc;
mod source_graph;
mod target_census;

use crate::fasthash::{HashMap, HashSet};
use crate::{
    ast_output, cfg, edition, literal_output, macros, names, source, syntax, token_output,
    tree_output,
};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use edition::Edition;
use source::{Diagnostic, Source, SourceError};

struct Invocation {
    mode: Mode,
    count: bool,
    object_opt: Option<u32>,
    object_view: bool,
    edition: Edition,
    source: Option<OsString>,
    output: Option<OsString>,
    crate_name: Option<String>,
    library_identity: Option<names::LibraryIdentity>,
    source_core: bool,
    source_graph: source_graph::Guests,
    source_options: names::SourceOptions,
    metadata: metadata_options::Options,
    procedural: procedural::Options,
}

enum Mode {
    Tokens,
    Literals,
    Ast,
    CrateAst(cfg::Options),
    TokenTrees(cfg::Options),
    Names(cfg::Options),
    Expanded(cfg::Options),
    ExpandedCrate(cfg::Options),
    Types(cfg::Options),
    Semantics(cfg::Options, names::SemanticView),
    BodyIr(cfg::Options),
    LowIr(cfg::Options),
    Constants(cfg::Options),
    Layouts(cfg::Options),
    Patterns(cfg::Options),
    Ownership(cfg::Options),
    Regions(cfg::Options),
    Loans(cfg::Options),
    Unimplemented,
}

impl Mode {
    fn select(name: &[u8]) -> Result<Self, Failure> {
        if name.is_empty() || !name.iter().all(|&b| b.is_ascii_lowercase() || b == b'-') {
            return Err(Failure::Usage("invalid compiler mode"));
        }
        let selected = match name {
            b"tokens" => Mode::Tokens,
            b"literals" => Mode::Literals,
            b"ast" => Mode::Ast,
            b"crate-ast" => Mode::CrateAst(cfg::Options::default()),
            b"names" => Mode::Names(cfg::Options::default()),
            b"expanded" => Mode::Expanded(cfg::Options::default()),
            b"expanded-crate" => Mode::ExpandedCrate(cfg::Options::expansion_view()),
            b"types" => Mode::Types(cfg::Options::default()),
            b"semantics" => Mode::Semantics(cfg::Options::default(), names::SemanticView::Crate),
            b"trait-semantics" => {
                Mode::Semantics(cfg::Options::default(), names::SemanticView::Trait)
            }
            b"generic-semantics" => {
                Mode::Semantics(cfg::Options::default(), names::SemanticView::Generic)
            }
            b"body-ir" => Mode::BodyIr(cfg::Options::default()),
            b"lowir" | b"object" => Mode::LowIr(cfg::Options::default()),
            b"constants" => Mode::Constants(cfg::Options::default()),
            b"layouts" => Mode::Layouts(cfg::Options::default()),
            b"patterns" => Mode::Patterns(cfg::Options::default()),
            b"ownership" => Mode::Ownership(cfg::Options::default()),
            b"regions" => Mode::Regions(cfg::Options::default()),
            b"loans" => Mode::Loans(cfg::Options::default()),
            b"token-trees" => Mode::TokenTrees(cfg::Options::default()),
            _ => Mode::Unimplemented,
        };
        Ok(selected)
    }

    fn emit(&self, source: &Source, output: impl Write) -> io::Result<Option<Diagnostic>> {
        match self {
            Self::Tokens => token_output::emit(source, output),
            Self::Literals => literal_output::emit(source, output),
            Self::Ast => ast_output::emit(source, output),
            Self::CrateAst(options) => ast_output::emit_crate(source, options, output),
            Self::TokenTrees(options) => tree_output::emit(source, options, output),
            Self::Names(_)
            | Self::Expanded(_)
            | Self::ExpandedCrate(_)
            | Self::Types(_)
            | Self::Semantics(..)
            | Self::BodyIr(_)
            | Self::LowIr(_)
            | Self::Constants(_)
            | Self::Layouts(_)
            | Self::Patterns(_)
            | Self::Ownership(_)
            | Self::Regions(_)
            | Self::Loans(_)
            | Self::Unimplemented => {
                unreachable!()
            }
        }
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Tokens => "tokens",
            Self::Literals => "literals",
            Self::Ast => "AST",
            Self::CrateAst(_) => "crate AST",
            Self::TokenTrees(_) => "token trees",
            Self::Names(_) => "names",
            Self::Expanded(_) => "expanded",
            Self::ExpandedCrate(_) => "expanded crate",
            Self::Types(_) => "types",
            Self::Semantics(_, names::SemanticView::Crate) => "semantics",
            Self::Semantics(_, names::SemanticView::Trait) => "trait semantics",
            Self::Semantics(_, names::SemanticView::Generic) => "generic semantics",
            Self::BodyIr(_) => "body IR",
            Self::LowIr(_) => "LowIR",
            Self::Constants(_) => "constants",
            Self::Layouts(_) => "layouts",
            Self::Patterns(_) => "patterns",
            Self::Ownership(_) => "ownership",
            Self::Regions(_) => "regions",
            Self::Loans(_) => "loans",
            Self::Unimplemented => unreachable!(),
        }
    }
}

enum Failure {
    Usage(&'static str),
    UnknownOption(String),
    Unimplemented,
    Read(io::Error),
    Metadata(String),
    MetadataVersion(&'static str),
    Write(&'static str, io::Error),
    Source(SourceError),
    Diagnostic(Diagnostic),
    Names(names::Error),
    Expansion(names::ExpansionError),
    SourceUnit(String, names::ExpansionError),
    TargetCensus(PathBuf),
}

impl Failure {
    /// An absent compiler fact: it must never qualify a negative source test.
    fn is_internal(&self) -> bool {
        match self {
            Self::Names(error) => error.is_internal(),
            Self::Write(_, error) => {
                matches!(error.get_ref(), Some(cause) if cause.is::<crate::source::Missing>())
            }
            Self::SourceUnit(_, error) | Self::Expansion(error) => error.is_internal(),
            _ => false,
        }
    }

    fn macro_analysis(error: macros::AnalysisError) -> Self {
        match error {
            macros::AnalysisError::Source(error) => Self::Diagnostic(error),
            macros::AnalysisError::Missing(fact) => {
                Self::Names(crate::source::Missing(fact).into())
            }
        }
    }
}

#[derive(Default)]
enum Render {
    #[default]
    Listing,
    Count,
    Object,
}

impl Render {
    fn object_level(
        &self,
        no_text_fallback: bool,
        level: Option<u32>,
    ) -> Result<Option<u32>, Failure> {
        if matches!(self, Self::Object) {
            return Ok(Some(level.unwrap_or_default()));
        }
        if no_text_fallback {
            return Err(Failure::Usage("--no-text-fallback requires --emit-object"));
        }
        if level.is_some() {
            return Err(Failure::Usage("--object-opt-level requires --emit-object"));
        }
        Ok(None)
    }
}

type LintSetting = (Box<str>, syntax::configuration::Level);

#[derive(Default)]
struct Arguments {
    mode: Option<Mode>,
    render: Render,
    no_text_fallback: bool,
    object_opt: Option<u32>,
    object_view: bool,
    edition: Option<Edition>,
    source: Option<OsString>,
    output: Option<OsString>,
    cfg_args: Vec<OsString>,
    crates: crate_options::Options,
    source_graph: source_graph::Guests,
    panic_unwind: Option<bool>,
    cap_lints: bool,
    overflow_checks: Option<bool>,
    lint_levels: Vec<LintSetting>,
    metadata: metadata_options::Options,
    procedural: procedural::Options,
}

impl Arguments {
    fn read(&mut self, mut args: impl Iterator<Item = OsString>) -> Result<(), Failure> {
        while let Some(arg) = args.next() {
            let bytes = arg.as_encoded_bytes();
            if let Some(name) = bytes
                .strip_prefix(b"--emit-")
                .or_else(|| bytes.strip_prefix(b"--count-"))
            {
                let selected = Mode::select(name)?;
                self.render = match (bytes.starts_with(b"--count-"), name) {
                    (true, b"object") => return Err(Failure::Usage("objects have no count view")),
                    (true, _) => Render::Count,
                    (false, b"object") => Render::Object,
                    (false, _) => Render::Listing,
                };
                if self.mode.replace(selected).is_some() {
                    return Err(Failure::Usage("expected one compiler mode"));
                }
            } else if bytes == b"--no-text-fallback" {
                // Object emission always requires a live backend. The bridge
                // qualification uses this flag to require that contract.
                if self.no_text_fallback {
                    return Err(Failure::Usage("duplicate --no-text-fallback"));
                }
                self.no_text_fallback = true;
            } else if let Some(level) = bytes.strip_prefix(b"--object-opt-level=") {
                self.object_opt = Some(parse_object_level(level, self.object_opt)?);
            } else if bytes == b"--cfg" {
                self.cfg_args.push(
                    args.next()
                        .ok_or(Failure::Usage("expected an option after --cfg"))?,
                );
            } else if bytes == b"--cap-lints" {
                if args.next().as_deref() != Some(std::ffi::OsStr::new("allow")) {
                    return Err(Failure::Usage(
                        "unsupported lint cap, expected allow after --cap-lints",
                    ));
                }
                self.cap_lints = true;
            } else if bytes == b"--cap-lints=allow" {
                self.cap_lints = true;
            } else if bytes == b"--object-view" {
                if self.object_view {
                    return Err(Failure::Usage("duplicate --object-view"));
                }
                self.object_view = true;
            } else if let Some(value) = bytes.strip_prefix(b"--overflow-checks=") {
                let checks = match value {
                    b"yes" => true,
                    b"no" => false,
                    _ => return Err(Failure::Usage("expected --overflow-checks=yes or no")),
                };
                if self.overflow_checks.replace(checks).is_some() {
                    return Err(Failure::Usage("duplicate --overflow-checks"));
                }
            } else if bytes == b"--ub-checks=no" {
                // UB checks use the fixed course setting.
            } else if let Some((name, level)) = lint_option(bytes)? {
                self.lint_levels.push((name, level));
            } else if let Some(strategy) = bytes.strip_prefix(b"--panic=") {
                let unwind = match strategy {
                    b"abort" => false,
                    b"unwind" => true,
                    _ => return Err(Failure::Usage("invalid panic strategy")),
                };
                if self.panic_unwind.replace(unwind).is_some() {
                    return Err(Failure::Usage("expected one panic strategy"));
                }
            } else if self.crates.parse(bytes, &mut args)?
                || self.metadata.parse(bytes, &mut args)?
                || self.source_graph.parse(bytes, &mut args)?
                || self.procedural.parse(bytes, &mut args)?
            {
                // The owning option group consumed its operands.
            } else if let Some(value) = bytes.strip_prefix(b"--edition=") {
                // The course CLI takes the last selection. Interpret all cfg
                // arguments with that edition after parsing the full command.
                self.edition =
                    Some(Edition::parse(value).ok_or_else(|| {
                        Failure::UnknownOption(arg.to_string_lossy().into_owned())
                    })?);
            } else if bytes == b"-o" {
                let path = args
                    .next()
                    .ok_or(Failure::Usage("expected an output path after -o"))?;
                if self.output.replace(path).is_some() {
                    return Err(Failure::Usage("expected at most one -o option"));
                }
            } else if bytes == b"-" || !bytes.starts_with(b"-") {
                if self.source.replace(arg).is_some() {
                    return Err(Failure::Usage("expected at most one source path"));
                }
            } else {
                return Err(Failure::Usage("unrecognized option"));
            }
        }

        Ok(())
    }
}

impl Invocation {
    fn parse(args: impl Iterator<Item = OsString>) -> Result<Self, Failure> {
        let mut arguments = Arguments::default();
        arguments.read(args)?;
        Self::configure(arguments)
    }

    fn configure(arguments: Arguments) -> Result<Self, Failure> {
        let Arguments {
            mode,
            render,
            no_text_fallback,
            object_opt,
            object_view,
            edition,
            source,
            output,
            cfg_args,
            crates,
            mut source_graph,
            panic_unwind,
            cap_lints,
            overflow_checks,
            lint_levels,
            metadata,
            procedural,
        } = arguments;
        // The course's checked arithmetic default is independent of
        // exposing the unstable cfg(overflow_checks) predicate.
        let arithmetic = if overflow_checks == Some(false) {
            names::Arithmetic::Wrapping
        } else {
            names::Arithmetic::Checked
        };
        let overflow_checks = overflow_checks.unwrap_or_default();
        let count = matches!(render, Render::Count);
        let edition = edition.unwrap_or_default();
        let source_core = crates.source_core.is_some();
        let mode = Self::configure_mode(
            mode,
            edition,
            cfg_args,
            source_core,
            overflow_checks,
            panic_unwind,
        )?;
        let interface = procedural.interface(&mode)?;
        let unwind = panic_unwind.unwrap_or_default();
        let mut source_options = names::SourceOptions {
            cap_lints,
            overflow_checks,
            arithmetic,
            unwind,
            lint_levels: lint_levels.into_boxed_slice(),
            contract_limits: metadata.source_contract,
            ..names::SourceOptions::default()
        };
        let library_identity = crates.configure(
            &mode,
            interface,
            !source_graph.is_empty(),
            &mut source_options,
        )?;
        let lowir = matches!(mode, Mode::LowIr(_));
        if object_view && !(lowir && matches!(render, Render::Listing) && !source_graph.present()) {
            return Err(Failure::Usage(
                "--object-view requires a single --emit-lowir unit",
            ));
        }
        if count
            && (interface
                || source_graph.present()
                || metadata.output.is_some()
                || metadata.native_links.is_some()
                || metadata.target_census.path().is_some())
        {
            return Err(Failure::Usage(
                "counts require a single crate without artifact outputs",
            ));
        }
        metadata.validate_target_census(lowir && source_core && !interface && output.is_none())?;
        if source_graph.present() {
            if !(lowir || interface)
                || !source_core
                || crates.library && metadata.target_census.path().is_none()
                || !metadata.validates_source_graph()
            {
                return Err(Failure::Usage(
                    "source guests require a source core program without external metadata",
                ));
            }
            source_graph.validate(
                crates.crate_name.as_deref().unwrap_or_default(),
                edition,
                overflow_checks,
                unwind,
                &procedural.selected,
            )?;
        }
        source_graph.validate_macro_crate(procedural.crate_name.as_deref(), interface)?;
        metadata.validate(
            lowir || interface,
            crates.library,
            matches!(mode, Mode::Names(_)),
        )?;
        if metadata.output.is_some() {
            crates.validate_export_edition(edition)?;
        }
        Ok(Self {
            mode,
            count,
            object_opt: render.object_level(no_text_fallback, object_opt)?,
            object_view,
            edition,
            source,
            output,
            crate_name: crates.crate_name,
            library_identity,
            source_core,
            source_graph,
            source_options,
            metadata,
            procedural,
        })
    }

    fn configure_mode(
        mode: Option<Mode>,
        edition: Edition,
        cfg_args: Vec<OsString>,
        source_core: bool,
        overflow_checks: bool,
        panic_unwind: Option<bool>,
    ) -> Result<Mode, Failure> {
        let mut mode = mode.ok_or(Failure::Usage("expected a compiler mode"))?;
        if matches!(mode, Mode::Unimplemented) {
            return Err(Failure::Unimplemented);
        }
        if !cfg_args.is_empty() && matches!(mode, Mode::Tokens | Mode::Literals | Mode::Ast) {
            return Err(Failure::Usage(
                "--cfg requires a configurable compiler mode",
            ));
        }
        if let Some(unwind) = panic_unwind {
            match &mut mode {
                Mode::Types(cfg) => {
                    cfg.enable_body_attributes();
                    cfg.unwind = unwind;
                }
                Mode::LowIr(cfg)
                | Mode::ExpandedCrate(cfg)
                | Mode::Semantics(cfg, _)
                | Mode::BodyIr(cfg)
                | Mode::Constants(cfg)
                | Mode::Layouts(cfg)
                | Mode::Patterns(cfg)
                | Mode::Ownership(cfg)
                | Mode::Loans(cfg)
                | Mode::Regions(cfg) => cfg.unwind = unwind,
                _ => {
                    return Err(Failure::Usage(
                        "panic strategy requires a semantic compiler mode",
                    ));
                }
            }
        }
        if let Mode::BodyIr(options)
        | Mode::LowIr(options)
        | Mode::Constants(options)
        | Mode::Layouts(options)
        | Mode::Patterns(options)
        | Mode::Ownership(options)
        | Mode::Loans(options)
        | Mode::Regions(options)
        | Mode::Semantics(options, _) = &mut mode
        {
            options.enable_body_attributes();
        }
        if source_core && let Mode::Types(options) = &mut mode {
            options.enable_body_attributes();
        }
        match &mut mode {
            Mode::TokenTrees(options) | Mode::CrateAst(options) | Mode::Names(options) => {
                options.overflow_checks = overflow_checks;
                for arg in cfg_args {
                    options.define(arg, edition).map_err(Failure::Usage)?;
                }
            }
            Mode::Expanded(options)
            | Mode::ExpandedCrate(options)
            | Mode::Types(options)
            | Mode::Semantics(options, _)
            | Mode::BodyIr(options)
            | Mode::LowIr(options)
            | Mode::Constants(options)
            | Mode::Layouts(options)
            | Mode::Patterns(options)
            | Mode::Ownership(options)
            | Mode::Loans(options)
            | Mode::Regions(options) => {
                options.overflow_checks = overflow_checks;
                for arg in cfg_args {
                    options
                        .define_expansion(arg, edition)
                        .map_err(Failure::Usage)?;
                }
            }
            _ => {}
        }
        Ok(mode)
    }

    fn run(
        self,
        files: &dyn SourceFiles,
        emit: impl FnOnce(names::ObjectWriter, u32, Option<&Path>) -> io::Result<()>,
    ) -> Result<(), Failure> {
        if !self.source_graph.is_empty() {
            self.validate_roots(files)?;
        }
        if self.procedural.interface_output.is_some() {
            return self.run_proc_macro_interface(files);
        }
        if !self.source_graph.is_empty() {
            return self.run_source_graph(files, emit);
        }
        if let Mode::Names(options)
        | Mode::ExpandedCrate(options)
        | Mode::Types(options)
        | Mode::Semantics(options, _)
        | Mode::BodyIr(options)
        | Mode::LowIr(options)
        | Mode::Constants(options)
        | Mode::Layouts(options)
        | Mode::Patterns(options)
        | Mode::Ownership(options)
        | Mode::Loans(options)
        | Mode::Regions(options) = &self.mode
        {
            return self.run_names(options, files, emit);
        }
        let bytes = match self.source.as_deref() {
            Some(path) if path != "-" => files.read(Path::new(path)),
            _ => {
                let mut bytes = Vec::new();
                io::stdin().lock().read_to_end(&mut bytes).map(|_| bytes)
            }
        }
        .map_err(Failure::Read)?;
        let source = Source::from_bytes_in(bytes, self.edition).map_err(Failure::Source)?;
        if self.count {
            return self.syntax_counts(&source);
        }
        let write_error = |error| Failure::Write(self.mode.name(), error);
        if let Mode::Expanded(options) = &self.mode {
            let expanded = macros::analyze(&source, options).map_err(Failure::macro_analysis)?;
            return match self.output {
                Some(path) => expanded.write(&source, File::create(path).map_err(write_error)?),
                None => expanded.write(&source, io::stdout().lock()),
            }
            .map_err(write_error);
        }
        let outcome = match self.output {
            Some(path) => {
                let file = File::create(path).map_err(write_error)?;
                self.mode.emit(&source, file)
            }
            None => self.mode.emit(&source, io::stdout().lock()),
        }
        .map_err(write_error)?;
        match outcome {
            Some(error) => Err(Failure::Diagnostic(error)),
            None => Ok(()),
        }
    }

    fn listing(&self, write: impl FnOnce(&mut dyn Write) -> io::Result<()>) -> Result<(), Failure> {
        let error = |e| Failure::Write(self.mode.name(), e);
        match &self.output {
            Some(path) => write(&mut File::create(path).map_err(error)?),
            None => write(&mut io::stdout().lock()),
        }
        .map_err(error)
    }

    fn load_graph(
        &self,
        options: &cfg::Options,
        files: &dyn SourceFiles,
    ) -> Result<names::Graph, Failure> {
        let input = read_input(files, self.source.as_deref(), self.edition)?;
        let metadata = self.metadata.load(
            self.library_identity.as_ref(),
            matches!(self.source_options.sysroot, names::Sysroot::Client(_)),
        )?;
        let mut inspection_options;
        let graph_options = if matches!(self.mode, Mode::Types(_)) && !options.body_attributes() {
            inspection_options = options.clone();
            inspection_options.enable_body_attributes();
            &inspection_options
        } else {
            options
        };
        // Source providers must check builtin declarations even for a
        // names listing. Ordinary names requests keep their raw syntax.
        if matches!(self.mode, Mode::Names(_)) && !self.source_core {
            let graph = names::resolve(input, &mut FileSystem::new(files), options)
                .map_err(Failure::Names)?;
            graph
                .check_contract_limits(self.source_options.contract_limits)
                .map_err(Failure::Names)?;
            return Ok(graph);
        }
        names::expand(
            input,
            &mut FileSystem {
                macros: procedural::Hosts::load(
                    &self.procedural.selected,
                    self.procedural.timeout,
                    None,
                )
                .map_err(Failure::Read)?,
                ..FileSystem::new(files)
            },
            graph_options,
            self.crate_name.as_deref(),
            metadata,
            self.source_options.clone(),
        )
        .map_err(Failure::Expansion)
    }

    fn run_names(
        &self,
        options: &cfg::Options,
        files: &dyn SourceFiles,
        emit: impl FnOnce(names::ObjectWriter, u32, Option<&Path>) -> io::Result<()>,
    ) -> Result<(), Failure> {
        let mut graph = self.load_graph(options, files)?;
        let write_error = |error| Failure::Write(self.mode.name(), error);
        if let Some(path) = self.metadata.target_census.path() {
            let mut census = names::TargetIntrinsicCensus::default();
            census.record(&graph).map_err(Failure::Expansion)?;
            return target_census::write(path, census);
        }
        match self.mode {
            Mode::LowIr(_) => self.lower(graph, options, files, emit),
            Mode::Patterns(_) => {
                let (typed, warnings) = graph.select_patterns().map_err(Failure::Expansion)?;
                names::Warning::write_all(&warnings, io::stderr().lock()).map_err(write_error)?;
                self.listing(|out| {
                    if self.count {
                        typed.write_pattern_counts(out)
                    } else {
                        typed.write_patterns(out)
                    }
                })
            }
            Mode::Layouts(_) => {
                let view = graph.inspect_layouts().map_err(Failure::Expansion)?;
                self.listing(|out| {
                    if self.count {
                        view.write_counts(out)
                    } else {
                        view.write(&graph, out)
                    }
                })
            }
            Mode::Constants(_) => {
                let mut warnings = Vec::new();
                let typed = graph.inspect_constants(&mut warnings, self.source_core);
                names::Warning::write_all(&warnings, io::stderr().lock()).map_err(write_error)?;
                let typed = typed.map_err(Failure::Expansion)?;
                self.listing(|out| {
                    if self.count {
                        typed.write_constants(&graph, io::sink(), Some(out))
                    } else {
                        typed.write_constants(&graph, out, None)
                    }
                })
            }
            Mode::Semantics(_, view) => {
                let (typed, warnings) =
                    graph.inspect_semantics(view).map_err(Failure::Expansion)?;
                names::Warning::write_all(&warnings, io::stderr().lock()).map_err(write_error)?;
                self.listing(|out| {
                    if self.count {
                        typed.write_semantics(&graph, io::sink(), view, Some(out))
                    } else {
                        typed.write_semantics(&graph, out, view, None)
                    }
                })
            }
            Mode::Types(_) => {
                let mut warnings = Vec::new();
                let typed = graph.typecheck(&mut warnings);
                names::Warning::write_all(&warnings, io::stderr().lock()).map_err(write_error)?;
                let typed = typed.map_err(Failure::Expansion)?;
                let foreign = options.body_attributes() && !self.source_core;
                self.listing(|out| {
                    if self.count {
                        typed.write_type_counts(&graph, foreign, out)
                    } else {
                        typed.write(&graph, foreign, out)
                    }
                })
            }
            Mode::Names(_) | Mode::ExpandedCrate(_) => self.listing(|out| {
                if self.count {
                    graph.write_counts(out)
                } else {
                    graph.write(out)
                }
            }),
            _ => self.inspect_bodies(graph),
        }
    }

    fn inspect_bodies(&self, graph: names::Graph) -> Result<(), Failure> {
        let write_error = |error| Failure::Write(self.mode.name(), error);
        let mut warnings = Vec::new();
        match self.mode {
            Mode::Loans(_) => {
                let view = graph.loans(&mut warnings);
                names::Warning::write_all(&warnings, io::stderr().lock()).map_err(write_error)?;
                let view = view.map_err(Failure::Expansion)?;
                drop(graph);
                self.listing(|out| {
                    if self.count {
                        view.write_counts(out)
                    } else {
                        view.write(out)
                    }
                })
            }
            Mode::Regions(_) => {
                let view = graph.region_contracts(&mut warnings);
                names::Warning::write_all(&warnings, io::stderr().lock()).map_err(write_error)?;
                let view = view.map_err(Failure::Expansion)?;
                drop(graph);
                self.listing(|out| {
                    if self.count {
                        view.write_counts(out)
                    } else {
                        view.write(out)
                    }
                })
            }
            Mode::Ownership(_) => {
                let view = graph.ownership(&mut warnings);
                names::Warning::write_all(&warnings, io::stderr().lock()).map_err(write_error)?;
                let view = view.map_err(Failure::Expansion)?;
                drop(graph);
                self.listing(|out| {
                    if self.count {
                        view.write_counts(out)
                    } else {
                        view.write(out)
                    }
                })
            }
            Mode::BodyIr(_) => {
                let view = graph.build_bodies().map_err(Failure::Expansion)?;
                drop(graph);
                names::Warning::write_all(view.warnings(), io::stderr().lock())
                    .map_err(write_error)?;
                self.listing(|out| {
                    if self.count {
                        view.write_counts(out)
                    } else {
                        view.write(out)
                    }
                })
            }
            _ => Err(Failure::Usage("expected a body inspection mode")),
        }
    }

    fn lower(
        &self,
        graph: names::Graph,
        options: &cfg::Options,
        files: &dyn SourceFiles,
        emit: impl FnOnce(names::ObjectWriter, u32, Option<&Path>) -> io::Result<()>,
    ) -> Result<(), Failure> {
        let output_kind = if self.object_opt.is_some() {
            "object"
        } else {
            self.mode.name()
        };
        let write_error = |error| Failure::Write(output_kind, error);
        names::AllocatorSelection::default()
            .include(&graph, self.library_identity.is_none())
            .map_err(Failure::Expansion)?;
        let native_links = self
            .metadata
            .native_links
            .as_ref()
            .map(|path| graph.native_links(options).map(|links| (path, links)))
            .transpose()
            .map_err(Failure::Expansion)?;
        let mut warnings = Vec::new();
        let program = graph
            .into_lowir(
                &mut warnings,
                self.library_identity.as_ref(),
                self.source_core,
                self.metadata.output.is_some(),
                false,
            )
            .map_err(Failure::Expansion);
        names::Warning::write_all(&warnings, io::stderr().lock()).map_err(write_error)?;
        let (mut program, metadata) = program?;
        // Standalone executables have no downstream Rust clients. Keep
        // the course listing stable unless the object view is requested.
        if (self.object_opt.is_some() || self.object_view) && self.library_identity.is_none() {
            program.localize_rust_functions();
        }
        if let Some(level) = self.object_opt {
            let mut writer = names::ObjectWriter::new(files.open_backend()).map_err(write_error)?;
            writer.write(&program).map_err(write_error)?;
            emit(writer, level, self.output.as_deref().map(Path::new)).map_err(write_error)?;
        } else {
            self.listing(|out| {
                if self.count {
                    program.write_counts(out)
                } else {
                    program.write(out)
                }
            })?;
        }
        if let Some(metadata) = metadata {
            let path = self
                .metadata
                .output
                .as_ref()
                .ok_or(Failure::Usage("missing metadata output"))?;
            let error = |error| Failure::Write("metadata", error);
            metadata
                .write(File::create(path).map_err(error)?)
                .map_err(error)?;
        }
        if let Some((path, links)) = native_links {
            let error = |error| Failure::Write("native links", error);
            links
                .write(File::create(path).map_err(error)?)
                .map_err(error)?;
        }
        Ok(())
    }
}

fn lint_option(bytes: &[u8]) -> Result<Option<LintSetting>, Failure> {
    use syntax::configuration::Level;
    for (prefix, level) in [
        (b"--allow=".as_slice(), Level::Allow),
        (b"--warn=", Level::Warn),
        (b"--deny=", Level::Deny),
        (b"--forbid=", Level::Forbid),
    ] {
        let Some(name) = bytes.strip_prefix(prefix) else {
            continue;
        };
        let name = std::str::from_utf8(name).map_err(|_| Failure::Usage("invalid lint name"))?;
        if name.is_empty() {
            return Err(Failure::Usage("invalid lint name"));
        }
        return Ok(Some((name.replace('-', "_").into_boxed_str(), level)));
    }
    Ok(None)
}

fn parse_object_level(value: &[u8], previous: Option<u32>) -> Result<u32, Failure> {
    if previous.is_some() {
        return Err(Failure::Usage("expected one object optimization level"));
    }
    match *value {
        [level @ b'0'..=b'3'] => Ok(u32::from(level - b'0')),
        _ => Err(Failure::Usage(
            "expected an object optimization level from 0 to 3",
        )),
    }
}

fn parse_edition(value: &[u8]) -> Result<Edition, Failure> {
    Edition::parse(value).ok_or(Failure::Usage("edition must be 2015, 2018, 2021 or 2024"))
}

/// Input access shared by root sources, module discovery and macro expansion.
/// Paths passed to `read` may be relative for `include_bytes!` and token-only requests.
trait SourceFiles {
    fn open_backend(&self) -> io::Result<Box<dyn crate::backend::Backend>>;
    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf>;
    fn is_file(&self, canonical: &Path) -> io::Result<bool>;
    fn read(&self, path: &Path) -> io::Result<Vec<u8>>;
}

struct LocalFiles(crate::backend::Open);

impl SourceFiles for LocalFiles {
    fn open_backend(&self) -> io::Result<Box<dyn crate::backend::Backend>> {
        (self.0)()
    }
    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        fs::canonicalize(path)
    }

    fn is_file(&self, canonical: &Path) -> io::Result<bool> {
        fs::metadata(canonical).map(|metadata| metadata.is_file())
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        fs::read(path)
    }
}

fn read_input(
    files: &dyn SourceFiles,
    source: Option<&OsStr>,
    edition: Edition,
) -> Result<names::Input, Failure> {
    let (requested, canonical, bytes) = match source {
        Some(path) if path != "-" => {
            let requested = PathBuf::from(path);
            let canonical = files.canonicalize(&requested).map_err(Failure::Read)?;
            let bytes = files.read(&canonical).map_err(Failure::Read)?;
            (requested, Some(canonical), bytes)
        }
        _ => {
            let mut bytes = Vec::new();
            io::stdin()
                .lock()
                .read_to_end(&mut bytes)
                .map_err(Failure::Read)?;
            (PathBuf::from("<stdin>"), None, bytes)
        }
    };
    let source = Source::from_bytes_in(bytes, edition)
        .map_err(|error| Failure::Names(names::Error::root_source(error)))?;
    Ok(names::Input {
        requested,
        canonical,
        source,
    })
}

struct FileSystem<'a> {
    files: &'a dyn SourceFiles,
    environment: Option<&'a HashMap<String, String>>,
    // Whether `environment` holds every variable the crate may read.
    closed: bool,
    macros: Option<Box<procedural::Hosts>>,
    // What one crate's expansion reads, kept only when its dep-info is wanted.
    reads: Option<Reads>,
}

/// The files and environment variables a crate's expansion read, in order.
#[derive(Default)]
struct Reads {
    files: Vec<PathBuf>,
    variables: Vec<(String, Option<String>)>,
}

impl<'a> FileSystem<'a> {
    fn new(files: &'a dyn SourceFiles) -> Self {
        Self {
            files,
            environment: None,
            closed: false,
            macros: None,
            reads: None,
        }
    }

    fn record_file(&mut self, path: &Path) {
        if let Some(reads) = &mut self.reads
            && !reads.files.iter().any(|known| known == path)
        {
            reads.files.push(path.to_owned());
        }
    }
}

impl names::SourceProvider for FileSystem<'_> {
    fn canonical_path(&mut self, requested: &Path) -> io::Result<Option<PathBuf>> {
        let canonical = match self.files.canonicalize(requested) {
            Ok(path) => path,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        Ok(self.files.is_file(&canonical)?.then_some(canonical))
    }

    fn read(&mut self, canonical: &Path) -> io::Result<Vec<u8>> {
        let bytes = self.files.read(canonical)?;
        self.record_file(canonical);
        Ok(bytes)
    }
}

impl names::ExpansionProvider for FileSystem<'_> {
    fn proc_macros(&mut self) -> Option<&mut dyn crate::procedural::Hosts> {
        self.macros
            .as_deref_mut()
            .map(|hosts| hosts as &mut dyn crate::procedural::Hosts)
    }

    fn read_resource(&mut self, requested: &Path) -> io::Result<Vec<u8>> {
        let bytes = self.files.read(requested)?;
        if self.reads.is_some() {
            let canonical = self.files.canonicalize(requested)?;
            self.record_file(&canonical);
        }
        Ok(bytes)
    }

    fn environment(&mut self, name: &str) -> names::Environment {
        let value = if let Some(value) = self.environment.and_then(|variables| variables.get(name))
        {
            names::Environment::Value(value.clone())
        } else if self.closed {
            names::Environment::Absent
        } else {
            match env::var(name) {
                Ok(value) => names::Environment::Value(value),
                Err(env::VarError::NotPresent) => names::Environment::Absent,
                Err(env::VarError::NotUnicode(_)) => names::Environment::NonUnicode,
            }
        };
        if let Some(reads) = &mut self.reads {
            let recorded = match &value {
                names::Environment::Value(value) => Some(value.clone()),
                names::Environment::Absent | names::Environment::NonUnicode => None,
            };
            reads.variables.push((name.into(), recorded));
        }
        value
    }
}

/// Where one crate's dep-info goes, and the outputs it names as targets.
struct DepInfo {
    path: PathBuf,
    targets: Vec<PathBuf>,
    // Files under this folder are named relative to it, as rustc names the
    // files of a crate whose root it was given as a relative path.
    relative_to: Option<PathBuf>,
}

/// Write rustc's Makefile dep-info for one crate: a rule for each target
/// over its root and every file its expansion read, an empty rule per file,
/// and an `env-dep` line per variable it read, sorted as rustc sorts them.
fn write_dep_info(dep_info: &DepInfo, root: &Path, reads: &Reads) -> io::Result<()> {
    fn escape(text: &str) -> String {
        text.replace('\\', "\\\\")
            .replace('\n', "\\n")
            .replace('\r', "\\r")
    }
    let file = |path: &Path| -> String {
        let path = dep_info
            .relative_to
            .as_deref()
            .and_then(|base| path.strip_prefix(base).ok())
            .unwrap_or(path);
        path.to_string_lossy().replace(' ', "\\ ")
    };
    let mut files = vec![root.to_owned()];
    files.extend(reads.files.iter().filter(|path| *path != root).cloned());
    let mut out = String::new();
    for target in &dep_info.targets {
        out.push_str(&target.to_string_lossy().replace(' ', "\\ "));
        out.push(':');
        for path in &files {
            out.push(' ');
            out.push_str(&file(path));
        }
        out.push_str("\n\n");
    }
    for path in &files {
        out.push_str(&file(path));
        out.push_str(":\n");
    }
    let mut seen = HashSet::default();
    let mut variables: Vec<(String, Option<String>)> = reads
        .variables
        .iter()
        .filter(|(name, _)| seen.insert(name.clone()))
        .map(|(name, value)| (escape(name), value.as_deref().map(escape)))
        .collect();
    variables.sort_unstable();
    if !variables.is_empty() {
        out.push('\n');
    }
    for (name, value) in variables {
        out.push_str("# env-dep:");
        out.push_str(&name);
        if let Some(value) = value {
            out.push('=');
            out.push_str(&value);
        }
        out.push('\n');
    }
    fs::write(&dep_info.path, out)
}

/// Compile one request. The arguments omit the executable name. The backend is
/// opened only when the request actually needs a native object.
///
/// A course mode (`--emit-MODE` or `--count-MODE`) selects the course
/// interface; every other command line is rustc's.
#[must_use]
pub fn run(args: impl Iterator<Item = OsString>, open: crate::backend::Open) -> ExitCode {
    let args: Vec<OsString> = args.collect();
    if !args.iter().any(|arg| {
        let bytes = arg.as_encoded_bytes();
        bytes.starts_with(b"--emit-") || bytes.starts_with(b"--count-")
    }) {
        return rustc::run(args, &LocalFiles(open));
    }
    report(Invocation::parse(args.into_iter()).and_then(|request| {
        request.run(&LocalFiles(open), |mut writer, level, path| {
            let object = writer.finish(level, crate::backend::SectionLayout::Combined)?;
            match path {
                Some(path) => File::create(path)?.write_all(object),
                None => io::stdout().lock().write_all(object),
            }
        })
    }))
}

fn report(result: Result<(), Failure>) -> ExitCode {
    let internal = result.as_ref().err().is_some_and(Failure::is_internal);
    match result {
        Ok(()) => return ExitCode::SUCCESS,
        Err(Failure::UnknownOption(option)) => {
            eprintln!("USAGE: unknown option: {option}");
            return ExitCode::from(2);
        }
        Err(Failure::Usage(message)) => {
            eprintln!("USAGE: {message}");
            return ExitCode::from(2);
        }
        Err(Failure::Unimplemented) => {
            eprintln!("rustgm: the requested compiler mode has yet to be implemented");
            return ExitCode::from(86);
        }
        Err(Failure::Metadata(error))
            if error == "source diagnostic identity belongs to a foreign provider" =>
        {
            eprintln!("ERROR: {error}");
        }
        Err(Failure::Metadata(error)) => eprintln!("ERROR: metadata: {error}"),
        Err(Failure::MetadataVersion(error)) => eprintln!("ERROR: {error}"),
        Err(Failure::TargetCensus(path)) => eprintln!(
            "ERROR: analysis-only target intrinsic census written to {}; no artifacts produced",
            path.display()
        ),
        Err(Failure::Read(error)) => eprintln!("ERROR: reading source: {error}"),
        Err(Failure::Write(mode, error)) => eprintln!("ERROR: writing {mode}: {error}"),
        Err(Failure::Names(error)) => eprintln!("ERROR: {error}"),
        Err(Failure::SourceUnit(name, error)) => {
            eprintln!("error compiling source crate {name}");
            let _ = error.report(io::stderr().lock());
        }
        Err(Failure::Expansion(error)) => {
            let _ = error.report(io::stderr().lock());
        }
        Err(Failure::Source(error)) => eprintln!("ERROR: {error}"),
        Err(Failure::Diagnostic(error)) => eprintln!("ERROR: {}: {}", error.offset, error.message),
    }
    if internal {
        ExitCode::from(86)
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod failure_tests {
    use super::{ExitCode, Failure, names, report};

    #[test]
    fn missing_compiler_facts_cannot_pass_a_negative_fixture() {
        let invariant = || names::Error::internal("unpublished compiler fact");
        for failure in [
            Failure::Names(invariant()),
            Failure::Write("LowIR", crate::source::Missing("unpublished symbol").into()),
            Failure::Expansion(invariant().into()),
            Failure::SourceUnit("guest".into(), invariant().into()),
        ] {
            assert_eq!(report(Err(failure)), ExitCode::from(86));
        }
        assert_eq!(
            report(Err(Failure::Write(
                "LowIR",
                std::io::Error::other("broken stream")
            ))),
            ExitCode::FAILURE
        );
        let source = names::Error::root_source(super::SourceError::TooLong);
        assert_eq!(
            report(Err(Failure::Expansion(source.into()))),
            ExitCode::FAILURE
        );
    }
}
