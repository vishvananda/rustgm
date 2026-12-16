//! Guest crates resolve as crates of their own inside one source session.
//!
//! Every outcome was declared before either compiler ran. `rustc:` names what
//! rustc 1.98.0 does with the same sources as real separate crates (the host
//! as `--crate-type=lib --crate-name core`, each guest with `--extern` for the
//! host and the guests before it); `rustc: no analog` marks a driver-only
//! case.
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

/// A minimal core. Its `Marker` is a unit struct and its root has names that
/// no guest declares, so a guest path that reached this root would not type.
const HOST: &str = r#"#![feature(no_core, lang_items, rustc_attrs)]
#![no_core]
#![allow(internal_features, dead_code, unused_variables, unused_macros)]
#[lang = "pointee_sized"]
pub trait PointeeSized {}
#[lang = "meta_sized"]
pub trait MetaSized: PointeeSized {}
#[lang = "sized"]
pub trait Sized: MetaSized {}
#[lang = "legacy_receiver"]
pub trait LegacyReceiver: PointeeSized {}
impl<T: PointeeSized> LegacyReceiver for &T {}
impl<T: PointeeSized> LegacyReceiver for &mut T {}
#[lang = "clone"]
pub trait Clone: Sized {
    #[lang = "clone_fn"]
    fn clone(&self) -> Self;
}
#[lang = "copy"]
pub trait Copy: Clone {}
impl Clone for u8 {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for u8 {}
impl Clone for i32 {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for i32 {}
pub struct Marker;
impl Marker {
    pub(crate) const HIDDEN: usize = 1;
}
pub(crate) struct Hidden;
pub type Alias = Hidden;
pub const fn size<T>() -> usize {
    1
}
pub fn host_value() -> u8 {
    7
}
pub(crate) fn host_private() -> u8 {
    1
}
pub fn from_prelude() -> u8 {
    9
}
#[macro_export]
macro_rules! host_seven {
    () => {
        $crate::host_value()
    };
}
macro_rules! host_only {
    () => {
        0u8
    };
}
pub mod prelude {
    pub mod rust_2024 {
        pub use crate::{Clone, Copy, Sized, from_prelude};
    }
}
"#;

/// The first guest: its own `crate` root, restricted visibility, an exported
/// macro whose `$crate` names this crate, and every way to name the host.
const FIRST: &str = r"#![feature(no_core)]
#![no_core]
#![allow(dead_code)]
extern crate core as base;
pub struct Marker(pub u8);
pub(crate) fn hidden() -> u8 {
    5
}
pub mod inner {
    pub(in crate::inner) fn deep() -> u8 {
        crate::hidden()
    }
    pub fn through() -> u8 {
        self::deep()
    }
    pub(crate) fn sibling() -> u8 {
        super::hidden()
    }
}
pub fn own_root() -> u8 {
    crate::Marker(crate::inner::sibling()).0
}
#[macro_export]
macro_rules! first_marker {
    ($value:expr) => {
        $crate::Marker($value)
    };
}
pub fn exported_here() -> u8 {
    crate::first_marker!(3).0
}
pub fn host_macro() -> u8 {
    core::host_seven!()
}
pub fn host_path() -> u8 {
    core::host_value()
}
pub fn host_absolute() -> u8 {
    ::core::host_value()
}
pub fn host_alias() -> u8 {
    base::host_value()
}
pub fn same() -> u8 {
    1
}
";

/// The program: a second guest that depends on the first and on the host.
/// Its own `Marker` is a unit struct, so the first guest's `$crate::Marker(..)`
/// types only when `$crate` names the first guest.
const APP: &str = r#"#![feature(no_core)]
#![no_core]
#![no_main]
#![allow(dead_code, unused_variables)]
#[macro_use]
extern crate first;
pub struct Marker;
pub fn same() -> u8 {
    2
}
fn checks() -> u8 {
    let direct = first::Marker(1).0;
    let by_path = first::first_marker!(2).0;
    let by_macro_use = first_marker!(3).0;
    let own = crate::Marker;
    let host = core::host_seven!();
    let both = first::same();
    first::own_root();
    first::exported_here();
    first::host_macro();
    first::host_path();
    first::host_absolute();
    first::host_alias();
    first::inner::through();
    crate::same()
}
#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    checks();
    0
}
"#;

/// A program with a Rust entry point instead of an exported C `main`.
const RUST_MAIN: &str = r"#![feature(no_core)]
#![no_core]
extern crate core;
fn main() {
    first::own_root();
}
";

/// A `no_std` program: the host's prelude module and its exported macros are
/// in scope without being named.
const NO_STD: &str = r#"#![no_std]
#![no_main]
fn checks() -> u8 {
    from_prelude();
    host_seven!()
}
#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    checks();
    0
}
"#;

