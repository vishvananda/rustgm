fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}

#[repr(C)]
union Word {
    whole: u32,
    bytes: [u8; 4],
}

fn main() {
    let mut w = Word { whole: 0x0403_0201 };
    unsafe {
        check(w.bytes[0] == 1);
        check(w.bytes[1] == 2);
        check(w.bytes[2] == 3);
        check(w.bytes[3] == 4);
        w.bytes[0] = 9;
        check(w.whole == 0x0403_0209);
    }
    let mut arr = [10u32, 20, 30, 40];
    let raw: *mut [u32] = &raw mut arr;
    unsafe {
        let slice: &mut [u32] = &mut *raw;
        slice[2] = 99;
    }
    check(arr[2] == 99);
    check(arr[0] + arr[1] + arr[2] + arr[3] == 169);
}
