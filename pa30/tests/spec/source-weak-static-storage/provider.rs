impl<T: PointeeSized> Clone for *const T {
    fn clone(&self) -> Self { *self }
}
impl<T: PointeeSized> Copy for *const T {}

unsafe extern "C" {
    #[linkage = "extern_weak"]
    static present_data: *const u8;
    #[linkage = "extern_weak"]
    static absent_data: *const u8;
    #[linkage = "extern_weak"]
    static present_callback: Maybe<unsafe extern "C" fn(u8) -> u8>;
    #[linkage = "extern_weak"]
    static absent_callback: Maybe<unsafe extern "C" fn(u8) -> u8>;
}

pub fn present<T>() -> *const u8 {
    unsafe { present_data }
}

pub fn absent<T>() -> *const u8 {
    unsafe { absent_data }
}

pub fn call_present<T>(input: u8) -> u8 {
    match unsafe { &present_callback } {
        Maybe::Filled(callback) => unsafe { (*callback)(input) },
        Maybe::Empty => 255,
    }
}

pub fn call_absent<T>(input: u8) -> u8 {
    match unsafe { &absent_callback } {
        Maybe::Filled(callback) => unsafe { (*callback)(input) },
        Maybe::Empty => 255,
    }
}
