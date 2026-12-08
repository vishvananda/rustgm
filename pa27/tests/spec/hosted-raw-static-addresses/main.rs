static mut MUTABLE: (u8, [u32; 2]) = (31, [37, 41]);
const MUTABLE_FIELD: &u32 = unsafe { &*(&raw const MUTABLE.1[1]) };

#[unsafe(export_name = "pa27_raw_static_address_provider")]
static EXTERNAL_PROVIDER: u32 = 53;

unsafe extern "C" {
    #[link_name = "pa27_raw_static_address_provider"]
    static EXTERNAL: u32;
}
const EXTERNAL_REF: &u32 = unsafe { &*(&raw const EXTERNAL) };

fn main() {
    // Never write to the mutable storage while a shared reference can alias it.
    assert!(std::ptr::eq(MUTABLE_FIELD, unsafe {
        &*(&raw const MUTABLE.1[1])
    }));
    assert!(std::ptr::eq(EXTERNAL_REF, &EXTERNAL_PROVIDER));
    println!("{} {}", *MUTABLE_FIELD, *EXTERNAL_REF);
}