/// The same program under `no_core`: nothing of the host is in scope unnamed.
const NO_CORE_PRELUDE: &str = r"#![feature(no_core)]
#![no_core]
#![no_main]
extern crate core;
fn checks() -> u8 {
    from_prelude()
}
";
const NO_CORE_MACRO_USE: &str = r"#![feature(no_core)]
#![no_core]
#![no_main]
extern crate core;
fn checks() -> u8 {
    host_seven!()
}
";

const PRIVATE_ACROSS: &str = r"#![feature(no_core)]
#![no_core]
#![no_main]
extern crate core;
fn checks() -> u8 {
    first::hidden()
}
";
const PRIVATE_IN_PATH: &str = r"#![feature(no_core)]
#![no_core]
#![no_main]
extern crate core;
fn checks() -> u8 {
    first::inner::deep()
}
";
const HOST_PRIVATE: &str = r"#![feature(no_core)]
#![no_core]
#![no_main]
extern crate core;
fn checks() -> u8 {
    core::host_private()
}
";
const HOST_ROOT_AS_CRATE: &str = r"#![feature(no_core)]
#![no_core]
#![no_main]
extern crate core;
fn checks() -> u8 {
    crate::host_value()
}
";
const UNKNOWN_EXTERN: &str = r"#![feature(no_core)]
#![no_core]
#![no_main]
extern crate core;
extern crate missing;
";
const UNKNOWN_PATH: &str = r"#![feature(no_core)]
#![no_core]
#![no_main]
extern crate core;
fn checks() -> u8 {
    missing::value()
}
";
const TEXTUAL_ACROSS: &str = r"#![feature(no_core)]
#![no_core]
#![no_main]
extern crate core;
fn checks() -> u8 {
    first_marker!(3).0
}
";
const UNEXPORTED_MACRO: &str = r"#![feature(no_core)]
#![no_core]
#![no_main]
extern crate core;
fn checks() -> u8 {
    core::host_only!()
}
";
/// A guest names only the crates before it.
const LATER_GUEST: &str = r"#![feature(no_core)]
#![no_core]
extern crate core;
pub fn early() -> u8 {
    app::same()
}
";
/// The later crate that the guest above may not name.
const LATER_APP: &str = r"#![feature(no_core)]
#![no_core]
#![no_main]
extern crate core;
pub fn same() -> u8 {
    2
}
";
/// An inherent method on a primitive, as `alloc` declares for slices.
const INCOHERENT_ALLOWED: &str = r"#![feature(no_core, rustc_attrs)]
#![no_core]
#![no_main]
#![allow(internal_features, dead_code)]
extern crate core;
impl u8 {
    #[rustc_allow_incoherent_impl]
    pub fn twice(self) -> u8 {
        self
    }
}
pub fn uses() -> u8 {
    7u8.twice()
}
";
const INCOHERENT_PLAIN: &str = r"#![feature(no_core, rustc_attrs)]
#![no_core]
#![no_main]
#![allow(internal_features, dead_code)]
extern crate core;
impl u8 {
    pub fn twice(self) -> u8 {
        self
    }
}
";
/// A crate that needs an allocator, as `alloc` declares itself.
const NEEDS_ALLOCATOR: &str = r"#![feature(no_core, allocator_internals)]
#![no_core]
#![no_main]
#![needs_allocator]
#![allow(internal_features)]
extern crate core;
pub fn same() -> u8 {
    2
}
";
const UNGATED_ALLOCATOR: &str = r"#![feature(no_core)]
#![no_core]
#![no_main]
#![needs_allocator]
extern crate core;
";
const DUPLICATE_LANG: &str = r#"#![feature(no_core, lang_items)]
#![no_core]
#![no_main]
#![allow(internal_features)]
extern crate core;
#[lang = "sized"]
pub trait AlsoSized {}
"#;
/// A lang item that the host lacks belongs to the whole session.
const GUEST_LANG: &str = r#"#![feature(no_core, lang_items)]
#![no_core]
#![no_main]
#![allow(internal_features, dead_code)]
extern crate core;
#[lang = "drop"]
pub trait Drop {
    fn drop(&mut self);
}
pub struct Guard(pub u8);
impl Drop for Guard {
    fn drop(&mut self) {}
}
fn checks() {
    let guard = Guard(1);
}
#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    checks();
    0
}
"#;

