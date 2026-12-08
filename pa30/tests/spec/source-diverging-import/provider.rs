unsafe extern "C" {
    fn leave_process(status: i32) -> !;
}

pub fn direct<T>(exit_now: bool, status: i32) -> i32 {
    if exit_now {
        unsafe { leave_process(status) }
    } else {
        41
    }
}

pub fn indirect<T>(exit_now: bool, status: i32) -> i32 {
    if exit_now {
        let leave: unsafe extern "C" fn(i32) -> ! = leave_process;
        unsafe { leave(status) }
    } else {
        43
    }
}
