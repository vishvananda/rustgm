//! Only the facade has a direct dependency on the procedural macro crate.
facade::tools::make_function!(seven, 7);

fn main() {
    println!("{} {}", seven(), facade::triple!(seven() + 1));
}
