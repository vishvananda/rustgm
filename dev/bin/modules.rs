use rustgm::{
    expand::config::Config,
    resolve::{
        self,
        load::{InputFile, Sources},
    },
    support::source::SourceFile,
};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
struct Files {
    hosts: crate::procedural::Hosts,
}
impl Sources for Files {
    fn procedural(&mut self) -> Option<&mut dyn rustgm::expand::procedural::Transport> {
        Some(&mut self.hosts)
    }
    fn resource(&mut self, path: &Path) -> Result<Option<Vec<u8>>, String> {
        match fs::read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }
    fn environment(&mut self, name: &str) -> Result<Option<String>, String> {
        match std::env::var(name) {
            Ok(value) => Ok(Some(value)),
            Err(std::env::VarError::NotPresent) => Ok(None),
            Err(std::env::VarError::NotUnicode(_)) => {
                Err(format!("environment variable {name:?} is not Unicode"))
            }
        }
    }

    fn read(&mut self, path: &Path) -> Result<Option<InputFile>, String> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        Ok(Some(InputFile {
            identity: fs::canonicalize(path).map_err(|e| e.to_string())?,
            path: path.to_owned(),
            source: SourceFile::new(bytes)?,
        }))
    }
}
#[derive(Clone, Copy)]
pub enum Mode {
    Names,
    Expanded,
    Types,
    Semantics,
    Relationships,
    Generics,
    Patterns,
    Layouts,
    Bodies,
    Ownership,
    Regions,
    Loans,
    Lowir,
    Constants,
}
pub fn run(
    source: SourceFile,
    path: Option<&str>,
    config: &Config,
    crates: &crate::crates::Options,
    count: bool,
    mode: Mode,
    out: &mut impl Write,
) -> Result<(), String> {
    let identity = path.filter(|p| *p != "-").map_or_else(
        || Ok(PathBuf::from("stdin.rs")),
        |p| fs::canonicalize(p).map_err(|e| e.to_string()),
    )?;
    let root = InputFile {
        identity,
        path: path.filter(|p| *p != "-").unwrap_or("<anon>").into(),
        source,
    };
    let mut files = Files {
        hosts: crates.targets.hosts(config),
    };
    let artifact =
        matches!(mode, Mode::Lowir) || (crates.source_client.is_some() && crates.census.is_some());
    let context = crates.context(artifact)?;
    if matches!(mode, Mode::Lowir)
        && let rustgm::support::bindings::Mode::SourceClient { provider } = &context.mode
        && context.dependencies.as_ref().is_some_and(|inventory| {
            inventory.artifacts().iter().any(|artifact| {
                artifact.identity() == provider
                    && artifact.source_descriptor().is_some_and(|descriptor| {
                        descriptor.profile()
                            == rustgm::support::crates::generics::source::Profile::Source2024ProvidedContracts
                    })
            })
        })
    {
        if crates.is_library() {
            return Err("provided-contracts-v1 currently requires an executable consumer".into());
        }
        return rustgm::lower::instances::with_provided_client(
            resolve::crates::ConsumerRequest::new(root, &mut files, config, &context), |report, facts, program| {
                emit_warnings(facts)?;
                let links = crate::link_manifest::prepare(report, facts, crates.native_links.as_deref())?;
                crate::link_manifest::write(&links, crates.native_links.as_deref())?;
                crate::emission::emit(program, count, out, crates.executable_metadata(report)?)
            },
        ).map_err(|error| semantic_error(&error))?;
    }
    if matches!(
        mode,
        Mode::Expanded
            | Mode::Types
            | Mode::Semantics
            | Mode::Relationships
            | Mode::Generics
            | Mode::Patterns
            | Mode::Layouts
            | Mode::Bodies
            | Mode::Ownership
            | Mode::Regions
            | Mode::Loans
            | Mode::Constants
            | Mode::Lowir
    ) {
        let report = resolve::expansion::analyze_with_context(root, &mut files, config, &context)
            .and_then(resolve::analyze_expanded);
        if crates.census.is_some() {
            return crate::census::run(report, crates, matches!(mode, Mode::Semantics));
        }
        let report = report.map_err(|error| semantic_error(&error))?;
        if matches!(
            mode,
            Mode::Types
                | Mode::Semantics
                | Mode::Relationships
                | Mode::Generics
                | Mode::Patterns
                | Mode::Layouts
                | Mode::Bodies
                | Mode::Ownership
                | Mode::Regions
                | Mode::Loans
                | Mode::Constants
                | Mode::Lowir
        ) {
            return semantic(report, count, mode, crates, out);
        }
        return expanded(&report, crates, count, out);
    }
    let mut package = resolve::load::load_with_context(root, &mut files, config, &context)
        .map_err(|e| e.to_string())?;
    let facts = resolve::analyze(&mut package).map_err(|e| e.to_string())?;
    if count {
        writeln!(
            out,
            "files {} modules {} names {} scopes {} definitions {} references {}",
            package.units.len(),
            package.modules.len(),
            package.names.len(),
            facts.scopes.len(),
            facts.definitions.len(),
            facts.references.len()
        )
        .map_err(|e| e.to_string())
    } else {
        resolve::render::write(&package, &facts, out).map_err(|e| e.to_string())
    }
}

