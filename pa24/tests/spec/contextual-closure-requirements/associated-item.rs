// The closure's result reaches its input's lifetime only through the
// associated `Item` of the cursor its body creates.
fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}

enum Opt<T> {
    Some(T),
    None,
}

impl<T> Opt<T> {
    fn as_ref(&self) -> Opt<&T> {
        match self {
            Opt::Some(value) => Opt::Some(value),
            Opt::None => Opt::None,
        }
    }

    fn map<U, F: FnOnce(T) -> U>(self, f: F) -> Opt<U> {
        match self {
            Opt::Some(value) => Opt::Some(f(value)),
            Opt::None => Opt::None,
        }
    }
}

trait Cursor {
    type Item;
    fn step(&mut self) -> Opt<Self::Item>;
}

struct Bag([u32; 2]);

struct Walk<'a>(&'a Bag, usize);

impl Bag {
    fn walk(&self) -> Walk<'_> {
        Walk(self, 0)
    }
}

impl<'a> Cursor for Walk<'a> {
    type Item = &'a u32;
    fn step(&mut self) -> Opt<&'a u32> {
        let bag: &'a Bag = self.0;
        if self.1 < 2 {
            self.1 += 1;
            Opt::Some(&bag.0[self.1 - 1])
        } else {
            Opt::None
        }
    }
}

fn first<'a>(bag: &'a Opt<Bag>) -> Opt<Opt<&'a u32>> {
    bag.as_ref().map(|ns| ns.walk().step())
}

fn main() {
    let bag = Opt::Some(Bag([5, 6]));
    let found = match first(&bag) {
        Opt::Some(Opt::Some(value)) => *value,
        _ => 0,
    };
    check(found == 5);
}
