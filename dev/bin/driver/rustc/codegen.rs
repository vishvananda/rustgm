//! rustc's `-C` settings (`pa45/tests/README.md`, "Codegen settings").
use super::Error;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Panic {
    #[default]
    Unwind,
    Abort,
}

/// The settings that change what the compiler does. A setting accepted
/// without a field has no observable effect, or its effect comes from LLVM.
#[derive(Default)]
pub(super) struct Codegen {
    opt_level: Option<String>,
    units: Option<usize>,
    debug_assertions: Option<bool>,
    overflow_checks: Option<bool>,
    pub(super) panic: Panic,
    pub(super) extra_filename: String,
    pub(super) metadata: Vec<String>,
    pub(super) prefer_dynamic: bool,
    // The host link's settings, kept for a program's link.
    pub(super) link: Vec<String>,
}

fn boolean(name: &str, value: Option<&str>) -> Result<bool, Error> {
    match value {
        None | Some("y" | "yes" | "on" | "true") => Ok(true),
        Some("n" | "no" | "off" | "false") => Ok(false),
        Some(other) => Err(Error::usage(format!(
            "incorrect value `{other}` for codegen option `{name}` - one of: `y`, `yes`, `on`, \
             `true`, `n`, `no`, `off` or `false` was expected"
        ))),
    }
}

fn string<'a>(name: &str, value: Option<&'a str>, what: &str) -> Result<&'a str, Error> {
    value.ok_or_else(|| {
        Error::usage(format!(
            "codegen option `{name}` requires {what} (`-C {name}=<value>`)"
        ))
    })
}

fn one_of(name: &str, value: Option<&str>, allowed: &[&str], expected: &str) -> Result<(), Error> {
    match value {
        Some(value) if allowed.contains(&value) => Ok(()),
        Some(value) => Err(Error::usage(format!(
            "incorrect value `{value}` for codegen option `{name}` - {expected} was expected"
        ))),
        None => Err(Error::usage(format!(
            "codegen option `{name}` requires {expected} (`-C {name}=<value>`)"
        ))),
    }
}

