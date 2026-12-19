// A second crate re-exports the provider's prelude through its own glob.
pub mod prelude {
    pub use narrow::prelude::*;
}
