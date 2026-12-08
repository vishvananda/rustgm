#[repr(align(16))]
struct Empty;

const SHARED: &Empty = unsafe { &*(0x20usize as *const Empty) };
static RECORD: (&Empty, u8) = (SHARED, 41);

const fn mutable_address() -> *mut Empty {
    let address = 0x40usize as *mut Empty;
    let view = unsafe { &mut *address };
    view
}

const WRITABLE_ADDRESS: *mut Empty = mutable_address();

fn main() {
    let first = RECORD.0 as *const Empty as usize;
    let second = WRITABLE_ADDRESS as usize;
    assert_eq!((first, second, RECORD.1), (32, 64, 41));
    println!("{first} {second} {}", RECORD.1);
}
