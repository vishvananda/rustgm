#![deny(dead_code)]

const LIMIT: u32 = 7;
static COUNT: u32 = LIMIT;

fn main() {
    #[cfg(reachable)]
    assert_eq!(COUNT, 7);
}
