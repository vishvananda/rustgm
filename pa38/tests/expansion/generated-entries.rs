//! Entries that `macro_rules!` expansions define at the macro crate's root,
//! one of them through a nested expansion, expand like its written entry.
const OUT: &str = concat!(
    generator::written!(),
    " ",
    generator::first!(),
    " ",
    generator::second!(),
    " ",
    generator::third!()
);

#[cfg(rustc_oracle)]
fn main() {
    print!("{}", OUT);
}
