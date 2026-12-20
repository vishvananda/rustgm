trait Values {
    type Item;
    fn test(&self, value: &Self::Item) -> bool;
}

struct Bag;

impl Values for Bag {
    type Item = u8;
    fn test(&self, value: &u8) -> bool {
        *value == 42
    }
}

fn accept<S: Values>(values: &S, item: &S::Item) -> bool {
    values.test(item)
}

fn check<S: Values>(values: &mut S, item: &&S::Item) -> bool {
    accept::<S>(values, item)
}

fn main() {
    let _ = 1 / (check(&mut Bag, &&42) as u8);
}
