// The closure's result reaches its input's lifetime only through the
// associated `Item` of the cursor its body creates from a field of the input.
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

struct Holder {
    tag: u8,
    bag: Bag,
}

fn first<'a>(holder: &'a Opt<Holder>) -> Opt<Opt<&'a u32>> {
    holder.as_ref().map(|ns| ns.bag.walk().step())
}

fn main() {
    let bag = Opt::Some(Holder { tag: 1, bag: Bag([5, 6]) });
    let found = match first(&bag) {
        Opt::Some(Opt::Some(value)) => *value,
        _ => 0,
    };
    let tag = match &bag {
        Opt::Some(holder) => holder.tag,
        Opt::None => 0,
    };
    check(found == 5 && tag == 1);
}
