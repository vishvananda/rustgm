enum Choice<T> {
    Got(T),
    Empty,
}

impl<T> Choice<T> {
    fn map_or<B, F: FnOnce(T) -> B>(self, default: B, f: F) -> B {
        match self {
            Choice::Got(v) => f(v),
            Choice::Empty => default,
        }
    }
    fn and_then<B, F: FnOnce(T) -> Choice<B>>(self, f: F) -> Choice<B> {
        match self {
            Choice::Got(v) => f(v),
            Choice::Empty => Choice::Empty,
        }
    }
}

struct Group {
    targets: [u8; 2],
}

impl Group {
    fn values(&self) -> &[u8] {
        &self.targets
    }
}

fn run<'a>(input: Choice<&'a Group>) -> &'a [u8] {
    input
        .and_then(|x| Choice::Got(x))
        .map_or::<&[u8], _>(&[], |g| g.values())
}

fn main() {
    let g = Group { targets: [3, 4] };
    let _ = 1 / ((run(Choice::Got(&g))[1] == 4) as i32);
    let _ = 1 / ((run(Choice::Empty).len() == 0) as i32);
}
