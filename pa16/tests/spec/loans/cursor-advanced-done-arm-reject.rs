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

// The result can become the new `buf`, so the receiver's loan lasts as
// long as `buf`, also in the arm that does not overwrite it.
fn skip(mut buf: &mut Buf) -> u8 {
    loop {
        buf = match buf.advance(1) {
            Rest::More(rest) => rest,
            Rest::Done => return buf.data[0],
        };
    }
}

fn main() {
    let mut buf = Buf { data: [0; 4], start: 0 };
    let _ = skip(&mut buf);
}
