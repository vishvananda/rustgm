//! A satisfied `cfg_attr` becomes the attributes it selects, each framed as
//! its own `#[...]`; an unsatisfied one disappears. A `cfg_attr` may select
//! an attribute macro.
#[cfg_attr(all(), inline, allow(unused))]
#[cfg_attr(any(), cold)]
#[probe::stamp(configured)]
fn configured() {}

#[cfg_attr(all(), probe::stamp(selected))]
#[doc = "kept"]
/// A doc comment reaches the macro as an attribute.
fn selected() {}

#[cfg(rustc_oracle)]
fn main() {
    println!("{}", STAMP_CONFIGURED);
    println!("{}", STAMP_SELECTED);
    configured();
    selected();
}
