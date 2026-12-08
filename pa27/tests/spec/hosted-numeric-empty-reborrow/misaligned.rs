#[repr(align(16))]
struct Empty;

const BAD: &Empty = unsafe { &*(0x21usize as *const Empty) };

fn main() {
    std::hint::black_box(BAD);
}
