#![feature(linkage)]

type Callback = unsafe extern "C" fn(i32) -> i32;

unsafe extern "C" {
    #[linkage = "extern_weak"]
    #[link_name = "abs"]
    static PRESENT: Option<Callback>;
    #[linkage = "extern_weak"]
    #[link_name = "rustgm_absent_unary_callback"]
    static ABSENT: Option<Callback>;
}

fn main() {
    let value = match unsafe { PRESENT } {
        Some(f) => unsafe { f(-42) },
        None => 0,
    };
    assert_eq!(value, 42);
    assert!(unsafe { ABSENT }.is_none());
    println!("{value}");
}
