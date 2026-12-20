struct Row<'a>(&'a u8);
struct Rows<'a>(&'a u8);
struct Statement(u8);
struct Mapped<'a, F>(Rows<'a>, F);
type Answer<T> = Result<T, u8>;
impl<'a> Rows<'a> {
    fn mapped<F, B>(self, f: F) -> Mapped<'a, F>
    where
        F: FnMut(&Row<'_>) -> Answer<B>,
    {
        Mapped(self, f)
    }
}
impl Statement {
    fn query(&mut self) -> Answer<Rows<'_>> {
        Ok(Rows(&self.0))
    }
    fn query_map<F, T>(&mut self, f: F) -> Answer<Mapped<'_, F>>
    where
        F: FnMut(&Row<'_>) -> Answer<T>,
    {
        self.query().map(|rows| rows.mapped(f))
    }
}
fn main() {
    let mut stmt = Statement(42);
    let mut mapped = stmt.query_map(|r| Ok(*r.0)).unwrap();
    assert_eq!((mapped.1)(&Row(mapped.0.0)), Ok(42));
}
