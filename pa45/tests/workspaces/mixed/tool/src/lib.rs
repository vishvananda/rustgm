//! The library of a package whose program has the same crate name.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(feature = "loud")]
pub fn volume() -> &'static str {
    "loud"
}

#[cfg(not(feature = "loud"))]
pub fn volume() -> &'static str {
    "soft"
}

#[cfg(feature = "quiet")]
compile_error!("the quiet feature is not selected");
