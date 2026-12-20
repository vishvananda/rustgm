// Moving both middle fields leaves two nonzero offsets without cleanup.
// Each exit still drops the end fields once.
struct Guard<'a>(&'a mut u32);

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        *self.0 += 1;
    }
}

struct Row<'a>(Guard<'a>, Guard<'a>, Guard<'a>, Guard<'a>);

fn peel(row: Row<'_>, early: bool) {
    {
        let pair = (row.2, row.1);
        *pair.0.0 += 20;
        *pair.1.0 += 10;
    }
    if early {
        return;
    }
    *row.3.0 += 30;
}

fn check(early: bool) {
    let mut a = 0;
    let mut b = 0;
    let mut c = 0;
    let mut d = 0;
    let row = Row(Guard(&mut a), Guard(&mut b), Guard(&mut c), Guard(&mut d));
    peel(row, early);
    let last = if early { 1 } else { 31 };
    let _ = 1 / ((a == 1 && b == 11 && c == 21 && d == last) as u8);
}

fn main() {
    check(true);
    check(false);
}
