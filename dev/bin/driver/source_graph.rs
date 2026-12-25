use crate::fasthash::{HashMap, HashSet};
use std::os::unix::ffi::OsStrExt;

use super::library::{Export, Input as LibraryInput, Libraries, Object, Publication};
use super::{
    DepInfo, Edition, Failure, File, FileSystem, Invocation, LintSetting, Mode, OsStr, OsString,
    Path, SourceFiles, Write, cfg, io, names, parse_edition, procedural, read_input, target_census,
};

#[derive(Default)]
pub(super) struct Guests {
    pub(super) libraries: Libraries,
    units: Vec<Guest>,
    cfgs: HashMap<String, Vec<OsString>>,
    environments: HashMap<String, HashMap<String, String>>,
    macros: HashMap<String, procedural::Selection>,
    crate_names: HashMap<String, String>,
    externs: HashMap<String, Vec<(String, String)>>,
    dep_infos: HashMap<String, DepInfo>,
    stable: HashSet<String>,
    profiles: HashMap<String, Profile>,
    // The final guest is a library, as when rustc checks a library crate.
    final_library: bool,
    // The guest whose reads the session returns, as its unit's recipe
    // records them.
    reads_of: Option<String>,
    // Where that guest's warnings go in place of `RustGM`'s own lines.
    warnings: Option<std::sync::Arc<dyn WarningSink + Send + Sync>>,
}

/// Writes one crate's warnings in place of `RustGM`'s own lines: rustc's
/// interface renders them in rustc's diagnostic formats.
pub(super) trait WarningSink {
    fn warn(&self, warnings: &[names::Warning]) -> io::Result<()>;
}

/// What rustc's interface gives one guest beyond the course options: its
/// own `-C debug-assertions` and `-C overflow-checks`, the `proc_macro` cfg
/// of its crate type, its own lint levels in place of the session's, and
/// whether its environment holds every variable it may read.
#[derive(Clone, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is one of rustc's independent per-crate settings"
)]
pub(super) struct Profile {
    pub(super) debug_assertions: bool,
    pub(super) overflow_checks: Option<bool>,
    pub(super) proc_macro: bool,
    pub(super) lints: Option<Lints>,
    // A crate compiled again from its recipe reads only the variables it
    // read in its own unit; any other is absent, as it was there.
    pub(super) closed_environment: bool,
    // rustc's `--test`: `cfg(test)` and a generated harness `main`.
    pub(super) test_harness: bool,
}

/// A guest's lint levels: the `--cap-lints` level, and the command line's
/// levels in order.
#[derive(Clone)]
pub(super) struct Lints {
    pub(super) cap: Option<LintCap>,
    pub(super) levels: Box<[LintSetting]>,
}

/// `--cap-lints`: no lint is reported above this level.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LintCap {
    Allow,
    Warn,
}

/// What a session read and links: the native libraries its crates name, and
/// the reads of the guest `Guests::set_reads` selects.
pub(super) struct Built {
    pub(super) library: Option<Publication>,
    pub(super) lowir: Option<Vec<u8>>,
    pub(super) objects: Vec<Object>,
    pub(super) links: names::NativeLinks,
    pub(super) reads: Option<super::Reads>,
}

struct Guest {
    // The key that names this guest on the command line. It is also the
    // crate name unless `--source-guest-crate-name` gives another.
    name: String,
    crate_name: Option<String>,
    edition: Option<Edition>,
    path: OsString,
    cfg: Option<cfg::Options>,
    externs: Option<Vec<(String, String)>>,
    dep_info: Option<DepInfo>,
    stable: bool,
    profile: Profile,
}

impl Guest {
    fn crate_name(&self) -> &str {
        self.crate_name.as_deref().unwrap_or(&self.name)
    }

    /// A renamed guest keeps its key as the disambiguator, so two crates of
    /// one name keep distinct identities.
    fn identity(&self) -> Option<names::LibraryIdentity> {
        let disambiguator = if self.crate_name.is_some() {
            &self.name
        } else {
            "source"
        };
        names::LibraryIdentity::new(self.crate_name(), disambiguator)
    }
}

