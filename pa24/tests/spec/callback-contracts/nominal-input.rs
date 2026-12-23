trait Valid {}
struct Checked<T: Valid>(T);

fn register<T, F: Fn(Checked<T>)>(f: F) {}

fn main() {}
