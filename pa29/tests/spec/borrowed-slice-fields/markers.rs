#[derive(Clone, Copy)]
pub enum Mark<'a> {
    Digit(&'a u8),
    Gap,
}

#[derive(Clone, Copy)]
pub struct Row<'a> {
    pub marks: &'a [Mark<'a>],
    pub label: &'a str,
}
