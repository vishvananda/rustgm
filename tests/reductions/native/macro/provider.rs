#[macro_export]
macro_rules! value { () => {42u8}; }
pub mod compat { pub use crate::value; }