/// Constants typed in the guest's own crate: a `pub(crate)` associated
/// constant in a field length, a nested function's result length and body
/// lengths.
const LENGTHS: &str = r#"#![feature(no_core)]
#![no_core]
#![no_main]
#![allow(dead_code, unused_variables)]
extern crate core;
pub(crate) struct Group(u8);
impl Group {
    pub(crate) const WIDTH: usize = 2;
}
struct Aligned([u8; Group::WIDTH]);
pub mod inner {
    pub(crate) fn tags() -> [u8; crate::Group::WIDTH] {
        [0; crate::Group::WIDTH]
    }
}
fn checks() -> u8 {
    let tags: [u8; Group::WIDTH] = [0; Group::WIDTH];
    let aligned = Aligned(inner::tags());
    0
}
#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    checks();
    0
}
"#;
/// A guest whose items exist only under its own `feature = "first"` and
/// without the session's `feature = "session"`, in its source and in the
/// output of its own macro.
const OWN_CFG: &str = r#"#![feature(no_core)]
#![no_core]
#[cfg(all(feature = "first", not(feature = "session")))]
pub fn configured() -> u8 {
    1
}
#[cfg(not(all(feature = "first", not(feature = "session"))))]
pub fn configured() -> u8 {
    missing_configured()
}
macro_rules! expanded {
    () => {
        #[cfg(all(feature = "first", not(feature = "session")))]
        pub fn expanded() -> u8 {
            2
        }
        #[cfg(not(all(feature = "first", not(feature = "session"))))]
        pub fn expanded() -> u8 {
            missing_expanded()
        }
    };
}
expanded!();
"#;
/// A program that exists only under the session's `feature = "session"`.
const SESSION_CFG: &str = r#"#![feature(no_core)]
#![no_core]
#![no_main]
#[cfg(feature = "session")]
fn checks() -> u8 {
    first::configured();
    first::expanded()
}
#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    checks();
    0
}
"#;

/// A guest that reads a variable its own scope declares, as Cargo gives a
/// build script's `rustc-env` to the script's crate alone.
const OWN_VARIABLE: &str = r#"#![feature(no_core, rustc_attrs)]
#![no_core]
use core::env;
pub fn own() -> &'static str {
    env!("RUSTGM_GUEST_OWN")
}
"#;
/// The next crate reads the same variable, which its scope does not declare.
const OTHER_VARIABLE: &str = r#"#![feature(no_core, rustc_attrs)]
#![no_core]
#![no_main]
use core::env;
fn checks() -> &'static str {
    first::own();
    env!("RUSTGM_GUEST_OWN")
}
#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    checks();
    0
}
"#;
/// The same crate without the read.
const NO_VARIABLE: &str = r#"#![feature(no_core)]
#![no_core]
#![no_main]
#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    first::own();
    0
}
"#;

/// A guest constant naming the host's `pub(crate)` associated constant, in
/// a body and in a field length.
const HIDDEN_BODY: &str = r"#![feature(no_core)]
#![no_core]
#![no_main]
extern crate core;
fn checks() {
    let tags = [0u8; core::Marker::HIDDEN];
}
";
const HIDDEN_FIELD: &str = r"#![feature(no_core)]
#![no_core]
#![no_main]
extern crate core;
struct Shape([u8; core::Marker::HIDDEN]);
";
/// A guest body length naming the host's `pub(crate)` type through its
/// public alias.
const HIDDEN_TYPE: &str = r"#![feature(no_core)]
#![no_core]
#![no_main]
extern crate core;
fn checks() {
    let tags = [0u8; core::size::<core::Alias>()];
}
";
/// A host that requests `staged_api` and is stable, as the real core is.
const STAGED_HOST: &str = r#"#![feature(no_core, lang_items, rustc_attrs, staged_api)]
#![no_core]
#![stable(feature = "probe_core", since = "1.0.0")]
#![allow(internal_features)]
#[lang = "pointee_sized"]
#[stable(feature = "probe_core", since = "1.0.0")]
pub trait PointeeSized {}
#[lang = "meta_sized"]
#[stable(feature = "probe_core", since = "1.0.0")]
pub trait MetaSized: PointeeSized {}
#[lang = "sized"]
#[stable(feature = "probe_core", since = "1.0.0")]
pub trait Sized: MetaSized {}
"#;
/// A guest that requests `staged_api`, with a deprecation that names no
/// release.
const STAGED_UNSPECIFIED: &str = r#"#![feature(no_core, staged_api)]
#![no_core]
#![stable(feature = "staged_probe", since = "1.0.0")]
extern crate core;
#[stable(feature = "staged_probe", since = "1.0.0")]
pub fn staged() -> u8 {
    1
}
#[stable(feature = "staged_probe", since = "1.0.0")]
#[deprecated(note = "use staged")]
pub fn old() -> u8 {
    1
}
"#;
/// A guest without `staged_api`, whose deprecations need no release.
const PLAIN_DEPRECATIONS: &str = r#"#![feature(no_core)]
#![no_core]
#![no_main]
extern crate core;
#[deprecated(note = "use current")]
pub fn old() -> u8 {
    1
}
#[deprecated]
pub fn bare() -> u8 {
    1
}
pub fn current() -> u8 {
    2
}
"#;

