fn selected(value: u8) -> bool {
    match value {
        1...3 => true,
        _ => false,
    }
}

unsafe extern "C" {
    fn abort() -> !;
}

fn main() {
    if !selected(1) || !selected(3) || selected(4) {
        unsafe { abort() }
    }
}
