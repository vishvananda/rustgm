struct Forever<T: 'static>(T);

fn register<T, F: Fn(&u8) -> Forever<T>>(f: F) {}

fn main() {}
