use crate::fasthash::{HashMap, HashSet};
use std::os::unix::ffi::OsStrExt;

use super::{
    Edition, Failure, File, FileSystem, Invocation, Mode, OsStr, OsString, Path, SourceFiles,
    Write, cfg, io, names, parse_edition, procedural, read_input, target_census,
};

#[derive(Default)]
pub(super) struct Guests {
    units: Vec<Guest>,
    cfgs: HashMap<String, Vec<OsString>>,
    environments: HashMap<String, HashMap<String, String>>,
    macros: HashMap<String, procedural::Selection>,
}

struct Guest {
    name: String,
    edition: Option<Edition>,
    path: OsString,
    cfg: Option<cfg::Options>,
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
                    edition,
                    path: path.into(),
                    cfg: None,
                });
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
            if names::LibraryIdentity::new(&guest.name, "source").is_none() {
                return Err(Failure::Usage("invalid source guest name"));
            }
            if guest.name == core_name || !names.insert(&guest.name) {
                return Err(Failure::Usage("duplicate source crate name"));
            }
            if let Some(settings) = self.cfgs.remove(&guest.name) {
                let mut cfg = cfg::Options::default();
                cfg.enable_body_attributes();
                cfg.overflow_checks = overflow_checks;
                cfg.unwind = unwind;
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
            self.units.last().is_some_and(|guest| guest.name == name)
        } else {
            self.units
                .iter()
                .rev()
                .skip(1)
                .any(|guest| guest.name == name)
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
        if let Some(source) = self.source.as_deref().filter(|path| *path != "-") {
            roots.insert(
                files
                    .canonicalize(Path::new(source))
                    .map_err(Failure::Read)?,
            );
        }
        for guest in &self.source_graph.units {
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
            &guest.name,
            &self.procedural,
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
                Some(&mut census),
            )?;
            return target_census::write(path, census);
        }
        let write_error = |error| Failure::Write("LowIR", error);
        let links = if let Some(level) = self.object_opt {
            let mut writer = names::ObjectWriter::new(files.open_backend())
                .map_err(|error| Failure::Write("object", error))?;
            let links = self.build_source_graph(
                files,
                cfg,
                |program, identity| {
                    writer
                        .write_unit(program, identity)
                        .map_err(|error| Failure::Write("object", error))
                },
                None,
            )?;
            emit(writer, level, self.output.as_deref().map(Path::new))
                .map_err(|error| Failure::Write("object", error))?;
            links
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
        let links = self.build_source_graph(
            files,
            cfg,
            |program, identity| writer.write(program, identity).map_err(error),
            None,
        )?;
        writer.finish().map_err(error)?;
        Ok(links)
    }

    fn build_source_graph(
        &self,
        files: &dyn SourceFiles,
        cfg: &cfg::Options,
        mut write_unit: impl FnMut(names::Program, &names::LibraryIdentity) -> Result<(), Failure>,
        mut census: Option<&mut names::TargetIntrinsicCensus>,
    ) -> Result<names::NativeLinks, Failure> {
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
        // The source sysroot uses the pointer ABI for transparent carriers,
        // including erased calls that pass a NonNull in place of a reference.
        // Publish that choice with core so guests use the same calling convention.
        options.layout.pointer_abi = true;
        // All participants in this graph are compiled together, including
        // core. Keep the standalone LowIR provider ABI unchanged.
        options.layout.compact = true;
        let mut allocator = names::AllocatorSelection::default();
        let mut links = names::NativeLinks::default();
        let collect_links = self.metadata.native_links.is_some();
        let mut build = |unit: SourceUnit<'_>| {
            let inputs = if unit.provider {
                None
            } else {
                Some(artifacts.inputs().map_err(Failure::Metadata)?)
            };
            let graph = unit.expand(files, inputs, self.procedural.timeout)?;
            if let Some(census) = census.as_deref_mut() {
                census
                    .record(&graph)
                    .map_err(|error| Failure::SourceUnit(unit.name.into(), error))?;
                if !unit.library {
                    return Ok(());
                }
            }
            allocator
                .include(&graph, !unit.library)
                .map_err(|error| Failure::SourceUnit(unit.name.into(), error))?;
            let (program, metadata, native) =
                unit.compile(graph, collect_links, links.links_libc())?;
            if census.is_none()
                && let Some(program) = program
            {
                write_unit(program, unit.identity)?;
                links.extend(native);
            }
            if let Some(metadata) = metadata {
                artifacts
                    .publish(unit.name, metadata)
                    .map_err(Failure::Metadata)?;
            }
            Ok(())
        };
        build(SourceUnit {
            name: core_name,
            edition: self.edition,
            path: self.source.as_deref(),
            cfg,
            environment: None,
            macros: None,
            identity: core,
            options: &options,
            provider: true,
            library: true,
        })?;
        options.sysroot = names::Sysroot::Client(core.crate_identity().clone());
        let mut guests = self.source_graph.units.iter().peekable();
        // Hosts selected by earlier guests serve the macros they re-export.
        let mut inherited = procedural::Selection::default();
        while let Some(guest) = guests.next() {
            let identity = names::LibraryIdentity::new(&guest.name, "source")
                .ok_or(Failure::Usage("invalid source guest name"))?;
            options.identity = Some(Box::new(identity.crate_identity().clone()));
            let library = guests.peek().is_some();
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
                name: &guest.name,
                edition: guest.edition.unwrap_or(self.edition),
                path: Some(&guest.path),
                identity: &identity,
                cfg: guest.cfg.as_ref().unwrap_or(cfg),
                environment: self.source_graph.environments.get(&guest.name),
                macros: Some(&selection).filter(|selection| !selection.is_empty()),
                options: &options,
                provider: false,
                library,
            })?;
        }
        Ok(links)
    }
}

struct SourceUnit<'a> {
    name: &'a str,
    edition: Edition,
    path: Option<&'a OsStr>,
    cfg: &'a cfg::Options,
    environment: Option<&'a HashMap<String, String>>,
    macros: Option<&'a procedural::Selection>,
    options: &'a names::SourceOptions,
    identity: &'a names::LibraryIdentity,
    provider: bool,
    library: bool,
}

impl SourceUnit<'_> {
    fn expand(
        &self,
        files: &dyn SourceFiles,
        inputs: Option<names::MetadataInputs>,
        timeout: Option<std::time::Duration>,
    ) -> Result<names::Graph, Failure> {
        let input = read_input(files, self.path, self.edition)?;
        names::expand(
            input,
            &mut FileSystem {
                files,
                environment: self.environment,
                macros: self
                    .macros
                    .map(|selection| procedural::Hosts::load(selection, timeout, self.environment))
                    .transpose()
                    .map_err(Failure::Read)?
                    .flatten(),
            },
            self.cfg,
            Some(self.name),
            inputs,
            self.options.clone(),
        )
        .map_err(|error| Failure::SourceUnit(self.name.into(), error))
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
        let result = graph.into_lowir(
            &mut warnings,
            library,
            self.provider,
            self.library,
            libc || links.links_libc(),
        );
        names::Warning::write_all(&warnings, io::stderr().lock())
            .map_err(|error| Failure::Write("LowIR", error))?;
        let (program, metadata) = result.map_err(error)?;
        Ok(((!unused_runtime).then_some(program), metadata, links))
    }
}
