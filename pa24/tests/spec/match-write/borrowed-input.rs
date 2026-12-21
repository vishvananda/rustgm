enum State<T> {
    Empty,
    Ready(T),
}

fn main() {
    let mut state = State::Empty;
    let mut update = |x: &u8| {
        state = match state {
            State::Empty => State::Ready(x),
            State::Ready(old) => State::Ready(old),
        };
    };
    let value = 9;
    update(&value);
    if let State::Ready(result) = state {
        let _ = *result;
    }
}
