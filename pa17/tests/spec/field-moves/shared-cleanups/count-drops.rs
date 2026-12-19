struct Guard<'a>(&'a mut u32);

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        *self.0 += 1;
    }
}

struct Row<'a>(Guard<'a>, Guard<'a>, Guard<'a>);

fn take(row: Row<'_>, exit: u32) -> u32 {
    let _first = row.0;
    if exit == 0 {
        return 10;
    }
    if exit == 1 {
        return 11;
    }
    let _second = row.1;
    if exit == 2 {
        return 12;
    }
    13
}

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

fn main() {
    let mut exit = 0;
    while exit < 4 {
        let mut a = 0;
        let mut b = 0;
        let mut c = 0;
        let row = Row(Guard(&mut a), Guard(&mut b), Guard(&mut c));
        check(take(row, exit) == 10 + exit);
        check(a == 1 && b == 1 && c == 1);
        exit += 1;
    }
}
