trait Apply<T> {
    fn apply(&self, arg: T) -> u8;
}

fn run<X: Apply<(fn(u8) -> u8, u8)>>(x: X) -> u8 {
    x.apply((|v| v + 1, 41))
}

struct Runner;
impl Apply<(fn(u8) -> u8, u8)> for Runner {
    fn apply(&self, arg: (fn(u8) -> u8, u8)) -> u8 {
        (arg.0)(arg.1)
    }
}

fn main() {
    let _ = 1 / (run(Runner) == 42) as u8;
}