/// The crate expansion view, or a procedural-macro crate's interface files.
fn expanded(
    report: &resolve::expansion::Report,
    crates: &crate::crates::Options,
    count: bool,
    out: &mut impl Write,
) -> Result<(), String> {
    if crates.procedural.writes_interface() {
        return crates.procedural.write(report);
    }
    if count {
        resolve::render::count_expanded(report, out)
    } else {
        resolve::render::expanded(report, out)
    }
    .map_err(|e| e.to_string())
}

fn phase_error(
    report: &resolve::expansion::Report,
    site: impl Into<rustgm::body::ir::ProofSite>,
    message: &str,
) -> String {
    report
        .diagnostic(report.body_error(site, message))
        .to_string()
}

fn region_proofs(
    report: &resolve::expansion::Report,
    facts: &mut rustgm::sema::model::Declarations,
    program: &rustgm::body::ir::Program,
) -> Result<rustgm::borrow::regions::Analysis, String> {
    let mut bodies = rustgm::body::regions::collect(facts)
        .map_err(str::to_owned)?
        .bodies;
    if facts.uses_source_copy()
        || bodies
            .iter()
            .any(rustgm::body::regions::Contract::requires_defining_cleanup_preparation)
    {
        let mut rows = rustgm::support::hash::HashMap::default();
        for (index, contract) in bodies.iter().enumerate() {
            if rows.insert(contract.key, index).is_some() {
                return Err("source Copy inspection has duplicate contracts".into());
            }
        }
        for body in &program.bodies {
            let index = *rows
                .get(&body.key())
                .ok_or("source Copy inspection body has no contract")?;
            rustgm::body::prepare_source_copy(facts, body, &mut bodies[index])?;
        }
    }
    let contracts = rustgm::body::regions::Contracts {
        bodies,
        callables: &facts.lifetimes.callables,
        nominal_requirements: &facts.lifetimes.nominal_requirements,
    };
    rustgm::borrow::regions::check_bodies(
        &facts.types,
        &facts.lifetimes.variances,
        &contracts,
        program,
    )
    .map_err(|e| borrow_error(report, e.source, e.message))
}
fn borrow_error(
    report: &resolve::expansion::Report,
    node: Option<rustgm::body::ir::ProofSite>,
    message: String,
) -> String {
    match node {
        Some(node) => phase_error(report, node, &message),
        None => message,
    }
}
fn ownership_view(
    report: &resolve::expansion::Report,
    facts: &mut rustgm::sema::model::Declarations,
    program: &rustgm::body::ir::Program,
    mode: Mode,
    count: bool,
    out: &mut impl Write,
) -> Result<(), String> {
    let contracts =
        region_proofs(report, facts, program).map_err(|message| failure_message(facts, message))?;
    let check = if matches!(mode, Mode::Loans) {
        rustgm::borrow::inspect
    } else {
        rustgm::borrow::check
    };
    let checked = check(
        &mut rustgm::borrow::Environment {
            types: &facts.types,
            definitions: &facts.aggregates,
            derives: &facts.derives,
            source_copy: facts.uses_source_copy(),
            copies: &mut facts.copies,
        },
        &contracts,
        program,
    )
    .map_err(|error| {
        let error = rustgm::pipeline::render_borrow_error(report, facts, error);
        failure_message(facts, borrow_error(report, error.node, error.message))
    })?;
    rustgm::lower::alignment::check(facts, program).map_err(|e| {
        failure_message(
            facts,
            report
                .diagnostic(report.body_optional_error(e.node, e.message))
                .to_string(),
        )
    })?;
    emit_warnings(facts)?;
    if matches!(mode, Mode::Loans) {
        return if count {
            rustgm::borrow::loans::view::count(&checked, out)
        } else {
            rustgm::borrow::loans::view::write_with_origins(&checked, facts.body_origins(), out)
        }
        .map_err(|e| e.to_string());
    }
    if count {
        rustgm::borrow::ownership::view::count(checked.owned(), out)
    } else {
        rustgm::borrow::ownership::view::write_with_origins(
            checked.owned(),
            facts.body_origins(),
            out,
        )
    }
    .map_err(|e| e.to_string())
}
fn semantic(
    report: resolve::expansion::Report,
    count: bool,
    mode: Mode,
    crates: &crate::crates::Options,
    out: &mut impl Write,
) -> Result<(), String> {
    let rustgm::pipeline::Analysis {
        mut facts,
        prepared,
    } = rustgm::pipeline::analyze_source(&report)
        .map_err(|error| analysis_error(&report, &error))?;
    if matches!(mode, Mode::Semantics | Mode::Relationships) {
        rustgm::sema::semantic_view::check_ordinary_profile(&report, &facts)
            .map_err(|error| semantic_error(&facts.retain_error_warnings(error)))?;
    }
    if matches!(mode, Mode::Semantics) {
        emit_warnings(&facts)?;
        return if count {
            rustgm::sema::semantic_view::count(&facts, out)
        } else {
            rustgm::sema::semantic_view::write(&report, &facts, out)
        }
        .map_err(|e| e.to_string());
    }
    if matches!(mode, Mode::Relationships) {
        emit_warnings(&facts)?;
        return if count {
            rustgm::sema::semantic_view::relationships::count(&report, &facts, out)
        } else {
            rustgm::sema::semantic_view::relationships::write(&report, &facts, out)
        }
        .map_err(|e| e.to_string());
    }
    if matches!(mode, Mode::Generics) {
        emit_warnings(&facts)?;
        return if count {
            rustgm::sema::semantic_view::generics::count(&report, &facts, out)
        } else {
            rustgm::sema::semantic_view::generics::write(&report, &facts, out)
        }
        .map_err(|e| e.to_string());
    }
    if matches!(mode, Mode::Patterns) {
        emit_warnings(&facts)?;
        return if count {
            rustgm::sema::pattern_view::count(&facts, out)
        } else {
            rustgm::sema::pattern_view::write(&facts, out)
        }
        .map_err(|e| e.to_string());
    }
    if matches!(mode, Mode::Layouts) {
        rustgm::sema::layout_view::analyze(&mut facts)
            .map_err(|error| failure_message(&facts, error.to_string()))?;
        emit_warnings(&facts)?;
        return if count {
            rustgm::sema::layout_view::count(&facts, out)
        } else {
            rustgm::sema::layout_view::write(&report, &facts, out)
        }
        .map_err(|e| e.to_string());
    }
    if matches!(mode, Mode::Constants) {
        return emit_constants(&report, &mut facts, prepared, count, out);
    }
    if matches!(mode, Mode::Lowir) {
        return emit_lowir(report, facts, prepared, crates, count, out);
    }
    if matches!(
        mode,
        Mode::Bodies | Mode::Ownership | Mode::Regions | Mode::Loans
    ) {
        return emit_body_view(&report, &mut facts, mode, count, out);
    }
    emit_warnings(&facts)?;
    if count {
        rustgm::sema::type_view::count(&facts, out)
    } else {
        rustgm::sema::type_view::write(&report, &facts, out)
    }
    .map_err(|e| e.to_string())
}

