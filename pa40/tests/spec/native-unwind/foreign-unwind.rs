unsafe extern "C" {
    fn trace(byte: u8);
}
unsafe extern "C-unwind" {
    fn foreign_raise();
    fn foreign_guard(return_normally: bool) -> Guard;
}

#[repr(C)]
struct Guard(u8);
impl Drop for Guard {
    fn drop(&mut self) {
        unsafe { trace(self.0) }
    }
}

struct Bomb;
impl Drop for Bomb {
    fn drop(&mut self) {
        unsafe {
            trace(b'X');
            foreign_raise();
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C-unwind" fn rg_through(callback: extern "C-unwind" fn()) {
    let _outer = Guard(b'A');
    let _inner = Guard(b'B');
    callback();
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_boundary() {
    let _guard = Guard(b'C');
    unsafe { foreign_raise() }
}

#[unsafe(no_mangle)]
pub extern "C-unwind" fn rg_double() {
    let _guard = Guard(b'D');
    let _bomb = Bomb;
    unsafe { foreign_raise() }
}

#[unsafe(no_mangle)]
pub extern "C-unwind" fn rg_result(return_normally: bool) {
    let _before = Guard(b'A');
    let _returned = unsafe { foreign_guard(return_normally) };
}
