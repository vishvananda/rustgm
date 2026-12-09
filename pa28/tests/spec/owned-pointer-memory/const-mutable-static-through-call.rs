static mut SOURCE: u32 = 17;

const fn read_source() -> u32 {
    unsafe { core::ptr::read(&raw const SOURCE) }
}

const VALUE: u32 = read_source();

fn main() {
    let _ = VALUE;
}
