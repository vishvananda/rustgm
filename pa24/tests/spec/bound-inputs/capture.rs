trait Apply<T> {
    fn apply(&self, action: T) -> u8;
}
struct Run;
impl Apply<fn(u8) -> u8> for Run {
    fn apply(&self, action: fn(u8) -> u8) -> u8 {
        action(3)
    }
}

fn check<A: Apply<fn(u8) -> u8>>(runner: A) -> u8 {
    let offset = 6;
    runner.apply(|x| x + offset)
}

fn main() {
    let _ = 1 / ((check(Run) == 9) as u8);
}
