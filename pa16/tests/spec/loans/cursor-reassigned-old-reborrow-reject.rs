struct Buf {
    data: [u8; 4],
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

// The new `buf` is derived from `old`, so `old` cannot be used again
// while `buf` is live.
fn reuse(mut buf: &mut Buf) -> usize {
    let old = &mut *buf;
    buf = match old.advance(1) {
        Rest::More(rest) => rest,
        Rest::Done => return 0,
    };
    buf.start = 1;
    old.start = 2;
    buf.start
}

fn main() {
    let mut buf = Buf { data: [0; 4], start: 0 };
    let _ = reuse(&mut buf);
}
