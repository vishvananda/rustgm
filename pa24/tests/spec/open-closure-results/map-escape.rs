trait Tag {
    type Key;
}
struct Empty;
impl Tag for Empty {
    type Key = u8;
}

struct Data<'a>(&'a u8);
struct Read<'a>(Data<'a>);
enum Extra<T> {
    Some(T),
    None,
}
struct Pair<T, U>(T, U);
impl<T, U> Pair<T, U> {
    fn map<R, F: FnOnce(T) -> R>(self, f: F) -> Pair<R, U> {
        Pair(f(self.0), self.1)
    }
}

struct Value<T>(T);
impl<T> Value<T> {
    fn apply<R, F: FnOnce(T) -> R>(self, f: F) -> R {
        f(self.0)
    }
}
fn make<'a, U: Tag>(n: &'a u8, _k: U::Key) -> Value<Pair<Data<'a>, Extra<U>>> {
    Value(Pair(Data(n), Extra::None))
}
fn convert<'a, 'b, U: Tag>(n: &'a u8, k: U::Key) -> Pair<Read<'b>, Extra<U>> {
    let mapped = make(n, k).apply(|pair| pair.map(|data| Read(data)));
    mapped
}
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}

fn main() {
    let n = 27u8;
    let mapped = convert::<Empty>(&n, 2);
    check(*mapped.0.0.0 == 27);
}
