trait Build<T: ?Sized, A, R> {
    fn run(self) -> u8;
}

enum Token<T: ?Sized> {
    Ready,
    Waiting(*const T),
}

fn wrap<T: ?Sized, F: Build<T, A, R>, A, R>(_callback: F) -> Token<T> {
    Token::Ready
}

impl<F: FnOnce() -> R, R: 'static> Build<dyn FnMut() -> R, (), R> for F {
    fn run(self) -> u8 {
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let captured = slot.clone();
        // Selecting wrap fixes the type of both slot and captured.
        let token = wrap(move || {
            drop(captured.take());
            self()
        });
        *slot.borrow_mut() = Some(token);
        1
    }
}

trait Value {}
impl Value for u8 {}

impl<F: FnOnce(A) -> R, A: Value + 'static, R: 'static> Build<dyn FnMut(A) -> R, A, R> for F {
    fn run(self) -> u8 {
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let captured = slot.clone();
        let token = wrap(move |a: A| {
            drop(captured.take());
            self(a)
        });
        *slot.borrow_mut() = Some(token);
        2
    }
}

impl<F: FnOnce(&A) -> R, A: 'static, R: 'static> Build<dyn FnMut(&A) -> R, &A, R> for F {
    fn run(self) -> u8 {
        3
    }
}

fn main() {
    assert_eq!(<_ as Build<dyn FnMut() -> u8, (), u8>>::run(|| 7u8), 1);
    assert_eq!(<_ as Build<dyn FnMut(u8) -> u8, u8, u8>>::run(|v: u8| v), 2);
    assert_eq!(
        <_ as Build<dyn FnMut(&u8) -> u8, &u8, u8>>::run(|v: &u8| *v),
        3
    );
}
