//! The trait and its derive macro under one name, as serde exports them.
pub use derive_macros::Describe;

pub trait Describe {
    fn describe() -> String;
}
