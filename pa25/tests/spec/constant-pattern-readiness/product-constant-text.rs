#[derive(PartialEq, Eq)]
struct Named(u8, &'static str);

const FIRST: Named = Named(1, "first");

// Testing the constant compares a `str` field, which needs `PartialEq`.
const fn first(named: Named) -> u8 {
    match named {
        FIRST => 1,
        _ => 2,
    }
}

fn main() {
    let _ = first(Named(1, "first"));
}
