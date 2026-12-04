//! A host's statics persist across the invocations of one compilation, and
//! its own output stays out of the program's.
const FIRST: &str = isolation::counter!();
const SECOND: &str = isolation::counter!();

fn main() {
    println!("{FIRST} {SECOND} {}", isolation::counter!());
    println!("{}", isolation::nested!());
    println!("{}", isolation::noisy!());
}
