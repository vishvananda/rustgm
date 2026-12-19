static VALUE: u8 = 42;

fn keep(value: &'static u8) -> &'static u8 {
    value
}

fn main() {
    let held = keep(&VALUE);
    let _ = *held;
}
