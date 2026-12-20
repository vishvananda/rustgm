trait Supply {
    type Value;
    fn value(self) -> Self::Value;
}

struct Copier<'a>(&'a u32);

impl<'a> Supply for Copier<'a> {
    type Value = &'a u32;
    fn value(self) -> &'a u32 {
        self.0
    }
}

enum Slot<T> {
    Empty,
    Full(T),
}

impl<T> Slot<T> {
    fn add<I: Supply<Value = T>>(&mut self, from: I) {
        *self = Slot::Full(from.value());
    }
}

fn invoke(f: impl FnOnce()) {
    f()
}

fn main() {
    let mut slot = Slot::Empty;
    invoke(|| {
        let n = 42u32;
        slot.add(Copier(&n));
    });
    let value = match slot {
        Slot::Full(x) => *x,
        Slot::Empty => 0,
    };
    let _ = 1 / ((value == 42) as u32);
}
