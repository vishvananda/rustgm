struct Envelope<T>(u8, T, (), u32);

enum Mail<T> {
    Empty,
    Full(Envelope<T>),
}

struct Ticket<'a>(&'a mut u32);

impl<'a> Drop for Ticket<'a> {
    fn drop(&mut self) {
        *self.0 += 1;
    }
}

fn send<T>(payload: T, by_address: bool) -> Mail<T> {
    if by_address {
        let wrap: fn(u8, T, (), u32) -> Envelope<T> = Envelope;
        let put: fn(Envelope<T>) -> Mail<T> = Mail::Full;
        put(wrap(3, payload, (), 70000))
    } else {
        Mail::Full(Envelope(3, payload, (), 70000))
    }
}

fn score<T>(mail: Mail<T>) -> u32 {
    match mail {
        Mail::Empty => 0,
        Mail::Full(Envelope(tag, _payload, (), code)) => (tag as u32) + code,
    }
}

fn main() {
    let mut drops = 0;
    let first = score(send(Ticket(&mut drops), false));
    let second = score(send(Ticket(&mut drops), true));
    let unit = score(send((), false));
    let empty = score(Mail::<()>::Empty);
    let valid = first == 70003 && second == 70003 && unit == 70003 && empty == 0 && drops == 2;
    let _ = 1 / (valid as i32);
}
