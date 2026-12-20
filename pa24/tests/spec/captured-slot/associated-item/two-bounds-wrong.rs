enum Slot<T> {
    Empty,
    Full(T),
}

struct One<T>(T);

trait Supply {
    type Item;
    type Size;
    fn take(self) -> Self::Item;
}

impl<T> Supply for One<T> {
    type Item = T;
    type Size = u32;
    fn take(self) -> T {
        self.0
    }
}

impl<T> Slot<T> {
    fn append<I: Supply<Size = bool, Item = T>>(&mut self, source: I) {
        *self = Slot::Full(source.take());
    }
}

struct Page {
    item: u32,
}

fn walk<'a>(p: &'a Page, visit: &mut impl FnMut(&'a Page)) {
    visit(p);
}

impl Page {
    fn entry(&self) -> Slot<&u32> {
        let mut result = Slot::Empty;
        walk(self, &mut |p| {
            result.append(p.local());
        });
        result
    }

    fn local(&self) -> One<&u32> {
        One(&self.item)
    }
}

fn main() {
    let page = Page { item: 4 };
    let found = match page.entry() {
        Slot::Full(v) => *v,
        Slot::Empty => 0,
    };
    let _ = 1 / ((found == 4) as i32);
}
