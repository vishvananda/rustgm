//! An attribute macro can use ordinary type syntax for its own input.
//! No generic foreign type remains after the macro replaces the block.
#[probe::replace(opaque)]
unsafe extern "C" {
    type Handle<T>;
}

#[cfg(rustc_oracle)]
fn main() {
    println!("{}", REPLACED_UNNAMED);
}
