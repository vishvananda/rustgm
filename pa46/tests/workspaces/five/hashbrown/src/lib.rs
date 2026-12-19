//! A local crate that shares its name with one of std's own dependencies.
pub fn owner() -> &'static str {
    "workspace hashbrown"
}
