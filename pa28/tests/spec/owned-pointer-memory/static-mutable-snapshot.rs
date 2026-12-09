static mut SOURCE: u32 = 17;

const fn read_source() -> u32 {
    unsafe { core::ptr::read(&raw const SOURCE) }
}

static SNAPSHOT: u32 = read_source();

fn require(ok: bool) -> u8 {
    1 / ok as u8
}

fn main() {
    unsafe { core::ptr::write(&raw mut SOURCE, 41) };
    let _ = require(SNAPSHOT == 17);
    let _ = require(read_source() == 41);
}