impl Codegen {
    /// Apply one `-C NAME[=VALUE]`; a later setting replaces an earlier one.
    pub(super) fn set(&mut self, setting: &str) -> Result<(), Error> {
        let (name, value) = match setting.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (setting, None),
        };
        // rustc accepts `_` for `-` in setting names.
        let name = name.replace('_', "-");
        let name = name.as_str();
        match name {
            "opt-level" => {
                let level = string(name, value, "one of: `0`, `1`, `2`, `3`, `s`, `z`")?;
                if !matches!(level, "0" | "1" | "2" | "3" | "s" | "z") {
                    return Err(Error::usage(format!(
                        "optimization level needs to be between 0-3, s or z (instead was `{level}`)"
                    )));
                }
                self.opt_level = Some(level.into());
            }
            "debug-assertions" => self.debug_assertions = Some(boolean(name, value)?),
            "overflow-checks" => self.overflow_checks = Some(boolean(name, value)?),
            "panic" => {
                self.panic = match value {
                    Some("unwind") => Panic::Unwind,
                    Some("abort") => Panic::Abort,
                    Some("immediate-abort") => {
                        return Err(Error::usage(
                            "`-C panic=immediate-abort` requires `-Z unstable-options`",
                        ));
                    }
                    _ => {
                        return Err(Error::usage(format!(
                            "incorrect value `{}` for codegen option `panic` - either `unwind`, \
                             `abort`, or `immediate-abort` was expected",
                            value.unwrap_or_default()
                        )));
                    }
                };
            }
            "extra-filename" => {
                self.extra_filename = string(name, value, "a string")?.into();
            }
            "metadata" => {
                let list = string(name, value, "a space-separated list of strings")?;
                self.metadata
                    .extend(list.split_whitespace().map(str::to_owned));
            }
            "prefer-dynamic" => self.prefer_dynamic = boolean(name, value)?,
            "codegen-units" => {
                let count = string(name, value, "a number")?;
                let parsed = count.parse::<usize>().map_err(|_| {
                    Error::usage(format!(
                        "incorrect value `{count}` for codegen option `codegen-units` - a number was expected"
                    ))
                })?;
                if parsed == 0 {
                    return Err(Error::usage(
                        "value for codegen units must be a positive non-zero integer",
                    ));
                }
                self.units = Some(parsed);
            }
            // Cargo's incremental directory: RustGM keeps no incremental state.
            "incremental" => {
                string(name, value, "a string")?;
            }
            "rpath" => {
                boolean(name, value)?;
                self.link.push(setting.into());
            }
            "strip" => {
                one_of(
                    name,
                    value,
                    &["none", "debuginfo", "symbols"],
                    "either `none`, `debuginfo`, or `symbols`",
                )?;
                self.link.push(setting.into());
            }
            "linker" | "link-arg" | "link-args" => {
                string(name, value, "a string")?;
                self.link.push(setting.into());
            }
            // The backend emits neither debug information nor bitcode.
            "debuginfo" => one_of(
                name,
                value,
                &[
                    "0",
                    "1",
                    "2",
                    "none",
                    "line-directives-only",
                    "line-tables-only",
                    "limited",
                    "full",
                ],
                "one of `0`, `1`, `2`, `none`, `limited`, `full`, `line-directives-only`, or `line-tables-only`",
            )?,
            "split-debuginfo" => one_of(
                name,
                value,
                &["off", "packed", "unpacked"],
                "one of supported split-debuginfo modes (`off`, `packed`, or `unpacked`)",
            )?,
            "embed-bitcode" => {
                boolean(name, value)?;
            }
            "linker-plugin-lto" => {}
            "lto" => {
                if !matches!(value, None | Some("thin" | "fat")) {
                    boolean(name, value)?;
                }
            }
            "collapse-macro-debuginfo"
            | "dwarf-version"
            | "jump-tables"
            | "no-prepopulate-passes"
            | "no-vectorize-loops"
            | "no-vectorize-slp"
            | "remark"
            | "code-model"
            | "relocation-model"
            | "force-frame-pointers"
            | "force-unwind-tables"
            | "no-redzone"
            | "control-flow-guard"
            | "dlltool"
            | "default-linker-libraries"
            | "link-dead-code"
            | "relro-level"
            | "linker-flavor"
            | "linker-features"
            | "link-self-contained"
            | "symbol-mangling-version"
            | "target-cpu"
            | "target-feature"
            | "save-temps"
            | "help"
            | "unsafe-allow-abi-mismatch" => return Err(Error::later(&format!("-C {name}"))),
            "llvm-args" | "passes" => {
                return Err(Error::rejected(
                    &format!("-C {name}"),
                    "it passes text to LLVM",
                ));
            }
            "instrument-coverage" | "profile-generate" | "profile-use" => {
                return Err(Error::rejected(
                    &format!("-C {name}"),
                    "it needs LLVM's profiling runtime",
                ));
            }
            "ar" | "inline-threshold" | "no-stack-check" | "soft-float" => {
                return Err(Error::usage(format!(
                    "`-C {name}`: this option has been removed"
                )));
            }
            _ => return Err(Error::usage(format!("unknown codegen option: `{name}`"))),
        }
        Ok(())
    }

    /// `-C debug-assertions`, by default on exactly at `opt-level=0`.
    pub(super) fn debug_assertions(&self) -> bool {
        self.debug_assertions
            .unwrap_or(matches!(self.opt_level.as_deref(), None | Some("0")))
    }

    /// CPPGM's optimization level for `-C opt-level`: its levels 0 to 3,
    /// with `s` and `z` at 2.
    pub(super) fn object_level(&self) -> u32 {
        match self.opt_level.as_deref() {
            Some("1") => 1,
            Some("2" | "s" | "z") => 2,
            Some("3") => 3,
            _ => 0,
        }
    }

    /// Explicit `-C codegen-units=N`, if specified on the command line.
    pub(super) fn codegen_units(&self) -> Option<usize> {
        self.units
    }

    /// `-C overflow-checks`, by default as debug assertions.
    pub(super) fn overflow_checks(&self) -> bool {
        self.overflow_checks
            .unwrap_or_else(|| self.debug_assertions())
    }
}
