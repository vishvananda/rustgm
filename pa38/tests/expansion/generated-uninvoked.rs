//! A `macro_rules!` body that would define `uninvoked` is never invoked, so
//! the macro crate has no such entry.
const OUT: &str = generator::uninvoked!();
