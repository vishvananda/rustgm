struct Counter(u32);
impl Counter {
    fn get(&self) -> u32 {
        self.0
    }
    fn add(&mut self, n: u32) -> bool {
        self.0 += n;
        true
    }
}
fn touch(mut counter: Counter) -> u32 {
    match counter.0 {
        1 if counter.add(counter.get()) => 1,
        _ => 0,
    }
}
fn main() {
    let _ = touch(Counter(1));
}
