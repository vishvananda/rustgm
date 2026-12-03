pub mod values { pub const X: u8 = 7; }
mod declaration { extern crate self as local; pub use local::*; }
pub fn read() -> u8 { declaration::values::X }
