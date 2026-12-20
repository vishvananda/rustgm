trait Arg<'a>: Sized {
    fn read(value: &'a str) -> Self;
}
impl<'a> Arg<'a> for &'a str {
    fn read(value: &'a str) -> Self {
        value
    }
}
struct Args;
impl Args {
    fn get<'a, T: Arg<'a>>(&'a self, key: &'a str) -> T {
        T::read(key)
    }
}
fn check(args: Args) -> &'static str {
    let answer = args.get("word");
    match answer {
        "word" => answer,
        _ => "missing",
    }
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let _ = check(Args);
}
