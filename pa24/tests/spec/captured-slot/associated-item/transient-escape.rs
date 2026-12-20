trait Supply {
    type Value;
    type Other;
    fn value(self) -> Self::Value;
}

struct Pair<'a, 'b>(&'a u32, &'b u32);

impl<'a, 'b> Supply for Pair<'a, 'b> {
    type Value = &'a u32;
    type Other = &'b u32;
    fn value(self) -> &'a u32 {
        self.0
    }
}

enum Slot<T> {
    Empty,
    Full(T),
}

impl<T> Slot<T> {
    fn add<U, I: Supply<Other = U, Value = T>>(&mut self, from: I) {
        *self = Slot::Full(from.value());
    }
}

fn invoke(f: impl FnOnce()) {
    f()
}

fn main() {
    let outer = 42u32;
    let mut slot = Slot::Empty;
    invoke(|| {
        let n = 1u32;
        slot.add(Pair(&n, &outer));
    });
    let value = match slot {
        Slot::Full(x) => *x,
        Slot::Empty => 0,
    };
    let _ = 1 / ((value == 42) as u32);
}
