//! Re-exports the probe entries, as serde re-exports serde_derive's derives,
//! so that a crate using them never names the macro crate.
extern crate probe;

pub use probe::Describe;
pub use probe::stamp as label;

/// A module whose glob import carries every probe entry.
pub mod all {
    pub use probe::*;
}
