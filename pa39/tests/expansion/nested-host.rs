//! A macro whose crate was itself built with another crate's macros: the
//! probe derive and attribute it used through relay expanded during its
//! build, and the constants they added appear in its output.
herald::herald!();

#[cfg(rustc_oracle)]
fn main() {
    println!("{}", HERALD_DERIVED);
    println!("{}", HERALD_STAMPED);
    println!("{}", HERALD_CALLED);
}
