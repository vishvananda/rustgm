struct Buf {
    start: usize,
}

enum Rest<'a> {
    More(&'a mut Buf),
    Done,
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
}

// The receiver's two-phase reservation permits reading `buf.start` while
// the arguments are evaluated.
fn skip(mut buf: &mut Buf) -> u8 {
    loop {
        buf = match buf.advance(buf.start + 1) {
            Rest::More(rest) => rest,
            Rest::Done => return 0,
        };
    }
}

fn main() {
    let mut buf = Buf { start: 0 };
    let _ = skip(&mut buf);
}
