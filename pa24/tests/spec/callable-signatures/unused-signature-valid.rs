struct Callback<F: Fn(u8) -> u8>(F);
fn inspect(_: Callback<fn(u8) -> u8>) {}
fn main() {}