/// Compile `HOST` with the named guests, in order, as one strict source graph.
fn session(name: &str, guests: &[(&str, &str)]) -> Result<Output> {
    hosted_session(HOST, name, guests)
}
/// As [`session`], with `host` as the host's source.
fn hosted_session(host: &str, name: &str, guests: &[(&str, &str)]) -> Result<Output> {
    let (folder, mut command) = prepare_graph(name, guests)?;
    std::fs::write(folder.join("core.rs"), host)?;
    Ok(command.arg(folder.join("core.rs")).output()?)
}
pub(crate) fn prepare_graph(name: &str, guests: &[(&str, &str)]) -> Result<(PathBuf, Command)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../obj/guest-crates")
        .join(format!("{name}-{}", std::process::id()));
    std::fs::create_dir_all(&folder)?;
    std::fs::write(folder.join("core.rs"), HOST)?;
    let mut command = Command::new(crate::compiler::path());
    let identity = "source_graph";
    command
        .args(["--emit-lowir", "--cap-lints=allow", "--edition=2024"])
        .args(["--crate-name", "core", "--crate-disambiguator", identity])
        .args(["--source-core", &format!("core@{identity}")]);
    for (guest, source) in guests {
        let root = folder.join(format!("{guest}.rs"));
        std::fs::write(&root, source)?;
        command
            .arg("--source-guest")
            .arg(format!("{guest}@2024={}", root.display()));
    }
    Ok((folder, command))
}
fn accepted(output: &Output) -> Result<&str> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(std::str::from_utf8(&output.stdout)?)
}
/// These graphs have one file per crate. The diagnostic can locate the
/// guest by name with local file zero, or by file number in the graph
/// (host first). Both must still identify the offending token and cause.
fn rejected(
    output: &Output,
    (guest, ordinal, source): (&str, usize, &str),
    construct: &str,
    message: &str,
) -> Result {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    let offset = source
        .find(construct)
        .ok_or_else(|| format!("the source has no `{construct}`"))?;
    let diagnostic = |file| format!("ERROR: file {file}: {offset}: {message}");
    let local = format!("error compiling source crate {guest}\n{}", diagnostic(0));
    let global = diagnostic(ordinal);
    assert!(
        stderr.contains(&local) || stderr.lines().any(|line| line.starts_with(&global)),
        "expected {guest} at byte {offset}: {message}\n{stderr}"
    );
    assert!(output.stdout.is_empty(), "published a partial source graph");
    Ok(())
}

/// rustc: accepts both programs when each crate is compiled with its own
/// `--cfg` options (`first` with `feature="first"`, `app` and the host with
/// `feature="session"`); rejects `OWN_CFG` with E0425 (cannot find function
/// `missing_configured`) when `first` is also given `feature="session"`.
#[test]
fn a_guest_with_cfg_options_of_its_own_never_sees_the_sessions() -> Result {
    let run = |name: &str, scoped: bool| -> Result<Output> {
        let (folder, mut command) =
            prepare_graph(name, &[("first", OWN_CFG), ("app", SESSION_CFG)])?;
        command.args(["--cfg", "feature=\"session\""]);
        if scoped {
            command.args(["--source-guest-cfg", "first=feature=\"first\""]);
        } else {
            command.args(["--cfg", "feature=\"first\""]);
        }
        Ok(command.arg(folder.join("core.rs")).output()?)
    };
    let strict = run("strict-own-cfg", true)?;
    assert!(accepted(&strict)?.contains("function @main"));
    assert!(strict.stderr.is_empty());
    rejected(
        &run("session-cfg", false)?,
        ("first", 1, OWN_CFG),
        "missing_configured()",
        "unresolved value name",
    )?;
    for (option, message) in [
        ("nobody", "no --source-guest names this crate"),
        ("first=feature=", "cfg"),
    ] {
        let (folder, mut command) = prepare_graph("cfg-usage", &[("first", OWN_CFG)])?;
        let output = command
            .args(["--source-guest-cfg", option])
            .arg(folder.join("core.rs"))
            .output()?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{option}: {stderr}");
        assert!(
            output.stdout.is_empty() && stderr.contains(message),
            "{option}: {stderr}"
        );
    }
    Ok(())
}

