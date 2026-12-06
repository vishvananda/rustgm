#![feature(gen_blocks)]

fn needs_fused(_: &impl std::iter::FusedIterator) {}

fn main() {
    let mut values = gen {
        yield 11u8;
        yield 42u8;
    };
    needs_fused(&values);
    assert_eq!(values.next(), Some(11));
    assert_eq!(values.next(), Some(42));
    assert_eq!(values.next(), None);
    assert_eq!(values.next(), None);
}
