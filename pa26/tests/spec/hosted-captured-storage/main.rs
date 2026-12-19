trait Input {}
trait Reference {}
impl Reference for u8 {}
trait Build<T: ?Sized, A, R>: 'static {
    fn run(self) -> u8;
}
impl<F, A, R> Build<dyn FnMut(A) -> R, A, R> for F
where
    F: FnOnce(A) -> R + 'static,
    A: Input + 'static,
    R: 'static,
{
    fn run(self) -> u8 {
        19
    }
}
impl<F, A, R> Build<dyn FnMut(&A) -> R, &A, R> for F
where
    F: FnOnce(&A) -> R + 'static,
    A: Reference + 'static,
    R: 'static,
{
    fn run(self) -> u8 {
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let handle = slot.clone();
        // The slot starts empty, but the closure already captures it.
        let token = Token::new(move |x: &A| {
            let answer = self(x);
            drop(handle.borrow_mut().take());
            answer
        });
        let value = *token.as_ref();
        *slot.borrow_mut() = Some(token);
        drop(slot);
        value
    }
}
trait Kind {}
impl<'a, A: Reference, R> Kind for dyn FnMut(&A) -> R + 'a {}
impl<'a, A: Input, R> Kind for dyn FnMut(A) -> R + 'a {}
trait Safe {}
impl<T: ?Sized> Safe for T {}
type Token<T> = Scoped<'static, T>;
enum Scoped<'a, T: ?Sized> {
    Value(u8),
    Other(*const T, &'a ()),
}
impl<T: ?Sized + Kind> Scoped<'static, T> {
    fn new<F, A, R>(_f: F) -> Self
    where
        F: Build<T, A, R> + Safe,
    {
        Scoped::Value(42)
    }
}
impl<T: ?Sized> AsRef<u8> for Scoped<'_, T> {
    fn as_ref(&self) -> &u8 {
        match self {
            Scoped::Value(v) => v,
            Scoped::Other(..) => panic!(),
        }
    }
}
fn register<A: Reference + 'static, F: FnOnce(&A) -> R + 'static, R: 'static>(f: F) -> u8 {
    <F as Build<dyn FnMut(&A) -> R, &A, R>>::run(f)
}

fn main() {
    let id = register(|v: &u8| *v);
    assert_eq!(id, 42);
}
