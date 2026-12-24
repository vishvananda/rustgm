//! rustc's stable command line (`pa45/tests/README.md`, "Option census"):
//! `@file` expansion, getopts' option syntax and each option's value.
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use super::Error;
use super::codegen::Codegen;
use super::diagnostic::{Color, Format, Settings};
use crate::edition::Edition;

/// The crate's root source.
pub(super) enum Input {
    File(PathBuf),
    Stdin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CrateType {
    Bin,
    Rlib,
    Dylib,
    Cdylib,
    Staticlib,
    ProcMacro,
}

impl CrateType {
    fn parse(name: &str) -> Result<Self, Error> {
        Ok(match name {
            "bin" => Self::Bin,
            // `lib` is rustc's default library type, `rlib` on this target.
            "lib" | "rlib" => Self::Rlib,
            "dylib" => Self::Dylib,
            "cdylib" => Self::Cdylib,
            "staticlib" => Self::Staticlib,
            "proc-macro" => Self::ProcMacro,
            _ => {
                return Err(Error::usage(format!(
                    "unknown crate type: `{name}`, expected one of: `lib`, `rlib`, \
                     `staticlib`, `dylib`, `cdylib`, `bin`, `proc-macro`"
                )));
            }
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EmitKind {
    DepInfo,
    Metadata,
    Link,
    LlvmIr,
}

impl EmitKind {
    fn parse(name: &str) -> Result<Self, Error> {
        Ok(match name {
            "dep-info" => Self::DepInfo,
            "metadata" => Self::Metadata,
            "link" => Self::Link,
            "llvm-ir" => Self::LlvmIr,
            "llvm-bc" => return Err(Error::later("--emit=llvm-bc")),
            "obj" => return Err(Error::stage_b("--emit=obj")),
            "asm" => {
                return Err(Error::rejected(
                    "--emit=asm",
                    "the backend writes ELF directly and has no assembly text",
                ));
            }
            "mir" => return Err(Error::rejected("--emit=mir", "RustGM has no MIR")),
            "thin-link-bitcode" => {
                return Err(Error::rejected(
                    "--emit=thin-link-bitcode",
                    "it is unstable in rustc too",
                ));
            }
            _ => {
                return Err(Error::usage(format!(
                    "unknown emission type: `{name}` - expected one of: `asm`, `llvm-bc`, \
                     `dep-info`, `link`, `llvm-ir`, `metadata`, `mir`, `obj`, `thin-link-bitcode`"
                )));
            }
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PrintKind {
    Cfg,
    CrateName,
    FileNames,
    HostTuple,
    SplitDebuginfo,
    Sysroot,
    TargetFeatures,
    TargetLibdir,
}

impl PrintKind {
    fn parse(name: &str) -> Result<Self, Error> {
        Ok(match name {
            "cfg" => Self::Cfg,
            "crate-name" => Self::CrateName,
            "file-names" => Self::FileNames,
            "host-tuple" => Self::HostTuple,
            "split-debuginfo" => Self::SplitDebuginfo,
            "sysroot" => Self::Sysroot,
            "target-features" => Self::TargetFeatures,
            "target-libdir" => Self::TargetLibdir,
            "target-list"
            | "target-cpus"
            | "code-models"
            | "relocation-models"
            | "tls-models"
            | "stack-protector-strategies"
            | "calling-conventions"
            | "link-args"
            | "deployment-target" => {
                return Err(Error::later(&format!("--print {name}")));
            }
            "native-static-libs" => return Err(Error::stage_b("--print native-static-libs")),
            "all-target-specs-json"
            | "backend-has-mnemonic"
            | "backend-has-zstd"
            | "check-cfg"
            | "crate-root-lint-levels"
            | "supported-crate-types"
            | "target-spec-json"
            | "target-spec-json-schema" => {
                return Err(Error::usage(format!(
                    "the `-Z unstable-options` flag must also be passed to enable the \
                     `{name}` print option"
                )));
            }
            _ => return Err(Error::usage(format!("unknown print request: `{name}`"))),
        })
    }
}

/// A lint level from `-A`, `-W`, `--force-warn`, `-D`, `-F` or `--cap-lints`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LintLevel {
    Allow,
    Warn,
    ForceWarn,
    Deny,
    Forbid,
}

impl LintLevel {
    fn parse(name: &str) -> Result<Self, Error> {
        Ok(match name {
            "allow" => Self::Allow,
            "warn" => Self::Warn,
            "force-warn" => Self::ForceWarn,
            "deny" => Self::Deny,
            "forbid" => Self::Forbid,
            _ => return Err(Error::usage(format!("unknown lint level: `{name}`"))),
        })
    }
}

/// One rustc invocation, after `@file` expansion.
#[derive(Default)]
pub(super) struct Command {
    pub(super) input: Option<Input>,
    pub(super) crate_name: Option<String>,
    /// The root's `#![crate_name]`, read when `--crate-name` is absent.
    declared_crate_name: Option<String>,
    /// Standard input, read once as rustc reads it before anything else.
    pub(super) stdin: Option<Vec<u8>>,
    pub(super) crate_types: Vec<CrateType>,
    edition: Option<Edition>,
    pub(super) emit: Vec<(EmitKind, Option<PathBuf>)>,
    pub(super) prints: Vec<(PrintKind, Option<PathBuf>)>,
    pub(super) cfgs: Vec<OsString>,
    pub(super) output: Option<PathBuf>,
    pub(super) out_dir: Option<PathBuf>,
    pub(super) externs: Vec<(String, Option<PathBuf>)>,
    // `-L` and `-l` as written; they reach the host link in a later unit.
    pub(super) search: Vec<String>,
    pub(super) libraries: Vec<String>,
    pub(super) sysroot: Option<PathBuf>,
    pub(super) lints: Vec<(LintLevel, String)>,
    pub(super) cap_lints: Option<LintLevel>,
    // `--json`, which requires `--error-format=json`.
    pub(super) json: Option<Json>,
    // `--error-format`, `--color` and the diagnostic `--json` settings.
    pub(super) diagnostics: Settings,
    pub(super) codegen: Codegen,
    pub(super) test: bool,
    pub(super) requests: Requests,
}

/// `-h`, `-V` and `-v`.
#[derive(Default)]
pub(super) struct Requests {
    pub(super) help: bool,
    pub(super) version: bool,
    pub(super) verbose: bool,
}

/// What `--json` asks for beyond diagnostics.
#[derive(Default)]
pub(super) struct Json {
    // rustc's artifact notifications, which Cargo's pipelining reads.
    pub(super) artifacts: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Repeat {
    // getopts' `optopt` and `optflag`: a second occurrence is an error.
    Once,
    Many,
}

struct Spec {
    short: Option<char>,
    long: &'static str,
    value: bool,
    repeat: Repeat,
}

const fn spec(short: Option<char>, long: &'static str, value: bool, repeat: Repeat) -> Spec {
    Spec {
        short,
        long,
        value,
        repeat,
    }
}

// rustc 1.98's stable options; short-only options carry their getopts name.
const OPTIONS: &[Spec] = &[
    spec(Some('h'), "help", false, Repeat::Once),
    spec(None, "cfg", true, Repeat::Many),
    spec(None, "check-cfg", true, Repeat::Many),
    spec(Some('L'), "L", true, Repeat::Many),
    spec(Some('l'), "l", true, Repeat::Many),
    spec(None, "crate-type", true, Repeat::Many),
    spec(None, "crate-name", true, Repeat::Once),
    spec(None, "edition", true, Repeat::Once),
    spec(None, "emit", true, Repeat::Many),
    spec(None, "print", true, Repeat::Many),
    spec(Some('g'), "g", false, Repeat::Many),
    spec(Some('O'), "O", false, Repeat::Many),
    spec(Some('o'), "o", true, Repeat::Once),
    spec(None, "out-dir", true, Repeat::Once),
    spec(None, "explain", true, Repeat::Once),
    spec(None, "test", false, Repeat::Once),
    spec(None, "target", true, Repeat::Once),
    spec(Some('A'), "allow", true, Repeat::Many),
    spec(Some('W'), "warn", true, Repeat::Many),
    spec(None, "force-warn", true, Repeat::Many),
    spec(Some('D'), "deny", true, Repeat::Many),
    spec(Some('F'), "forbid", true, Repeat::Many),
    spec(None, "cap-lints", true, Repeat::Many),
    spec(Some('C'), "codegen", true, Repeat::Many),
    spec(Some('V'), "version", false, Repeat::Once),
    spec(Some('v'), "verbose", false, Repeat::Once),
    spec(None, "extern", true, Repeat::Many),
    spec(None, "sysroot", true, Repeat::Once),
    spec(None, "error-format", true, Repeat::Once),
    spec(None, "json", true, Repeat::Many),
    spec(None, "color", true, Repeat::Once),
    spec(None, "diagnostic-width", true, Repeat::Once),
    spec(None, "remap-path-prefix", true, Repeat::Many),
    spec(None, "remap-path-scope", true, Repeat::Many),
    spec(Some('Z'), "Z", true, Repeat::Many),
];

/// Replace each `@path` argument with the lines of `path`, as rustc does.
pub(super) fn expand_argument_files(args: Vec<OsString>) -> Result<Vec<OsString>, Error> {
    let mut expanded = Vec::with_capacity(args.len());
    for arg in args {
        let Some(path) = arg.as_encoded_bytes().strip_prefix(b"@") else {
            expanded.push(arg);
            continue;
        };
        // The bytes after the ASCII '@' are still an OsStr.
        let path = std::path::Path::new(OsStr::from_bytes(path));
        let text = std::fs::read(path).map_err(|error| {
            Error::usage(format!(
                "failed to load argument file: IO Error: {}: {error}",
                path.display()
            ))
        })?;
        let text = String::from_utf8(text).map_err(|_| {
            Error::usage(format!(
                "failed to load argument file: UTF-8 error in {}",
                path.display()
            ))
        })?;
        expanded.extend(text.lines().map(OsString::from));
    }
    Ok(expanded)
}

/// The options found, by index into `OPTIONS` with their values, and the
/// free arguments.
type Scanned = (Vec<(usize, Option<OsString>)>, Vec<OsString>);

/// getopts' scan: long options with `=VALUE` or a following value, clusters
/// of short flags ending in at most one short option with a value, `-` and
/// free arguments, and `--` ending the options.
fn scan(args: Vec<OsString>) -> Result<Scanned, Error> {
    let mut found: Vec<(usize, Option<OsString>)> = Vec::new();
    let mut free = Vec::new();
    let mut args = args.into_iter();
    let mut add = |index: usize, value: Option<OsString>| -> Result<(), Error> {
        if OPTIONS[index].repeat == Repeat::Once && found.iter().any(|(seen, _)| *seen == index) {
            return Err(Error::usage(format!(
                "Option '{}' given more than once",
                OPTIONS[index].long
            )));
        }
        found.push((index, value));
        Ok(())
    };
    while let Some(arg) = args.next() {
        let Some(text) = arg.to_str() else {
            if arg.as_encoded_bytes().starts_with(b"-") {
                return Err(Error::usage("an option is not valid UTF-8"));
            }
            free.push(arg);
            continue;
        };
        if text == "--" {
            free.extend(args.by_ref());
            break;
        }
        if let Some(long) = text.strip_prefix("--") {
            let (name, attached) = match long.split_once('=') {
                Some((name, value)) => (name, Some(OsString::from(value))),
                None => (long, None),
            };
            let index = OPTIONS
                .iter()
                .position(|option| option.long == name && option.long.len() > 1)
                .ok_or_else(|| Error::usage(format!("Unrecognized option: '{name}'")))?;
            let value =
                match (OPTIONS[index].value, attached) {
                    (true, Some(value)) => Some(value),
                    (true, None) => Some(args.next().ok_or_else(|| {
                        Error::usage(format!("Argument to option '{name}' missing"))
                    })?),
                    (false, None) => None,
                    (false, Some(_)) => {
                        return Err(Error::usage(format!(
                            "Option '{name}' does not take an argument"
                        )));
                    }
                };
            add(index, value)?;
        } else if text.len() > 1 && text.starts_with('-') {
            let cluster = &text[1..];
            for (position, letter) in cluster.char_indices() {
                let index = OPTIONS
                    .iter()
                    .position(|option| option.short == Some(letter))
                    .ok_or_else(|| Error::usage(format!("Unrecognized option: '{letter}'")))?;
                if !OPTIONS[index].value {
                    add(index, None)?;
                    continue;
                }
                let rest = &cluster[position + letter.len_utf8()..];
                let value = if rest.is_empty() {
                    args.next().ok_or_else(|| {
                        Error::usage(format!("Argument to option '{letter}' missing"))
                    })?
                } else {
                    OsString::from(rest)
                };
                add(index, Some(value))?;
                break;
            }
        } else {
            free.push(arg);
        }
    }
    Ok((found, free))
}

fn text(value: &OsStr, option: &str) -> Result<String, Error> {
    value
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| Error::usage(format!("the value of {option} is not valid UTF-8")))
}

impl Command {
    pub(super) fn parse(args: Vec<OsString>) -> Result<Self, Error> {
        let (found, free) = scan(args)?;
        let mut command = Self::default();
        let mut free = free.into_iter();
        if let Some(input) = free.next() {
            if let Some(second) = free.next() {
                return Err(Error::usage(format!(
                    "multiple input filenames provided (first two filenames are `{}` and `{}`)",
                    input.to_string_lossy(),
                    second.to_string_lossy()
                )));
            }
            command.input = Some(if input == "-" {
                Input::Stdin
            } else {
                Input::File(input.into())
            });
        }
        let mut error_format_json = false;
        for (index, value) in found {
            let name = OPTIONS[index].long;
            match value {
                None => command.flag(name)?,
                Some(value) => {
                    if command.option(name, &value)? {
                        error_format_json = true;
                    }
                }
            }
        }
        if command.json.is_some() && !error_format_json {
            return Err(Error::usage(
                "using `--json` requires also using `--error-format=json`",
            ));
        }
        Ok(command)
    }

    fn flag(&mut self, name: &str) -> Result<(), Error> {
        match name {
            "help" => self.requests.help = true,
            "version" => self.requests.version = true,
            "verbose" => self.requests.verbose = true,
            "test" => self.test = true,
            // `-g` is `-C debuginfo=2`: the backend emits no debug information.
            "g" => self.codegen.set("debuginfo=2")?,
            "O" => self.codegen.set("opt-level=3")?,
            _ => return Err(Error::usage(format!("Unrecognized option: '{name}'"))),
        }
        Ok(())
    }

    /// Apply one option with a value. Returns whether it selects JSON errors.
    fn option(&mut self, name: &str, value: &OsStr) -> Result<bool, Error> {
        match name {
            "cfg" => self.cfgs.push(value.to_owned()),
            "check-cfg" => {
                // The `unexpected_cfgs` lint reads these; RustGM does not
                // implement it, so only the syntax is checked.
                let spec = text(value, "--check-cfg")?;
                if !(spec.starts_with("cfg(") && spec.ends_with(')')) {
                    return Err(Error::usage(format!(
                        "invalid `--check-cfg` argument: `{spec}`"
                    )));
                }
            }
            "L" => self.search.push(search_path(&text(value, "-L")?)?),
            "l" => self.libraries.push(native_library(&text(value, "-l")?)?),
            "crate-type" => {
                for kind in text(value, "--crate-type")?.split(',') {
                    let kind = CrateType::parse(kind)?;
                    if !self.crate_types.contains(&kind) {
                        self.crate_types.push(kind);
                    }
                }
            }
            "crate-name" => self.crate_name = Some(crate_name(&text(value, "--crate-name")?)?),
            "edition" => self.edition = Some(edition(&text(value, "--edition")?)?),
            "emit" => {
                for entry in text(value, "--emit")?.split(',') {
                    let (kind, path) = match entry.split_once('=') {
                        Some((kind, path)) => (kind, Some(PathBuf::from(path))),
                        None => (entry, None),
                    };
                    let kind = EmitKind::parse(kind)?;
                    self.emit.retain(|(seen, _)| *seen != kind);
                    self.emit.push((kind, path));
                }
            }
            "print" => {
                let request = text(value, "--print")?;
                let (kind, path) = match request.split_once('=') {
                    Some((kind, path)) => (kind, Some(PathBuf::from(path))),
                    None => (request.as_str(), None),
                };
                let kind = PrintKind::parse(kind)?;
                if let Some(path) = &path
                    && self
                        .prints
                        .iter()
                        .any(|(_, seen)| seen.as_ref() == Some(path))
                {
                    return Err(Error::usage(format!(
                        "cannot print multiple outputs to the same path: {}",
                        path.display()
                    )));
                }
                self.prints.push((kind, path));
            }
            "o" => self.output = Some(value.into()),
            "out-dir" => self.out_dir = Some(value.into()),
            "explain" => return Err(Error::later("--explain")),
            "target" => {
                let target = text(value, "--target")?;
                if target != super::TARGET {
                    return Err(Error::rejected(
                        &format!("--target {target}"),
                        "RustGM targets only x86_64-unknown-linux-gnu",
                    ));
                }
            }
            "allow" | "warn" | "force-warn" | "deny" | "forbid" => {
                let lint = text(value, name)?;
                if lint == "help" {
                    return Err(Error::later("-W help"));
                }
                self.lints.push((LintLevel::parse(name)?, lint));
            }
            "cap-lints" => self.cap_lints = Some(LintLevel::parse(&text(value, name)?)?),
            "codegen" => self.codegen.set(&text(value, "-C")?)?,
            "extern" => self.externs.push(extern_crate(&text(value, "--extern")?)?),
            "sysroot" => self.sysroot = Some(value.into()),
            "error-format" => {
                let format = match text(value, name)?.as_str() {
                    "json" => Format::Json,
                    "human" => Format::Human,
                    "short" => Format::Short,
                    format @ ("human-unicode" | "pretty-json") => {
                        return Err(Error::usage(format!(
                            "`--error-format={format}` is unstable"
                        )));
                    }
                    other => {
                        return Err(Error::usage(format!(
                            "argument for `--error-format` must be `human`, `human-unicode`, \
                             `json`, `pretty-json` or `short` (instead was `{other}`)"
                        )));
                    }
                };
                self.diagnostics.format = format;
                return Ok(format == Format::Json);
            }
            "json" => self.json(&text(value, name)?)?,
            "color" => {
                self.diagnostics.color = match text(value, name)?.as_str() {
                    "auto" => Color::Auto,
                    "always" => Color::Always,
                    "never" => Color::Never,
                    color => {
                        return Err(Error::usage(format!(
                            "argument for `--color` must be auto, always or never (instead was `{color}`)"
                        )));
                    }
                };
            }
            "diagnostic-width" => {
                let width = text(value, name)?;
                width.parse::<usize>().map_err(|_| {
                    Error::usage(format!(
                        "`--diagnostic-width` must be an positive integer, not `{width}`"
                    ))
                })?;
            }
            "remap-path-prefix" | "remap-path-scope" => {
                return Err(Error::later(&format!("--{name}")));
            }
            "Z" => {
                return Err(Error::usage(
                    "the option `Z` is only accepted on the nightly compiler",
                ));
            }
            _ => return Err(Error::usage(format!("Unrecognized option: '{name}'"))),
        }
        Ok(false)
    }

    fn json(&mut self, value: &str) -> Result<(), Error> {
        let json = self.json.get_or_insert_default();
        for option in value.split(',') {
            match option {
                "artifacts" => json.artifacts = true,
                "diagnostic-short" => self.diagnostics.short_rendering = true,
                "diagnostic-rendered-ansi" => self.diagnostics.ansi_rendering = true,
                // rustc reports future incompatibilities only for lints
                // RustGM does not implement, so there is never a report.
                "future-incompat" => {}
                "unused-externs" | "unused-externs-silent" | "timings" => {
                    return Err(Error::later(&format!("--json={option}")));
                }
                _ => return Err(Error::usage(format!("unknown `--json` option `{option}`"))),
            }
        }
        Ok(())
    }

    /// Read the input as rustc does before it answers anything: standard
    /// input whole, and the root's `#![crate_name]` when `--crate-name` is
    /// absent. A root that cannot be read or lexed is left to the session,
    /// which reports it.
    pub(super) fn read_input(&mut self) -> Result<(), Error> {
        use std::io::Read as _;
        let source = match &self.input {
            Some(Input::Stdin) => {
                let mut bytes = Vec::new();
                std::io::stdin()
                    .lock()
                    .read_to_end(&mut bytes)
                    .map_err(|error| Error::io("reading standard input", &error))?;
                self.stdin = Some(bytes.clone());
                bytes
            }
            Some(Input::File(path)) if self.crate_name.is_none() => {
                std::fs::read(path).unwrap_or_default()
            }
            _ => return Ok(()),
        };
        if self.crate_name.is_some() {
            return Ok(());
        }
        let declared = crate::source::Source::from_bytes_in(source, self.edition())
            .ok()
            .and_then(|source| crate::attribute::declared_crate_name(&source).ok())
            .flatten();
        self.declared_crate_name = declared.map(|name| crate_name(&name)).transpose()?;
        Ok(())
    }

    /// rustc's crate name: `--crate-name`, else the root's `#![crate_name]`,
    /// else the input's file stem.
    pub(super) fn crate_name(&self) -> Result<String, Error> {
        if let Some(name) = &self.crate_name {
            return Ok(name.clone());
        }
        crate_name(&self.output_stem()?.replace('-', "_"))
    }

    /// The stem of the outputs rustc names: the crate name when one is given
    /// or declared, else the input's file stem, `rust_out` for standard input.
    pub(super) fn output_stem(&self) -> Result<String, Error> {
        if let Some(name) = self
            .crate_name
            .as_ref()
            .or(self.declared_crate_name.as_ref())
        {
            return Ok(name.clone());
        }
        match &self.input {
            Some(Input::File(path)) => path
                .file_stem()
                .and_then(OsStr::to_str)
                .map(str::to_owned)
                .ok_or_else(|| Error::usage("the input file name is not valid UTF-8")),
            Some(Input::Stdin) => Ok("rust_out".into()),
            None => Err(Error::usage("no input filename given")),
        }
    }

    /// `--edition`, by default 2015 as in rustc.
    pub(super) fn edition(&self) -> Edition {
        self.edition.unwrap_or(Edition::E2015)
    }

    pub(super) fn crate_types(&self) -> Vec<CrateType> {
        if self.crate_types.is_empty() {
            vec![CrateType::Bin]
        } else {
            self.crate_types.clone()
        }
    }

    pub(super) fn emits(&self) -> Vec<(EmitKind, Option<PathBuf>)> {
        if self.emit.is_empty() {
            vec![(EmitKind::Link, None)]
        } else {
            self.emit.clone()
        }
    }
}

fn crate_name(name: &str) -> Result<String, Error> {
    if name.is_empty() {
        return Err(Error::usage("crate name must not be empty"));
    }
    if let Some(bad) = name
        .chars()
        .find(|letter| !(letter.is_alphanumeric() || *letter == '_'))
    {
        return Err(Error::usage(format!(
            "invalid character '{bad}' in crate name: `{name}`"
        )));
    }
    Ok(name.into())
}

fn edition(value: &str) -> Result<Edition, Error> {
    if value == "future" {
        return Err(Error::usage(
            "the crate requires edition future, but the latest edition supported by this \
             Rust version is 2024",
        ));
    }
    Edition::parse(value.as_bytes()).ok_or_else(|| {
        Error::usage(format!(
            "argument for `--edition` must be one of: <2015|2018|2021|2024|future>. \
             (instead was `{value}`)"
        ))
    })
}

fn search_path(value: &str) -> Result<String, Error> {
    if let Some((kind, path)) = value.split_once('=') {
        match kind {
            "dependency" | "crate" | "native" | "all" => {
                if path.is_empty() {
                    return Err(Error::usage("empty search path given via `-L`"));
                }
            }
            "framework" => {
                return Err(Error::rejected(
                    "-L framework",
                    "frameworks exist only on Apple targets",
                ));
            }
            // rustc reads any other prefix as part of the path.
            _ => {}
        }
    } else if value.is_empty() {
        return Err(Error::usage("empty search path given via `-L`"));
    }
    Ok(value.into())
}

fn native_library(value: &str) -> Result<String, Error> {
    let (kind, name) = match value.split_once('=') {
        Some((kind, name)) => (Some(kind), name),
        None => (None, value),
    };
    if let Some(kind) = kind {
        let (kind, modifiers) = match kind.split_once(':') {
            Some((kind, modifiers)) => (kind, Some(modifiers)),
            None => (kind, None),
        };
        match kind {
            "static" | "dylib" => {}
            "framework" => {
                return Err(Error::rejected(
                    "-l framework",
                    "frameworks exist only on Apple targets",
                ));
            }
            "link-arg" => {
                return Err(Error::usage(
                    "library kind `link-arg` is unstable and only accepted on the nightly compiler",
                ));
            }
            _ => {
                return Err(Error::usage(format!(
                    "unknown library kind `{kind}`, expected one of: static, dylib, framework, link-arg"
                )));
            }
        }
        for modifier in modifiers.into_iter().flat_map(|list| list.split(',')) {
            let known = modifier.strip_prefix(['+', '-']).is_some_and(|name| {
                matches!(name, "bundle" | "verbatim" | "whole-archive" | "as-needed")
            });
            if !known {
                return Err(Error::usage(format!(
                    "unknown linking modifier `{modifier}`, expected one of: \
                     bundle, verbatim, whole-archive, as-needed"
                )));
            }
        }
    }
    if name.is_empty() || name.starts_with(':') {
        return Err(Error::usage("library name must not be empty"));
    }
    Ok(value.into())
}

fn extern_crate(value: &str) -> Result<(String, Option<PathBuf>), Error> {
    let (name, path) = match value.split_once('=') {
        Some((name, path)) => (name, Some(PathBuf::from(path))),
        None => (value, None),
    };
    if name.contains(':') {
        return Err(Error::usage(
            "the `-Z unstable-options` flag must also be passed to enable `--extern` options",
        ));
    }
    let valid = name
        .chars()
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_')
        && name
            .chars()
            .all(|letter| letter.is_alphanumeric() || letter == '_');
    if !valid {
        return Err(Error::usage(format!(
            "crate name `{name}` passed to `--extern` is not a valid ASCII identifier"
        )));
    }
    Ok((name.into(), path))
}

#[cfg(test)]
mod tests {
    use super::{Command, CrateType, EmitKind, PrintKind, expand_argument_files};
    use std::ffi::OsString;

    fn parse(args: &[&str]) -> Result<Command, String> {
        Command::parse(args.iter().map(OsString::from).collect()).map_err(|error| error.message())
    }

    #[test]
    fn short_clusters_long_values_and_repeats_follow_getopts() -> Result<(), String> {
        let command = parse(&["-vV", "-Copt-level=2", "-O", "--crate-type=lib,bin", "-"])?;
        assert!(command.requests.verbose && command.requests.version);
        assert_eq!(command.crate_types, [CrateType::Rlib, CrateType::Bin]);
        assert!(!command.codegen.debug_assertions());
        let command = parse(&[
            "-O",
            "-C",
            "opt-level=0",
            "--print=cfg",
            "--print",
            "sysroot",
        ])?;
        assert!(command.codegen.debug_assertions());
        assert!(
            command
                .prints
                .iter()
                .map(|(kind, _)| *kind)
                .eq([PrintKind::Cfg, PrintKind::Sysroot])
        );
        let command = parse(&["--emit=metadata,dep-info", "--emit", "metadata=x.rmeta"])?;
        assert!(
            command
                .emit
                .iter()
                .map(|(kind, _)| *kind)
                .eq([EmitKind::DepInfo, EmitKind::Metadata])
        );
        for (args, message) in [
            (
                &["--crate-name", "a", "--crate-name", "b"][..],
                "Option 'crate-name' given more than once",
            ),
            (&["-v", "-v"], "Option 'verbose' given more than once"),
            (&["--bogus"], "Unrecognized option: 'bogus'"),
            (&["-x"], "Unrecognized option: 'x'"),
            (&["--crate-name"], "Argument to option 'crate-name' missing"),
            (&["--test=yes"], "Option 'test' does not take an argument"),
            (
                &["a.rs", "b.rs"],
                "multiple input filenames provided (first two filenames are `a.rs` and `b.rs`)",
            ),
            (
                &["-Zunpretty=x"],
                "the option `Z` is only accepted on the nightly compiler",
            ),
            (
                &["--json=artifacts"],
                "using `--json` requires also using `--error-format=json`",
            ),
            (
                &["--crate-name", "foo-bar"],
                "invalid character '-' in crate name: `foo-bar`",
            ),
        ] {
            assert_eq!(parse(args).err().as_deref(), Some(message));
        }
        Ok(())
    }

    #[test]
    fn deferred_and_rejected_entries_name_their_option() {
        for (args, named) in [
            (&["--emit=obj"][..], "--emit=obj"),
            (&["--emit=asm"], "--emit=asm"),
            (
                &["--print", "native-static-libs"],
                "--print native-static-libs",
            ),
            (&["--explain", "E0308"], "--explain"),
            (&["-C", "target-cpu=native"], "-C target-cpu"),
            (&["-C", "llvm-args=-x"], "-C llvm-args"),
            (
                &["--target", "wasm32-unknown-unknown"],
                "--target wasm32-unknown-unknown",
            ),
            (&["-l", "framework=Cocoa"], "-l framework"),
        ] {
            let message = parse(args).err().unwrap_or_default();
            assert!(message.contains(named), "{message}");
        }
        assert_eq!(
            parse(&["-C", "ar=x"]).err().as_deref(),
            Some("`-C ar`: this option has been removed")
        );
    }

    #[test]
    fn argument_files_hold_one_argument_per_line() -> std::io::Result<()> {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "../obj/parallel/rustc-argfile-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&folder)?;
        let file = folder.join("args");
        std::fs::write(&file, "--crate-name\nwith space\n\n--cfg\nfeature=\"x\"\n")?;
        let mut argument = OsString::from("@");
        argument.push(&file);
        let expanded = expand_argument_files(vec!["-v".into(), argument, "x.rs".into()])
            .map_err(|error| std::io::Error::other(error.message()))?;
        assert_eq!(
            expanded,
            [
                "-v",
                "--crate-name",
                "with space",
                "",
                "--cfg",
                "feature=\"x\"",
                "x.rs"
            ]
        );
        let missing = expand_argument_files(vec!["@/nonexistent/rustgm-args".into()]);
        assert!(
            missing.is_err_and(|error| error.message().starts_with("failed to load argument file"))
        );
        std::fs::remove_dir_all(folder)
    }
}
