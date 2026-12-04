//! A derive from a procedural-macro crate, which PA39 runs. Until then the
//! strict build refuses it instead of dropping the derive.
#[derive(introspect::Thing)]
struct Marked;

fn main() {
    let _ = Marked;
    println!("marked");
}
