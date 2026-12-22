trait Archive {
    type Id<K>;
    type View<'a, T>
    where
        Self: 'a,
        T: 'a;
    fn view<'a>(&'a self) -> Self::View<'a, Self::Id<u16>>;
}

fn main() {}
