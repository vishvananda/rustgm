use std::env;
use std::fs;
use std::path::Path;

fn main() {
    let out = env::var("OUT_DIR").unwrap();
    fs::write(Path::new(&out).join("table.rs"), "pub const TABLE: [u8; 3] = [2, 3, 5];\n").unwrap();
    println!("cargo::rustc-cfg=leaf_generated");
    println!("cargo::rustc-check-cfg=cfg(leaf_generated)");
    println!("cargo::rustc-env=LEAF_STAMP=from-build-script");
    println!("cargo::rerun-if-changed=build.rs");
}
