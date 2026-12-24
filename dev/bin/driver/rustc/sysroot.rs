//! The `RustGM` sysroot, laid out as rustc's by `make toolchain`
//! (`scripts/rustgm_toolchain.py`).
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::codegen::Panic;
use super::{Error, TARGET, link};
use crate::driver::library::{Export, Image, Libraries};
use crate::driver::{Arguments, Invocation, SourceFiles};

#[derive(Clone)]
pub(super) struct Hosted {
    pub(super) arguments: Vec<OsString>,
    pub(super) libraries: Libraries,
}

// Bump when the native layout or calling convention of installed Rust
// libraries changes. Metadata alone cannot detect mismatched field offsets.
const HOSTED_ABI: &str = "# rustgm hosted ABI 2\n";
const ABORT: &str = "hosted-abort";
const UNWIND: &str = "hosted-unwind";
const TEST: &str = "hosted-unwind-test";
const MACRO_HOST: &str = "hosted-unwind-macro";

pub(super) struct Sysroot {
    root: PathBuf,
}

fn crate_keys(options: &[OsString]) -> impl Iterator<Item = &str> {
    let guests = options.windows(2).filter_map(|pair| {
        if pair[0] != "--source-guest" {
            return None;
        }
        pair[1].to_str()?.split_once('@').map(|(key, _)| key)
    });
    std::iter::once("core").chain(guests)
}

