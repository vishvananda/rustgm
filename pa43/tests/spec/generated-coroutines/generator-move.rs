#![feature(gen_blocks)]
fn main() {
    let value = 11u8;
    let mut values = gen move {
        yield value;
        yield 42;
    };
    assert_eq!(values.next(), Some(11));
    assert_eq!(values.next(), Some(42));
    assert_eq!(values.next(), None);
}
