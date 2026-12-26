#![cfg_attr(deny_semi, deny(semicolon_in_expressions_from_macros))]
#![cfg_attr(not(deny_semi), allow(semicolon_in_expressions_from_macros))]

// 1. Expression-position macro trailing semicolon lint (bytecheck)
macro_rules! expr_with_semi {
    () => {
        41 + 1;
    };
}

// 2. Opaque :ty forwarded to :path macro matcher (icu_normalizer)
macro_rules! make_from_path {
    ($p:path) => {
        <$p as Default>::default()
    };
}

macro_rules! forward_ty_to_path {
    ($t:ty) => {
        make_from_path!($t)
    };
}

#[derive(Default)]
struct Built {
    v: u32,
}

// 3. Edition-aware raw identifiers in module_path! (zerocopy)
mod r#ref {
    pub fn path_here() -> &'static str {
        module_path!()
    }
}

fn main() {
    let val: i32 = expr_with_semi!();
    let built: Built = forward_ty_to_path!(Built);
    let path = r#ref::path_here();
    assert!(path.ends_with("::ref") || path.ends_with("::r#ref"));
    println!("{} {} {}", val, built.v, path);
}