/// rustc: accepts `OWN_VARIABLE` then `NO_VARIABLE` when `first` is compiled
/// with `RUSTGM_GUEST_OWN` set; rejects `OWN_VARIABLE` without it, and
/// `OTHER_VARIABLE` whose own compile lacks it, with "environment variable
/// `RUSTGM_GUEST_OWN` not defined at compile time". The option errors have
/// no rustc analog.
#[test]
fn a_guest_environment_variable_belongs_to_that_guest_alone() -> Result {
    let run = |name: &str, app: &str, options: &[&str]| -> Result<Output> {
        let (folder, mut command) = prepare_graph(name, &[("first", OWN_VARIABLE), ("app", app)])?;
        // Only the selected source provider may declare a compiler builtin.
        let builtin = r#"
#[macro_export]
#[rustc_builtin_macro]
macro_rules! env {
    ($name:expr $(,)?) => {{}};
}
"#;
        std::fs::write(folder.join("core.rs"), format!("{HOST}{builtin}"))?;
        Ok(command.args(options).arg(folder.join("core.rs")).output()?)
    };
    let scoped = [
        "--source-guest-cfg",
        "first",
        "--source-guest-env",
        "first=RUSTGM_GUEST_OWN=own",
    ];
    accepted(&run("own-variable", NO_VARIABLE, &scoped)?)?;
    let undefined = "environment variable \"RUSTGM_GUEST_OWN\" is not defined";
    rejected(
        &run("undeclared-variable", NO_VARIABLE, &[])?,
        ("first", 1, OWN_VARIABLE),
        "env!(",
        undefined,
    )?;
    rejected(
        &run("other-variable", OTHER_VARIABLE, &scoped)?,
        ("app", 2, OTHER_VARIABLE),
        "env!(",
        undefined,
    )?;
    for (options, message) in [
        (
            &["--source-guest-env", "first=RUSTGM_GUEST_OWN=own"][..],
            "the crate needs its own --source-guest-cfg scope",
        ),
        (
            &[
                "--source-guest-cfg",
                "nobody",
                "--source-guest-env",
                "nobody=A=b",
            ][..],
            "no --source-guest names this crate",
        ),
        (
            &["--source-guest-env", "first=RUSTGM_GUEST_OWN"][..],
            "--source-guest-env requires NAME=VARIABLE=VALUE",
        ),
    ] {
        let output = run("variable-usage", NO_VARIABLE, options)?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{options:?}: {stderr}");
        assert!(
            output.stdout.is_empty() && stderr.contains(message),
            "{options:?}: {stderr}"
        );
    }
    Ok(())
}

/// rustc: accepts `LENGTHS`; rejects `HIDDEN_BODY` and `HIDDEN_FIELD` with
/// E0624 (associated constant `HIDDEN` is private) and `HIDDEN_TYPE` with
/// "type `core::Hidden` is private".
#[test]
fn guest_constants_are_typed_in_their_own_crate() -> Result {
    accepted(&session("constant-lengths", &[("app", LENGTHS)])?)?;
    for (name, program, site, message) in [
        (
            "hidden-body",
            HIDDEN_BODY,
            "core::Marker::HIDDEN",
            "inherent method is private",
        ),
        (
            "hidden-field",
            HIDDEN_FIELD,
            "core::Marker::HIDDEN",
            "inherent method is private",
        ),
        (
            "hidden-type",
            HIDDEN_TYPE,
            "core::Alias",
            "semantic type or associated item is private",
        ),
    ] {
        rejected(
            &session(name, &[("app", program)])?,
            ("app", 1, program),
            site,
            message,
        )?;
        let public = HOST
            .replace("pub(crate) const HIDDEN", "pub const HIDDEN")
            .replace("pub(crate) struct Hidden", "pub struct Hidden");
        accepted(&hosted_session(&public, name, &[("app", program)])?)?;
        if program != HIDDEN_TYPE {
            // rustc E0599. A missing constant is distinct from a private one.
            let absent = HOST.replace("const HIDDEN", "const ABSENT");
            let output = hosted_session(&absent, name, &[("app", program)])?;
            assert_eq!(output.status.code(), Some(1));
            assert!(!String::from_utf8_lossy(&output.stderr).contains("private"));
        }
    }
    Ok(())
}

