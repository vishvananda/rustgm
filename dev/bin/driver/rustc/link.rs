//! Emit one object for the requested unit with the in-process bridge or
//! the pinned CPPGM driver. Bind its unwind tables to Rust's personality.
//! A program links that object, the compiled dependencies, the installed
//! sysroot and the native libraries with the host linker.
mod personality;

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command as Process;

use super::Error;
use super::sysroot::Sysroot;
use crate::driver::source_graph::Built;
use crate::driver::{Failure, Invocation, SourceFiles};
use crate::names;

/// The native-link plan: search folders, then libraries in link order.
#[derive(Default)]
pub(super) struct Natives {
    search: Vec<PathBuf>,
    libraries: Vec<OsString>,
}

impl Natives {
    /// A `-L [KIND=]PATH` from the command line or a dependency's recipe.
    /// Crate search paths name rustc's libraries, never native ones.
    pub(super) fn search(&mut self, value: &str) {
        let path = match value.split_once('=') {
            Some(("native" | "all", path)) => path,
            Some(("dependency" | "crate", _)) => return,
            _ => value,
        };
        let path = std::path::absolute(path).unwrap_or_else(|_| PathBuf::from(path));
        if !self.search.contains(&path) {
            self.search.push(path);
        }
    }

    /// A `-l [KIND[:MODIFIERS]=]NAME[:RENAME]`. The name links as written;
    /// a rename only changes how rustc's own metadata names it.
    pub(super) fn library(&mut self, value: &str) {
        let (kind, name) = value.split_once('=').unwrap_or(("dylib", value));
        let (kind, modifiers) = kind.split_once(':').unwrap_or((kind, ""));
        let name = name.split_once(':').map_or(name, |(name, _)| name);
        let enabled = |modifier: &str| {
            modifiers
                .split(',')
                .any(|written| written.strip_prefix('+') == Some(modifier))
        };
        let whole = kind == "static" && enabled("whole-archive");
        if whole {
            self.libraries.push("-Wl,--whole-archive".into());
        }
        self.libraries.push(match (enabled("verbatim"), kind) {
            (true, _) => format!("-l:{name}").into(),
            (false, "static") => format!("-l:lib{name}.a").into(),
            (false, _) => format!("-l{name}").into(),
        });
        if whole {
            self.libraries.push("-Wl,--no-whole-archive".into());
        }
    }

    /// The libraries the graph's `#[link]` attributes name, after every
    /// library the units' command lines name.
    fn session(&mut self, links: &names::NativeLinks) {
        for (is_static, name) in links.libraries() {
            let argument: OsString = if is_static {
                format!("-l:lib{name}.a").into()
            } else {
                format!("-l{name}").into()
            };
            if !self.libraries.contains(&argument) {
                self.libraries.push(argument);
            }
        }
    }

    fn arguments(&self) -> Vec<OsString> {
        let mut arguments: Vec<OsString> = self
            .search
            .iter()
            .map(|path| {
                let mut argument = OsString::from("-L");
                argument.push(path);
                argument
            })
            .collect();
        if !self.libraries.is_empty() {
            // One group, so the archives' order among themselves never
            // decides a symbol, as rustc's own ordering ensures.
            arguments.push("-Wl,--start-group".into());
            arguments.extend(self.libraries.iter().cloned());
            arguments.push("-Wl,--end-group".into());
        }
        arguments
    }
}

/// One native image to link.
pub(super) struct Image<'a> {
    pub(super) output: &'a Path,
    pub(super) shared: bool,
    // CPPGM's optimization level, from `-C opt-level`.
    pub(super) level: u32,
    pub(super) natives: Natives,
    // `-C linker`, `-C link-arg(s)` and `-C strip`, in order.
    pub(super) settings: &'a [String],
}

/// `path` with `suffix` appended to its file name.
pub(super) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Run one host tool; a failure carries its standard error.
fn run(mut command: Process, what: &str) -> Result<(), Error> {
    let output = command.output();
    check_status(command.get_program(), what, output)
}

fn check_status(
    program: &OsStr,
    what: &str,
    output: std::io::Result<std::process::Output>,
) -> Result<(), Error> {
    let program = program.to_string_lossy();
    let output = output
        .map_err(|error| Error::usage(format!("could not run `{program}` for {what}: {error}")))?;
    if output.status.success() {
        return Ok(());
    }
    Err(Error::usage(format!(
        "{what} with `{program}` failed: {}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim_end()
    )))
}

