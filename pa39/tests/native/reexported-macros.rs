//! A derive and attribute macros reached only through a library's re-exports:
//! an import, a qualified path, a renamed re-export and a glob import.
use relay::Describe;
use relay::all::*;

#[derive(Describe)]
#[describe(imported)]
struct Imported;

#[derive(relay::Describe)]
struct Qualified(#[describe(field)] u8);

#[relay::label(renamed)]
fn renamed() -> u8 {
    3
}

#[stamp(glob)]
const GLOBBED: u8 = 4;

#[derive(relay::all::Describe)]
enum Nested {
    Only,
}

fn main() {
    println!("{}", DESCRIBE_IMPORTED);
    println!("{}", DESCRIBE_QUALIFIED);
    println!("{}", STAMP_RENAMED);
    println!("{}", STAMP_GLOB);
    println!("{}", DESCRIBE_NESTED);
    println!("{} {} {}", renamed(), GLOBBED, Qualified(5).0);
    let _ = (Imported, Nested::Only);
}
