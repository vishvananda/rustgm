enum State<T> {
    Empty,
    Ready(T),
}

struct Total(u8);

impl Total {
    fn amount(&self) -> u8 {
        self.0
    }
}

fn main() {
    let value = Total(9);
    let mut state = State::Empty;
    let mut update = || {
        state = match state {
            State::Empty => State::Ready(&value),
            State::Ready(old) => {
                verify(old.amount() == 9);
                State::Ready(old)
            }
        };
    };
    update();
    update();
    match state {
        State::Ready(total) => verify(total.amount() == 9),
        State::Empty => verify(false),
    }
}

fn verify(ok: bool) {
    let _ = 1 / (ok as u8);
}
