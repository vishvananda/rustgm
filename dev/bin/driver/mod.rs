mod metadata_options;
pub(crate) mod procedural;
mod source_graph;
mod target_census;

use crate::fasthash::HashMap;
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
    object_opt: Option<u32>,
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

impl Invocation {
    fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Self, Failure> {
        let mut mode = None;
        let mut emit_object = false;
        let mut no_text_fallback = false;
        let mut object_opt = None;
        let mut edition = None;
        let mut source = None;
        let mut output = None;
        let mut cfg_args = Vec::new();
        let mut crate_name = None;
        let mut source_core = None;
        let mut source_client = None;
        let mut source_profile = None;
        let mut source_graph = source_graph::Guests::default();
        let mut panic_unwind = None;
        let mut cap_lints = false;
        let mut overflow_checks = false;
        let mut lint_levels = Vec::new();
        let mut library = false;
        let mut disambiguator = None;
        let mut metadata = metadata_options::Options::default();
        let mut procedural = procedural::Options::default();

        while let Some(arg) = args.next() {
            let bytes = arg.as_encoded_bytes();
            if let Some(name) = bytes.strip_prefix(b"--emit-") {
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
                    b"semantics" => {
                        Mode::Semantics(cfg::Options::default(), names::SemanticView::Crate)
                    }
                    b"trait-semantics" => {
                        Mode::Semantics(cfg::Options::default(), names::SemanticView::Trait)
                    }
                    b"generic-semantics" => {
                        Mode::Semantics(cfg::Options::default(), names::SemanticView::Generic)
                    }
                    b"body-ir" => Mode::BodyIr(cfg::Options::default()),
                    b"lowir" | b"object" => {
                        emit_object = name == b"object";
                        Mode::LowIr(cfg::Options::default())
                    }
                    b"constants" => Mode::Constants(cfg::Options::default()),
                    b"layouts" => Mode::Layouts(cfg::Options::default()),
                    b"patterns" => Mode::Patterns(cfg::Options::default()),
                    b"ownership" => Mode::Ownership(cfg::Options::default()),
                    b"regions" => Mode::Regions(cfg::Options::default()),
                    b"loans" => Mode::Loans(cfg::Options::default()),
                    b"token-trees" => Mode::TokenTrees(cfg::Options::default()),
                    _ => Mode::Unimplemented,
                };
                if mode.replace(selected).is_some() {
                    return Err(Failure::Usage("expected one compiler mode"));
                }
            } else if bytes == b"--no-text-fallback" {
                // Object emission always requires a live backend. The bridge
                // qualification uses this flag to require that contract.
                if no_text_fallback {
                    return Err(Failure::Usage("duplicate --no-text-fallback"));
                }
                no_text_fallback = true;
            } else if let Some(level) = bytes.strip_prefix(b"--object-opt-level=") {
                object_opt = Some(parse_object_level(level, object_opt)?);
            } else if bytes == b"--cfg" {
                cfg_args.push(
                    args.next()
                        .ok_or(Failure::Usage("expected an option after --cfg"))?,
                );
            } else if bytes == b"--crate-name" {
                let name = args
                    .next()
                    .ok_or(Failure::Usage("expected a name after --crate-name"))?;
                let name = name
                    .into_string()
                    .map_err(|_| Failure::Usage("invalid crate name"))?;
                if crate_name.replace(name).is_some() {
                    return Err(Failure::Usage("expected at most one --crate-name option"));
                }
            } else if bytes == b"--source-core" {
                let identity = args
                    .next()
                    .ok_or(Failure::Usage("expected a source core identity"))?;
                let identity = identity
                    .into_string()
                    .map_err(|_| Failure::Usage("invalid source core identity"))?;
                if source_core.replace(identity).is_some() {
                    return Err(Failure::Usage("expected at most one source core identity"));
                }
            } else if bytes == b"--source-client" {
                let value = args
                    .next()
                    .and_then(|arg| arg.into_string().ok())
                    .ok_or(Failure::Usage("expected a source client provider identity"))?;
                let (name, disambiguator) = value
                    .split_once('@')
                    .ok_or(Failure::Usage("invalid source client provider identity"))?;
                let identity = names::LibraryIdentity::new(name, disambiguator)
                    .ok_or(Failure::Usage("invalid source client provider identity"))?;
                if source_client
                    .replace(identity.crate_identity().clone())
                    .is_some()
                {
                    return Err(Failure::Usage(
                        "expected at most one source client identity",
                    ));
                }
            } else if bytes == b"--source-profile" {
                let value = args
                    .next()
                    .and_then(|arg| arg.into_string().ok())
                    .ok_or(Failure::Usage("expected a source profile"))?;
                if source_profile.replace(value).is_some() {
                    return Err(Failure::Usage("expected at most one source profile"));
                }
            } else if bytes == b"--cap-lints" {
                if args.next().as_deref() != Some(std::ffi::OsStr::new("allow")) {
                    return Err(Failure::Usage("expected allow after --cap-lints"));
                }
                cap_lints = true;
            } else if bytes == b"--cap-lints=allow" {
                cap_lints = true;
            } else if bytes == b"--overflow-checks=yes" {
                overflow_checks = true;
            } else if bytes == b"--ub-checks=no" {
                // UB checks use the fixed course setting.
            } else if let Some((name, level)) = lint_option(bytes)? {
                lint_levels.push((name, level));
            } else if bytes == b"--crate-type=lib" {
                if std::mem::replace(&mut library, true) {
                    return Err(Failure::Usage("expected at most one --crate-type option"));
                }
            } else if bytes == b"--crate-disambiguator" {
                let value = args
                    .next()
                    .ok_or(Failure::Usage(
                        "expected a value after --crate-disambiguator",
                    ))?
                    .into_string()
                    .map_err(|_| Failure::Usage("invalid crate disambiguator"))?;
                if disambiguator.replace(value).is_some() {
                    return Err(Failure::Usage(
                        "expected at most one --crate-disambiguator option",
                    ));
                }
            } else if let Some(strategy) = bytes.strip_prefix(b"--panic=") {
                let unwind = match strategy {
                    b"abort" => false,
                    b"unwind" => true,
                    _ => return Err(Failure::Usage("invalid panic strategy")),
                };
                if panic_unwind.replace(unwind).is_some() {
                    return Err(Failure::Usage("expected one panic strategy"));
                }
            } else if metadata.parse(bytes, &mut args)?
                || source_graph.parse(bytes, &mut args)?
                || procedural.parse(bytes, &mut args)?
            {
                continue;
            } else if let Some(value) = bytes.strip_prefix(b"--edition=") {
                if edition.replace(parse_edition(value)?).is_some() {
                    return Err(Failure::Usage("expected at most one --edition option"));
                }
            } else if bytes == b"-o" {
                let path = args
                    .next()
                    .ok_or(Failure::Usage("expected an output path after -o"))?;
                if output.replace(path).is_some() {
                    return Err(Failure::Usage("expected at most one -o option"));
                }
            } else if bytes == b"-" || !bytes.starts_with(b"-") {
                if source.replace(arg).is_some() {
                    return Err(Failure::Usage("expected at most one source path"));
                }
            } else {
                return Err(Failure::Usage("unrecognized option"));
            }
        }

