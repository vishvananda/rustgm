unsafe extern "C" {
    fn leave_process(status: i32) -> !;
}

pub fn direct<T>(status: i32) -> i32 {
    match status {
        0 => 41,
        _ => unsafe { leave_process(status) },
    }
}

pub fn indirect<T>(status: i32) -> i32 {
    match status {
        0 => 43,
        _ => {
            let leave: unsafe extern "C" fn(i32) -> ! = leave_process;
            unsafe { leave(status) }
        }
    }
}
