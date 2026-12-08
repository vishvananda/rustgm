#![feature(gen_blocks)]

type Wide = u64;

fn unsigned() -> impl Iterator<Item = Wide> {
    gen {
        yield 4_294_967_321;
        yield 19;
    }
}

fn narrow() -> impl Iterator<Item = u16> {
    gen {
        if std::hint::black_box(false) {
            yield 23;
        }
        yield 43_000;
    }
}

fn main() {
    let mut wide = unsigned();
    assert_eq!(wide.next(), Some(4_294_967_321u64));
    assert_eq!(wide.next(), Some(19));
    assert_eq!(wide.next(), None);
    let mut short = narrow();
    assert_eq!(short.next(), Some(43_000u16));
    assert_eq!(short.next(), None);
    println!("authored generator items follow their declared iterator bounds");
}
