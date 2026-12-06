#[repr(align(64))]
struct Token;

const READ: unsafe fn(*const Token) -> Token = core::ptr::read_volatile;
const WRITE: unsafe fn(*mut Token, Token) = core::ptr::write_volatile;

unsafe extern "C" {
    safe fn report_volatile_events(events: u32);
}

fn pointer(events: &mut u32, slot: *mut Token, digit: u32) -> *mut Token {
    *events = *events * 10 + digit;
    slot
}

fn value(events: &mut u32, digit: u32) -> Token {
    *events = *events * 10 + digit;
    Token
}

fn main() {
    let mut slot = Token;
    let raw = &raw mut slot;
    let mut events = 0;
    unsafe {
        let _ = core::ptr::read_volatile(pointer(&mut events, raw, 1));
        core::ptr::write_volatile(pointer(&mut events, raw, 2), value(&mut events, 3));
        let _ = READ(pointer(&mut events, raw, 4));
        WRITE(pointer(&mut events, raw, 5), value(&mut events, 6));
    }
    report_volatile_events(events);
}
