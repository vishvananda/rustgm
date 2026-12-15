enum Id<'a> {
    Empty,
    Key(&'a mut &'a u8),
}

impl<'a> Id<'a> {
    const NONE: Self = Self::Empty;
}

fn empty<'a, 'b>(_: &'a u8, _: &'b u8) -> Id<'b> {
    #[cfg(wrong_owner)]
    return Id::<'a>::NONE;

    #[cfg(not(wrong_owner))]
    Id::<'b>::NONE
}

fn main() {}
