struct Buf {
    data: [u8; 4],
    start: usize,
}

enum Rest<'a> {
    More(&'a mut Buf),
    Done,
}

enum Outcome<'a> {
    Ready(&'a mut Buf),
    Failed(u8),
}

impl Buf {
    fn advance(&mut self, count: usize) -> Rest<'_> {
        if self.start + count < 4 {
            self.start += count;
            Rest::More(self)
        } else {
            Rest::Done
        }
    }

    fn filled(&self) -> bool {
        self.start == 4
    }
}

fn ready_or(rest: Rest<'_>, error: u8) -> Outcome<'_> {
    match rest {
        Rest::More(buf) => Outcome::Ready(buf),
        Rest::Done => Outcome::Failed(error),
    }
}

// The reborrow of `*buf` moves through a conversion that takes the variant
// by value before the new pointer overwrites `buf`.
fn fill_exact(mut buf: &mut Buf) -> u8 {
    while !buf.filled() {
        buf.data[buf.start] = 1;
        buf = match ready_or(buf.advance(1), 7) {
            Outcome::Ready(rest) => rest,
            Outcome::Failed(error) => return error,
        };
    }
    0
}

fn main() {
    let mut buf = Buf { data: [0; 4], start: 0 };
    let _ = fill_exact(&mut buf);
}
