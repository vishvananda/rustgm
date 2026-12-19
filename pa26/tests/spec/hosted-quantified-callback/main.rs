trait Input {}
trait Reference {}
impl Reference for u8 {}
trait Build<T: ?Sized, A, R> {
    fn tag(self) -> u8;
}
impl<F, A, R> Build<dyn FnMut(A) -> R, A, R> for F
where
    F: FnOnce(A) -> R,
    A: Input,
{
    fn tag(self) -> u8 {
        19
    }
}
impl<F, A, R> Build<dyn FnMut(&A) -> R, &A, R> for F
where
    F: FnOnce(&A) -> R,
    A: Reference,
{
    fn tag(self) -> u8 {
        42
    }
}
enum Token<T: ?Sized> {
    Value(u8),
    Other(*const T),
}
impl<T: ?Sized> Token<T> {
    fn new<F, A, R>(f: F) -> Self
    where
        F: Build<T, A, R>,
    {
        Token::Value(f.tag())
    }
}
fn number<T: ?Sized>(token: Token<T>) -> u8 {
    match token {
        Token::Value(x) => x,
        Token::Other(_) => 0,
    }
}
struct Pair<T>(Option<T>, Option<T>);

fn register<A: Reference, F: FnOnce(&A) -> R, R>(f: F) -> u8 {
    let mut slots = Pair(None, None);
    // The first slot moves into the closure before the second slot
    // determines their common type. The closure's input is already known.
    let first = slots.0;
    let token = Token::new(move |x: &A| {
        let _hold = first;
        f(x)
    });
    slots.1 = Some(token);
    match slots.1 {
        Some(member) => number(member),
        None => 0,
    }
}

fn main() {
    let id = register(|v: &u8| *v);
    assert_eq!(id, 42);
}
