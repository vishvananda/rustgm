use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let object = out.join("shim.o");
    let compiled = Command::new("cc")
        .args(["-c", "-fPIC", "-ffunction-sections", "shim.c", "-o"])
        .arg(&object)
        .status()
        .unwrap();
    assert!(compiled.success());
    let archived = Command::new("ar").arg("crs").arg(out.join("libshim.a")).arg(&object).status().unwrap();
    assert!(archived.success());
    println!("cargo::rustc-link-search=native={}", out.display());
    println!("cargo::rustc-link-lib=static=shim");
    println!("cargo::rerun-if-changed=shim.c");
}
