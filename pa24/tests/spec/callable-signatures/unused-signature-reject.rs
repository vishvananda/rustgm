struct Callback<F: Fn(u8) -> u8>(F);
fn inspect(_: Callback<fn(u16) -> u8>) {}
fn main() {}
