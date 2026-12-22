use std::rc::Rc;

struct Tail<T: ?Sized> {
    first: u8,
    word: u32,
    next: u8,
    last: T,
}

trait Value {
    fn value(&self) -> u16;
}
impl Value for u16 {
    fn value(&self) -> u16 {
        *self
    }
}

fn main() {
    let nested: Box<Tail<Tail<[u16]>>> = Box::new(Tail {
        first: 1,
        word: 2,
        next: 3,
        last: Tail {
            first: 4,
            word: 5,
            next: 6,
            last: [700, 800],
        },
    });
    assert_eq!((nested.first, nested.word, nested.next), (1, 2, 3));
    assert_eq!((nested.last.first, nested.last.word, nested.last.next), (4, 5, 6));
    assert_eq!(&nested.last.last, &[700, 800]);
    let shared: Rc<Tail<dyn Value>> = Rc::new(Tail {
        first: 11,
        word: 12,
        next: 13,
        last: 14u16,
    });
    let other = Rc::clone(&shared);
    assert_eq!(other.last.value(), 14);
    assert_eq!(other.word, 12);
    assert_eq!(Rc::strong_count(&shared), 2);
}