fn emit_body_view(
    report: &resolve::expansion::Report,
    facts: &mut rustgm::sema::model::Declarations,
    mode: Mode,
    count: bool,
    out: &mut impl Write,
) -> Result<(), String> {
    let mut program = rustgm::body::build(report, facts)
        .map_err(|error| semantic_error(&facts.retain_error_warnings(error)))?;
    if matches!(mode, Mode::Ownership | Mode::Regions | Mode::Loans) {
        rustgm::body::promote::analyze(report, facts, &mut program)
            .map_err(|error| semantic_error(&facts.retain_error_warnings(error)))?;
    }
    // Selected patterns have become explicit places and binding actions.
    // Ownership and lowering consume those actions, so release this arena.
    drop(std::mem::take(&mut facts.patterns));
    if matches!(mode, Mode::Regions) {
        let contracts = region_proofs(report, facts, &program)
            .map_err(|message| failure_message(facts, message))?;
        emit_warnings(facts)?;
        return if count {
            rustgm::borrow::regions::view::count(&contracts, out)
        } else {
            rustgm::borrow::regions::view::write_with_origins(&contracts, facts.body_origins(), out)
        }
        .map_err(|e| e.to_string());
    }
    if matches!(mode, Mode::Ownership | Mode::Loans) {
        return ownership_view(report, facts, &program, mode, count, out);
    }
    emit_warnings(facts)?;
    if count {
        rustgm::body::body_view::count(&program, out)
    } else {
        rustgm::body::body_view::write_with_origins(
            &program,
            &facts.types,
            facts.body_origins(),
            out,
        )
    }
    .map_err(|e| e.to_string())
}

