struct State(u8);

impl State {
    fn read(&mut self) -> u8 {
        self.0
    }
}

fn apply<T>(callback: impl Fn(&mut T) -> u8, state: &mut T) -> u8 {
    callback(state)
}

pub fn run() -> u8 {
    let mut state = State(9);
    #[cfg(mismatch)]
    let mut state = 9u8;
    apply(|s: &mut State| s.read(), &mut state)
}

fn main() { let _ = run(); }
