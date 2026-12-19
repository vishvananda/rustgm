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

// A shared reborrow of `*buf` taken before the advance is still used.
fn advance_seen(mut buf: &mut Buf) -> usize {
    loop {
        let seen = &*buf;
        buf = match buf.advance(1) {
            Rest::More(rest) => rest,
            Rest::Done => return 0,
        };
        let _ = seen.start;
    }
}

fn main() {
    let mut buf = Buf { data: [0; 4], start: 0 };
    let _ = advance_seen(&mut buf);
}