        let edition = edition.unwrap_or_default();
        let mut mode = Self::configure_mode(
            mode,
            edition,
            cfg_args,
            source_core.is_some(),
            overflow_checks,
        )?;
        let interface = procedural.interface(&mode)?;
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
        let unwind = panic_unwind.unwrap_or_default();
        if crate_name.is_some()
            && !matches!(
                mode,
                Mode::ExpandedCrate(_)
                    | Mode::Types(_)
                    | Mode::Semantics(..)
                    | Mode::BodyIr(_)
                    | Mode::LowIr(_)
                    | Mode::Constants(_)
                    | Mode::Layouts(_)
                    | Mode::Patterns(_)
                    | Mode::Ownership(_)
                    | Mode::Loans(_)
                    | Mode::Regions(_)
            )
        {
            return Err(Failure::Usage(
                "--crate-name requires --emit-expanded-crate",
            ));
        }
        let identity = crate_name
            .as_deref()
            .zip(disambiguator.as_deref())
            .map(|(name, disambiguator)| Box::new(names::CrateIdentity::new(name, disambiguator)));
        let source_core = if let Some(identity) = source_core {
            let Some((name, discriminator)) = identity.split_once('@') else {
                return Err(Failure::Usage("invalid source core identity"));
            };
            if !(matches!(mode, Mode::LowIr(_) | Mode::Constants(_) | Mode::Types(_)) || interface)
                || library && !matches!(mode, Mode::LowIr(_))
                || crate_name.as_deref() != Some(name)
                || disambiguator.as_deref() != Some(discriminator)
                || names::LibraryIdentity::new(name, discriminator).is_none()
            {
                return Err(Failure::Usage(
                    "constant inspection requires a matching source core identity",
                ));
            }
            if !library && source_graph.is_empty() {
                disambiguator = None;
            }
            true
        } else {
            false
        };
        let lowir = matches!(mode, Mode::LowIr(_));
        metadata.validate_target_census(lowir && source_core && !interface && output.is_none())?;
        if source_graph.present() {
            if !(lowir || interface)
                || !source_core
                || library && metadata.target_census.path().is_none()
                || !metadata.validates_source_graph()
            {
                return Err(Failure::Usage(
                    "source guests require a source core program without external metadata",
                ));
            }
            source_graph.validate(
                crate_name.as_deref().unwrap_or_default(),
                overflow_checks,
                unwind,
                &procedural.selected,
            )?;
        }
        source_graph.validate_macro_crate(procedural.crate_name.as_deref(), interface)?;
        if source_client.is_some() && (source_core || !lowir) {
            return Err(Failure::Usage(
                "source clients require LowIR and a separate provider",
            ));
        }
        Self::validate_source_profile(source_profile.as_deref(), source_core, lowir)?;
        if source_client.is_some() && !library {
            let valid = crate_name
                .as_deref()
                .zip(disambiguator.as_deref())
                .is_some_and(|(name, disambiguator)| {
                    names::LibraryIdentity::new(name, disambiguator).is_some()
                });
            if !valid {
                return Err(Failure::Usage(
                    "source client programs require a crate identity",
                ));
            }
            disambiguator = None;
        }
        let sysroot = if source_core
            && matches!(mode, Mode::LowIr(_) | Mode::Types(_) | Mode::Constants(_))
        {
            names::Sysroot::Provider
        } else if let Some(provider) = source_client {
            names::Sysroot::Client(provider)
        } else {
            names::Sysroot::Bootstrap
        };
        let library_identity = match (library || !source_graph.is_empty(), disambiguator) {
            (object, Some(value)) if lowir || object && interface => Some(
                names::LibraryIdentity::new(crate_name.as_deref().unwrap_or_default(), &value)
                    .ok_or(Failure::Usage("invalid LowIR library identity"))?,
            ),
            (false, None) => None,
            _ => {
                return Err(Failure::Usage(
                    "LowIR library output requires a crate identity",
                ));
            }
        };
        metadata.validate(lowir || interface, library)?;
        if no_text_fallback && !emit_object {
            return Err(Failure::Usage("--no-text-fallback requires --emit-object"));
        }
        let inspect_headers = source_core && matches!(mode, Mode::Constants(_));
        let inspect_types = matches!(mode, Mode::Types(_));
        if object_opt.is_some() && !emit_object {
            return Err(Failure::Usage("--object-opt-level requires --emit-object"));
        }
        Ok(Self {
            mode,
            object_opt: emit_object.then(|| object_opt.unwrap_or_default()),
            edition,
            source,
            output,
            crate_name,
            library_identity,
            source_core,
            source_graph,
            source_options: names::SourceOptions {
                sysroot,
                identity,
                inspect_types,
                inspect_headers,
                cap_lints,
                overflow_checks,
                unwind,
                lint_levels: lint_levels.into_boxed_slice(),
                portable_bodies: matches!(
                    source_profile.as_deref(),
                    Some(
                        "module-bodies-v13"
                            | "module-body-operations-v14"
                            | "bootstrap-bodies-v15"
                            | "module-generated-bodies-v16"
                    )
                ),
                source_pointer_abi: matches!(
                    source_profile.as_deref(),
                    Some("module-body-operations-v14" | "module-generated-bodies-v16")
                ),
                generated_bodies: source_profile.as_deref() == Some("module-generated-bodies-v16"),
                provided_method_bodies: source_profile.as_deref() == Some("provided-contracts-v1"),
                compact_layout: false,
                contract_limits: metadata.source_contract,
            },
            metadata,
            procedural,
        })
    }

    fn validate_source_profile(
        profile: Option<&str>,
        source_core: bool,
        lowir: bool,
    ) -> Result<(), Failure> {
        if let Some(profile) = profile {
            let recognized = if source_core {
                matches!(
                    profile,
                    "module-bodies-v13"
                        | "module-body-operations-v14"
                        | "module-generated-bodies-v16"
                        | "provided-contracts-v1"
                )
            } else {
                profile == "bootstrap-bodies-v15"
            };
            if !lowir || !recognized {
                return Err(Failure::Usage(
                    "invalid LowIR source profile for the selected sysroot",
                ));
            }
        }
        Ok(())
    }

    fn configure_mode(
        mode: Option<Mode>,
        edition: Edition,
        cfg_args: Vec<OsString>,
        source_core: bool,
        overflow_checks: bool,
    ) -> Result<Mode, Failure> {
        if !cfg_args.is_empty()
            && !matches!(
                mode,
                Some(
                    Mode::TokenTrees(_)
                        | Mode::CrateAst(_)
                        | Mode::Names(_)
                        | Mode::Expanded(_)
                        | Mode::ExpandedCrate(_)
                        | Mode::Types(_)
                        | Mode::Semantics(..)
                        | Mode::BodyIr(_)
                        | Mode::LowIr(_)
                        | Mode::Constants(_)
                        | Mode::Layouts(_)
                        | Mode::Patterns(_)
                        | Mode::Ownership(_)
                        | Mode::Loans(_)
                        | Mode::Regions(_)
                )
            )
        {
            return Err(Failure::Usage(
                "--cfg requires --emit-token-trees, --emit-crate-ast, --emit-names, or --emit-expanded",
            ));
        }
        let mut mode = match mode {
            Some(mode @ (Mode::Tokens | Mode::Literals | Mode::Ast)) => mode,
            Some(
                mode @ (Mode::TokenTrees(_)
                | Mode::CrateAst(_)
                | Mode::Names(_)
                | Mode::Expanded(_)
                | Mode::ExpandedCrate(_)
                | Mode::Types(_)
                | Mode::Semantics(..)
                | Mode::BodyIr(_)
                | Mode::LowIr(_)
                | Mode::Constants(_)
                | Mode::Layouts(_)
                | Mode::Patterns(_)
                | Mode::Ownership(_)
                | Mode::Loans(_)
                | Mode::Regions(_)),
            ) => mode,
            Some(Mode::Unimplemented) => return Err(Failure::Unimplemented),
            None => {
                return Err(Failure::Usage(
                    "expected --emit-tokens, --emit-literals, --emit-token-trees, --emit-ast, --emit-crate-ast, --emit-names, or --emit-expanded",
                ));
            }
        };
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
        let bytes = match self.source {
            Some(path) if path != "-" => files.read(Path::new(&path)),
            _ => {
                let mut bytes = Vec::new();
                io::stdin().lock().read_to_end(&mut bytes).map(|_| bytes)
            }
        }
        .map_err(Failure::Read)?;
        let source = Source::from_bytes_in(bytes, self.edition).map_err(Failure::Source)?;
        let write_error = |error| Failure::Write(self.mode.name(), error);
        if let Mode::Expanded(options) = &self.mode {
            let expanded = macros::analyze(&source, options).map_err(Failure::Diagnostic)?;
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

    fn run_names(
        &self,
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
        let typed_output = if self.object_opt.is_none()
            && matches!(
                self.mode,
                Mode::Types(_)
                    | Mode::Semantics(..)
                    | Mode::BodyIr(_)
                    | Mode::LowIr(_)
                    | Mode::Constants(_)
                    | Mode::Layouts(_)
                    | Mode::Patterns(_)
                    | Mode::Ownership(_)
                    | Mode::Loans(_)
                    | Mode::Regions(_)
            ) {
            self.output
                .as_ref()
                .map(File::create)
                .transpose()
                .map_err(write_error)?
        } else {
            None
        };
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
        let mut graph = if matches!(
            self.mode,
            Mode::ExpandedCrate(_)
                | Mode::Types(_)
                | Mode::Semantics(..)
                | Mode::BodyIr(_)
                | Mode::LowIr(_)
                | Mode::Constants(_)
                | Mode::Layouts(_)
                | Mode::Patterns(_)
                | Mode::Ownership(_)
                | Mode::Loans(_)
                | Mode::Regions(_)
        ) {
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
            .map_err(Failure::Expansion)?
        } else {
            names::resolve(input, &mut FileSystem::new(files), options).map_err(Failure::Names)?
        };
        if let Some(path) = self.metadata.target_census.path() {
            let mut census = names::TargetIntrinsicCensus::default();
            census.record(&graph).map_err(Failure::Expansion)?;
            return target_census::write(path, census);
        }
        if matches!(self.mode, Mode::Patterns(_)) {
            let (typed, warnings) = graph.select_patterns().map_err(Failure::Expansion)?;
            names::Warning::write_all(&warnings, io::stderr().lock()).map_err(write_error)?;
            return match typed_output {
                Some(file) => typed.write_patterns(file),
                None => typed.write_patterns(io::stdout().lock()),
            }
            .map_err(write_error);
        }
        if matches!(self.mode, Mode::Layouts(_)) {
            let view = graph.inspect_layouts().map_err(Failure::Expansion)?;
            return match typed_output {
                Some(file) => view.write(&graph, file),
                None => view.write(&graph, io::stdout().lock()),
            }
            .map_err(write_error);
        }
        if matches!(self.mode, Mode::Constants(_)) {
            let mut warnings = Vec::new();
            let typed = graph
                .inspect_constants(&mut warnings, self.source_core)
                .map_err(Failure::Expansion);
            names::Warning::write_all(&warnings, io::stderr().lock()).map_err(write_error)?;
            let typed = typed?;
            return match typed_output {
                Some(file) => typed.write_constants(&graph, file),
                None => typed.write_constants(&graph, io::stdout().lock()),
            }
            .map_err(write_error);
        }
        if matches!(self.mode, Mode::LowIr(_)) {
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
            let (program, metadata) = program?;
            if let Some(level) = self.object_opt {
                let mut writer =
                    names::ObjectWriter::new(files.open_backend()).map_err(write_error)?;
                writer.write(&program).map_err(write_error)?;
                emit(writer, level, self.output.as_deref().map(Path::new)).map_err(write_error)?;
            } else {
                match typed_output {
                    Some(file) => program.write(file),
                    None => program.write(io::stdout().lock()),
                }
                .map_err(write_error)?;
            }
            if let Some(metadata) = metadata {
                let path = self.metadata.output.as_ref().unwrap();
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
            return Ok(());
        }
        if let Mode::Semantics(_, view) = self.mode {
            let (typed, warnings) = graph.inspect_semantics(view).map_err(Failure::Expansion)?;
            names::Warning::write_all(&warnings, io::stderr().lock()).map_err(write_error)?;
            return match typed_output {
                Some(file) => typed.write_semantics(&graph, file, view),
                None => typed.write_semantics(&graph, io::stdout().lock(), view),
            }
            .map_err(write_error);
        }
        if let Mode::Types(options) = &self.mode {
            let mut warnings = Vec::new();
            let typed = graph.typecheck(&mut warnings).map_err(Failure::Expansion);
            names::Warning::write_all(&warnings, io::stderr().lock()).map_err(write_error)?;
            let typed = typed?;
            return match typed_output {
                Some(file) => {
                    typed.write(&graph, options.body_attributes() && !self.source_core, file)
                }
                None => typed.write(
                    &graph,
                    options.body_attributes() && !self.source_core,
                    io::stdout().lock(),
                ),
            }
            .map_err(write_error);
        }
        if matches!(self.mode, Mode::Loans(_)) {
            let mut warnings = Vec::new();
            let loans = graph.loans(&mut warnings).map_err(Failure::Expansion);
            names::Warning::write_all(&warnings, io::stderr().lock()).map_err(write_error)?;
            let loans = loans?;
            drop(graph);
            return match typed_output {
                Some(file) => loans.write(file),
                None => loans.write(io::stdout().lock()),
            }
            .map_err(write_error);
        }
        if matches!(self.mode, Mode::Regions(_)) {
            let mut warnings = Vec::new();
            let contracts = graph
                .region_contracts(&mut warnings)
                .map_err(Failure::Expansion);
            names::Warning::write_all(&warnings, io::stderr().lock()).map_err(write_error)?;
            let contracts = contracts?;
            drop(graph);
            return match typed_output {
                Some(file) => contracts.write(file),
                None => contracts.write(io::stdout().lock()),
            }
            .map_err(write_error);
        }
        if matches!(self.mode, Mode::Ownership(_)) {
            let mut warnings = Vec::new();
            let ownership = graph.ownership(&mut warnings).map_err(Failure::Expansion);
            names::Warning::write_all(&warnings, io::stderr().lock()).map_err(write_error)?;
            let ownership = ownership?;
            drop(graph);
            return match typed_output {
                Some(file) => ownership.write(file),
                None => ownership.write(io::stdout().lock()),
            }
            .map_err(write_error);
        }
        if matches!(self.mode, Mode::BodyIr(_)) {
            let bodies = graph.build_bodies().map_err(Failure::Expansion)?;
            drop(graph);
            names::Warning::write_all(bodies.warnings(), io::stderr().lock())
                .map_err(write_error)?;
            return match typed_output {
                Some(file) => bodies.write(file),
                None => bodies.write(io::stdout().lock()),
            }
            .map_err(write_error);
        }
        match &self.output {
            Some(path) => graph.write(File::create(path).map_err(write_error)?),
            None => graph.write(io::stdout().lock()),
        }
        .map_err(write_error)
    }
}

fn lint_option(bytes: &[u8]) -> Result<Option<(Box<str>, syntax::configuration::Level)>, Failure> {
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
    Edition::parse(value).ok_or(Failure::Usage("expected edition 2015, 2018, 2021, or 2024"))
}

/// Input access shared by root sources, module discovery and macro resources.
/// Paths passed to read may be relative for include_bytes! and token-only requests.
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
    macros: Option<Box<procedural::Hosts>>,
}

impl<'a> FileSystem<'a> {
    fn new(files: &'a dyn SourceFiles) -> Self {
        Self {
            files,
            environment: None,
            macros: None,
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
        self.files.read(canonical)
    }
}

impl names::ExpansionProvider for FileSystem<'_> {
    fn proc_macros(&mut self) -> Option<&mut procedural::Hosts> {
        self.macros.as_deref_mut()
    }

    fn read_resource(&mut self, requested: &Path) -> io::Result<Vec<u8>> {
        self.files.read(requested)
    }

    fn environment(&mut self, name: &str) -> names::Environment {
        if let Some(value) = self.environment.and_then(|variables| variables.get(name)) {
            return names::Environment::Value(value.clone());
        }
        match env::var(name) {
            Ok(value) => names::Environment::Value(value),
            Err(env::VarError::NotPresent) => names::Environment::Absent,
            Err(env::VarError::NotUnicode(_)) => names::Environment::NonUnicode,
        }
    }
}

/// Compile one request. The arguments omit the executable name. The backend is
/// opened only when the request actually needs a native object.
pub fn run(args: impl Iterator<Item = OsString>, open: crate::backend::Open) -> ExitCode {
    report(Invocation::parse(args).and_then(|request| {
        request.run(&LocalFiles(open), |mut writer, level, path| {
            let object = writer.finish(level)?;
            match path {
                Some(path) => File::create(path)?.write_all(object),
                None => io::stdout().lock().write_all(object),
            }
        })
    }))
}

fn report(result: Result<(), Failure>) -> ExitCode {
    match result {
        Ok(()) => return ExitCode::SUCCESS,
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
    ExitCode::FAILURE
}
