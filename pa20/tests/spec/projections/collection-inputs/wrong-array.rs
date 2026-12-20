trait Feed {
    type Item;
    fn one(self) -> Self::Item;
}

impl<T: Copy> Feed for [T; 1] {
    type Item = T;
    fn one(self) -> T {
        self[0]
    }
}

fn choose<'a, F: Feed<Item = &'a u8>>(first: &'a u8, last: F) -> &'a u8 {
    if *first > 0 { first } else { last.one() }
}

const END: [&u16; 1] = [&42];

fn main() {
    let n = 7u8;
    let _ = 1 / ((*choose(&n, END) == 7) as u8);
}