/// Compile the session to an object at `object`.
pub(super) fn object(
    invocation: &Invocation,
    files: &dyn SourceFiles,
    sysroot: &Sysroot,
    level: u32,
    object: &Path,
    exports: Option<&mut Vec<String>>,
) -> Result<Built, Error> {
    let shared = exports.is_some();
    let mut target = exports.and_then(|names| invocation.final_identity().map(|id| (id, names)));
    let mut record = move |unit: &names::Program, identity: &names::LibraryIdentity| {
        if let Some((id, names)) = &mut target
            && id.prefix() == identity.prefix()
        {
            names.extend(unit.native_exports().map(str::to_owned));
        }
    };
    let write_error = |error| Error::Compile(Failure::Write("object", error));
    let installing = matches!(
        invocation.source_graph.libraries.export,
        crate::driver::library::Export::Sysroot(_)
    );
    let mut built = match files.open_backend() {
        Ok(backend) => {
            let mut writer = names::ObjectWriter::new(Ok(backend)).map_err(write_error)?;
            let mut built = invocation
                .compile_source_graph(files, |program, identity| {
                    record(&program, identity);
                    writer
                        .write_unit(program, identity)
                        .map_err(|error| Failure::Write("object", error))
                })
                .map_err(Error::Compile)?;
            if installing {
                writer.allow_allocator_override();
            }
            let bytes = writer
                .finish(level, crate::backend::SectionLayout::PerSymbol)
                .map_err(write_error)?;
            let native = if built.links.rust_personality() {
                personality::Object::bind(bytes)
            } else {
                Some(personality::Object::plain(bytes))
            };
            let writing = |error| Error::io(format_args!("writing {}", object.display()), &error);
            if let Some(native) = native {
                if let Some(library) = &mut built.library {
                    // The archive writer consumes these bytes directly.
                    library.object = Vec::with_capacity(bytes.len());
                    native.write(&mut library.object).map_err(writing)?;
                    if shared {
                        std::fs::write(object, &library.object).map_err(writing)?;
                    }
                } else {
                    let out = File::create(object).map_err(writing)?;
                    native.write(out).map_err(writing)?;
                }
                return Ok(built);
            }
            std::fs::write(object, bytes).map_err(writing)?;
            built
        }
        Err(bridge) => {
            let Some(cppgm) = sysroot.text_backend() else {
                return Err(Error::usage(format!(
                    "cannot load the object backend ({bridge}), and the sysroot records no \
                     text backend; run `make toolchain` after configuring the backend"
                )));
            };
            let text = with_suffix(object, ".lowir");
            let out = File::create(&text)
                .map_err(|error| Error::io(format_args!("writing {}", text.display()), &error))?;
            let mut writer = names::UnitWriter::new(out);
            let built = invocation
                .compile_source_graph(files, |program, identity| {
                    record(&program, identity);
                    writer
                        .write(program, identity)
                        .map_err(|error| Failure::Write("LowIR", error))
                })
                .map_err(Error::Compile)?;
            writer
                .finish_with_allocator(installing)
                .map_err(|error| Error::Compile(Failure::Write("LowIR", error)))?;
            let mut command = Process::new(cppgm);
            // The in-process bridge already requests position-independent code.
            if shared || installing || built.library.is_some() {
                command.arg("-fPIC");
            }
            command
                .arg("-ffunction-sections")
                .arg(format!("-O{level}"))
                .arg("-c")
                .arg(&text)
                .arg("-o")
                .arg(object);
            run(command, "emitting the program's object")?;
            let _ = std::fs::remove_file(&text);
            built
        }
    };
    if built.links.rust_personality() {
        // The pinned CPPGM writes GCC-compatible tables that name its C++
        // personality; bind them, and their COMDAT cell, to Rust's.
        use personality::{CPP, RUST, cell};
        let mut command = Process::new("objcopy");
        command
            .args([
                "--redefine-sym".into(),
                format!("{CPP}={RUST}"),
                "--redefine-sym".into(),
                format!("{}={}", cell(CPP), cell(RUST)),
            ])
            .arg(object);
        run(command, "binding the unwind personality")?;
    }
    if let Some(library) = &mut built.library {
        library.object =
            std::fs::read(object).map_err(|error| Error::io("reading library object", &error))?;
    }
    Ok(built)
}

/// Keep an explicit linker or its arguments completely under the caller's control.
fn linker(settings: &[String]) -> Option<OsString> {
    settings
        .iter()
        .rev()
        .find_map(|setting| setting.strip_prefix("linker="))
        .map(OsString::from)
        .or_else(|| std::env::var_os("RUSTGM_LINKER"))
}