impl Sysroot {
    /// `--sysroot`, else the parent of the folder that holds the compiler,
    /// as rustc finds its own.
    pub(super) fn find(explicit: Option<&Path>) -> Result<Self, Error> {
        if let Some(root) = explicit {
            return Ok(Self {
                root: root.to_owned(),
            });
        }
        let executable =
            std::env::current_exe().map_err(|error| Error::io("locating the compiler", &error))?;
        let root = executable
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| Error::usage("the compiler has no sysroot above its folder"))?;
        Ok(Self {
            root: root.to_owned(),
        })
    }

    pub(super) fn root(&self) -> &Path {
        &self.root
    }

    pub(super) fn target_libdir(&self) -> PathBuf {
        self.root.join("lib/rustlib").join(TARGET).join("lib")
    }

    fn configuration(&self) -> PathBuf {
        self.root.join("lib/rustlib/rustgm")
    }

    /// Only the generated macro harness needs the compiler's server.
    pub(super) fn macro_host(&self) -> Result<Hosted, Error> {
        self.load(MACRO_HOST)
    }

    /// The pinned CPPGM driver that turns serialized `LowIR` into an object
    /// when the in-process bridge cannot load, if the sysroot records one.
    pub(super) fn text_backend(&self) -> Option<PathBuf> {
        let text = std::fs::read_to_string(self.configuration().join("text-backend")).ok()?;
        let path = text.lines().next().filter(|line| !line.is_empty())?;
        Some(PathBuf::from(path))
    }

    /// The hosted configuration for `panic`: the course's source-core and
    /// source-guest options, one argument per line. A test harness, which
    /// unwinds, adds the original `test` crate and its dependencies.
    pub(super) fn hosted(&self, panic: Panic, test: bool) -> Result<Hosted, Error> {
        let name = match (panic, test) {
            (Panic::Abort, _) => ABORT,
            (Panic::Unwind, false) => UNWIND,
            (Panic::Unwind, true) => TEST,
        };
        self.load(name)
    }

    fn load(&self, name: &str) -> Result<Hosted, Error> {
        let mut hosted = Hosted {
            arguments: self.options(name)?,
            libraries: Libraries::default(),
        };
        self.install(&mut hosted.libraries, name)?;
        let mut count = 0;
        for key in crate_keys(&hosted.arguments) {
            if !hosted.libraries.imports.contains_key(key) {
                return Err(Error::usage(format!(
                    "missing installed crate {key}; run `make toolchain`"
                )));
            }
            count += 1;
        }
        if count != hosted.libraries.imports.len() {
            return Err(Error::usage(
                "unexpected installed crate; run `make toolchain`",
            ));
        }
        Ok(hosted)
    }

    fn options(&self, name: &str) -> Result<Vec<OsString>, Error> {
        if name == MACRO_HOST {
            let mut arguments = self.options(UNWIND)?;
            let server = self
                .configuration()
                .join("proc-macro-server/rustgm/proc-macro-server/src/lib.rs");
            let key = "rustgm_proc_macro_server";
            arguments.extend([
                "--source-guest".into(),
                format!("{key}@2024={}", super::recipe::utf8(&server)?).into(),
                "--source-guest-cfg".into(),
                key.into(),
            ]);
            return Ok(arguments);
        }
        let path = self.configuration().join(format!("{name}.args"));
        let arguments = std::fs::read_to_string(&path).map_err(|error| {
            Error::usage(format!(
                "no RustGM sysroot at {}: cannot read {}: {error}; run `make toolchain` or pass \
                 --sysroot",
                self.root.display(),
                path.display()
            ))
        })?;
        Ok(arguments.lines().map(OsString::from).collect())
    }

    fn install(&self, libraries: &mut Libraries, name: &str) -> Result<(), Error> {
        if matches!(name, TEST | MACRO_HOST) {
            self.install(libraries, UNWIND)?;
        }
        let root = self.target_libdir().join(name);
        let manifest = root.join("crates");
        let crates = std::fs::read_to_string(&manifest).map_err(|error| {
            Error::io(
                format_args!("reading {} (run `make toolchain`)", manifest.display()),
                &error,
            )
        })?;
        let crates = crates.strip_prefix(HOSTED_ABI).ok_or_else(|| {
            Error::usage("incompatible installed RustGM libraries; rebuild with `make toolchain`")
        })?;
        for key in crates.lines() {
            if crate::names::LibraryIdentity::new(key, "source").is_none() {
                return Err(Error::usage("invalid hosted crate name"));
            }
            let image = Image::installed(root.join(format!("{key}.rmeta")));
            if libraries.imports.insert(key.into(), image).is_some() {
                return Err(Error::usage("duplicate hosted crate"));
            }
        }
        libraries.installed_objects.push(root.join("library.o"));
        Ok(())
    }

    fn build(&self, name: &str, files: &dyn SourceFiles) -> Result<(), Error> {
        let root = self.target_libdir().join(name);
        std::fs::create_dir_all(&root)
            .map_err(|error| Error::io("creating sysroot libraries", &error))?;
        let mut arguments = Arguments::default();
        let options = self.options(name)?;
        let libraries = &mut arguments.source_graph.libraries;
        if matches!(name, TEST | MACRO_HOST) {
            self.install(libraries, UNWIND)?;
        }
        let mut manifest = String::from(HOSTED_ABI);
        for key in crate_keys(&options) {
            if !libraries.imports.contains_key(key) {
                manifest.push_str(key);
                manifest.push('\n');
            }
        }
        libraries.export = Export::Sysroot(root.clone());
        arguments
            .read(options.into_iter())
            .map_err(Error::Compile)?;
        arguments.source_graph.set_final_library();
        let mut invocation = Invocation::configure(arguments).map_err(Error::Compile)?;
        invocation.source_options.arithmetic = crate::names::Arithmetic::Wrapping;
        // Like rustc, build an optimized sysroot independently of the
        // consuming crate's optimization and overflow-check settings.
        let object = root.join("library.o");
        link::object(&invocation, files, self, 3, None, &object, None)?;
        std::fs::write(root.join("crates"), manifest)
            .map_err(|error| Error::io("publishing sysroot libraries", &error))
    }
}

/// Build the pinned sources once per panic strategy. The test harness and
/// the procedural-macro server independently extend the unwind sysroot.
pub(super) fn build(files: &dyn SourceFiles) -> Result<(), Error> {
    let sysroot = Sysroot::find(None)?;
    for name in [UNWIND, TEST, ABORT, MACRO_HOST] {
        sysroot.build(name, files)?;
    }
    Ok(())
}
