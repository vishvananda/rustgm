static SOURCE: u8 = 42;

fn replace(out: &mut u8, value: &'static u8) {
    *out = *value;
}

fn main() {
    let mut local = 0;
    let held = &local;
    replace(&mut local, &SOURCE);
    if *held != 0 {
        return;
    }
}
