mod util;

pub const NAME: &str = env!("CARGO_PKG_NAME");
pub const DESCRIPTION: &str = env!("CARGO_PKG_DESCRIPTION");
pub const TEXT: &str = include_str!("data.txt");

pub fn value() -> u32 {
    util::base() + 1
}

#[cfg(feature = "extra")]
pub fn extra() -> u32 {
    10
}

#[cfg(feature = "fancy")]
compile_error!("the fancy feature is not selected");

#[cfg(debug_assertions)]
pub fn mode() -> &'static str {
    "debug"
}

#[cfg(not(debug_assertions))]
pub fn mode() -> &'static str {
    "release"
}
