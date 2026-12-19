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

// Overwriting `buf` releases loans taken through it, but `rest` still
// borrows `*first`.
fn switch(first: &mut Buf, other: &mut Buf) -> usize {
    let mut buf = &mut *first;
    let rest = match buf.advance(1) {
        Rest::More(rest) => rest,
        Rest::Done => return 0,
    };
    buf = other;
    let start = first.start;
    rest.start = buf.start;
    start
}

fn main() {
    let mut first = Buf { data: [0; 4], start: 0 };
    let mut other = Buf { data: [0; 4], start: 1 };
    let _ = switch(&mut first, &mut other);
}
