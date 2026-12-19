const FIRST: &str = "first";

// Testing a `str` constant compares text, which needs `PartialEq`.
const fn first(name: &str) -> u8 {
    match name {
        FIRST => 1,
        _ => 2,
    }
}

fn main() {
    let _ = first("first");
}
