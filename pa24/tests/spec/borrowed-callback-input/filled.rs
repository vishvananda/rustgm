enum Opt<T> {
    Missing,
    Has(T),
}

struct Slot<T>(Opt<T>);

impl<T> Slot<T> {
    fn edit<F: FnOnce(&mut T)>(&mut self, f: F) -> &mut Self {
        if let Opt::Has(ref mut old) = self.0 {
            f(old);
        }
        self
    }
    fn add(&mut self, x: T) {
        if let Opt::Missing = self.0 {
            self.0 = Opt::Has(x)
        }
    }
}

fn collect(item: &u32) -> Slot<Opt<&u32>> {
    let mut slot = Slot(Opt::Missing);
    slot.add(Opt::Has(item));
    slot.edit(|old| *old = Opt::Missing).add(Opt::Has(item));
    slot
}

fn main() {
    let entry = 5;
    let found = match collect(&entry).0 {
        Opt::Has(Opt::Has(x)) => *x,
        _ => 0,
    };
    let _ = 1 / ((found == 0) as i32);
}
