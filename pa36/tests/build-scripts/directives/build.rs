//! Generated sources in nested folders, cfg and environment directives, and
//! the declared environment a script reads.
use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR is declared"));
    fs::create_dir_all(out.join("nested")).expect("create nested");
    fs::write(out.join("values.rs"), "pub const GENERATED: u32 = 6 * 7;\n").expect("write values");
    fs::write(out.join("nested/text.txt"), "generated text\n").expect("write text");
    let mut features: Vec<String> = env::vars()
        .filter_map(|(key, _)| key.strip_prefix("CARGO_FEATURE_").map(str::to_owned))
        .collect();
    features.sort();
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed=DIRECTIVE_INPUT");
    println!("cargo::rustc-check-cfg=cfg(directive_mode)");
    println!("cargo::rustc-check-cfg=cfg(directive_value, values(\"seven\"))");
    println!("cargo::rustc-cfg=directive_mode");
    println!("cargo::rustc-cfg=directive_value=\"seven\"");
    println!("cargo::rustc-env=DIRECTIVE_TAG=tagged");
    println!("cargo::rustc-env=DIRECTIVE_FEATURES={}", features.join(","));
    println!("cargo::rustc-env=DIRECTIVE_TARGET={}", env::var("TARGET").expect("TARGET"));
    println!("cargo::warning=directives ran in {}", env::var("CARGO_PKG_NAME").expect("name"));
}
