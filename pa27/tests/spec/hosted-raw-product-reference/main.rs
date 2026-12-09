#[repr(C)]
struct Inner<T: ?Sized> {
    mark: u16,
    items: T,
}

#[repr(C)]
struct Outer<T: ?Sized> {
    tag: u8,
    inner: Inner<T>,
}

const fn visit(next: u16) -> u32 {
    let mut owner = Outer {
        tag: 3,
        inner: Inner {
            mark: 19,
            items: [1u16, 4, 7],
        },
    };
    let unsized_view: &mut Outer<[u16]> = &mut owner;
    let raw = unsized_view as *mut Outer<[u16]>;
    let selected = unsafe { &mut *raw };
    selected.inner.items[1] = next;
    let read_back = unsafe { &*(raw as *const Outer<[u16]>) };
    read_back.tag as u32 * 10_000
        + read_back.inner.mark as u32 * 1_000
        + read_back.inner.items[0] as u32 * 100
        + read_back.inner.items[1] as u32 * 10
        + read_back.inner.items[2] as u32
}

const fn empty() -> u32 {
    let mut owner = Outer {
        tag: 2,
        inner: Inner {
            mark: 7,
            items: [0u16; 0],
        },
    };
    let view: &mut Outer<[u16]> = &mut owner;
    let selected = unsafe { &mut *(view as *mut Outer<[u16]>) };
    selected.inner.mark += 1;
    selected.tag as u32 * 100 + selected.inner.mark as u32 * 10 + selected.inner.items.len() as u32
}

const VISITED: u32 = visit(5);
const EMPTY: u32 = empty();

fn main() {
    println!(
        "{VISITED} {} {EMPTY} {}",
        visit(std::hint::black_box(8)),
        empty()
    );
}
