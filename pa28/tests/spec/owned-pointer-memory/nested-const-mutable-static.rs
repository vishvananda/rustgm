static mut SOURCE: u32 = 17;

const fn read_source() -> u32 {
    unsafe { core::ptr::read(&raw const SOURCE) }
}

static SNAPSHOT: u32 = {
    const VALUE: u32 = read_source();
    VALUE
};

fn main() {
    let _ = SNAPSHOT;
}