impl Guests {
    pub(super) fn is_empty(&self) -> bool {
        self.units.is_empty()
    }

    pub(super) fn present(&self) -> bool {
        !self.units.is_empty()
            || !self.cfgs.is_empty()
            || !self.environments.is_empty()
            || !self.macros.is_empty()
            || !self.crate_names.is_empty()
            || !self.externs.is_empty()
            || !self.dep_infos.is_empty()
            || !self.stable.is_empty()
            || !self.profiles.is_empty()
    }

    /// Give `guest` rustc's settings that the course options do not spell.
    pub(super) fn set_profile(&mut self, guest: &str, profile: Profile) {
        self.profiles.insert(guest.into(), profile);
    }

    /// Write `guest`'s dep-info with a rule for each of `targets`.
    pub(super) fn set_dep_info(&mut self, guest: &str, dep_info: DepInfo) {
        self.dep_infos.insert(guest.into(), dep_info);
    }

    /// Compile the final guest as a library rather than the program.
    pub(super) fn set_final_library(&mut self) {
        self.final_library = true;
    }

    /// Return what `guest`'s expansion reads.
    pub(super) fn set_reads(&mut self, guest: &str) {
        self.reads_of = Some(guest.into());
    }

    /// Give the warnings of the guest `set_reads` selects to `sink`. A
    /// session's other crates belong to other units, which report their
    /// own warnings, so theirs are not written.
    pub(super) fn set_warnings(&mut self, sink: std::sync::Arc<dyn WarningSink + Send + Sync>) {
        self.warnings = Some(sink);
    }

