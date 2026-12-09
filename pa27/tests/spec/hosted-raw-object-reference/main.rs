#[repr(C)]
struct Payload {
    head: u64,
    number: u32,
}

trait Inspect {
    fn number(&self) -> u32;
}

impl Inspect for Payload {
    fn number(&self) -> u32 {
        self.number
    }
}

const fn reference(data: &Payload) -> &dyn Inspect {
    let object: &dyn Inspect = data;
    let raw = object as *const dyn Inspect;
    unsafe { &*raw }
}

static VALUE: Payload = Payload {
    head: 0x12,
    number: 31,
};
const VIEW: &dyn Inspect = reference(&VALUE);
const LAYOUT: (usize, usize) = (std::mem::size_of_val(VIEW), std::mem::align_of_val(VIEW));

fn main() {
    let local = Payload {
        head: 0x34,
        number: std::hint::black_box(47),
    };
    let view = reference(&local);
    println!(
        "{} {} {} {} {} {}",
        LAYOUT.0,
        LAYOUT.1,
        VIEW.number(),
        std::mem::size_of_val(view),
        std::mem::align_of_val(view),
        view.number()
    );
}
