trait Apply<T> {
    fn apply(&self, arg: T) -> u8;
}

fn run<X: Apply<Option<fn(u8) -> u8>>>(x: X) -> u8 {
    x.apply(Some(|v| v + 1))
}

struct Runner;
impl Apply<Option<fn(u8) -> u8>> for Runner {
    fn apply(&self, arg: Option<fn(u8) -> u8>) -> u8 {
        match arg {
            Some(f) => f(41),
            None => 0,
        }
    }
}

fn main() {
    let _ = 1 / (run(Runner) == 42) as u8;
}
