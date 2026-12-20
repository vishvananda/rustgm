pub enum Group<'p> {
    Rows(&'p [&'p [&'p [&'p str]]]),
    Any,
}
pub struct List<'p>(pub &'p [Group<'p>]);
impl<'p> List<'p> {
    pub const fn new(g: &'p [Group<'p>]) -> Self {
        Self(g)
    }
}
pub const SET: List<'static> = List::new(&[
    Group::Rows(&[&[&["red"], &["green", "blue"]], &[&["pink"]]]),
    Group::Any,
]);
