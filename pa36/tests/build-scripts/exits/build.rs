//! A script that reports a missing input and fails with its own status.
fn main() {
    println!("cargo::rustc-cfg=never_used");
    eprintln!("exits: the required input is missing");
    std::process::exit(3);
}