/// rustc: no analog. The text transport must publish only complete graphs,
/// including when the provider is too large for the stdout buffer.
#[test]
fn large_source_graphs_publish_stdout_only_after_the_last_guest() -> Result {
    use std::fmt::Write;
    let mut provider = HOST.to_owned();
    // Keep the functions reachable even when a compiler drops unused items.
    let mut calls = String::new();
    for index in 0..1024 {
        writeln!(provider, "pub fn value_{index}() -> u8 {{ 7 }}")?;
        writeln!(calls, "    core::value_{index}();")?;
    }
    let program = LENGTHS.replace("    checks();", &calls);
    let prepare_output = |program| -> Result<_> {
        let (folder, mut command) = prepare_graph("large-output", &[("app", program)])?;
        std::fs::write(folder.join("core.rs"), &provider)?;
        command.env("TMPDIR", &folder);
        Ok((folder, command))
    };
    let (folder, mut direct) = prepare_output(&program)?;
    let core = folder.join("core.rs");
    let path = folder.join("graph.lowir");
    accepted(&direct.arg("-o").arg(&path).arg(&core).output()?)?;
    let expected = std::fs::read(&path)?;
    assert!(expected.len() > 64 * 1024);
    let (_, mut valid) = prepare_output(&program)?;
    let output = valid.arg(&core).output()?;
    accepted(&output)?;
    assert!(
        expected == output.stdout,
        "LowIR differs across destinations"
    );
    let (_, mut invalid) = prepare_output(HIDDEN_FIELD)?;
    rejected(
        &invalid.arg(&core).output()?,
        ("app", 1, HIDDEN_FIELD),
        "core::Marker::HIDDEN",
        "inherent method is private",
    )?;
    assert_eq!(
        std::fs::read_dir(folder)?.count(),
        3,
        "unexpected scratch files"
    );
    Ok(())
}

/// rustc: accepts `plain` after the staged `core` and after `HOST`; rejects
/// the staged deprecation without `since` with E0542 (missing 'since').
#[test]
fn deprecations_follow_the_staged_rules_of_their_own_crate() -> Result {
    let plain = [("plain", PLAIN_DEPRECATIONS)];
    accepted(&hosted_session(STAGED_HOST, "deprecations", &plain)?)?;
    accepted(&session("plain-deprecations", &plain)?)?;
    rejected(
        &hosted_session(
            STAGED_HOST,
            "staged-deprecations",
            &[("staged", STAGED_UNSPECIFIED)],
        )?,
        ("staged", 1, STAGED_UNSPECIFIED),
        "#[deprecated(note",
        "staged deprecation requires its since field",
    )
}

/// rustc: accepts `core`, `first` and `app` as three crates.
#[test]
fn each_guest_resolves_its_own_root_macros_and_dependencies() -> Result {
    let output = session("positive", &[("first", FIRST), ("app", APP)])?;
    let lowir = accepted(&output)?;
    // The program's exported C `main` is the executable's entry point.
    assert!(lowir.contains("function @main"), "{lowir}");
    Ok(())
}

/// rustc: accepts; a binary crate's `fn main` is its entry point.
#[test]
fn a_guest_program_may_supply_a_rust_entry_point() -> Result {
    let output = session("rust-main", &[("first", FIRST), ("app", RUST_MAIN)])?;
    accepted(&output)?;
    Ok(())
}

/// rustc: rejects both `no_core` programs (E0425 cannot find function, cannot
/// find macro). `NO_STD` was declared accepted, but rustc cannot show it over
/// a minimal core: its injected `core` is the toolchain's own, beside the
/// `--extern` one (E0152). The `no_std` consumers of real core cover it.
#[test]
fn the_root_attributes_select_the_prelude_and_macro_use_crate() -> Result {
    accepted(&session("no-std", &[("app", NO_STD)])?)?;
    rejected(
        &session("no-core-prelude", &[("app", NO_CORE_PRELUDE)])?,
        ("app", 1, NO_CORE_PRELUDE),
        "from_prelude()",
        "unresolved value name",
    )?;
    rejected(
        &session("no-core-macros", &[("app", NO_CORE_MACRO_USE)])?,
        ("app", 1, NO_CORE_MACRO_USE),
        "host_seven!()",
        "unresolved macro",
    )
}

/// rustc: rejects each program with E0603 (private function).
#[test]
fn restricted_visibility_stops_at_the_crate_that_declares_it() -> Result {
    for (name, program, path, item) in [
        (
            "private-across",
            PRIVATE_ACROSS,
            "first::hidden()",
            "hidden",
        ),
        (
            "private-in-path",
            PRIVATE_IN_PATH,
            "first::inner::deep()",
            "deep",
        ),
        (
            "host-private",
            HOST_PRIVATE,
            "core::host_private()",
            "host_private",
        ),
    ] {
        rejected(
            &session(name, &[("first", FIRST), ("app", program)])?,
            ("app", 2, program),
            path,
            &format!("private value name `{item}`"),
        )?;
    }
    Ok(())
}

