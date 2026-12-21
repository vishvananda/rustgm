fn count(items: impl IntoIterator<Item = &'static u32>) -> usize {
    items.into_iter().count()
}

fn nested(items: impl IntoIterator<Item = Option<&'static u32>>) -> usize {
    items.into_iter().count()
}

fn main() {
    println!(
        "{} {}",
        count(std::iter::empty()),
        nested(std::iter::empty())
    );
    #[cfg(wrong)]
    {
        let local = 3;
        count(std::iter::once(&local));
    }
}
