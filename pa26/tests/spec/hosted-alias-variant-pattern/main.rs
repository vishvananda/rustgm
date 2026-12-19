// A variant path through an alias writes the enum's arguments on the alias
// segment, in patterns as in expressions.
#[derive(Clone, Copy)]
enum Slot<T> {
    Full(T),
    Empty,
}

type Alias<T> = Slot<T>;
type Bytes = Slot<u8>;

fn describe(slot: Slot<u8>) -> u8 {
    match slot {
        Bytes::Full(0) => 100,
        Alias::<u8>::Full(value) if value > 9 => value * 2,
        Alias::Full(value) => value,
        Bytes::Empty => 0,
    }
}

fn arguments(slot: Slot<u8>) -> u8 {
    match slot {
        #[cfg(variant_arguments)]
        Alias::Full::<u8>(value) => value,
        _ => 1,
    }
}

fn main() {
    let full = Alias::<u8>::Full(7);
    println!(
        "{} {} {}",
        describe(full),
        describe(Bytes::Full(12)),
        describe(Slot::Full(0))
    );
    println!("{} {}", describe(Bytes::Empty), arguments(full));
}
