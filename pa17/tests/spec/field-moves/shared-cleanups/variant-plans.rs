struct Guard<'a>(&'a mut u32);

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        *self.0 += 1;
    }
}

enum Packet<'a> {
    Empty,
    One(Guard<'a>),
    Pair(Guard<'a>, Guard<'a>),
}

fn receive(first: Packet<'_>, second: Packet<'_>, third: Packet<'_>) {
    if let Packet::Pair(_, tail) = first {
        *tail.0 += 10;
    }
    if let Packet::Pair(_, tail) = second {
        *tail.0 += 20;
    }
    if let Packet::Pair(head, _) = third {
        *head.0 += 30;
    }
}

fn main() {
    let mut a = 0;
    let mut b = 0;
    let mut c = 0;
    let mut d = 0;
    let mut e = 0;
    let mut f = 0;
    receive(
        Packet::Pair(Guard(&mut a), Guard(&mut b)),
        Packet::Pair(Guard(&mut c), Guard(&mut d)),
        Packet::Pair(Guard(&mut e), Guard(&mut f)),
    );
    let _ = 1 / ((a == 1 && b == 11 && c == 1 && d == 21 && e == 31 && f == 1) as u8);
    receive(Packet::Empty, Packet::One(Guard(&mut c)), Packet::Empty);
    let _ = 1 / ((c == 2) as u8);
}
