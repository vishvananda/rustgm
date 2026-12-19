struct Counter(u32);
impl Counter {
    fn bump(&mut self) -> bool {
        self.0 += 1;
        true
    }
}
fn touch(mut counter: Counter) -> u32 {
    match counter {
        Counter(1) if counter.bump() => 1,
        Counter(_) => 0,
    }
}
fn main() {
    let _ = touch(Counter(1));
}
