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

    fn filled(&self) -> bool {
        self.start == 4
    }
}

fn fill(buf: &mut Buf) -> usize {
    buf.data[buf.start] = 1;
    1
}

// The variant returned for the receiver reborrows `*buf`. Overwriting
// `buf` with it releases the loans taken through the old pointer.
fn fill_exact(mut buf: &mut Buf) -> u8 {
    while !buf.filled() {
        let count = fill(buf);
        buf = match buf.advance(count) {
            Rest::More(rest) => rest,
            Rest::Done => return 0,
        };
    }
    1
}

// After the overwrite, `buf` reaches the other buffer, while `rest` still
// borrows the first one.
fn switch(first: &mut Buf, other: &mut Buf) -> usize {
    let mut buf = &mut *first;
    let rest = match buf.advance(1) {
        Rest::More(rest) => rest,
        Rest::Done => return 0,
    };
    buf = other;
    let start = buf.start;
    rest.start = start;
    first.start
}

fn main() {
    let mut buf = Buf { data: [0; 4], start: 0 };
    let _ = fill_exact(&mut buf);
    let mut first = Buf { data: [0; 4], start: 0 };
    let mut other = Buf { data: [0; 4], start: 2 };
    let _ = switch(&mut first, &mut other);
}
