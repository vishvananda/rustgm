#[repr(C)]
struct Storage {
    guard: u32,
    value: u32,
}

static mut STORAGE: Storage = Storage {
    guard: 7,
    value: 13,
};

const FROM_ROOT: *mut u32 = unsafe {
    let owner = &mut *(&raw mut STORAGE);
    &raw mut owner.value
};
const FROM_FIELD: *mut u32 = unsafe { (&mut *(&raw mut STORAGE.value)) as *mut u32 };

fn check(ok: bool) -> u32 {
    1 / (ok as u32)
}

fn main() {
    unsafe {
        let storage = &raw mut STORAGE;
        let _ = check(FROM_ROOT as usize == FROM_FIELD as usize);
        let _ = check(FROM_FIELD as usize == storage as usize + 4);
        *FROM_FIELD = 37;
        let _ = check((*storage).value == 37 && (*storage).guard == 7);
    }
}
