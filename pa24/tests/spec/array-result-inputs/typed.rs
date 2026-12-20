trait Sample {
    fn get() -> Self;
}
impl Sample for u32 {
    fn get() -> u32 {
        42
    }
}
impl Sample for u16 {
    fn get() -> u16 {
        2
    }
}
struct Group<T> {
    value: T,
}
fn sample<T: Sample>() -> Group<T> {
    Group { value: T::get() }
}
struct Row<T>(Group<T>);
impl<T> Row<T> {
    fn apply<U, F: Fn(Group<T>) -> U>(self, f: F) -> [U; 1] {
        [f(self.0)]
    }
}
trait Build {
    type Element;
    fn make(x: Self::Element) -> Self;
}
struct Word(u32);
impl Build for Word {
    type Element = u32;
    fn make(x: u32) -> Word {
        Word(x)
    }
}
impl Build for u16 {
    type Element = u16;
    fn make(x: u16) -> u16 {
        x
    }
}
struct Output {
    a: [Word; 1],
}
fn build() -> Output {
    let value = sample::<u32>();
    Output {
        a: Row(value).apply(|g| Build::make(g.value)),
    }
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    if build().a[0].0 != 42 {
        let _ = fail(0);
    }
}
