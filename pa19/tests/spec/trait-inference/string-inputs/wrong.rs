trait Arg<'a>: Sized {
    fn read(value: &'a str) -> Self;
}
impl<'a> Arg<'a> for &'a str {
    fn read(value: &'a str) -> Self {
        value
    }
}
enum Maybe<T> {
    Some(T),
    None,
}
impl<'a, T: Arg<'a>> Arg<'a> for Maybe<T> {
    fn read(value: &'a str) -> Self {
        Maybe::Some(T::read(value))
    }
}
struct Args;
impl Args {
    fn get<'a, T: Arg<'a>>(&'a self, key: &'a str) -> T {
        T::read(key)
    }
}
fn check(args: Args) -> u32 {
    match args.get::<Maybe<u32>>("word") {
        Maybe::Some("word") => 42,
        _ => 1,
    }
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    if check(Args) != 42 {
        let _ = fail(0);
    }
}
