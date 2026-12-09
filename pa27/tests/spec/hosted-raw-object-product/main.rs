#[repr(C)]
struct Inner<T: ?Sized> {
    marker: u16,
    tail: T,
}

#[repr(C)]
struct Outer<T: ?Sized> {
    header: u32,
    inner: Inner<T>,
}

#[repr(C, align(16))]
struct Payload(u64);

trait Inspect {
    fn observe(&self) -> u64;
}

impl Inspect for Payload {
    fn observe(&self) -> u64 {
        self.0
    }
}

const fn through_raw(value: &Outer<Payload>) -> &Outer<dyn Inspect> {
    let wide: &Outer<dyn Inspect> = value;
    let raw = wide as *const Outer<dyn Inspect>;
    unsafe { &*raw }
}

static INITIAL: Outer<Payload> = Outer {
    header: 19,
    inner: Inner {
        marker: 23,
        tail: Payload(31),
    },
};
const VIEW: &Outer<dyn Inspect> = through_raw(&INITIAL);
const PREFIX: (u32, u16) = (VIEW.header, VIEW.inner.marker);
const LAYOUT: (usize, usize) = (std::mem::size_of_val(VIEW), std::mem::align_of_val(VIEW));

fn main() {
    let runtime = Outer {
        header: 29,
        inner: Inner {
            marker: 37,
            tail: Payload(std::hint::black_box(47)),
        },
    };
    let view = through_raw(&runtime);
    println!(
        "{} {} {} {} {} {} {} {}",
        PREFIX.0,
        PREFIX.1,
        VIEW.inner.tail.observe(),
        LAYOUT.0,
        LAYOUT.1,
        view.header,
        view.inner.marker,
        view.inner.tail.observe()
    );
}
