//! Immutable compilation settings and body-owned decisions precede code generation.
/// The compilation profile owns `cfg(panic)`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PanicStrategy {
    #[default]
    Abort,
    Unwind,
}
