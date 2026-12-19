trait Seed<'de> {
    fn put(&mut self, x: u8);
}
impl<'de> Seed<'de> for u8 {
    fn put(&mut self, x: u8) {
        *self = x;
    }
}

trait Tag<'de> {
    fn value() -> u8;
}
struct Code;
impl<'de> Tag<'de> for Code {
    fn value() -> u8 {
        19
    }
}

struct Variant<'de> {
    visit: fn(&mut dyn Seed<'de>),
}

fn visit<'de, T: Tag<'de>>(seed: &mut dyn Seed<'de>) {
    seed.put(T::value());
}

fn apply<U, F: FnOnce(u8) -> U>(f: F) -> U {
    f(7)
}

fn make<'de, T: Tag<'de>>() -> (u8, Variant<'de>) {
    let result = apply(|n| {
        let variant = Variant { visit: visit::<T> };
        (n, variant)
    });
    result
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
    let (n, v) = make::<Code>();
    let mut slot = 0u8;
    (v.visit)(&mut slot);
    check(n == 7 && slot == 19);
}
