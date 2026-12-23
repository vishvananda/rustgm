#[derive(Clone, Copy)]
pub struct Pair(pub u8, pub u8);

#[derive(Clone, Copy)]
pub enum Item {
    Flags(bool, u8, bool, u32),
    Bytes(Pair),
    Words([u32; 4]),
}

#[inline(never)]
fn first(pair: &Pair) -> u8 {
    pair.0
}

#[inline(never)]
pub fn read(item: &Item) -> u8 {
    let copy = *item;
    match copy {
        Item::Flags(use_word, _, flag, word) => {
            if use_word {
                word as u8
            } else {
                flag as u8
            }
        }
        Item::Bytes(pair) => first(&pair),
        Item::Words(_) => 42,
    }
}

fn main() {
    for item in [
        Item::Bytes(Pair(202, 77)),
        Item::Bytes(Pair(55, 22)),
        Item::Flags(true, 0, false, 7),
        Item::Flags(false, 0, true, 8),
        Item::Words([0; 4]),
    ] {
        println!("{}", read(&item));
    }
}
