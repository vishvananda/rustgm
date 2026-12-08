static mut STORAGE: u32 = 13;

const READ: u32 = unsafe {
    let reference = &mut *(&raw mut STORAGE);
    *reference
};

fn main() {
    let _ = READ;
}
