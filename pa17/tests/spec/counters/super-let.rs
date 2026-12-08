#![feature(super_let)]

struct Guard<'a>(&'a mut u8, u8);

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        *self.0 = self.1;
    }
}

fn check(condition: bool) {
    if !condition {
        let _ = fail(0);
    }
}

fn fail(divisor: u8) -> u8 {
    1 / divisor
}

fn read(guard: &Guard<'_>) -> u8 {
    guard.1
}

fn main() {
    let mut first = 0;
    let mut second = 0;
    let mut last = 0;
    {
        let selected = 'result: {
            let _inner = Guard(&mut first, 11);
            super let mut survivor = Guard(&mut second, 17);
            break 'result &mut survivor;
        };
        check(first == 11);
        check(read(selected) == 17);
        selected.1 = 29;
    }
    check(second == 29);
    let read_back = read({
        super let statement = Guard(&mut last, 37);
        &statement
    });
    check(read_back == 37 && last == 37);
}
