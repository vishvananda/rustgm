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
    let input = State::Empty;
    let mut output = State::Empty;
    let mut push = |next: Total| {
        output = match &input {
            State::Empty => State::Ready(next),
            State::Ready(old) => State::Ready(old.add(next)),
        };
    };
    push(Total(3));
}
