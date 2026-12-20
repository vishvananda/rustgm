enum Row<T> {
    Some(T),
    Empty,
}

trait Gather<T> {
    fn gather(x: T) -> Self;
}

impl<T> Gather<T> for Row<T> {
    fn gather(x: T) -> Self {
        Self::Some(x)
    }
}
struct One<T>(T);
impl<T> One<T> {
    fn map<U, F: FnOnce(T) -> U>(self, f: F) -> One<U> {
        One(f(self.0))
    }

    fn collect<U: Gather<T>>(self) -> U {
        U::gather(self.0)
    }
}

struct Seat {
    taken: bool,
    price: u8,
}

fn apply<T, U, F: FnOnce(T) -> U>(value: T, call: F) -> U {
    call(value)
}

fn read(seat: &Seat) -> Row<&u8> {
    let row = apply(seat, |member| {
        if member.taken {
            One(member).map(|x| &x.price).collect()
        } else {
            Row::Empty
        }
    });
    row
}

fn main() {
    let seat = Seat {
        taken: true,
        price: 44,
    };
    let result = match read(&seat) {
        Row::Some(v) => *v,
        Row::Empty => 0,
    };
    let _ = 1 / ((result == 44) as u8);
}
