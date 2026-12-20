struct Indices<'a, I> {
    iter: std::iter::Copied<std::slice::Iter<'a, I>>,
}

impl<'a, I: Copy> Iterator for Indices<'a, I> {
    type Item = I;
    fn next(&mut self) -> Option<I> {
        self.iter.next()
    }
}

impl<'a, I: Copy + 'static> Indices<'a, I> {
    fn last_matching<P>(&mut self, predicate: P) -> Option<I>
    where
        P: FnMut(&'static <Self as Iterator>::Item) -> bool,
    {
        self.iter.rfind(predicate)
    }
}

fn main() {}