/// rustc: rejects with E0425 (`host_value` is not in the program's root),
/// E0463 (can't find crate for `missing`), E0433 (unresolved `missing`) and
/// E0433 (`app` is not a crate that `first` can name).
#[test]
fn a_guest_names_only_its_own_root_the_host_and_earlier_guests() -> Result {
    rejected(
        &session("host-root", &[("app", HOST_ROOT_AS_CRATE)])?,
        ("app", 1, HOST_ROOT_AS_CRATE),
        "crate::host_value()",
        "unresolved value name",
    )?;
    rejected(
        &session("unknown-extern", &[("app", UNKNOWN_EXTERN)])?,
        ("app", 1, UNKNOWN_EXTERN),
        "extern crate missing;",
        "can't find crate for `missing`",
    )?;
    rejected(
        &session("unknown-path", &[("app", UNKNOWN_PATH)])?,
        ("app", 1, UNKNOWN_PATH),
        "missing::value()",
        "unresolved value name",
    )?;
    rejected(
        &session("later-guest", &[("first", LATER_GUEST), ("app", LATER_APP)])?,
        ("first", 1, LATER_GUEST),
        "app::same()",
        "unresolved value name",
    )
}

/// rustc: rejects both (cannot find macro `first_marker` in this scope;
/// E0433 could not find `host_only` in `core`).
#[test]
fn macros_cross_a_crate_boundary_only_when_exported_and_named() -> Result {
    rejected(
        &session("textual", &[("first", FIRST), ("app", TEXTUAL_ACROSS)])?,
        ("app", 2, TEXTUAL_ACROSS),
        "first_marker!(3)",
        "unresolved macro",
    )?;
    rejected(
        &session("unexported", &[("app", UNEXPORTED_MACRO)])?,
        ("app", 1, UNEXPORTED_MACRO),
        "core::host_only!()",
        "unresolved macro",
    )
}

/// rustc: rejects the duplicate with E0152 and accepts the guest-only item.
#[test]
fn lang_items_belong_to_the_session() -> Result {
    rejected(
        &session("duplicate-lang", &[("app", DUPLICATE_LANG)])?,
        ("app", 1, DUPLICATE_LANG),
        "pub trait AlsoSized",
        "duplicate source language item",
    )?;
    accepted(&session("guest-lang", &[("app", GUEST_LANG)])?)?;
    Ok(())
}

/// rustc: accepts the method that carries the allowance and rejects the plain
/// impl with E0390 (inherent impl for a primitive outside `core`).
#[test]
fn a_guest_extends_a_primitive_only_through_the_incoherent_allowance() -> Result {
    accepted(&session(
        "incoherent-allowed",
        &[("app", INCOHERENT_ALLOWED)],
    )?)?;
    rejected(
        &session("incoherent-plain", &[("app", INCOHERENT_PLAIN)])?,
        ("app", 1, INCOHERENT_PLAIN),
        "u8 {",
        "inherent impl requires a local nominal type",
    )
}

/// rustc (the guest as `--crate-type=bin`): rejects the gated crate, a
/// program that needs an allocator and has no `#[global_allocator]`, with
/// "no global memory allocator found but one is required; ...", and the
/// ungated one with E0658 at `#![needs_allocator]`. The program gets the
/// allocator shim; `global_allocators.rs` runs programs that have one.
#[test]
fn a_guest_program_that_needs_an_allocator_must_have_one() -> Result {
    let output = session("needs-allocator", &[("app", NEEDS_ALLOCATOR)])?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    let missing = "no global memory allocator found but one is required; link to std or add `#[global_allocator]` to a static item that implements the GlobalAlloc trait";
    assert!(stderr.contains(missing), "{stderr}");

    // As with alloc, a library may request an allocator. Resolve the
    // obligation at the program, after any later provider has been read.
    let earlier = ("requires", NEEDS_ALLOCATOR);
    let output = session("library-needs-allocator", &[earlier, ("app", LATER_APP)])?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(output.stdout.is_empty(), "published an unlinked program");
    assert!(stderr.contains(missing), "{stderr}");
    let default = NEEDS_ALLOCATOR.replace("#![needs_allocator]", "#![default_lib_allocator]");
    accepted(&session("later-default", &[earlier, ("app", &default)])?)?;
    let inactive = UNGATED_ALLOCATOR.replace(
        "#![needs_allocator]",
        "#![cfg_attr(any(), needs_allocator)]",
    );
    accepted(&session("inactive-allocator", &[("app", &inactive)])?)?;
    rejected(
        &session("ungated-allocator", &[("app", UNGATED_ALLOCATOR)])?,
        ("app", 1, UNGATED_ALLOCATOR),
        "#![needs_allocator]",
        "`#![needs_allocator]` requires `#![feature(allocator_internals)]`",
    )
}

