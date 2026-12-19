//! The `RustGM` sysroot, laid out as rustc's by `make toolchain`
//! (`scripts/rustgm_toolchain.py`).
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::codegen::Panic;
use super::{Error, TARGET};

pub(super) struct Sysroot {
    root: PathBuf,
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

    /// The root of the procedural-macro server crate, which every macro
    /// host links.
    pub(super) fn macro_server(&self) -> PathBuf {
        self.configuration()
            .join("proc-macro-server/rustgm/proc-macro-server/src/lib.rs")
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
    pub(super) fn hosted(&self, panic: Panic, test: bool) -> Result<Vec<OsString>, Error> {
        let name = match (panic, test) {
            (Panic::Abort, _) => "hosted-abort.args",
            (Panic::Unwind, false) => "hosted-unwind.args",
            (Panic::Unwind, true) => "hosted-unwind-test.args",
        };
        let path = self.configuration().join(name);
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
}
