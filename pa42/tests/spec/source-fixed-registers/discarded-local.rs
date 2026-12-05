#[unsafe(no_mangle)]
pub extern "C" fn rg_discarded_fixed(value: u32) -> u32 {
    discarded_fixed::<u8>(value)
}

#[unsafe(no_mangle)]
pub extern "C" fn rg_discarded_pointer(value: *mut u8) -> *mut u8 {
    discarded_pointer::<u8>(value)
}

unsafe extern "C" {
    fn rg_discarded_observe();
}

fn main() {
    unsafe { rg_discarded_observe() }
}
