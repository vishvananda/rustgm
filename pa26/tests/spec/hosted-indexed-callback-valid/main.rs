struct Slot<F>(F);
impl<F> std::ops::Index<usize> for Slot<F> {
    type Output = F;
    fn index(&self, _: usize) -> &F { &self.0 }
}
impl<F> std::ops::IndexMut<usize> for Slot<F> {
    fn index_mut(&mut self, _: usize) -> &mut F { &mut self.0 }
}
fn main() {
    let mut n = 0;
    let mut table = Slot(|| { n += 1; n });
    assert_eq!(table[0]() + table[0](), 3);
}
