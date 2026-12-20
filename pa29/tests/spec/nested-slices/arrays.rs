pub enum Group<'p> {
    Rows(&'p [&'p [&'p u8; 2]]),
    Any,
}
pub struct List<'p>(pub &'p [Group<'p>]);
impl<'p> List<'p> {
    pub const fn new(g: &'p [Group<'p>]) -> Self {
        Self(g)
    }
}
pub const SET: List<'static> = List::new(&[Group::Rows(&[&[&1, &2], &[&3, &4]]), Group::Any]);
