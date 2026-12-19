struct Counter(u32);
fn touch(mut counter: Counter) -> u32 {
    match counter.0 {
        1 if {
            let pointer = &raw mut counter;
            let _ = pointer;
            true
        } =>
        {
            1
        }
        _ => 0,
    }
}
fn main() {
    let _ = touch(Counter(1));
}
