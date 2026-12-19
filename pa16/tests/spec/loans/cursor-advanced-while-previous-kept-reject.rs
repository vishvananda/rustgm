struct Buf {
    data: [u8; 4],
    start: usize,
}

enum Rest<'a> {
    More(&'a mut Buf),
    Done,
}

enum Kept<'a> {
    Empty,
    Rest(&'a mut Buf),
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

// The previous visit's `rest` still borrows the buffer that the advance
// reborrows again.
fn advance_kept(mut buf: &mut Buf) -> u8 {
    let mut kept = Kept::Empty;
    loop {
        let rest = match buf.advance(1) {
            Rest::More(rest) => rest,
            Rest::Done => return 0,
        };
        if let Kept::Rest(previous) = kept {
            previous.start = 0;
        }
        kept = Kept::Rest(rest);
        buf = match buf.advance(0) {
            Rest::More(next) => next,
            Rest::Done => return 1,
        };
    }
}

fn main() {
    let mut buf = Buf { data: [0; 4], start: 0 };
    let _ = advance_kept(&mut buf);
}
