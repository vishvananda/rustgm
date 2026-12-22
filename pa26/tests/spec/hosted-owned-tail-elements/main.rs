struct Tail<T: ?Sized> {
    code: u8,
    last: T,
}

fn main() {
    let _bad: Box<Tail<[u16]>> = Box::new(Tail {
        code: 4,
        last: [7u8, 8],
    });
}