    pub(super) fn parse(
        &mut self,
        option: &[u8],
        args: &mut impl Iterator<Item = OsString>,
    ) -> Result<bool, Failure> {
        match option {
            b"--source-guest" => {
                let value = args.next().ok_or(Failure::Usage(
                    "--source-guest requires NAME[@EDITION]=ROOT.rs",
                ))?;
                let (head, path) = split_value(&value)?;
                let path = path
                    .filter(|path| !path.is_empty() && *path != "-")
                    .ok_or(Failure::Usage("expected a source guest file"))?;
                // The edition option can follow the guest on the command line.
                // Resolve inherited editions only after parsing all arguments.
                let (name, edition) = match head.split_once('@') {
                    Some((name, edition)) => (name, Some(parse_edition(edition.as_bytes())?)),
                    None => (head, None),
                };
                self.units.push(Guest {
                    name: name.into(),
                    crate_name: None,
                    edition,
                    path: path.into(),
                    cfg: None,
                    externs: None,
                    dep_info: None,
                    stable: false,
                    profile: Profile::default(),
                });
            }
            b"--source-guest-stable" => {
                let guest = args.next().ok_or(Failure::Usage(
                    "--source-guest-stable requires a source guest",
                ))?;
                let guest = guest
                    .into_string()
                    .map_err(|_| Failure::Usage("invalid source guest name"))?;
                if !self.stable.insert(guest) {
                    return Err(Failure::Usage("repeated --source-guest-stable"));
                }
            }
            b"--source-guest-dep-info" => {
                const EXPECTED: Failure =
                    Failure::Usage("--source-guest-dep-info requires GUEST=PATH");
                let value = args.next().ok_or(EXPECTED)?;
                let (guest, path) = split_value(&value)?;
                let path: std::path::PathBuf =
                    path.filter(|path| !path.is_empty()).ok_or(EXPECTED)?.into();
                let dep_info = DepInfo {
                    targets: vec![path.clone()],
                    path,
                    relative_to: None,
                };
                if self.dep_infos.insert(guest.into(), dep_info).is_some() {
                    return Err(Failure::Usage("repeated source guest dep-info"));
                }
            }
            b"--source-guest-crate-name" => {
                const EXPECTED: Failure =
                    Failure::Usage("--source-guest-crate-name requires GUEST=NAME");
                let value = args.next().ok_or(EXPECTED)?;
                let (guest, name) = split_value(&value)?;
                let name = name.and_then(OsStr::to_str).ok_or(EXPECTED)?;
                if self.crate_names.insert(guest.into(), name.into()).is_some() {
                    return Err(Failure::Usage("repeated source guest crate name"));
                }
            }
            b"--source-guest-extern" => {
                const EXPECTED: Failure =
                    Failure::Usage("--source-guest-extern requires GUEST[=ALIAS=TARGET]");
                let value = args.next().ok_or(EXPECTED)?;
                let (guest, setting) = split_value(&value)?;
                // A bare GUEST gives the guest its own extern list, even an
                // empty one, in place of every earlier crate.
                let externs = self.externs.entry(guest.into()).or_default();
                if let Some(setting) = setting {
                    let (alias, target) = setting
                        .to_str()
                        .and_then(|setting| setting.split_once('='))
                        .filter(|(alias, target)| !alias.is_empty() && !target.is_empty())
                        .ok_or(EXPECTED)?;
                    externs.push((alias.into(), target.into()));
                }
            }
            b"--source-guest-cfg" => {
                let value = args
                    .next()
                    .ok_or(Failure::Usage("expected a source guest cfg"))?;
                let (name, setting) = split_value(&value)?;
                let cfg = self.cfgs.entry(name.into()).or_default();
                if let Some(setting) = setting {
                    cfg.push(setting.into());
                }
            }
            b"--source-guest-env" => {
                const EXPECTED: Failure =
                    Failure::Usage("--source-guest-env requires NAME=VARIABLE=VALUE");
                let value = args.next().ok_or(EXPECTED)?;
                let (guest, setting) = split_value(&value)?;
                let (name, value) = setting
                    .and_then(OsStr::to_str)
                    .and_then(|setting| setting.split_once('='))
                    .filter(|(name, _)| !name.is_empty())
                    .ok_or(EXPECTED)?;
                self.environments
                    .entry(guest.into())
                    .or_default()
                    .insert(name.into(), value.into());
            }
            b"--source-guest-proc-macro-extern" | b"--source-guest-proc-macro-host" => {
                const EXPECTED: Failure =
                    Failure::Usage("expected GUEST=NAME=PATH for source guest procedural macro");
                let value = args.next().ok_or(EXPECTED)?;
                let (guest, selection) = split_value(&value)?;
                self.macros.entry(guest.into()).or_default().insert(
                    option == b"--source-guest-proc-macro-extern",
                    selection.ok_or(EXPECTED)?,
                )?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub(super) fn validate(
        &mut self,
        core_name: &str,
        edition: Edition,
        overflow_checks: bool,
        unwind: bool,
        application_macros: &procedural::Selection,
    ) -> Result<(), Failure> {
        let mut names: HashSet<&str> = HashSet::default();
        for guest in &mut self.units {
            guest.crate_name = self.crate_names.remove(&guest.name);
            guest.dep_info = self.dep_infos.remove(&guest.name);
            guest.stable = self.stable.remove(&guest.name);
            guest.profile = self.profiles.remove(&guest.name).unwrap_or_default();
            if let Some(externs) = self.externs.remove(&guest.name) {
                for (alias, target) in &externs {
                    if names::LibraryIdentity::new(alias, "source").is_none() {
                        return Err(Failure::Usage("invalid source guest extern alias"));
                    }
                    if target != core_name && !names.contains(target.as_str()) {
                        return Err(Failure::Usage(
                            "--source-guest-extern: the target is not an earlier source guest",
                        ));
                    }
                }
                guest.externs = Some(externs);
            }
            if guest.identity().is_none() {
                return Err(Failure::Usage("invalid source guest name"));
            }
            if guest.name == core_name
                || guest.crate_name() == core_name
                || !names.insert(&guest.name)
            {
                return Err(Failure::Usage("duplicate source crate name"));
            }
            if let Some(settings) = self.cfgs.remove(&guest.name) {
                let mut cfg = cfg::Options::default();
                cfg.enable_body_attributes();
                cfg.overflow_checks = guest.profile.overflow_checks.unwrap_or(overflow_checks);
                cfg.unwind = unwind;
                cfg.build.debug_assertions = guest.profile.debug_assertions;
                cfg.build.proc_macro = guest.profile.proc_macro;
                if guest.profile.test_harness {
                    cfg.enable_test_harness();
                }
                for setting in settings {
                    cfg.define_expansion(setting, guest.edition.unwrap_or(edition))
                        .map_err(Failure::Usage)?;
                }
                guest.cfg = Some(cfg);
            } else if self.environments.contains_key(&guest.name) {
                return Err(Failure::Usage(
                    "--source-guest-env: the crate needs its own --source-guest-cfg scope",
                ));
            }
        }
        if !self.cfgs.is_empty() {
            return Err(Failure::Usage(
                "--source-guest-cfg: no --source-guest names this crate",
            ));
        }
        if !self.crate_names.is_empty()
            || !self.externs.is_empty()
            || !self.dep_infos.is_empty()
            || !self.stable.is_empty()
            || !self.profiles.is_empty()
        {
            return Err(Failure::Usage(
                "a crate name, extern, dep-info or stable channel names no earlier --source-guest",
            ));
        }
        if self
            .environments
            .keys()
            .any(|name| !names.contains(name.as_str()))
        {
            return Err(Failure::Usage(
                "--source-guest-env: no --source-guest names this crate",
            ));
        }
        if self
            .macros
            .keys()
            .any(|guest| !names.contains(guest.as_str()))
        {
            return Err(Failure::Usage(
                "procedural macros name an undeclared source guest",
            ));
        }
        for selection in self.macros.values() {
            selection.validate()?;
        }
        if !application_macros.is_empty()
            && self
                .units
                .last()
                .is_some_and(|guest| self.macros.contains_key(&guest.name))
        {
            return Err(Failure::Usage(
                "select application procedural macros in one place",
            ));
        }
        Ok(())
    }

    pub(super) fn validate_macro_crate(
        &self,
        name: Option<&str>,
        interface: bool,
    ) -> Result<(), Failure> {
        let Some(name) = name else { return Ok(()) };
        let valid = if interface {
            self.units
                .last()
                .is_some_and(|guest| guest.crate_name() == name)
        } else {
            self.units
                .iter()
                .rev()
                .skip(1)
                .any(|guest| guest.crate_name() == name)
        };
        if !valid {
            return Err(Failure::Usage(
                "procedural macro crate is missing from the source graph",
            ));
        }
        Ok(())
    }
}

fn split_value(value: &OsStr) -> Result<(&str, Option<&OsStr>), Failure> {
    let bytes = value.as_encoded_bytes();
    let (name, argument) = match bytes.iter().position(|&byte| byte == b'=') {
        Some(index) => {
            // The split is at the ASCII '=' boundary of an OsString.
            let argument = OsStr::from_bytes(&bytes[index + 1..]);
            (&bytes[..index], Some(argument))
        }
        None => (bytes, None),
    };
    let name =
        std::str::from_utf8(name).map_err(|_| Failure::Usage("invalid source crate name"))?;
    Ok((name, argument))
}

impl Invocation {
    /// Check aliases before opening the output or starting the first unit.
    pub(super) fn validate_roots(&self, files: &dyn SourceFiles) -> Result<(), Failure> {
        let mut roots = HashSet::default();
        let imports = &self.source_graph.libraries.imports;
        if let Some(source) = self.source.as_deref().filter(|path| *path != "-")
            && !self
                .crate_name
                .as_ref()
                .is_some_and(|name| imports.contains_key(name))
        {
            roots.insert(
                files
                    .canonicalize(Path::new(source))
                    .map_err(Failure::Read)?,
            );
        }
        for guest in &self.source_graph.units {
            if imports.contains_key(&guest.name) {
                continue;
            }
            let path = files
                .canonicalize(Path::new(&guest.path))
                .map_err(Failure::Read)?;
            if !roots.insert(path) {
                return Err(Failure::Metadata(format!(
                    "{} shares its root source with another crate",
                    guest.name
                )));
            }
        }
        Ok(())
    }

    pub(super) fn run_proc_macro_interface(&self, files: &dyn SourceFiles) -> Result<(), Failure> {
        let Mode::ExpandedCrate(cfg) = &self.mode else {
            return Err(Failure::Usage(
                "procedural interfaces require expanded crates",
            ));
        };
        let guest = self
            .source_graph
            .units
            .last()
            .ok_or(Failure::Usage("expected a procedural macro guest"))?;
        let input = read_input(
            files,
            Some(&guest.path),
            guest.edition.unwrap_or(self.edition),
        )?;
        procedural::write_interface(
            &input,
            guest.cfg.as_ref().unwrap_or(cfg),
            guest.crate_name(),
            &self.procedural,
            || self.expand_source_graph(files),
        )
    }

    pub(super) fn run_source_graph(
        &self,
        files: &dyn SourceFiles,
        emit: impl FnOnce(names::ObjectWriter, u32, Option<&Path>) -> io::Result<()>,
    ) -> Result<(), Failure> {
        let Mode::LowIr(cfg) = &self.mode else {
            return Err(Failure::Usage("source graphs require LowIR"));
        };
        if let Some(path) = self.metadata.target_census.path() {
            let mut census = names::TargetIntrinsicCensus::default();
            self.build_source_graph(
                files,
                cfg,
                |_, _| {
                    Err(Failure::Metadata(
                        "unexpected object during target census".into(),
                    ))
                },
                Observer::Census(&mut census),
            )?;
            return target_census::write(path, census);
        }
        let write_error = |error| Failure::Write("LowIR", error);
        let links = if let Some(level) = self.object_opt {
            let mut writer = names::ObjectWriter::new(files.open_backend())
                .map_err(|error| Failure::Write("object", error))?;
            let built = self.build_source_graph(
                files,
                cfg,
                |program, identity| {
                    writer
                        .write_unit(program, identity)
                        .map_err(|error| Failure::Write("object", error))
                },
                Observer::Compile,
            )?;
            emit(writer, level, self.output.as_deref().map(Path::new))
                .map_err(|error| Failure::Write("object", error))?;
            built.links
        } else if let Some(path) = &self.output {
            self.write_source_graph(files, cfg, File::create(path).map_err(write_error)?)?
        } else {
            let mut pending = super::graph_stdout::GraphStdout::default();
            let links = self.write_source_graph(files, cfg, &mut pending)?;
            pending.publish().map_err(write_error)?;
            links
        };
        if let Some(path) = &self.metadata.native_links {
            let error = |error| Failure::Write("native links", error);
            links
                .write(File::create(path).map_err(error)?)
                .map_err(error)?;
        }
        Ok(())
    }

    fn write_source_graph(
        &self,
        files: &dyn SourceFiles,
        cfg: &cfg::Options,
        out: impl Write,
    ) -> Result<names::NativeLinks, Failure> {
        let error = |error| Failure::Write("LowIR", error);
        let mut writer = names::UnitWriter::new(out);
        let built = self.build_source_graph(
            files,
            cfg,
            |program, identity| writer.write(program, identity).map_err(error),
            Observer::Compile,
        )?;
        writer.finish().map_err(error)?;
        Ok(built.links)
    }

    /// Compile the graph as rustc compiles its final crate: every unit
    /// expands, checks and lowers, and `write_unit` receives each unit's
    /// program in order.
    pub(super) fn compile_source_graph(
        &self,
        files: &dyn SourceFiles,
        write_unit: impl FnMut(names::Program, &names::LibraryIdentity) -> Result<(), Failure>,
    ) -> Result<Built, Failure> {
        let Mode::LowIr(cfg) = &self.mode else {
            return Err(Failure::Usage("source graphs require LowIR"));
        };
        self.validate_roots(files)?;
        self.build_source_graph(files, cfg, write_unit, Observer::Compile)
    }

    /// Compile the graph's libraries and return its final guest expanded,
    /// as a procedural-macro interface reads the macro crate.
    pub(super) fn expand_source_graph(
        &self,
        files: &dyn SourceFiles,
    ) -> Result<names::Graph, Failure> {
        let (Mode::LowIr(cfg) | Mode::ExpandedCrate(cfg)) = &self.mode else {
            return Err(Failure::Usage("source graphs require LowIR"));
        };
        // The interface session selects the expanded-crate view, but its
        // libraries compile as the host session compiles them.
        let mut cfg = cfg.clone();
        cfg.enable_body_attributes();
        cfg.parsing.expansion_view = false;
        self.validate_roots(files)?;
        let mut expanded = None;
        self.build_source_graph(
            files,
            &cfg,
            |_, _| {
                Err(Failure::Metadata(
                    "unexpected object while expanding a source graph".into(),
                ))
            },
            Observer::Expand(&mut expanded),
        )?;
        expanded.ok_or(Failure::Usage("expected a final source guest"))
    }

    /// The final guest's identity, which names its program's symbols.
    pub(super) fn final_identity(&self) -> Option<names::LibraryIdentity> {
        self.source_graph.units.last().and_then(Guest::identity)
    }

    fn build_source_graph(
        &self,
        files: &dyn SourceFiles,
        cfg: &cfg::Options,
        mut write_unit: impl FnMut(names::Program, &names::LibraryIdentity) -> Result<(), Failure>,
        mut observer: Observer<'_>,
    ) -> Result<Built, Failure> {
        let mut artifacts = names::SourceArtifacts::default();
        let core = self
            .library_identity
            .as_ref()
            .ok_or(Failure::Usage("expected source core identity"))?;
        let core_name = self
            .crate_name
            .as_deref()
            .ok_or(Failure::Usage("expected source core name"))?;
        let mut options = self.source_options.clone();
        options.bodies.portable = true;
        options.bodies.resumable = true;
        // The source sysroot uses the pointer ABI for transparent carriers,
        // including erased calls that pass a NonNull in place of a reference.
        // Publish that choice with core so guests use the same calling convention.
        options.layout.pointer_abi = true;
        // Hosted producers and consumers share this layout, including
        // core. Keep the standalone LowIR provider ABI unchanged.
        options.layout.compact = true;
        let mut allocator = names::AllocatorSelection::default();
        let mut links = names::NativeLinks::default();
        let mut reads = None;
        let mut objects = Vec::new();
        let mut library_output = None;
        let mut lowir = None;
        let libraries = &self.source_graph.libraries;
        let collect_links = self.metadata.native_links.is_some();
        let mut build = |unit: SourceUnit<'_>| {
            if let Some(image) = libraries.imports.get(unit.key) {
                let input = LibraryInput::open(image)?;
                let (allocation, native) = artifacts
                    .import(
                        unit.key,
                        unit.name,
                        unit.identity,
                        &input.header,
                        input.metadata,
                    )
                    .map_err(Failure::Metadata)?;
                allocator
                    .extend(&allocation)
                    .map_err(|message| Failure::Metadata(message.into()))?;
                links.extend(native);
                if let Some(object) = input.object {
                    objects.push(object);
                }
                return Ok(());
            }
            let inputs = if unit.provider {
                None
            } else {
                Some(artifacts.inputs(unit.externs).map_err(Failure::Metadata)?)
            };
            let (graph, read) = unit.expand(files, inputs, self.procedural.timeout)?;
            if read.is_some() {
                reads = read;
            }
            match &mut observer {
                Observer::Compile => {}
                Observer::Census(census) => {
                    census
                        .record(&graph)
                        .map_err(|error| Failure::SourceUnit(unit.name.into(), error))?;
                    if !unit.library {
                        return Ok(());
                    }
                }
                Observer::Expand(expanded) => {
                    if !unit.library {
                        **expanded = Some(graph);
                        return Ok(());
                    }
                }
            }
            let allocation = allocator
                .include(&graph, !unit.library)
                .map_err(|error| Failure::SourceUnit(unit.name.into(), error))?;
            let (program, metadata, native) =
                unit.compile(graph, collect_links, links.links_libc())?;
            let emitted = matches!(observer, Observer::Compile) && program.is_some();
            if matches!(observer, Observer::Compile)
                && let Some(mut program) = program
            {
                // The same writers also build rlibs and installed sysroots.
                // Consumers in other objects need their Rust definitions.
                if matches!(libraries.export, Export::None) {
                    program.localize_rust_functions();
                }
                if libraries.lowir && unit.track_reads {
                    let mut bytes = Vec::new();
                    let mut writer = names::UnitWriter::new(&mut bytes);
                    writer
                        .write_borrowed(&mut program, unit.identity)
                        .and_then(|()| writer.finish())
                        .map_err(|error| Failure::Write("LowIR", error))?;
                    lowir = Some(bytes);
                }
                write_unit(program, unit.identity)?;
            }
            if let Some(mut metadata) = metadata {
                if matches!(libraries.export, Export::Sysroot(_))
                    || (unit.track_reads && matches!(libraries.export, Export::Crate))
                {
                    let header = metadata
                        .hosted_header(&allocation, &native)
                        .map_err(|message| Failure::Metadata(message.into()))?;
                    let output = Publication {
                        header,
                        metadata,
                        objects: Vec::new(),
                    };
                    if let Export::Sysroot(root) = &libraries.export {
                        output
                            .write(&root.join(format!("{}.rmeta", unit.key)), "", 0, false)
                            .map_err(|error| Failure::Write("sysroot library", error))?;
                        metadata = output.metadata;
                    } else {
                        library_output = Some(output);
                        if emitted {
                            links.extend(native);
                        }
                        return Ok(());
                    }
                }
                artifacts
                    .publish(unit.key, unit.name, metadata)
                    .map_err(Failure::Metadata)?;
            }
            if emitted {
                links.extend(native);
            }
            Ok(())
        };
        let core_profile = Profile::default();
        build(SourceUnit {
            key: core_name,
            name: core_name,
            externs: None,
            dep_info: None,
            channel: options.channel,
            profile: &core_profile,
            track_reads: false,
            edition: self.edition,
            path: self.source.as_deref(),
            cfg,
            environment: None,
            macros: None,
            identity: core,
            options: &options,
            provider: true,
            library: true,
            warnings: None,
        })?;
        options.sysroot = names::Sysroot::Client(core.crate_identity().clone());
        let mut guests = self.source_graph.units.iter().peekable();
        // Hosts selected by earlier guests serve the macros they re-export.
        let mut inherited = procedural::Selection::default();
        while let Some(guest) = guests.next() {
            let identity = guest
                .identity()
                .ok_or(Failure::Usage("invalid source guest name"))?;
            options.identity = Some(Box::new(identity.crate_identity().clone()));
            let library = guests.peek().is_some() || self.source_graph.final_library;
            let macros = self
                .source_graph
                .macros
                .get(&guest.name)
                .or_else(|| (!library).then_some(&self.procedural.selected));
            let mut selection = macros.cloned().unwrap_or_default();
            selection.inherit(&inherited);
            if let Some(macros) = macros {
                inherited.inherit(macros);
            }
            build(SourceUnit {
                key: &guest.name,
                name: guest.crate_name(),
                externs: guest.externs.as_deref(),
                edition: guest.edition.unwrap_or(self.edition),
                path: Some(&guest.path),
                identity: &identity,
                cfg: guest.cfg.as_ref().unwrap_or(cfg),
                environment: self.source_graph.environments.get(&guest.name),
                dep_info: guest.dep_info.as_ref(),
                channel: if guest.stable {
                    names::ReleaseChannel::Stable
                } else {
                    options.channel
                },
                profile: &guest.profile,
                track_reads: self.source_graph.reads_of.as_deref() == Some(guest.name.as_str()),
                macros: Some(&selection).filter(|selection| !selection.is_empty()),
                options: &options,
                provider: false,
                library,
                warnings: self.source_graph.warnings.as_deref().map(|sink| {
                    let own = self.source_graph.reads_of.as_deref() == Some(guest.name.as_str());
                    (sink as &dyn WarningSink, own)
                }),
            })?;
        }
        Ok(Built {
            links,
            reads,
            objects,
            lowir,
            library: library_output,
        })
    }
}

/// What a session does with its units besides compiling them.
enum Observer<'a> {
    /// Write each unit's program.
    Compile,
    /// Record each unit's target intrinsics and write no program.
    Census(&'a mut names::TargetIntrinsicCensus),
    /// Write no program, and keep the final guest expanded, unchecked.
    Expand(&'a mut Option<names::Graph>),
}

struct SourceUnit<'a> {
    key: &'a str,
    dep_info: Option<&'a DepInfo>,
    channel: names::ReleaseChannel,
    profile: &'a Profile,
    track_reads: bool,
    name: &'a str,
    externs: Option<&'a [(String, String)]>,
    edition: Edition,
    path: Option<&'a OsStr>,
    cfg: &'a cfg::Options,
    environment: Option<&'a HashMap<String, String>>,
    macros: Option<&'a procedural::Selection>,
    options: &'a names::SourceOptions,
    identity: &'a names::LibraryIdentity,
    provider: bool,
    library: bool,
    // rustc's interface takes the warnings, and whether they are the unit's.
    warnings: Option<(&'a dyn WarningSink, bool)>,
}

impl SourceUnit<'_> {
    fn expand(
        &self,
        files: &dyn SourceFiles,
        inputs: Option<names::MetadataInputs>,
        timeout: Option<std::time::Duration>,
    ) -> Result<(names::Graph, Option<super::Reads>), Failure> {
        let input = read_input(files, self.path, self.edition)?;
        let root = input.canonical.clone();
        let mut provider = FileSystem {
            files,
            environment: self.environment,
            closed: self.profile.closed_environment,
            macros: self
                .macros
                .map(|selection| procedural::Hosts::load(selection, timeout, self.environment))
                .transpose()
                .map_err(Failure::Read)?
                .flatten(),
            reads: (self.dep_info.is_some() || self.track_reads).then(super::Reads::default),
        };
        let mut options = self.options.clone();
        options.channel = self.channel;
        if let Some(lints) = &self.profile.lints {
            options.lint_profile = names::LintProfile::Rustc;
            options.cap_lints = lints.cap == Some(LintCap::Allow);
            options.lint_cap = (lints.cap == Some(LintCap::Warn))
                .then_some(crate::syntax::configuration::Level::Warn);
            options.lint_levels.clone_from(&lints.levels);
        }
        if let Some(overflow_checks) = self.profile.overflow_checks {
            options.overflow_checks = overflow_checks;
            options.arithmetic = if overflow_checks {
                names::Arithmetic::Checked
            } else {
                names::Arithmetic::Wrapping
            };
        }
        let graph = names::expand(
            input,
            &mut provider,
            self.cfg,
            Some(self.name),
            inputs,
            options,
        )
        .map_err(|error| Failure::SourceUnit(self.name.into(), error))?;
        if let (Some(dep_info), Some(root), Some(reads)) =
            (self.dep_info, root, provider.reads.as_ref())
        {
            super::write_dep_info(dep_info, &root, reads)
                .map_err(|error| Failure::Write("dep-info", error))?;
        }
        Ok((graph, provider.reads.filter(|_| self.track_reads)))
    }

    fn compile(
        &self,
        mut graph: names::Graph,
        collect_links: bool,
        libc: bool,
    ) -> Result<
        (
            Option<names::Program>,
            Option<names::MetadataOutput>,
            names::NativeLinks,
        ),
        Failure,
    > {
        let error = |error| Failure::SourceUnit(self.name.into(), error);
        if self.library && !self.provider {
            graph.retain_source_async_drop_bodies();
        }
        // Cargo can provide both standard panic runtimes in one source graph.
        // Both provide metadata, but only the selected runtime is linked.
        let unused_runtime = self.library
            && matches!(
                (self.cfg.unwind, self.name),
                (true, "panic_abort") | (false, "panic_unwind")
            )
            && graph.declares_panic_runtime();
        let links = if collect_links {
            graph.native_links(self.cfg).map_err(error)?
        } else {
            // Discover runtime support even when no manifest was requested.
            graph.native_links(self.cfg).unwrap_or_default()
        };
        let mut warnings = Vec::new();
        let library = self.library.then_some(self.identity);
        let result = graph.into_checked_unit(
            &mut warnings,
            library,
            self.provider,
            self.library,
            libc || links.links_libc(),
        );
        match self.warnings {
            Some((sink, true)) => sink.warn(&warnings),
            Some((_, false)) => Ok(()),
            None => names::Warning::write_all(&warnings, io::stderr().lock()),
        }
        .map_err(|error| Failure::Write("LowIR", error))?;
        let (program, metadata) = result.map_err(error)?;
        Ok((program.filter(|_| !unused_runtime), metadata, links))
    }
}
