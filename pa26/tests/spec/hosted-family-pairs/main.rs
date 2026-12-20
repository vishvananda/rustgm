trait Store {
    type Code;
    type Pairs<'a>: Iterator<Item = (Self::Code, &'a str)>
    where
        Self: 'a;
    fn pairs(&self) -> Self::Pairs<'_>;
}
struct Table<B>(B);
impl<'a, B: Store> IntoIterator for &'a Table<B> {
    type Item = (B::Code, &'a str);
    type IntoIter = B::Pairs<'a>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.pairs()
    }
}
impl<B: Store> Table<B>
where
    for<'a> &'a B: IntoIterator<Item = (B::Code, &'a str)>,
{
    fn size(&self) -> usize {
        let mut n = 0;
        #[cfg(not(wrong))]
        for (_key, text) in self {
            n += text.len();
        }
        #[cfg(wrong)]
        for (_key, text, _) in self {
            n += text.len();
        }
        let mut pairs = self.into_iter();
        while let Some((_key, text)) = pairs.next() {
            n += text.len();
        }
        n
    }
}
struct Data(String);
impl Store for Data {
    type Code = u8;
    type Pairs<'a> = std::iter::Once<(u8, &'a str)>;
    fn pairs(&self) -> Self::Pairs<'_> {
        std::iter::once((4, &self.0))
    }
}
fn main() {
    let data = Table(Data(String::from("ab")));
    println!("{}", data.size() + 38);
}

impl<'a> IntoIterator for &'a Data {
    type Item = (u8, &'a str);
    type IntoIter = <Data as Store>::Pairs<'a>;
    fn into_iter(self) -> Self::IntoIter {
        self.pairs()
    }
}
