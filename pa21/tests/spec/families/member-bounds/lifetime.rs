trait Borrow {
    type View<'a>
    where
        Self: 'a;
}

trait Archive<'a> {
    type Backing: Borrow<View<'a> = Self>
    where
        Self: 'a;
}

fn main() {}
