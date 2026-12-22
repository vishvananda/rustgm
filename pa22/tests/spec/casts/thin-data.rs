#[unsafe(no_mangle)]
#[inline(never)]
pub fn slice_data(p: *const [u16]) -> *const u16 {
    p as *const u16
}

#[unsafe(no_mangle)]
#[inline(never)]
pub fn byte_data(p: *mut [u16]) -> *mut u8 {
    p as *mut [u8] as *mut u8
}

fn check(condition: bool) {
    if !condition {
        let _ = fail(0);
    }
}

fn fail(n: u8) -> u8 {
    1 / n
}

fn main() {
    let mut row = [1u16, 3, 5];
    let start = &row[0] as *const u16;
    let all: *const [u16] = &row;
    let single: *const [u16] = start as *const [u16; 1];
    let end = &row[2] as *const u16;
    let empty: *const [u16] = end as *const [u16; 0];
    check(slice_data(all) == start);
    check(slice_data(single) == start);
    check(slice_data(empty) == end);
    let writable: *mut [u16] = &mut row;
    check(byte_data(writable) as *const u16 == start);
}
