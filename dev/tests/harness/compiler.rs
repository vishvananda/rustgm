//! Cargo suites always exercise their sibling binary. The standalone harness
//! receives its executable at run time, before any child clears its environment.
use std::ffi::{OsStr, OsString};
use std::sync::OnceLock;

pub(crate) fn path() -> &'static OsStr {
    static APP: OnceLock<OsString> = OnceLock::new();
    if let Some(path) = option_env!("CARGO_BIN_EXE_rustgm") {
        return OsStr::new(path);
    }
    APP.get_or_init(|| std::env::var_os("RUSTGM_TEST_APP").unwrap_or_default())
}
