enum Void {}
fn consume<T>(_: T) {}
fn check(v: Void) {
    consume(match v {});
}
fn main() {
    let _ = check;
}
