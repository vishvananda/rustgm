struct Record<P> {
    lines: Vec<P>,
}
trait Source {
    type Value;
    type Mapped<T>: Source<Value = T>;
    fn convert<T, E>(
        &self,
        f: &mut impl FnMut(&Self::Value) -> Result<T, E>,
    ) -> Result<Self::Mapped<T>, E>;
}
struct Line<T> {
    key: T,
}
impl<T> Source for Line<T> {
    type Value = T;
    type Mapped<U> = Line<U>;
    fn convert<U, E>(&self, f: &mut impl FnMut(&T) -> Result<U, E>) -> Result<Line<U>, E> {
        Ok(Line { key: f(&self.key)? })
    }
}
impl<P: Source> Record<P> {
    fn convert<T, E>(
        &self,
        mut f: impl FnMut(&P::Value) -> Result<T, E>,
    ) -> Result<Record<P::Mapped<T>>, E> {
        Ok(Record {
            lines: self
                .lines
                .iter()
                .map(|line| line.convert(&mut f))
                .collect::<Result<_, E>>()?,
        })
    }
}
fn main() {
    let original = Record {
        lines: vec![Line { key: 12u8 }],
    };
    let mapped = original.convert(|x| Ok::<_, ()>(x.to_string())).unwrap();
    #[cfg(wrong)]
    assert_eq!(mapped.lines[0].missing, "12");
    #[cfg(not(wrong))]
    assert_eq!(mapped.lines[0].key, "12");
}
