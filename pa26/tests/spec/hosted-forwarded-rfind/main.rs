struct Indices<'a, I> {
    iter: std::iter::Copied<std::slice::Iter<'a, I>>,
}

impl<'a, I: Copy + 'a> Iterator for Indices<'a, I> {
    type Item = I;
    fn next(&mut self) -> Option<I> {
        self.iter.next()
    }
}

impl<'a, I: Copy + 'a> DoubleEndedIterator for Indices<'a, I> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.iter.next_back()
    }
    fn rfind<P>(&mut self, predicate: P) -> Option<Self::Item>
    where
        P: FnMut(&Self::Item) -> bool,
    {
        // Copied returns I. The bound above spells I as Self::Item.
        self.iter.rfind(predicate)
    }
}

fn main() {
    let mut values = Indices {
        iter: [6, 7, 8, 9].iter().copied(),
    };
    assert_eq!(values.rfind(|n| *n % 2 == 0), Some(8));
}