/// Guest roots must exist and have distinct crate names and source files.
#[test]
fn invalid_guest_roots_never_publish_a_program() -> Result {
    let (folder, _) = prepare_graph("root-validation", &[("app", APP), ("first", FIRST)])?;
    let host = folder.join("core.rs");
    let first = folder.join("first.rs");
    let app = folder.join("app.rs");
    let cases = [
        vec![String::from("app")],
        vec![format!("a-b@2024={}", app.display())],
        vec![format!("app@2024={}", folder.join("missing.rs").display())],
        vec![
            format!("app@2024={}", app.display()),
            format!("app@2024={}", first.display()),
        ],
        vec![
            format!("first@2024={}", app.display()),
            format!("app@2024={}", app.display()),
        ],
        vec![format!("core@2024={}", app.display())],
    ];
    for guests in cases {
        let (_, mut command) = prepare_graph("root-validation", &[])?;
        for guest in &guests {
            command.arg("--source-guest").arg(guest);
        }
        let output = command.arg(&host).output()?;
        assert!(
            matches!(output.status.code(), Some(1 | 2))
                && output.stdout.is_empty()
                && !output.stderr.is_empty(),
            "{guests:?}: {output:?}"
        );
    }
    Ok(())
}

#[test]
fn separate_crates_can_define_the_same_path() -> Result {
    let output = session("same-path", &[("first", FIRST), ("app", APP)])?;
    let lowir = accepted(&output)?;
    let mut names = std::collections::BTreeSet::new();
    for name in lowir
        .lines()
        .filter_map(|line| line.strip_prefix("function @"))
    {
        let name = name.split_once('(').ok_or("missing function parameters")?.0;
        assert!(names.insert(name), "duplicate function {name}");
    }
    assert!(!names.is_empty(), "guest program has no functions");
    Ok(())
}

/// A guest program whose bodies `mistyped` and `hidden` do not type. `caller`
/// calls the first; `holds` keeps a value of the opaque type that the second
/// would define. `main` reaches `caller` only when given an argument.
const MISTYPED_APP: &str = r#"#![feature(no_core)]
#![no_core]
#![no_main]
#![allow(dead_code, unused_variables)]
extern crate core;
fn mistyped() -> u8 {
    let value: u8 = 1i32;
    value
}
fn caller(reached: bool) -> u8 {
    if reached { mistyped() } else { 0 }
}
fn hidden() -> impl core::Copy {
    let value: u8 = 2i32;
    value
}
fn holds() -> u8 {
    let held = hidden();
    3
}
#[unsafe(no_mangle)]
pub extern "C" fn main(argc: i32, argv: *const *const u8) -> i32 {
    match argc {
        1 => 0,
        2 => caller(true) as i32,
        _ => holds() as i32,
    }
}
"#;

#[test]
fn mistyped_guest_bodies_reject_the_entire_program() -> Result {
    let output = session("mistyped", &[("app", MISTYPED_APP)])?;
    let message = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{message}");
    assert!(output.stdout.is_empty());
    assert!(message.contains("incompatible types"), "{message}");
    Ok(())
}

/// rustc: accepts cross-crate positional and turbofish calls to
/// `#[rustc_legacy_const_generics]` functions and rejects runtime values in
/// the legacy const argument slot.
#[test]
fn guest_cross_crate_legacy_const_call_rewrites_positional_argument() -> Result {
    let mut host = HOST.to_owned();
    host.push_str(
        "#[rustc_legacy_const_generics(1)]\n\
         pub fn pick_const<const IMM: i32>(_x: i32) -> i32 {\n\
             IMM\n\
         }\n",
    );
    let app = r#"#![feature(no_core)]
#![no_core]
#![no_main]
extern crate core;
use core::pick_const;
pub fn both(x: i32) -> (i32, i32) {
    (pick_const(x, 3), pick_const::<4>(x))
}
#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    let (a, _b) = both(10);
    a
}
"#;
    let output = hosted_session(&host, "legacy-const-ok", &[("app", app)])?;
    let lowir = accepted(&output)?;
    assert!(lowir.contains("function @main"), "{lowir}");

    let runtime_arg = r#"#![feature(no_core)]
#![no_core]
#![no_main]
extern crate core;
pub fn bad(x: i32, y: i32) -> i32 {
    core::pick_const(x, y)
}
#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    bad(1, 2)
}
"#;
    let output = hosted_session(&host, "legacy-const-runtime", &[("app", runtime_arg)])?;
    rejected(
        &output,
        ("app", 1, runtime_arg),
        "y)",
        "legacy const argument cannot use a runtime value",
    )?;
    Ok(())
}