/// Render a lowering failure; the bring-up profile also names its owning function.
fn lowering_error(
    report: &resolve::expansion::Report,
    facts: &mut rustgm::sema::model::Declarations,
    error: resolve::package::Error,
) -> String {
    let attribution = crate::bringup::attribute(report, Some(facts), &error)
        .and_then(|()| crate::bringup::unproven(report, facts));
    let message = semantic_error(&facts.retain_error_warnings(error));
    match attribution {
        Ok(()) => message,
        Err(failure) => format!("{message}; bring-up attribution failed: {failure}"),
    }
}
/// Render an analysis failure; the bring-up profile also names the functions
/// whose bodies did not type, which the typing stage set aside.
fn analysis_error(report: &resolve::expansion::Report, error: &resolve::package::Error) -> String {
    let attribution = crate::bringup::attribute(report, None, error);
    let message = semantic_error(error);
    match attribution {
        Ok(()) => message,
        Err(failure) => format!("{message}; bring-up attribution failed: {failure}"),
    }
}
fn semantic_error(error: &resolve::package::Error) -> String {
    let message = error.to_string();
    match write_warnings(error.warnings()) {
        Ok(()) => message,
        Err(failure) => format!("{message}; warning rendering failed: {failure}"),
    }
}
fn failure_message(facts: &rustgm::sema::model::Declarations, message: String) -> String {
    match emit_warnings(facts) {
        Ok(()) => message,
        Err(failure) => format!("{message}; warning rendering failed: {failure}"),
    }
}
fn emit_warnings(facts: &rustgm::sema::model::Declarations) -> Result<(), String> {
    write_warnings(facts.warnings())
}
fn write_warnings<'a>(
    warnings: impl IntoIterator<Item = &'a resolve::package::Warning>,
) -> Result<(), String> {
    let mut stderr = io::stderr().lock();
    for warning in warnings {
        writeln!(
            stderr,
            "warning[{}]: {}",
            warning.code.name(),
            warning.diagnostic
        )
        .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn emit_constants(
    report: &resolve::expansion::Report,
    facts: &mut rustgm::sema::model::Declarations,
    prepared: rustgm::pipeline::Prepared,
    count: bool,
    out: &mut impl Write,
) -> Result<(), String> {
    let inventory = rustgm::lower::instances::inspect_prepared(
        report,
        facts,
        prepared,
        rustgm::lower::constant_view::inspect,
    )
    .map_err(|error| semantic_error(&facts.retain_error_warnings(error)))?
    .map_err(|message| failure_message(facts, message.to_owned()))?;
    emit_warnings(facts)?;
    if count {
        inventory.count(out)
    } else {
        inventory.write(out)
    }
    .map_err(|e| e.to_string())
}

fn emit_lowir(
    mut report: resolve::expansion::Report,
    mut facts: rustgm::sema::model::Declarations,
    prepared: rustgm::pipeline::Prepared,
    crates: &crate::crates::Options,
    count: bool,
    out: &mut impl Write,
) -> Result<(), String> {
    if let Some(path) = &crates.export_census {
        return crate::export_census::run(&report, &mut facts, prepared, crates, path);
    }
    let (lowir, interface) = if crates.is_library() {
        let identity = crates
            .identity()
            .map_err(|message| failure_message(&facts, message))?
            .ok_or_else(|| failure_message(&facts, "missing library identity".into()))?;
        let built = if report.package.source_core().is_some() || crates.source_profile.is_some() {
            rustgm::lower::instances::build_source_library_profile(
                &report,
                &mut facts,
                identity,
                prepared,
                crates
                    .source_profile
                    .unwrap_or(rustgm::lower::instances::SourcePublication::FunctionContracts),
            )
        } else {
            rustgm::lower::instances::build_library_prepared(
                &report, &mut facts, identity, prepared,
            )
        };
        let (lowir, interface) =
            built.map_err(|error| lowering_error(&report, &mut facts, error))?;
        (lowir, Some(interface))
    } else {
        if let Some(identity) = crates
            .identity()
            .map_err(|message| failure_message(&facts, message))?
        {
            facts
                .crates
                .get_or_insert_default()
                .set_identity(identity)
                .map_err(|message| failure_message(&facts, message.to_owned()))?;
        }
        let no_main = report
            .package
            .program_no_main()
            .map_err(|message| failure_message(&facts, message.to_owned()))?;
        let entry = if no_main {
            None
        } else {
            Some(
                rustgm::sema::entry::select(&mut report, &facts).map_err(|error| {
                    semantic_error(&facts.retain_error_warnings(report.diagnostic(error)))
                })?,
            )
        };
        let roots = rustgm::lower::Roots {
            entry,
            exports: &[],
        };
        let lowir =
            rustgm::lower::instances::build_roots_prepared(&report, &mut facts, roots, prepared)
                .map_err(|error| lowering_error(&report, &mut facts, error))?;
        (lowir, None)
    };
    crate::bringup::unproven(&report, &facts)
        .map_err(|error| failure_message(&facts, error.to_string()))?;
    let native_links =
        crate::link_manifest::prepare(&report, &facts, crates.native_links.as_deref())
            .map_err(|message| failure_message(&facts, message))?;
    if let (Some(path), Some(interface)) = (&crates.metadata, interface.as_ref()) {
        let bytes = rustgm::support::crates::encode(interface)
            .map_err(|message| failure_message(&facts, message.to_owned()))?;
        fs::write(path, bytes).map_err(|error| failure_message(&facts, error.to_string()))?;
    }
    crate::link_manifest::write_for_program(&native_links, crates.native_links.as_deref(), &lowir)
        .map_err(|message| failure_message(&facts, message))?;
    let executable = crates
        .executable_metadata(&report)
        .map_err(|message| failure_message(&facts, message))?;
    emit_warnings(&facts)?;
    drop(facts);
    drop(report);
    crate::emission::emit(&lowir, count, out, executable)
}
