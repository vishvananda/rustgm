// Automatic receiver borrows follow the loan rules of explicit ones. Under an
// `FnOnce` bound the closure may return the unique loan it holds, both for
// the referent of a captured reference and for a captured local.
fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}

struct Counter {
    value: u8,
}

impl Counter {
    fn slot(&mut self) -> &mut u8 {
        &mut self.value
    }
}

fn read<'a, F: FnOnce() -> &'a mut u8>(f: F) -> &'a mut u8 {
    f()
}

fn main() {
    let mut counter = Counter { value: 1 };
    let cursor = &mut counter;
    let result = read(|| (*cursor).slot());
    *result += 1;
    cursor.value += 1;
    let total = read(|| counter.slot());
    *total += 1;
    check(counter.value == 4);
}