/// The many independent sections in a hosted build are costly for BFD.
/// Prefer the host's LLD when available, keeping one worker per Cargo job.
/// A cc without LLD support can still use its usual linker.
fn host_link(command: Process, default_linker: bool) -> Result<(), Error> {
    if default_linker
        && std::env::var_os("PATH").is_some_and(|path| {
            std::env::split_paths(&path).any(|dir| dir.join("ld.lld").is_file())
        })
    {
        let mut lld = Process::new(command.get_program());
        lld.args(["-fuse-ld=lld", "-Wl,--threads=1"])
            .args(command.get_args());
        let output = lld.output();
        // Retry only an unavailable tool or an unsupported option. Preserve
        // ordinary link errors and abnormal exits from the selected linker.
        let unavailable = output.as_ref().is_ok_and(|result| {
            let message = String::from_utf8_lossy(&result.stderr);
            result.status.code() == Some(1)
                && (message.contains("-fuse-ld=lld")
                    || message.contains("--threads=1")
                    || message.contains("cannot find 'ld'"))
        });
        if !unavailable {
            return check_status(lld.get_program(), "linking", output);
        }
    }
    run(command, "linking")
}

fn link_arguments(settings: &[String]) -> Vec<OsString> {
    let mut arguments = Vec::new();
    for setting in settings {
        let (name, value) = setting.split_once('=').unwrap_or((setting, ""));
        match name.replace('_', "-").as_str() {
            "link-arg" => arguments.push(value.into()),
            "link-args" => arguments.extend(value.split_whitespace().map(OsString::from)),
            "strip" if value == "symbols" => arguments.push("-Wl,--strip-all".into()),
            "strip" if value == "debuginfo" => arguments.push("-Wl,--strip-debug".into()),
            _ => {}
        }
    }
    arguments
}

/// A GNU linker version script hides the graph's internal Rust and
/// runtime definitions. Quote names so punctuation cannot act as a glob.
fn shared_exports(path: &Path, names: &[String]) -> Result<(), Error> {
    let mut script = String::from("{\n");
    if !names.is_empty() {
        script.push_str("  global:\n");
        for name in names {
            if name.contains(['"', '\\', '\n', '\r']) {
                return Err(Error::usage("unsupported character in cdylib export name"));
            }
            script.push_str("    \"");
            script.push_str(name);
            script.push_str("\";\n");
        }
    }
    script.push_str("  local: *;\n};\n");
    std::fs::write(path, script)
        .map_err(|error| Error::io(format_args!("writing {}", path.display()), &error))
}

/// Compile and link the session's native image at `image.output`.
pub(super) fn program(
    invocation: &Invocation,
    files: &dyn SourceFiles,
    sysroot: &Sysroot,
    mut image: Image<'_>,
) -> Result<Built, Error> {
    let object_path = with_suffix(image.output, ".rustgm.o");
    let mut names = image.shared.then(Vec::new);
    let mut built = object(
        invocation,
        files,
        sysroot,
        image.level,
        &object_path,
        names.as_mut(),
    )?;
    image.natives.session(&built.links);
    let partial = with_suffix(image.output, ".rustgm-partial");
    let selected = linker(image.settings);
    let default_linker = selected.is_none()
        && image
            .settings
            .iter()
            .all(|setting| setting.starts_with("strip="));
    let mut command = Process::new(selected.as_deref().unwrap_or_else(|| OsStr::new("cc")));
    // Let the linker discard unreachable input sections, including
    // unused functions in a selected member of a native archive. Put
    // the default before the user's explicit linker arguments.
    command.arg("-Wl,--gc-sections");
    let script = if let Some(names) = names {
        let path = with_suffix(image.output, ".rustgm.map");
        shared_exports(&path, &names)?;
        command
            .args(["-shared", "-Xlinker", "--version-script", "-Xlinker"])
            .arg(&path);
        Some(path)
    } else {
        None
    };
    let members: Vec<_> = (0..built.objects.len())
        .map(|index| with_suffix(&object_path, &format!(".{index}.o")))
        .collect();
    let linked = (|| {
        for (path, object) in members.iter().zip(&mut built.objects) {
            object
                .copy_to(path)
                .map_err(|error| Error::io("reading dependency object", &error))?;
        }
        command
            .arg(&object_path)
            .args(&members)
            .args(&invocation.source_graph.libraries.installed_objects)
            .args(image.natives.arguments())
            .arg("-lm")
            .args(link_arguments(image.settings))
            .arg(OsStr::new("-o"))
            .arg(&partial);
        host_link(command, default_linker)
    })();
    for member in members {
        let _ = std::fs::remove_file(member);
    }
    if let Some(path) = script {
        let _ = std::fs::remove_file(path);
    }
    let _ = std::fs::remove_file(&object_path);
    linked?;
    std::fs::rename(&partial, image.output)
        .map_err(|error| Error::io(format_args!("writing {}", image.output.display()), &error))?;
    Ok(built)
}
