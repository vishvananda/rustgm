enum Choice {
    Present,
}
fn consume<T>(_: T) {}
fn check(v: Choice) {
    consume(match v {});
}
fn main() {
    check(Choice::Present);
}
