static mut STORAGE: u32 = 13;

const WRITE: () = unsafe {
    let reference = &mut *(&raw mut STORAGE);
    *reference = 37;
};

fn main() {
    let _ = WRITE;
}
