enum State<T> {
    Empty,
    Ready(T),
}

struct Total(u8);

impl Total {
    fn add(&self, value: Total) -> Total {
        Total(self.0 + value.0)
    }
}

fn main() {
    let mut state = State::Empty;
    let mut push = |next: Total| {
        state = match &state {
            State::Empty => State::Ready(next),
            State::Ready(old) => State::Ready(old.add(next)),
        };
    };

    push(Total(3));
    push(Total(4));
    match state {
        State::Ready(value) => verify(value.0 == 7),
        State::Empty => verify(false),
    }
}

fn verify(ok: bool) {
    let _ = 1 / (ok as u8);
}
