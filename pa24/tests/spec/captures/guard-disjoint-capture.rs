struct Counter(u32);
impl Counter {
    fn get(&self) -> u32 {
        self.0
    }
    fn bump(&mut self) -> bool {
        self.0 += 1;
        true
    }
}
fn disjoint(mut pair: (u32, Counter)) -> u32 {
    match pair.0 {
        1 if (|| pair.1.bump())() => pair.1.0,
        _ => 0,
    }
}
fn shared(pair: (u32, Counter)) -> u32 {
    match pair.0 {
        1 if (|| pair.1.get() > pair.0)() => pair.1.0,
        _ => 0,
    }
}
fn check(v: bool) {
    if !v {
        let _ = fail(0);
    }
}
fn fail(x: u32) -> u32 {
    1 / x
}
fn main() {
    check(disjoint((1, Counter(7))) == 8);
    check(disjoint((2, Counter(7))) == 0);
    check(shared((1, Counter(3))) == 3);
    check(shared((1, Counter(1))) == 0);
}
